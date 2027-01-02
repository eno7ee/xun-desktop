# 验证说明

## 日常开发

在仓库根目录按测试目标构建，避免先链接全部集成程序再筛用例：

```sh
sh scripts/ci-local.sh focus xrz-app proxy::tests
sh scripts/ci-local.sh focus crates/xrz-app/tests/console/console_stage.rs single_node
```

第一个参数为 crate 名（仅库单测）或集成测试文件，第二个参数可省略，按测试名子串匹配。目标不存在、零匹配、测试失败都会非零退出。该命令不推断调用方，不跑文档测试、忽略用例或平台默认 feature，也不安装内核。

跨模块改动要同时验证接口和实际调用方。共享夹具改动、跨 crate 或无法确定范围时运行 `sh scripts/ci-local.sh tests-linux`（含工作区文档测试），并按平台和改动类型补充其他门禁。需要真实内核时先读[内核测试](#内核测试)，不能把提前返回视为覆盖。

在 `crates/xrz-app/tests/` 对应组的 `main.rs` 声明新增模块；`focus` 传模块路径只运行该模块，传 `main.rs` 选择整组。操作环境变量或替换探测后端前先持有公共环境守卫，直到应用退出和后端恢复。`DataDirGuard` 已持有 `EnvGuard`，两者不能嵌套获取同一把锁。不要另建模块私锁。

## 本地门禁与 CI

- `sh scripts/ci-local.sh docs`：当前状态文档日期与仓内链接。链接检查覆盖已跟踪及未被 Git 忽略的未跟踪 Markdown，被忽略的文件不检查。`workflows`：步骤映射、actionlint、Shell 语法与 ShellCheck。Linux CI 使用固定摘要的 actionlint 和 ShellCheck；本地使用 PATH，不自动安装。
- `sh scripts/ci-local.sh push` 用于日常代码；`all` 另做 Windows release 资源交叉验收。用 `sh scripts/ci-local.sh repro` 查各项复现命令。`linux-native` 需要 GTK 4.14+、WebKitGTK 6.0、Clang 开发依赖。`linux-bundle` 独立运行。
- [混合界面](desktop-ui.md)或原生导出变更另跑 `sh scripts/test-tsx.sh`。先准备[固定内核](#内核测试) `bin/xun`。脚本检查 `App.tsx` 构建、内嵌入口编译、TypeScript 与隔离交互。`hybrid-tests` 需要同一次构建的源代码包和能力清单，脚本设置路径并串行运行。默认工作区和 `focus` 不启用该 feature。Windows 和 macOS 的独立程序另在空目录核对，不依赖 `nsh/` 即可打开主窗口及设置。
- 仓库提供 `.githooks/pre-push`。先用 `git config --get core.hooksPath` 和 `git rev-parse --git-path hooks/pre-push` 核对已有 Hook；确认可以切换后，执行 `git config --local core.hooksPath .githooks`。该配置对仓库内所有 Hook 生效，不合并旧 Hook。用 `git config --local --unset core.hooksPath` 撤销本地覆盖（先前有自定义路径时还原原值）。
- Hook 只验证当前检出的提交，拒绝有已跟踪差异的推送。纯 Markdown 走 `docs`，日常代码走 `push`，版本标签、新引用、比较基线缺失、`KERNEL_VERSION`、资源、工作流和发行/打包脚本变更走 `all`。不能确定覆盖范围时手动跑 `all`。
- 直接推送分支（包括 `main`）不触发远程 CI。若分支已有 PR，更新 PR 仍触发 `pull_request` 检查，包括纯文档改动。同一 PR 的新运行会取消进行中的旧运行。
- 远程构建使用 Actions → `ci` → Run workflow，或推送 `v*` 发布标签。手动构建不发布，平台选项和依赖见[产物门禁](specs/SPEC-artifact-gating.md#契约)。
- 只需未签名 Windows 测试包时，手动选择 Linux `none`、勾选 Windows 和未签名测试包（`windows_test`），不勾选 macOS。同次双平台检查通过后下载 `xun-desktop-windows`。
- 手动勾选 `fast` 时，所选平台都生成 `fast-xun-desktop-*` 开发包，不签名、不公证。只对 `nsh package` 的 runner 关闭 LTO、设置 16 个代码生成单元、优化等级 2 和调试信息 0。保留 `describe`、双平台门禁与归档检查。包附 `FAST-BUILD.txt`，不得用作正式候选。Linux 本地用 `FAST_BUILD=true sh scripts/ci-local.sh linux-bundle`，输出 `.nsh/linux-fast/`，与 `.nsh/linux-release/` 分开。
- 对照相同提交、平台、构建模式和缓存状态的 Job Summary：`cache exact` 为 rust-cache 键命中，`Fresh`、`Compiling` 为 Cargo 详细日志行数，`final crate to finish` 从入口 crate 开始编译计到整个 profile 完成，包含可能重叠的依赖、代码生成、LTO 和链接。缺少对应行时查看原始构建日志。打包工作区独立解析依赖；标准 Cargo 使用根 `target/`，自定义 Cargo 可能另选目录。
- Linux 快门测试使用 `CARGO_PROFILE_TEST_DEBUG=0 sh scripts/ci-local.sh tests-linux`，本机默认测试配置不变。保留调试断言和符号名，但回溯可能缺少源码行号；排错时去掉变量重跑对应目标。Job Summary 记录缓存精确命中及测试前后工作区所在分区的可用空间（不是峰值）。对照日志中 Cargo 的 `Finished`、nextest 的 `Summary` 和缓存传输耗时，冷缓存与热缓存分开比较。
- Windows 门禁也使用 `CARGO_PROFILE_TEST_DEBUG=0`，排错需要源码行号时取消该变量。PR 即使测试失败也可保存 Rust 依赖缓存，其他 PR、主分支与标签不会读取该 PR 的缓存。检查始终重新执行。
- Linux、Windows 同时排队，打包等待两项都通过。按触发类型、缓存命中和完成阶段分组，分别比较创建到完成的时长、各任务排队时间与 runner 总用时。Windows Job Summary 中 `exact` 表示缓存键精确命中，`fresh` 和 `rebuilt` 分别统计首次编译命令实际复用和重建的 Cargo 产物，包含工作区目标。更换缓存键后先记录冷启动，再对比至少三次仅修改项目源码的热启动。正式发布和远端分支保护需单独验收。
- `sh scripts/ci-local.sh check-nsh` 核对当前 CLI 与应用的 `nsh-core` 精确版本。升级时核对 [NSH 稳定版](https://github.com/longbridge/nsh/releases/latest) 与 [官方安装 Action](https://github.com/native-shell/setup-nsh/releases/latest) 的发布提交。同步预览、正式工作流与 Cargo 依赖，运行 `scripts-tests` 检查版本和提交是否一致。

Windows 的 `windows_registry` 测试会改动当前用户的代理设置，只在隔离用户或托管运行器上执行。`.config/nextest.toml` 将同一次 Nextest 运行中的注册表测试串行调度；同一用户不要并行启动多次测试。用 `cargo nextest show-config test-groups --locked -p xrz-sysproxy` 核对分组。

### 正式候选包验收

从同一次构建下载并解包四个 artifact，保留各自目录名，在其父目录之外执行 `python3 -B scripts/release.py --verify ARTIFACTS`。记录提交、运行链接、系统与架构、文件摘要。预检不写候选目录、不访问发布接口。不同构建即使版本相同也不能混用。按[签名与公证规则](release/signing.md)对照随包说明与实际签名，再验证应用对内核和资源的使用。

**重复验收同一批包**：在与远程 `main` 一致的干净检出中，用具有 Actions 和仓库读取权限的 GitHub CLI 执行 `python3 -B scripts/candidate.py RUN_ID --out ARTIFACTS`。目标目录必须尚不存在，父目录必须存在。仅接受 24 小时内首次手动运行的完整签名候选。脚本逐份核对 GitHub 摘要、解包并执行上述预检，复查来源后才保留结果。保存命令输出中的 artifact ID 和摘要。后续本地检查可重复使用这个目录。原生签名与公证仍须实测；此命令不触发工作流，标签发布仍全量构建。

若 macOS 任务没有执行任何步骤，可用 `python3 -B scripts/candidate.py RUN_ID --diagnose-macos` 核对当前 `main` 近 24 小时首次手动运行的托管 ARM64 容量注释，单独记录排队时间。获授权后可只重跑未分配机器的任务排查；保留运行 ID、尝试序号和提交。诊断包不替代完整验收，不切换 Intel 架构或跳过门禁。

**归档复验**：使用相同工具版本、相同输入文件及权限，固定 `SOURCE_DATE_EPOCH` 为同一提交的 `git log -1 --format=%ct`。Linux 将第一轮 `.nsh/linux-release/` 移至独立目录，再次打包，在第二轮输出目录用 `sha256sum -c 第一轮目录/SHA256SUMS-linux.txt` 核对四个包。Windows 在两份相同的签名后 `bundle` 目录上分别执行 `bash scripts/windows-archive.sh`，比较最终 ZIP 的 SHA-256。记录编译输入、工具和时间基准；签名后不得修改程序字节。

| 平台 | 原生验收 |
| --- | --- |
| Windows x86_64 | ZIP 解包后检查签名、运行时、协议注册及内置内核；独立 EXE 另验缺内核引导，不能当安装器 |
| macOS | 分别核对 `Contents/Helpers/xun` 和 `.app` 的签名，验证公证、装订及首次打开。隔离数据目录下核对首次复制、已有内核不覆盖、失效 `XC_KERNEL_BIN` 不回退；更新可写副本后重新验证 `.app` 签名。裸程序和原始预览另验缺内核引导 |
| Linux x86_64、aarch64 | 分别安装 DEB、RPM 并从桌面启动；运行 AppImage 及解包后的 AppRun，核对图标、字体、协议、内置内核和版本 |

各平台用独立用户目录验证导入、本地启动、停止、退出、重开；核对系统代理和登录项恢复后再卸载或清除便携包，检查系统入口残留。真实接管需获准的隔离桌面，按下文执行。

候选包需断网首启，核对数据目录 `geo/geosite.dat` 与包内文件、`resources/geo/SHA256SUMS` 一致，默认无 `geoip.dat`。验证国内域名直连、专项代理预设、内核装配与离线试算。再次启动、清除目录设置或指定自己的目录后，不应覆盖用户数据。另测升级用户手动恢复、单独下载 IP 库并补齐国内直连、取消、无变化更新与分类不兼容。双库基线应核对两份摘要。

## 设置与诊断交互

- 完整应用的桌面交互测试使用 `common::desktop_app()` 或 `common::desktop_config`，按需覆盖 OS；在主窗出现后设置预览尺寸。独立分区宿主不创建桌面窗口，沿用单画布夹具。
- 在导入、域名匹配与 DNS 诊断中检查下拉框：键盘选择、Esc 取消、焦点返回、选中勾及错误朗读。分别点击后台通知正文和操作，核对诊断与网络设置的落点；故障解除后旧操作只显示主窗。检测只在用户明确发起后开始，控制台与诊断页共享取消和结果。
- 在桌面默认尺寸及最小可用尺寸分别检查浅色、深色、放大文字与减少动态效果。键盘切换诊断视图，打开错误记录、关闭后核对焦点。检查概览的图标、读数、历史状态，确认未检测时不显示绿色通过。检查按钮悬停、按压、控件间距、行高、圆角和对齐。
- 在分流试算失败时选「查看日志」，检查直达与过滤范围；切到事件再返回，核对搜索条件。改变偏好后切到概览，确认未保存状态与放弃入口可达。小窗口中核对列表滚动、日志操作与固定保存栏。
- 使用模拟数据分别测试含标识符的节点、系统代理绕过条目、凭据与失败事件。核对「复制给 AI」、两种报告预览、复制、导出与取消。严禁把真实诊断材料上传到外部服务进行验收。
- 无服务器时新增 Hosts，确认显示「仅静态映射 · 无上游」。核对 DNS 缓存、真实查询授权、嗅探范围与调试日志风险。展开详情不得查询。检查网络绕过条目的去重、移除、放弃与应用；移除只改草稿。

## 内核测试

`sh scripts/ci-local.sh cross-windows` 单独编译 `xrz-core` 的 Windows 测试，检查其 Windows API 依赖是否完整，再执行应用与系统代理的交叉 Clippy。单独编译可发现联合构建时由其他包启用的依赖特性。真实内核契约由 Windows 原生门禁执行。

`xrz-core` 的 `contract`、`e2e`、`kernel_process` 和 `xrz-app` 控制台中启动真实内核的用例在 Nextest 的 `kernel-ports` 组内串行运行。用 `cargo nextest show-config test-groups --locked --no-default-features -p xrz-app --test console` 核对分组。同一配置的端口同时预留，测试进程释放端口到内核绑定之间，其他进程仍可能抢占；遇到冲突保留报错，不自动重试。

运行内核门控测试前，使用 `sh scripts/fetch-kernel.sh` 将固定内核安装到仓库根 `bin/`。凭据、稳定版检查和升级流程见[内核发布通道](release/kernel-releases.md)。缺少内核时应报告显式 SKIP 的范围。

Windows 常规测试保留无内核环境，汇总显式 SKIP 提示（不是 Nextest 的过滤计数）。随后安装固定内核并运行 `sh scripts/ci-local.sh kernel-smoke`。Linux 可在本地复现同组测试，但不覆盖 Windows 原生行为；Unix SIGTERM 退出断言不能当成 Windows `TerminateProcess` 验收。

`kernel-smoke` 核对 `bin/xun`（Windows 为 `bin/xun.exe`）与 `KERNEL_VERSION`，验证 CLI、控制面、启动与节点切换，再分别运行 `xrz-core` 的 `inspection::tests::pinned_kernel_contract` 和 `xrz-app` 的 `updater::tests::pinned_kernel_file_install`。脚本传入已核对的绝对路径，不采用外部候选版。缺内核、版本不符、扩展用例零匹配或失败均阻断冒烟。安装测试在独立目录核对暂存副本的版本探测、首次安装和替换。扩展契约覆盖 `capabilities`、`config schema`、`validate --json-v1`、同文件与域名策略变更的 `config diff`、`doctor` 和回环实例 `status`；不替代下方其余候选版验收。

### 网络设置验收

- 先用 `sh scripts/ci-local.sh focus xrz-model` 和 `cargo test --locked -p xrz-model --no-default-features --test kernel_validate` 核对旧设置、装配与固定内核，再用 `sh scripts/ci-local.sh focus crates/xrz-app/tests/preferences/routing.rs` 验证交互。未安装内核时不得把提前返回计为内核通过。
- DNS：使用 `example.test` 的静态 Hosts 和文档保留地址，校验命中、不命中、空结果和双栈策略。设置无关的缺失 Geo 分类，再分别运行 DNS 测试与路由解释，前者不应因后者的规则失败。Hosts 命中不证明 DoH 可用；真实服务器测试单独授权，记录访问目标。
- 协议条件：用固定内核的 `explain --protocol http`、`--protocol tls` 与无假设重放对照；只说明模拟的规则选择。实际嗅探另用临时回环服务和自建客户端，比较开关前后 HTTP 与 TLS 首段的去向，不接触其他应用流量。嗅探域名与拨号目标不同时核对实际收件端。
- 固定出口：分别从分流面板和节点菜单新增规则；取消不得改变选择和磁盘配置。保存后切换当前节点，对比两个出站的目标。检查重名、改名、运行中修改连接参数、停用规则、批量删除、引用丢失及历史回退；不得静默替换为当前节点。隐私模式下检查菜单、列表、解释与错误反馈。
- 代理：自动化只用假代理或隔离的内存后端。隔离桌面另核对手动代理、PAC、自动发现、IPv6 回环、多网络服务、权限拒绝、切换中断和第三方改写。分别记录写前、写后、恢复后的读数与请求行为，不能用设置回读代替请求结果。
- 内核检查：旧版无 `capabilities` 时能继续启动和校验。对候选版先检查 `capabilities --json-v1`、`config schema`、`validate --json-v1`、`doctor --json-v1`，再用两份隔离配置测试 `config diff OLD NEW --impact --json-v1`，分别覆盖相同配置、只改域名策略、修改 DNS 和无效配置。检查输出不得出现配置正文或令牌。`status` 的正例需要本客户端启动并拥有的回环实例。
- 候选版实测：`XUN_INSPECTION_CONTRACT_KERNEL=/绝对路径/xun sh scripts/ci-local.sh focus xrz-core real_v06_contract_is_optional_via_explicit_environment`。仅指定可信二进制；测试会在本机回环地址启动临时内核，等待就绪、查询 `status` 后停止。不设置该变量时不会运行真实候选版，不能据此宣称新版兼容。该变量不替换正式内核路径 `XC_KERNEL_BIN`。

### P08 / P16 计时

Linux 可选运行真实原生内核与 NSH headless 测试：准备已核验的 `bin/xun` 或设置 `XC_KERNEL_BIN`，然后执行 `cargo test --locked -p xrz-app --no-default-features --test diagnostics ux_timing:: -- --ignored --nocapture`。缺少内核时测试失败，不计为已测。`XRZ_UX_NODES` 设置节点数，默认 3，范围 2–10000；使用独立数据目录、回环节点和本机临时端口，不进行外部探测。端口释放后存在被其他进程抢占的竞态，遇到冲突应记录失败。

输出单位为微秒：`mount_us` 从 headless 引擎启动到停止状态与内核开关可见；`start_us` 从点击到运行中可见；`open_us` 从点击节点选择器到目标行可见；`switch_us` 从选择节点到切换成功提示可见；`stop_us` 从点击到已停止可见。最多测两个不同目标节点。切换前确认 SOCKS5 入站握手，切换期间每次握手超时 40 ms、间隔 4 ms，最多观察 5 秒；`outage_us` 是首次失败到随后首次成功的采样间隔，`returned_us` 从选择操作开始计时。未捕获失败输出“未观测”，不是零中断；有失败但窗口内未恢复单独标明。采样不能证明真实业务流不中断，也不测外网连通性。该测试不包含真实桌面窗口和应用进程冷启动，不能称为桌面冷启动成绩。

同时记录 `start_batch_us`、`open_batch_us`、`switch_batch_us` 和 `stop_batch_us`，分别以观察到含“运行中”、目标行名称、成功提示和“已停止”的首个 NSH 文本挂载批次为终点。100 个节点以上还会在停止后重新打开列表，输入末行的数字编号，记录从输入到该行文本挂载的 `search_batch_us` 和测试驱动确认的 `search_us`。批次表示引擎向宿主交付内容，不是屏幕已绘制；常规计时包含 headless 的按下、动画与空闲等待，连续操作时可显著晚于该批次。不要混合这两种口径。

另在 Linux 执行 `cargo test --locked -p xrz-app --no-default-features --test diagnostics switch_safety:: -- --ignored --nocapture --test-threads=1`，验证拒绝校验时保留原进程、启动失败时恢复原运行配置，以及遗留进程缓慢退出期间主窗可用但禁止启动。需要真实内核和可执行脚本的独立临时目录；测试只使用回环节点和自建子进程。

原生手工计时另在隔离桌面和独立用户数据目录进行：记录系统、硬件、构建、内核版本、节点数和冷热状态；关闭应用并确认进程退出，从启动可执行文件到主窗口可交互计时，分别记录冷启动及多次热启动。用回环测试节点依次从点击内核开关到运行中、打开节点选择器到目标显示、选择节点到成功提示、点击停止到已停止计时；本机 SOCKS5 握手若需连续采样，记录采样频率、超时与未观测情况。重复多次保留每次结果，不将 headless 数据与真实桌面数据混为一谈；不得向外部目标发起探测。

## 桌面窗口与托盘验证

在独立数据目录分别验证 Windows、macOS 和 Linux。明暗主题下检查主窗和设置窗的标题栏高度、图标、拖动区域与系统按钮避让。关闭设置窗后主窗仍可操作，重开设置时未保存的绕过列表仍在。

在 Windows 100% 和 150% 缩放及 macOS 上，分别保存默认和高级视图，完全退出后从发行包冷启动。核对首帧按对应宽度在可用工作区居中，无先在左上角显示再跳动；小工作区检查标题栏可达。在多屏环境把窗口拖到副屏，隐藏到托盘后唤回或重复启动，确认保留位置；切换视图再切回，确认保留原水平锚点。Linux 记录桌面环境的实际放置结果，不要求应用强制定位。

在 760×600 和 960×720 设置窗分别用键盘和指针展开、收起 DNS 配置对照与内核检查详情。确认焦点留在触发项、内容可滚动到末尾，操作不触发新查询或检查。放大字号后核对警告、未验证状态和保存操作仍可见或可滚动到达。主窗核对系统代理适用范围的展开与收起不改变开关状态。

通过主窗「编辑规则…」打开分流。分别载入 0、8、24 条遮蔽警告，在 960×720 下检查列表仍可操作。打开详情并定位最后一条，按空格确认仅该行开关改变，再按一次恢复；筛选、编辑、撤销后核对原行号。先停用第一条，再通过全局档的规则档试算命中第二条，确认结论、轨迹和定位一致，返回后实际档位和系统代理不变。添加专项代理再预览国内直连，核对位置、重复、冲突和取消行为；同时修改 DNS 时检查保存栏差异与重启提示。

在「关于」切换稳定版和预览版，重启核对选择。切换不发请求，检查期间锁定渠道，渠道切换后撤下旧结果。无对应包时核对中性状态；分别检查旧 Windows 预览、跨平台包、较低版本、同版本正式版和无法访问发布源。打开发布页前确认仓库与原始标签；内核更新仍只用稳定版。

Windows 和 macOS 默认关闭主窗后，核对窗口已隐藏而非最小化、内核未停止。分别通过托盘菜单和重新打开应用唤回；另在托盘图标不可见时验证重新打开仍有效。关闭隐藏偏好后再按主窗 ×，以及在 Linux 上按主窗 ×，应进入退出流程。

选好节点后分别模拟缺少内核、指定路径失效，从主窗、托盘和应用菜单进入「设置 → 内核」。用可信测试文件取消首次安装，确认没有执行文件。模拟本地安装失败后检查恢复动作不访问网络。运行中取消更新或回退，确认原进程和连接不受影响。

用受控回环节点完成隧道检测，停止再启动，未重新检测前不能把上次成功当成当前可用。用模拟 DNS 依次执行 A 成功、A 超时、B 成功，对照不得将 A 标成当前成功。

把主窗分别放在屏幕中央和左右边缘，从更多菜单及应用菜单往返切换默认与高级视图，途中快速反向。确认主窗不累积偏移，设置窗不跟随调整，主开关和底部控件不闪空、不上下跳动，节点面板与搜索内容按最终选择恢复。分别在亮色、暗色及减少动态效果下检查；另用窄屏预览跨过 859/860 点验证入口与分栏互斥。Headless 可核对控件身份、坐标与动效指令，实际流畅度需真机确认。

Windows 在 150% 显示缩放、应用标准字号下检查默认窗（560 × 720 逻辑点）。使用长名称的本机回环 IPv4 节点，确认超宽时名称保留首尾、悬停可读全名，短名称不省略。停止内核后点击连通检测；结果出现时本地端口标题仍完整可见，无需滚动。展开端口，确认标题与按钮留有间距，SOCKS、HTTP 和五位端口号均不折行。两种视图分别进入隐私显示，检查标题不贴顶、开关与匿名节点对中、上下留白均衡；放大字号后检查滚动能到达完整的复制警告。

在高级列表首行、末行和快速切换中悬停长名称节点，检查明暗主题下提示内的名称与地址清晰可读、不与底层文字重叠。连续收藏和取消，检查星标随最终状态显示或隐藏，行高和延迟列位置不变；开启减少动态效果后星标直接切换。

分别从节点名和快捷键打开快速切换。标准字号下，方向键、回车、Esc 提示与运行中的重启提醒同排显示；放大文字后各组可换行。核对搜索有内容时 Esc 清空、空搜索时关闭，无结果时不提示回车切换。用读屏核对按键名称和代理中断提醒，信息图标应播报「适用范围」与展开状态。

NSH 的 Web 预览可检查提示全文与布局，单行中间省略时节点名称首尾是否完整需在桌面端验收。

在独立数据目录模拟慢盘，分别记录首次导入点击到出现保存反馈、到节点和当前选择均已落盘的时间。保存期间尝试重复提交、取消后重开、修改草稿和显式退出；确认窗口可响应，未提前显示成功或退出，旧任务没有覆盖新输入。另在日流量周期保存期间继续采样再停止，重开核对累计量没有回退。模拟延迟仅用于隔离测试，不代表真机磁盘耗时。

隐藏后从托盘或平台菜单退出，确认草稿选择出现在前台，返回编辑不启动清理。用隔离的模拟代理验证恢复失败时窗口保持可见、可以重试；退出处理中再次关闭不能隐藏进度。Headless 中的托盘命令和重开事件不能证明真实系统已显示图标或投递事件。

## 网络能力验证

- Linux 构建需要 GIO 开发包及 pkg-config。GNOME 测试需要 gsettings-desktop-schemas，无需桌面环境。运行 `cargo nextest run --locked -p xrz-sysproxy` 通过独立内存后端验证读写、回读和恢复逻辑。应用测试 `sh scripts/ci-local.sh focus crates/xrz-app/tests/exit_proxy/proxy_ui.rs` 注入失败后端。
- 异常退出专项：`cargo nextest run --locked -p xrz-app --no-default-features -E 'test(restart_after_interrupted) | test(stale_leftover) | test(unreadable_current)'` 用模拟后端验证重开、第三方改写和失败重试。Windows、macOS 和 GNOME 另在隔离用户下分别记录原设置、启动前标记、接管中断及已生效后强制退出，再启动时先核对提示与实际请求。未保存跨进程原快照时只允许显式关闭，不声称已恢复原设置；在确认前外部改写必须阻止旧操作。写入被拒后重新读取、再确认、重试，核对最终设置与标记。
- 固定内核就绪后，`python3 -B scripts/check_transparent_proxy.py` 仅检查透明代理配置的接受和拒绝，不能替代真实流量验收。
- 经授权的隔离 GNOME 用户会话：分别从关闭、手动、自动模式开启，核对入口和绕过项；改动绕过列表后停止，核对原模式与外部修改；第三方改写入口后退出，确认未覆盖。另验无总线、只读策略、异常退出后重新打开。不得在日常账户执行写入验证。

## 工具链升级

经用户授权后，确认目标 Rust 版本及其 rustfmt 版本和 commit，用 `cargo fmt --all -- --check` 检查格式影响，同步 `.fmt-toolchain` 和 `.github/workflows/` 下 `ci.yml`、`nsh-package-preview.yml` 中所有 `toolchain` 项，再运行全量门禁。缺少工具或 target 时报告阻塞和未运行的档位；CI 结果需另行验证。

## 平台资源

图标源或版本号调整后，运行 `sh scripts/ci-local.sh windows-resources`。该档交叉构建 Windows release 应用，检查 PE 图标组和 VERSIONINFO，并运行检查器的离线测试。

在仓库根目录运行 `python3 -B crates/xrz-app/assets/generate-app-icon.py --all`，从 `app-icon.svg`（100 × 100 网格）重建同目录的 8 档 ICO、1024 × 1024 PNG、窗口单色路径 `brand.path` 与托盘轮廓 `tray.alpha`。只重建托盘轮廓可运行 `python3 -B crates/xrz-app/assets/generate-tray.py`。重建需 Python 3、librsvg、GdkPixbuf 与 GObject，应用运行与常规构建直接用仓内产物。修改源图时同步核对[品牌母版](design-standards.md#产品标识)。

分别在深浅背景检查 16–32 px 的回锋、横向间隙、底部斜切留白与托盘状态文字。验证灰 → 金 → 绿、绿 → 金 → 灰、启动失败与运行异常直切红色、深浅切换及同相位下图标稳定。过渡期间打开托盘菜单，检查选项和点击响应。检查主窗、设置和关于页主题色切换，以及减少动态效果下的静态显示。

正式打包前执行 `python3 -B scripts/prepare_misans.py`，也可传入从[小米官网](https://hyperos.mi.com/font/zh/download)获取的 MiSans.zip。将 `XRZ_MISANS_PATH` 设为校验后的 `bin/MiSansVF.ttf` 绝对路径再构建。只在应用中嵌入，不单独分发。未设置时使用已安装的 MiSans 或系统回退。Geist 与 Geist Mono 来自 npm `geist@1.10.0` 的原始可变 TTF，许可随字体存放，在「关于」中可查看。检查常规设置三种方案、双窗同步、混排与缺字回退。

`nsh package` 的版本、独立锁文件风险与预览范围见[打包契约](specs/SPEC-nsh-package-migration.md#验证契约)。离线契约测试运行 `sh scripts/ci-local.sh scripts-tests`。

### 原生验收矩阵

在隔离用户数据目录和获准的原生环境逐格记录；自动化、交叉编译、headless 与编译通过不能填格。共同检查项为两种外观与三套主题色、放大文字、实际色对、键盘与读屏、悬停/按压/焦点、减少动态效果及降级、托盘与菜单和窗口退出、代理还原、真实剪贴板。Linux 正式包安装、升级、卸载与桌面启动见[Linux 正式包](#linux-x86_64-与-arm64-正式包)；内核门控与跳过区别见[内核测试](#内核测试)。

| 平台 | 窗口、布局与外观 | 系统集成与原生差异 |
| --- | --- | --- |
| Windows x86_64 | 100% 和 150% 缩放、中文字体、标题栏避让与系统按钮 | 任务栏深浅托盘配色、独立 EXE 与安装包缺内核引导、系统代理写入仅在隔离用户或托管运行器 |
| macOS（Apple Silicon） | 原生标题栏与菜单、中英混排、Retina 缩放与系统字体回退 | 26+ 玻璃材质亮暗可读性、减少透明度回退；签名、公证与首次打开；登录项与代理恢复 |
| GNOME（X11/Wayland 分别记录） | 标题栏由桌面绘制、实际放置不强制定位、缩放与字体回退 | 隔离用户会话经授权验证 gsettings 接管/切换/第三方改写/恢复；无代理权限、无总线也可启动 |
| 其他 Linux（含非 GNOME 的 X11/Wayland） | 桌面托盘、窗口装饰、缩放与字体按实际发行版记录 | 核对菜单退出与无托盘时的关闭行为；系统代理不可用时可复制本地地址，不改写桌面代理 |

### Linux 快速包图形验收

手动运行 `ci.yml`，开启 `fast`，选 Linux `x86_64` 或 `both`。只验证 Linux 时关闭 Windows 与 macOS 打包；既有 Linux、Windows 检查仍执行。`linux-bundle` 在 x86_64 打包成功后直接复用该次 tar.gz，图形失败阻断该架构快速包上传。成功和失败均尝试单独保存 `desktop-smoke-evidence-linux-x86_64` 三天，包含 `report.json` 及已取得的 PNG。PR、标签、正式包与 ARM64 不执行图形步骤。

在 Linux x86_64、支持 pidfd 的内核、Python 3.12+ 和 GTK 4 环境，准备 `Xvfb`、`xauth`、`xdotool`、`scrot`、`openbox`、`dbus-daemon`。只用本次可信构建的快速包，脚本核对版本文件名、快速包标记和清单摘要；同目录摘要无法验证来源。已有快速包时直接运行：

```sh
python3 -B scripts/desktop_smoke.py --bundle .nsh/linux-fast --out target/desktop-evidence
```

输出目录必须尚不存在。需要重新打包时按下节准备构建依赖，执行 `FAST_BUILD=true sh scripts/ci-local.sh linux-bundle`，会联网并替换 `.nsh/linux-fast`。验证进程使用独立 HOME、应用数据、内存设置后端、X11 和 D-Bus 会话。在一个进程里检查已停止主窗、Ctrl+逗号打开设置、Alt+F4 关闭设置并返回主窗、Ctrl+Q 正常退出。截图尺寸及文件大小用于排查空白首帧；复核 `main.png`、`settings.png` 的实际内容。失败时检查 `stage`、异常类型和可用的 `failure.png`，不上传原始日志。

`total_ms` 包含校验、解包、桌面准备、交互、截图及清理，`timeline_ms` 从创建虚拟桌面起记录各阶段起点。15 秒和截图合计 5 MiB 为观测目标，超出时 `within_budget=false`，功能结果单列。对照同一架构和构建模式的 Actions 摘要，分开看 apt 总耗时、缓存键命中、各编译阶段 Fresh/Compiling 数和图形耗时。重复运行同一包只能衡量图形阶段。该项不覆盖真实桌面合成器、托盘、读屏、系统代理还原或正式包性能。

### Linux x86_64 与 ARM64 正式包

CI 设置 `XRZ_MAX_GLIBC=2.39`。在较新发行版上复现此门槛时也应设置该变量；默认本地构建可能要求更高的 glibc 版本。符号检查不代替目标系统启动测试。

分别在两种架构的原生 Linux 上运行 `sh scripts/ci-local.sh linux-bundle`，产物位于 `.nsh/linux-release/`。需要 NSH 0.12.0、Rust、Python 3.12+、已授权的 gh、clang、GTK 4.14+ 和 WebKitGTK 6.0 开发库，以及 readelf、dpkg-deb、rpmbuild、rpm、rpm2cpio、cpio、mksquashfs、desktop-file-validate。打包机无需桌面会话。固定 AppImage type2-runtime 发行版 `20251108` 的 x86_64、aarch64 资产和 SHA-256；升级时同步修改下载 ID 与摘要。

在 Fedora 和 Debian 系桌面另测安装、升级、卸载、应用菜单、xun-desktop://、字体、启动内核和本地端口。AppImage 的 FUSE 启动与解包启动分别检查。无桌面解包验证不能替代这些检查。

### Windows 与 macOS

Windows 签名前检查 PE 资源；重建归档后、改名和删除包目录前检查最终包。`--ignore-build` 只放行文件版本第四段，最终检查仍要求该段等于 `nsh.json` 的 `build`，产品版本等于 `version`。

```sh
python3 -B scripts/check_windows_resources.py "bundle/XUN Desktop/XUN Desktop.exe" --binary-name "XUN Desktop" --ignore-build
python3 -B scripts/check_nsh_package.py --target windows --out bundle --require-sidecar --cargo-manifest crates/xrz-app/Cargo.toml
```

macOS 在注入内核前检查原始 `.app`，见[验证方法](specs/SPEC-macos-app-bundle.md#验证方法)与[签名和公证](release/signing.md)。
