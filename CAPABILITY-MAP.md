# XUN Desktop 连接工作台：能力图

按[产品约束](docs/product.md)和[规划](docs/roadmap.md)推进。能力 ID 不要求同名代码模块；规格中的待落实项和平台缺口不代表已交付。跨模块交互见[界面质量](docs/specs/SPEC-interface-quality.md)，打包与发布见 [CI 能力图](CAPABILITY-MAP-ci.md)。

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

默认路径相对 `crates/xrz-app/src/`。测试列用于[定位验证入口](docs/verification.md)，不代表场景已覆盖。

| 任务 | 状态来源 → 消费入口 | 聚焦测试 | 真机复核 |
| --- | --- | --- | --- |
| 控件、主题与隐私 | `theme.json`（仓根）、`ui/accent.rs`、`nav.rs` → `ui/`、`console/privacy.rs`、`tray.rs` | `ui::` 单元、`console_min_window` | 双窗切主题、放大文字、读屏及分享前后核对 |
| 导入与切换 | `import.rs`、`data.rs`、`switch.rs` → `import_dialog.rs`、`import_dialog/qr.rs`、`console/panel.rs`、`ui/node_row.rs`、`quick_switch.rs` | `import`、`console_panel`、`host_restart` | 粘贴、首次选择失败、切换回滚与焦点 |
| 启停、代理与退出 | `session.rs`、`proxy.rs`、`exit.rs` → `console/stage.rs`、`console/system_proxy.rs`、`tray.rs`、`exit_ui.rs` | `console_stage`、`proxy_ui`、`proxy::restart_tests`、`proxy_no_snapshot`、`exit_flow`、`exit_ui` | 停机恢复失败→返回应用→核对可用处置；需隔离授权 |
| 流量与历史 | `traffic.rs`、`session.rs`、`ui/sparkline.rs` → `console/traffic_tape.rs`、`console/signal_strip.rs` | `traffic::`、`ui::sparkline::` 单元、`console_stage` | 缺样、损坏账本、跨日、重启后清空速率历史 |
| 本机网络变化 | `network_watch.rs` → `probes.rs`、`proxy.rs`、`events.rs` | `workspace_lifetime`、`network_watch::`、`proxy_guard` | 接口变化、休眠恢复、代理只读核对与真实外网状态分开验证 |
| 显式探测 | `probes.rs` → `console/stage/receipt.rs`、`settings_window/diagnostics/report.rs`、`ui/latency.rs` | `probes::` 单元、`console_stage`、`console_sections`、`console_panel`、`logs::overview_runs` | 未测、过期、切换节点，未触发不发起外部探测 |
| 错误记录与日志 | `session.rs`、`ui/error_records.rs` → `ui/toast.rs`、`notifications.rs`、`settings_window/diagnostics.rs` | `logs`、`ui::toast::`、`log_actions_escape` | 通知消失后再定位，复制原文前核对筛选范围与风险 |
| 脱敏诊断报告 | `settings_window/diagnostics/snapshot.rs` → `settings_window/diagnostics/report.rs` | `settings_window::diagnostics`、`logs::diagnostic_export` | 核对节点归属、检测时效和未验证状态；分别比对 Markdown、JSON 的预览、复制与导出内容 |
| 分流草稿与规则 | `settings_window/routing.rs` → `settings_window/routing/` 下的 `navigator.rs`、`editor.rs`、`advanced.rs`、`presets.rs`、`history.rs`、`rule_io.rs`、`save.rs` | `settings`、`routing`、`routing_controls`、`geo` | 跨区留稿、定位与焦点、预设顺序、回退、保存与重启 |
| 分流试算与 DNS | `settings_window/routing/` 下的 `explain.rs`、`evidence.rs`、`dns_settings.rs`、`dns_diag.rs`、`report.rs` | `routing`、`routing_controls` | 规则档试算、慢响应后修改输入、真实 DNS 需授权、脱敏报告 |
| 内核只读检查 | `crates/xrz-core/src/inspection.rs`、`validate.rs` → `settings_window/kernel.rs` | `inspection::`、`validate::`、[候选版实测](docs/verification.md#网络设置验收) | 比较已保存配置与运行快照；区分命令不可用、收到失败和检查过期 |
| GNOME 原生代理 | `crates/xrz-sysproxy/src/gnome.rs`、`gnome/store.rs` → `proxy.rs` | `cargo nextest run --locked -p xrz-sysproxy`、`proxy_ui` | 隔离用户会话核对接管、切换、第三方改写与退出恢复 |
| 透明接入能力 | `KERNEL_VERSION` → `scripts/check_transparent_proxy.py` | `python3 -B scripts/check_transparent_proxy.py` | 仅验证配置；流量、权限和恢复另验 |
| 安装、更新与托盘 | `updater.rs`、`install.rs` → `settings_window/kernel.rs`、`tray.rs`、`lib.rs`；应用更新见 `update.rs`、`settings_window/about/client_update.rs` | `host_install`、`host_install_safety`、`settings`、`kernel_row`、`client_update::`、`tray::` 单元 | 缺内核、取消下载、渠道切换、更新失败与托盘资格 |

跨入口变更先写出“前置事实 → 动作 → 可观察结果 → 失败后的下一步”。同一业务判断由状态提供方统一推导，页面只负责呈现。测试覆盖生产入口，副作用隔离要求见[验证说明](docs/verification.md)和模块规格。回归时重点核对[体验审查](docs/research/product-experience-review.md)中的代理回执与恢复、解释请求失效、草稿保护；视觉复用见[设计规范](docs/design-standards.md#复用与可视化维护)。

## 依赖顺序

按上表依赖实施。连接状态与操作结果的接口确定后可并行设计下游模块；共享状态变更需协调。接口、错误语义和验收条件由提供方规格定义。

共同产品约束：启动内核与开启系统代理是两个明确操作；本地内核就绪不等于远端连通；不静默进行外部连通性测试；切换失败不静默重试；恢复选择、内核和系统代理分别报告。连通性探测仅由用户显式触发，默认目标为节点服务器自身，规则见 [SPEC-connectivity.md](docs/specs/SPEC-connectivity.md)；探测结果不改变连接状态，不自动触发切换。
