# XUN Desktop 连接工作台：能力图

按[产品约束](docs/product.md)和[规划](docs/roadmap.md)推进。能力 ID 不要求同名代码模块；规格中的待落实项和平台缺口不代表已交付。TSX 页面与原生控件的分工和测试见[桌面界面](docs/desktop-ui.md)，跨模块交互见[界面质量](docs/specs/SPEC-interface-quality.md)，打包与发布见 [CI 能力图](CAPABILITY-MAP-ci.md)。

| 模块 ID | 职责 | 依赖 | 规格 |
| --- | --- | --- | --- |
| `experience-foundations` | 视觉语言（无彩中性轴 + 三套主题色）、品牌标识、主题、隐私显示、共享语义控件、焦点及动效规范 | 无 | [SPEC-experience-foundations.md](docs/specs/SPEC-experience-foundations.md) |
| `connection-workspace` | 连接工作台；节点、内核与系统代理独立操作；代理冲突保护、只读核对与端口修复 | `experience-foundations` | [SPEC-connection-workspace.md](docs/specs/SPEC-connection-workspace.md) |
| `node-workflows` | 差异预览、批量管理、收藏、本地二维码、节点列表位置恢复和详情、选择与切换、失败后的显式恢复 | `connection-workspace` | [SPEC-node-workflows.md](docs/specs/SPEC-node-workflows.md) |
| `diagnostics` | 检测概览、会话事件、错误详情、日志搜索与复制、敏感信息提示、脱敏 Markdown / JSON 与基于事实的恢复结果 | `connection-workspace` | [SPEC-diagnostics.md](docs/specs/SPEC-diagnostics.md) |
| `maintenance` | 设置、内核维护与更新、托盘和退出体验，与工作台使用一致的状态语义 | `connection-workspace` | [SPEC-maintenance.md](docs/specs/SPEC-maintenance.md)（含 [退出子节](docs/specs/SPEC-maintenance-exit.md)） |
| `connectivity` | 节点连通性验证：DNS、ICMP、TCP、隧道、多轮质量与读数时效，仅用户显式触发 | `connection-workspace`、`node-workflows` | [SPEC-connectivity.md](docs/specs/SPEC-connectivity.md) |
| `dns-routing` | 组合规则、固定节点出口、协议嗅探、默认出口、域名策略、规则交换与解释、Hosts、DNS 双栈诊断及运行配置对照 | `connection-workspace`、`node-workflows` | [SPEC-dns-routing.md](docs/specs/SPEC-dns-routing.md)（含 [DNS 独立诊断](docs/specs/SPEC-dns-check.md)） |
| `kernel-inspection` | 内核扩展能力发现、校验与只读诊断边界 | `maintenance`、`dns-routing` | [SPEC-kernel-inspection.md](docs/specs/SPEC-kernel-inspection.md) |
| `transparent-proxy` | 透明接入的离线配置契约；尚未开放系统接管 | 离线校验无；接管依赖 `connection-workspace`、`maintenance` | [SPEC-transparent-proxy.md](docs/specs/SPEC-transparent-proxy.md) |

## 从任务定位实现与验证

实现路径相对 `crates/xrz-app/src/`。在仓库根目录的 POSIX shell 中先定义下面的函数，再复制表内命令。传 crate 名只选库单测；传测试文件选集成目标，可追加测试名子串。构建写 Cargo 缓存。部分集成测试使用回环端口、临时目录、替身进程或真实内核。平台默认 feature、忽略用例、文档测试及其他调用方需[另行验证](docs/verification.md)。

```sh
focus() { sh scripts/ci-local.sh focus "$@"; }
```

| 任务 | 状态来源 → 消费入口 | 验证入口 | 副作用；真机复核 |
| --- | --- | --- | --- |
| 控件、主题与隐私 | `theme.json`（仓根）、`ui/accent.rs`、`nav.rs` → `ui/`、`console/privacy.rs`、`tray.rs` | `focus xrz-app ui::`；`focus crates/xrz-app/tests/console/console_min_window.rs` | 读取工作区配置与主题；headless 更新布局。真机双窗切主题、放大文字、读屏及分享前后核对 |
| 导入与切换 | `import.rs`、`data.rs`、`switch.rs` → `import_dialog.rs`、`import_dialog/qr.rs`、`console/panel.rs`、`ui/node_row.rs`、`quick_switch.rs` | `focus xrz-app import::`；`focus crates/xrz-app/tests/console/import.rs`；`focus crates/xrz-app/tests/console/console_panel.rs`；`focus crates/xrz-app/tests/host/host_restart.rs` | 临时数据目录；部分用例需要真实内核。真机核对粘贴、首次选择失败、切换回滚与焦点 |
| 启停、代理与退出 | `session.rs`、`proxy.rs`、`exit.rs` → `console/stage.rs`、`console/system_proxy.rs`、`tray.rs`、`exit_ui.rs` | `focus crates/xrz-app/tests/console/console_stage.rs`；`focus crates/xrz-app/tests/exit_proxy/proxy_ui.rs`；`focus xrz-app proxy::restart_tests`；`focus crates/xrz-app/tests/exit_proxy/proxy_no_snapshot.rs`；`focus crates/xrz-app/tests/exit_proxy/exit_flow.rs`；`focus crates/xrz-app/tests/exit_proxy/exit_ui.rs` | 临时目录、可注入失败的代理后端；部分用例启动真实内核并使用回环端口。`proxy_ui` 不改当前用户代理。真机在授权的隔离环境核对停机恢复失败、返回应用及后续处置 |
| 配置保护与即时偏好 | `crates/xrz-model/src/store.rs` → `data.rs`、`data/preferences.rs`、`exit.rs` | `focus xrz-model store::`；`focus xrz-app data::update_tests::`；`focus crates/xrz-app/tests/exit_proxy/window_lifecycle.rs` | 临时配置目录模拟读取异常、慢盘和并发保存。真机核对修复后重启、保存失败提示与退出行为 |
| 流量与历史 | `traffic.rs`、`session.rs`、`ui/sparkline.rs` → `console/traffic_tape.rs`、`console/signal_strip.rs` | `focus xrz-app traffic::`；`focus xrz-app ui::sparkline::`；`focus crates/xrz-app/tests/console/console_stage.rs` | 临时数据目录与假内核；部分用例真实内核时走上文门控。真机核对缺样、损坏账本、跨日、重启后清空速率历史 |
| 本机网络变化 | `network_watch.rs` → `probes.rs`、`proxy.rs`、`events.rs` | `focus crates/xrz-app/tests/workspace_lifetime.rs`；`focus xrz-app network_watch::`；`focus crates/xrz-app/tests/exit_proxy/proxy_guard.rs` | 替换网络与代理观察后端，临时目录；不外发探测。真机分开验证接口变化、休眠恢复、代理只读核对与真实外网状态 |
| 显式探测 | `probes.rs` → `console/stage/receipt.rs`、`settings_window/diagnostics/report.rs`、`ui/latency.rs` | `focus xrz-app probes::`；`focus crates/xrz-app/tests/console/console_stage.rs`；`focus crates/xrz-app/tests/console/console_sections.rs`；`focus crates/xrz-app/tests/console/console_panel.rs`；`focus crates/xrz-app/tests/preferences/logs.rs overview_runs` | 回环端口或注入后端；`logs::overview_runs` 注入探测后端，部分控制台测试需真实内核。真机核对未测、过期、切换节点，未触发不发起外部探测 |
| 错误记录与日志 | `session.rs`、`ui/error_records.rs` → `ui/toast.rs`、`notifications.rs`、`settings_window/diagnostics.rs` | `focus crates/xrz-app/tests/preferences/logs.rs`；`focus xrz-app log_actions_escape`；`focus xrz-app ui::toast::` | 临时目录、模拟事件；错误记录仅存内存，诊断段真实内核子用例缺内核时跳过。真机通知消失后定位，复制原文前核对筛选范围与风险 |
| 脱敏诊断报告 | `settings_window/diagnostics/snapshot.rs` → `settings_window/diagnostics/report.rs` | `focus xrz-app settings_window::diagnostics::`；`focus crates/xrz-app/tests/preferences/logs.rs diagnostic_` | 模拟数据与临时目录，不访问外部服务。真机核对节点归属、检测时效、实际档位、多轮统计与末轮明细；比对 Markdown、JSON 的预览、复制与导出内容 |
| 分流草稿与规则 | `settings_window/routing.rs` → `settings_window/routing/` 下的 `navigator.rs`、`editor.rs`、`advanced.rs`、`presets.rs`、`history.rs`、`rule_io.rs`、`save.rs` | `focus crates/xrz-app/tests/preferences/settings.rs`；`focus crates/xrz-app/tests/preferences/routing.rs`；`focus crates/xrz-app/tests/preferences/routing_controls.rs`；`focus crates/xrz-app/tests/preferences/geo.rs` | 临时目录；`settings`、`routing` 部分用例需真实内核（缺则跳过），`geo` 用模拟下载与本地文件。真机核对跨区留稿、定位与焦点、预设顺序、回退、保存与重启 |
| 分流试算与 DNS | `settings_window/routing/` 下的 `explain.rs`、`evidence.rs`、`dns_settings.rs`、`dns_diag.rs`、`report.rs` | `focus crates/xrz-app/tests/preferences/routing.rs explain_shows_default_route_when_no_rule_matches`；`focus crates/xrz-app/tests/preferences/routing.rs`；`focus crates/xrz-app/tests/preferences/routing_controls.rs` | 纯函数与假事件；`routing` 真实内核子用例缺内核时跳过，真实 DNS 未授权不测。真机核对规则档试算、慢响应后修改输入、脱敏报告 |
| 内核只读检查 | `crates/xrz-core/src/inspection.rs`、`validate.rs` → `settings_window/kernel.rs` | `focus xrz-core inspection::`；`focus xrz-core validate::`；`focus crates/xrz-app/tests/preferences/kernel_row.rs`（真实内核缺则跳过）；候选版实测见[网络设置验收](docs/verification.md#网络设置验收)，不设变量时该用例跳过而非通过 | 回环临时内核、独立配置；候选版契约启动可信临时内核并于结束时停止。真机比较已保存配置与运行快照；区分命令不可用、收到失败和检查过期 |
| GNOME 原生代理 | `crates/xrz-sysproxy/src/gnome.rs`、`gnome/store.rs` → `proxy.rs` | `focus xrz-sysproxy`；`focus crates/xrz-app/tests/exit_proxy/proxy_ui.rs` | 独立内存 GIO 后端，不写桌面代理；仅在授权的隔离用户会话实测代理写入、切换、第三方改写与退出恢复 |
| 透明接入能力 | `KERNEL_VERSION` → `scripts/check_transparent_proxy.py` | `python3 -B scripts/check_transparent_proxy.py` | 仅 Linux 且仓根 `bin/xun` 已就绪时运行；缺内核时 `tests-linux` 打印显式 SKIP，裸跑脚本依赖固定版本内核。只验证配置；流量、权限和恢复另验 |
| 安装、更新与托盘 | `updater.rs`、`install.rs` → `settings_window/kernel.rs`、`tray.rs`、`lib.rs`；应用更新见 `update.rs`、`settings_window/about/client_update.rs` | `focus crates/xrz-app/tests/host/host_install.rs`；`focus crates/xrz-app/tests/host/host_install_safety.rs`；`focus xrz-app updater::`；`focus xrz-app client_update::`；`focus xrz-app tray::` | 安装测试用临时目录与替身脚本，真实内核缺失时部分用例显式 SKIP；更新请求由模拟 HTTP 响应驱动，禁止在验证中下载发行包。真机缺内核、取消下载、渠道切换、更新失败与托盘资格 |

单独记录**零匹配**（`focus` 非零退出，检查目标、分组 `main.rs` 和测试名）、**提前返回**（缺少内核时部分测试打印 `SKIP`，Nextest 可能计为通过）、**真实内核**（记录二进制来源、版本和实际用例）。固定内核用 `sh scripts/ci-local.sh kernel-smoke` 验证；候选版按[内核测试](docs/verification.md#内核测试)单列。

跨入口变更先写出“前置事实 → 动作 → 可观察结果 → 失败后的下一步”。同一业务判断由状态提供方统一推导，页面只负责呈现。测试覆盖生产入口，副作用隔离要求见[验证说明](docs/verification.md)和模块规格。回归时重点核对[体验审查](docs/research/product-experience-review.md)中的代理回执与恢复、解释请求失效、草稿保护；视觉复用见[设计规范](docs/design-standards.md#复用与可视化维护)。

## 依赖顺序

按上表依赖实施。连接状态与操作结果的接口确定后可并行设计下游模块；共享状态变更需协调。接口、错误语义和验收条件由提供方规格定义。

共同产品约束：启动内核与开启系统代理是两个明确操作；本地内核就绪不等于远端连通；不静默进行外部连通性测试；切换失败不静默重试；恢复选择、内核和系统代理分别报告。连通性探测仅由用户显式触发，默认目标为节点服务器自身，规则见 [SPEC-connectivity.md](docs/specs/SPEC-connectivity.md)；探测结果不改变连接状态，不自动触发切换。
