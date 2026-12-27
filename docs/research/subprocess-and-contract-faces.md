# 子进程生命周期与契约面：调研确认（原 M0 Spike 1+2）

> 依据：XUN 源码核查，不代替运行时验证（见 §5）。

## 1. 结论总览

| 原 Spike 项 | 判定 | 说明 |
|---|---|---|
| 1 子进程生命周期 | **go（附一项设计决策）** | Unix 优雅退出、就绪探测、日志、端口释放均确认可用；孤儿防护确认缺位（客户端侧解决）；Windows 优雅终止通道缺失（K-05 或硬杀，二选一） |
| 2 子命令与控制面集成 | **go** | 四个契约面全部机器可读，响应形状固定，无需内核改动（K-01 仍为导入预览的增强项） |

## 2. Spike 1 逐项结论：子进程生命周期

| # | 项 | 结论 | 证据 |
|---|---|---|---|
| 1.1 | 优雅退出（Unix） | ✅ 内核自带：SIGINT/SIGTERM → `stop_with_grace` 排水退出；SIGHUP 被消费忽略（无重载语义）；二次信号中止排水 | `xray-proxy/src/server.rs`（`run_until_signal` / `StopSignals`）；内核侧已有行为测试 `xray-bin/tests/shutdown_signals.rs` |
| 1.2 | 退出码语义 | ✅ 0 = 干净；2 = 强制/中止（排水超期或二次信号，`process::exit` 跳过 runtime drop、由 OS 回收端口）；1 = 运行错误。客户端状态机可据此区分三种结束原因 | `xray-bin/src/main.rs`（`run_server`） |
| 1.3 | 排水期限 | ✅ 默认 15 秒；配置键 `shutdown_grace_period`（秒，可选）可调 → 客户端装配器可写较短值（如 5s）以加快"停止"体感 | `xray-proxy/src/config/mod.rs`（`DEFAULT_SHUTDOWN_GRACE_SECS = 15`、`shutdown_grace()`） |
| 1.4 | Windows 优雅退出 | ⚠️ 内核只挂 Ctrl+C（注释明写 "best-effort"）。GUI 宿主无控制台 → 子进程**收不到 Ctrl+C**；`TerminateProcess` 硬杀可用但无排水（端口由 OS 回收）。→ 二选一：接受硬杀，或新增契约 **K-05**（§4） | `server.rs` `StopSignals`（`#[cfg(not(unix))]` 分支） |
| 1.5 | 就绪探测 | `GET /readyz` **免 Bearer**；200 仅表示本地入站监听已绑定，不证明远端连通；停止排水期翻 503，排水结束后才关闭 API。控制面断开不能证明进程已退出 | `server.rs`（`ready` 翻转点、`stop_with_grace` 注释）；`api.rs`（readyz 免鉴权分支）；`xrz-core/src/kernel_process.rs`（`reap_if_exited`） |
| 1.6 | 日志捕获 | ✅ tracing fmt subscriber 输出到 stdout，`--log-level` 控制级别。客户端需**专用线程持续读** stdout/stderr（OS 语义：管道满则写端阻塞——与内核无关的通用约束） | `xray-bin/src/main.rs`（`setup_logging`） |
| 1.7 | 孤儿防护 | ✅ 确认内核**无**任何父进程检测/自毁机制（全仓库 `prctl`/`pdeath`/`watchdog` 零命中）→ 必须客户端侧解决，方案见 §6 | 全仓库检索 |
| 1.8 | 端口释放 | ✅ 进程退出即 OS 回收监听 socket（内核注释明写 `process::exit` 交 OS 回收端口） | `xray-bin/src/main.rs` 注释 |

## 3. Spike 2 逐项结论：契约面集成

| 面 | 结论 | 证据 |
|---|---|---|
| `validate --json` | 固定内核支持 `valid` 与 `issues`，退出码与结构化结果共同判断；结构化校验不证明实际网络可用 | `crates/xrz-core/tests/contract.rs`、`crates/xrz-core/src/validate.rs` |
| `explain --json` | ✅ 顶层键集被内核测试钉死：`certainty / decision / input / notes / premises / rules`；可直接反序列化。调用形态：`-c` 是全局参数，须在子命令**之前**（`xun -c cfg explain --to host:port --json`） | `xray-bin/src/explain.rs`（`ExplainArgs` 与键集测试） |
| `GET /stats` | ✅ 200 `{"stat":{"name","value"}}`；缺 `name` → 400；不存在 → 404；`reset=1` 原子读并清零 | `xray-proxy/src/api.rs`（`route`） |
| `GET /stats/query` | ✅ `pattern` 为正则（非法 → 400）；200 `{"stats":[{"name","value"}...]}`；`reset` 同上。客户端可一次拉取自己装配的全部 tag 计数器 | 同上 |
| `GET /online` | 客户端场景不用（按 user email 查在线 gauge，本地 SOCKS 入站无 email 概念） | 同上 |
| `GET /sysstats` | ✅ 200 `{"uptime":<秒>, "mem_alloc_bytes":<字节>}` → 概览页"核心运行时长/内存"直接可用 | 同上 |
| `GET /readyz` | ✅ 纯文本 200 "ready" / 503 "stopping"；**免 Bearer**（健康探测不应携带凭据） | `api.rs`（免鉴权分支 + `plain_response`） |
| Bearer 鉴权 | ✅ 配置 token 后：缺/错 header → 401 + `WWW-Authenticate: Bearer`（RFC 6750），常量时间比较；未配置 token → 全放行。装配器固定生成随机 token | `api.rs`（`is_authorized` / `unauthorized_response` / `secrets_match`） |
| 方法约束 | ✅ 仅 GET 分支有处理，其余返回 404 | `api.rs`（模块注释 + `route`） |
| `version` | ✅ 输出 `XUN v<语义版本> — Be the wind.`；更新器读取 `--version` 的 `xun <语义版本>` | `xray-bin/src/main.rs`（`Commands::Version` → `print_banner`） |
| 计数器命名 | ✅ xray-core `>>>` 约定：`inbound>>>TAG>>>traffic>>>uplink|downlink`、`outbound>>>TAG>>>traffic>>>uplink|downlink`。tag 由客户端装配时自定 → 请求可预先构造 | `xray-proxy/src/stats/mod.rs`（`names` 模块） |

## 4. 新契约项：K-05（可选，P2）

**控制面关停触发**（如 `GET /shutdown` + Bearer）：供 Windows GUI 宿主优雅终止内核。

- 影响面：仅 Windows。Linux/macOS 经 SIGTERM 已完整覆盖。
- 默认决策：**M1 接受硬杀**（`TerminateProcess`；端口由 OS 回收，代价仅是未排水的在途连接——对"用户点停止"可接受），K-05 列入内核清单作可选增强，不阻塞任何里程碑。

## 5. 残留运行时项（调研无法替代，随 M1 首跑顺带实测，不阻塞）

| 项 | 验证方式 | 风险 |
|---|---|---|
| 冷启动耗时（spawn → `/readyz` 200） | M1 首跑计时 | 低（定性：Rust 二进制无重初始化） |
| Linux `pre_exec` + `PR_SET_PDEATHSIG` 行为（含父线程死亡语义、getppid 竞态校验） | M1 首跑：spawn 后强杀宿主，确认子进程收到 SIGTERM | 低 |
| Windows 全部行为（硬杀/Job Object/无控制台子进程） | CI runner（windows）或首批实机——本就因无实机延后 | 中（无法静态确认，已按 §4 默认决策规避依赖） |

## 6. 对 xrz-core 设计的直接输入

进程退出以宿主回收结果为准，错误时提供日志尾部供查看原因。

**终止与孤儿策略（按平台）**：

| 平台 | 终止 | 孤儿防护 |
|---|---|---|
| Linux | SIGTERM | `pre_exec` 中 `prctl(PR_SET_PDEATHSIG, SIGTERM)`（execve 保留该设置，无需内核改动；设置后校验 `getppid` 防竞态） |
| macOS | SIGTERM | 无内核级机制，依赖下次启动核对 pidfile 并清理，期间可能残留 |
| Windows | 默认 `TerminateProcess` 硬杀；K-05 落地后改控制面关停 | Job Object（`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`）；加入失败时孤儿防护降级 |

**控制面隔离**：`api.listen` 限回环地址，使用随机 Bearer token。
