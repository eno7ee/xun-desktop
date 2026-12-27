# 内核 DNS 与路由契约事实表（D-T1 交付物）

依据：XUN 发行版源码与 `xrz-model` 装配器。schema 权威文件在 `xun/crates/xray-proxy/src/config/`。

## 1. dns 配置块

- 顶层 `"dns"` 为 `DnsConfig`，`deny_unknown_fields`；字段全集仅 4 个：`servers`、`hosts`、`queryStrategy`、`disableCache`（dns.rs:36-56；入口 config/mod.rs:74-75）。
- `servers` 两种形式（untagged enum，dns.rs:60-68）：字符串 `"udp://host:port"` / `"tcp://host:port"` / 裸 `"host[:port]"`（UDP 缺省 53）；对象（deny_unknown_fields）：`address` 必填、`port` 缺省 53、`domains`（pattern 列表，命中的服务器先查）、`skipFallback`（不进回落序列）（dns.rs:71-90）。
- 服务器地址支持 DoH：`https://`（TLS）/ `h2c://`（明文），RFC 8484 POST over HTTP/2（dns.rs:8-11、156-175）。`"fakedns"` 需 fakeDns 引擎配置；`localhost`/DoQ 拒绝（dns.rs:13-14、178-184）。
- `hosts` 值为单个 IP 字符串或 IP 列表；域名值编译期拒绝（dns.rs:92-101、394-399）。键缺省精确匹配，也接受 `full:`/`domain:`/`geosite:` 前缀（matcher/mod.rs:37-44、dns.rs:387）。
- `queryStrategy`：`UseIP`（缺省）/`UseIPv4`/`UseIPv6` 及别名；未知拼写**报错**；`UseSys` 拒绝（dns.rs:100-116）。
- 查询语义：hosts 先行（TTL=10）→ 域名过滤命中者按配置序 → 未命中且非 skipFallback 者按配置序 → 全空回落 `servers[0]`；首个非空结果胜（dns.rs:39-40、docs/design/dns.md §3）。
- 不支持且解析期报错：`clientIp`、`disableFallback`、`tag`、`expectIPs`（deny_unknown_fields；docs/design/dns.md §1）。
- 不配 `dns` 时路由 IP 维度只匹配 IP 字面量目标（config/mod.rs:70-74；router/mod.rs:544-549）。路由解析与拨号解析分开：客户端装配的 freedom 出站没有设置 `domainStrategy` 或 `targetStrategy`，采用默认 `AsIs`，即使已配置 `dns`，直连域名拨号仍经系统解析器（v0.5.0 config/outbound.rs:146-156、handler/direct.rs:49-56）。
- `protocol: "dns"` 出站存在（任意 tag，靠路由规则导向；要求已配置 dns 模块否则启动报错；缺省 A/AAAA 走本地解析器、其余拒绝）（config/outbound.rs:134-184；dispatcher.rs:247-261；dns_outbound.rs:1-13）。

## 2. routing 配置块

- `RoutingConfig` 字段全集：`domainStrategy`、`balancers`、`rules`、`geoAssetDir`；无 `prioritizedDomain`（未知键报错）（routing.rs:12-33）。
- 规则字段全集（`RoutingRule`，deny_unknown_fields）：`type`（仅 `field`）、`domain`、`ip`、`protocol`（仅 TCP sniff 的 `http`/`tls` 可命中；UDP 永不命中）、`port`（字符串，单值 / `start-end` 闭区间 / 逗号列表，`u16` 且起点不得大于终点；router/mod.rs:777-810）、`sourcePort`、`network`（tcp/udp/tcp,udp）、`inboundTag`、`outboundTag` 与 `balancerTag`（互斥，双设或双缺编译报错）（routing.rs:136-179；router/mod.rs:716-724、820-825）。**无** `geoip`/`geosite` 独立字段（写进 `domain`/`ip` 列表）、**无** `source` 源 CIDR 维度、`user`、`attr`。
- domain pattern：`full:`、`domain:`（标签边界）、`keyword:`、`regexp:`、`geosite:<tag>`（`tag@attr` 拒绝）；裸 pattern = 子串（matcher/mod.rs:40-74）。
- ip pattern：CIDR / 裸 IP / `geoip:<cc>`；`geoip:private` **免数据库**内置（RFC1918/环回/链路本地/CGNAT/ULA/::1）；`geoip:!neg` 拒绝（matcher/ip.rs:170-238）。
- balancers：`tag`+`selector`（前缀匹配）+`strategy.type`（`random` 缺省/`roundRobin`；`leastping`/`leastload` 拒绝）+`fallbackTag`（routing.rs:102-128）。
- 出站 tag 非内建：出站表由配置 `outbounds` 数组构成，第一个是缺省路由；协议词汇仅 `freedom`/`blackhole`/`vless`/`dns`；规则引用不存在 tag 启动报错（dispatcher.rs:225-247、355-357、370-377；config/outbound.rs:27-54）。explain family 名：freedom/vless/reality/dns/blackhole（dispatcher.rs:83-91）。
- 匹配语义：规则按数组序线性，首条命中即胜，否则缺省出站；规则内维度 AND、维度内 OR；求值序 `inboundTag→network→port→sourcePort→domain→protocol→ip`，首个未命中维度短路（router/mod.rs:174-185、541-662）。`domainStrategy`：`AsIs` 缺省/`IPIfNonMatch`（首趟全空→解析→仅 IP 规则重走）/`IPOnDemand`；未知报错；IP 字面量目标永不匹配 domain 维度；每次决策最多一次解析（router/mod.rs:49-76、633-653、710-715、760-775）。

## 3. geo 资产

- 加载：`routing.geoAssetDir` → `XRAY_LOCATION_ASSET`；文件名固定 `geosite.dat`/`geoip.dat`（v2ray protobuf）；只解码被引用 section，首次引用解码后全进程共享（matcher/geo.rs:17-50；geodata.rs:1-12）。
- 目录或文件缺失**启动失败**（仅当规则/服务器/hosts 真正引用 geo pattern 时才读取）；section 缺失报 `geosite.dat has no section for "<TAG>"`（router/mod.rs:362-374；geo.rs:57-62、109-140；routing.rs:27-32）。
- `cn`/`private` 即资产 section 名，内核无内置别名表；唯一免数据库特例是 `geoip:private`（geo.rs:104-122；ip.rs:217-221）。

## 4. explain 子命令

- 读取配置文件本地重放（非运行中服务）：`load → compile → dispatcher.explain_route`；用法 `xun -c <path> explain --to host:port --json`（explain.rs:54-99；tests/route_explain_e2e.rs:43-60）。
- 参数：`--to` 必填、`--inbound`（缺省第一个有名入站）、`--network`、`--source`、`--protocol`、`--sniff-domain`、`--resolve`（允许真实 DNS 查询；不给则 IP 维度按空集评估并标注）、`--json`（explain.rs:17-52）。
- 输出顶层键：`input`/`premises`/`rules`/`decision`/`certainty`/`notes`（schema 钉子测试 explain.rs:350-371）。`rules[]` 含 `index`、`summary`、`target`、`matched`、`evaluated`、`first_miss_dimension`、`dimensions`；`decision` 含 `outbound`/`outbound_type`/`balancer`；`certainty` = `definitive`/`assumption`（任何假设前提整体降级）；`premises.dns.mode` = resolve/no-resolve（dispatcher.rs:1075-1234）。输出保证不含凭据词汇（explain.rs:415-432）。

## 5. sniffing

- 入站 `sniffing` 块：`enabled`（缺块即关）、`destOverride`（tls/http/quic/fakedns；空列表仍产出协议元数据）、`routeOnly`（sniff 域名只进路由视图，出站拨原始目的地）、`domainsExcluded`（inbound.rs:49-94；compile.rs:619-642；dispatcher.rs:584-589）。
- 内核只 sniff TCP（http/tls）；UDP 仅 QUIC/uTP 特例（dispatcher.rs:666-709）。
- v0.5.0 回环对照：SOCKS5 TCP 和 HTTP CONNECT 隧道发送合成 HTTP 请求或 TLS ClientHello 时，开启嗅探会命中相应 `protocol` 条件；直接发给 HTTP 代理的普通 GET 不命中。设置 `routeOnly: true` 后，Host/SNI 与拨号 IP 不同时本地服务仍从原 IP 和端口收到字节。调试级别会输出识别的域名。这些对照不证明外网连通或 TLS 握手成功。
- SOCKS/HTTP 入站下，应用经代理提交的目标本身就是域名，domain 维度可直接命中——**域名分流不依赖 sniffing**；sniffing 仅影响 `protocol` 维度与 IP 字面量目标的改写。

## 6. 客户端装配和离线验证

设置语义见 [DNS 与分流规格](../specs/SPEC-dns-routing.md)。装配入口见 `crates/xrz-model/src/assemble.rs`；`crates/xrz-model/tests/kernel_validate.rs` 用发行版内核核对装配结果。

固定内核 v0.5.0 的离线反例：在 `dns.hosts` 将 `example.test` 固定为 `192.0.2.9`，仅设一条 `192.0.2.9/32` 直连规则。对 `example.test:53` 执行 `explain --network udp --resolve --json`，两种配置的 `premises.dns.mode` 均为 `resolve`：

| domainStrategy | 输出证据 | 结论 |
| --- | --- | --- |
| `AsIs` | 无 `resolved`，`notes` 提示没有规则需要解析 | 未命中 IP 规则，不证明解析服务可用或不可用 |
| `IPOnDemand` | `resolved` 为 `192.0.2.9` | 命中 IP 规则，证明解析了静态映射，不证明访问过上游 |

端口语法见 §2，客户端预检不能替代内核 `validate`。`validate` 接受域名字符串中的逗号，不表示它会拆成多项。普通域名列表须由客户端拆为数组，保留正则等表达式内部的逗号。

## 7. 契约缺口清单（客户端想做但内核没有）

1. 规则无 per-rule 启停字段——客户端如需`禁用规则`须在客户端模型层持有 enabled 并在装配时跳过（不改内核）。
2. 无规则测试/延迟选择类 balancer 策略（leastping/leastload 拒绝）——多节点智能选择不可用；与客户端单节点切换模型一致，v1 不暴露 balancers。
3. 无 `source` 源 IP 维度、无 `expectIPs`、无 `clientIp`/`disableFallback`/dns `tag`——UI 不得暴露。
4. DNS 出站（hijack DNS 查询经隧道）内核支持但属高级场景——v1 不暴露，记为后续增量。
