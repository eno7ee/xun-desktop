# 桌面界面：TSX 与 Rust

[nsh.json](../nsh.json) 通过 `entry` 加载 [App.tsx](../App.tsx)，用 `rust` 链接 [xrz-app](../crates/xrz-app/src/lib.rs)。`nsh run`、`nsh build`、`nsh package` 共用这个入口。桌面端沿用[设计规范](design-standards.md)和现有主题。

## 所有权

- [Application](../src/Application.tsx) 声明唯一主窗口 `main`，在 Rust `Desktop` 下组合工作台、隐私显示、退出流程及设置。`Desktop` 挂载一份服务并发布视图变化；节点、会话、代理、设置草稿、探测、托盘与退出状态归 Rust。不要因视图切换重建 `Desktop`。
- [Workspace](../src/Workspace.tsx) 从 `Desktop.renderBody` 接收 `WorkspaceLayout`，与原生入口共用紧凑高度、分栏断点、列宽上限和比例。TSX 按高级视图和实际宽度选择分栏、窄窗切页或单栏，决定工具栏和首个节点引导的位置。原生控件复用 `EditSession`、列表记忆与选择。快速切换使用原生 `Command` 和中文快捷键说明。
- [控制台](../src/Console.tsx) 排列连接开关和状态，提供首个节点、未选择节点和缺内核三种引导，组合当前节点、检测回执、流量、端口、分流和系统代理。隐私显示独立挂载，只组合脱敏状态、摘要和显式复制操作。Rust 判断何时显示引导，处理开关、画布绘制、折叠测量和菜单交互。
- [节点和导入](../src/Nodes.tsx) 排列节点工具栏、批量选择、搜索、虚拟列表和二维码分享，并按导入方式挂载链接输入、预览或手动表单。`ManualRow` 排列地址和端口、UUID、名称、配置、传输、SNI 和 REALITY 字段。Rust 负责控件显隐、字段关联、校验、去重、剪贴板和保存，切换视图时保留草稿与筛选。批量删除只将计数与影响说明传给 `renderSummary`，Rust 保留待删清单并在确认时复核。二维码每次打开都隐藏，显示、复制和保存均由原生控件处理。
- [设置](../src/Settings.tsx) 用 `renderPage` 按需创建六个分区，排列导航、滚动区、固定保存栏、代理协议和绕过列表、内核版本与维护动作。[常规](../src/General.tsx) 逐行组合窗口、外观、通知和字体设置，仅在 Windows 与 macOS 显示启动方式。`InboundPorts` 中的 SOCKS5、HTTP 输入与保存操作共用端口草稿和错误状态。原生控件保留修复时的焦点定位、字段关联、异步校验、凭据和文件选择器。
- [分流](../src/Routing.tsx) 用 `renderTab` 创建规则、分流试算、DNS 和解析测试子页。规则、服务器、Hosts、导入和导出对话框挂在 `RoutingPanel` 下，和对应入口共用编辑状态。切换子页不会另建草稿。
- 诊断页组合日志工具栏、丢弃提示、虚拟列表、页脚、事件筛选和偏好行。概览的探测、会话和已保存配置使用同一份快照；工具栏和日志视图共用报告预览会话。两个窗口共用错误记录，分别维护弹窗和选中项。关闭设置会收起该窗的记录弹窗，未保存的设置草稿保留到应用退出。
- [退出页面](../src/Exit.tsx) 分开显示清理结果和强制退出确认。可用动作、重试和风险来自 Rust 退出状态机。
- [原生控件](../crates/xrz-app/src/ui/mod.rs) 统一处理主题、键盘、焦点、错误关联及减少动态效果。仅把需要展示的状态传给 TSX，避免在两个运行时各存一份可写数据。

混合入口收到首个有效主窗状态时锁定当前视图尺寸。已保存高级视图时，按原窗口中心和工作区边界调整宽度；后续状态回报不重置用户拖动的位置。正式入口测试加载实际窗口配置，覆盖启动、视图切换、重开和没有平台状态回报时的主动切换。

## 开发和验收

Linux 使用锁定版本的 NSH、已有 Cargo 缓存、TypeScript 7 和[固定内核](verification.md#内核测试) `bin/xun`。`NSH_TSC` 可指定本机已有的编译器路径。先构建刷新 `.nsh/types`，再检查 TSX 和运行交互测试。Linux 的 `nsh check` 检查默认二进制时没有启用 `platform-linux`，因此脚本分别调用 Cargo 和 TypeScript。

```sh
sh scripts/test-tsx.sh
```

脚本创建临时数据根目录，清除外部内核覆盖，GNOME 代理使用内存后端。[测试入口](../TestApp.tsx) 要求绝对路径，每次挂载在根目录下新建独立子目录。隔离挂载跳过启动时的安装恢复，更新器启动探测只查已挂载的 `DataStore` 目录。

[正式入口测试](../crates/xrz-app/tests/hybrid.rs) 启用 `hybrid-tests`，加载同次构建的 `bundle.js` 和 `capabilities.json`。每例复制仓库固定内核到独立数据目录，串行核对未选节点引导、双窗错误记录、端口保存和真实内核切换。端口校验失败时检查配置原件，保存成功后重新挂载并核对输入值。切换节点前后检查出站目标端口、进程记录、SOCKS5 握手和当前选择，退出后检查进程记录清理和监听端口释放。

Linux CI 运行 `sh scripts/test-tsx.sh --ci`，允许 NSH 获取构建依赖并运行相同交互测试；独立 TypeScript 检查在本地运行。正式入口会读取用户数据并执行启动策略。手动验收也要使用独立空目录和隔离桌面，例：

```sh
(
  set -eu
  data=$(mktemp -d)
  trap 'rm -rf -- "$data"' EXIT
  export XUN_DESKTOP_DATA_DIR="$data" GSETTINGS_BACKEND=memory
  nsh run --offline --port 0 --auto-reload
)
```

用 [App.test.tsx](../App.test.tsx) 检查混合页面，另按[验证说明](verification.md)检查 Rust 工作区、桌面端和制品。核对无指针输入的首屏、不同外观和字号、键盘与读屏、托盘及双窗焦点。仅在用户主动操作后探测；隐私显示要移除工作台中的敏感内容。

## 打包与回退

直接运行 `nsh package` 的程序需要完整的 `nsh/` 资源目录，包括 `bundle.nshc` 与 `capabilities.json`。Linux 发行包沿用该程序。Windows 和 macOS 还要提供能独立启动的文件。[打包脚本](../scripts/nsh_package.py) 在签名前用 `embedded-ui` 构建独立程序，嵌入 `nsh build --release` 从同一入口生成的 `bundle.js` 和能力清单。独立程序通过 `Bundle::source` 加载内嵌代码，应用标识、窗口和协议取自编译时的 `nsh.json`。归档保留 NSH 原始资源和平台运行库，签名后不改程序字节。

Linux 可在隔离环境中验证独立入口。构建后把 `target/debug/xrz-app` 单独复制到空目录运行，核对主窗、设置窗口和退出：

```sh
nsh build --offline --release --out .nsh/desktop-ui
XRZ_UI_SOURCE="$PWD/.nsh/desktop-ui/bundle.js" \
XRZ_UI_POLICY="$PWD/.nsh/desktop-ui/capabilities.json" \
cargo build --locked --offline -p xrz-app --features embedded-ui,platform-linux
```

原生 `App` 供 Rust 集成测试和未开启 `embedded-ui` 的 [Cargo 二进制](../crates/xrz-app/src/main.rs) 使用，不向 TSX 导出。设置单区测试从 [SectionHost](../crates/xrz-app/tests/preferences/main.rs) 指定分区。Linux 可在上述隔离环境内用 `cargo run --locked --offline -p xrz-app --features platform-linux` 验证回退入口。用户数据格式共用。Windows、macOS、Linux 的发布候选仍需各平台单独验收。
