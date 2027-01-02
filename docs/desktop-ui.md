# 桌面界面：TSX 与 Rust

[nsh.json](../nsh.json) 通过 `entry` 加载 [App.tsx](../App.tsx)，用 `rust` 链接 [xrz-app](../crates/xrz-app/src/lib.rs)。`nsh run`、`nsh build`、`nsh package` 共用这个入口。桌面端沿用[设计规范](design-standards.md)和现有主题。

## 所有权

- [Application](../src/Application.tsx) 声明唯一主窗口 `main`，在 Rust `Desktop` 下组合工作台、隐私显示、退出流程及设置。`Desktop` 挂载一份服务并发布视图变化；节点、会话、代理、设置草稿、探测、托盘与退出状态归 Rust。不要因视图切换重建 `Desktop`。
- [Workspace](../src/Workspace.tsx) 按高级视图和实际宽度选择分栏、窄窗切页或单栏，决定工具栏和首个节点引导的位置。原生控件复用 `EditSession`、列表记忆与选择。快速切换使用原生 `Command` 和中文快捷键说明。
- [控制台](../src/Console.tsx) 组合当前节点、检测回执、流量、端口、分流和系统代理。隐私显示独立挂载，只组合脱敏状态、摘要和显式复制操作。连接开关、画布绘制、折叠测量和菜单交互留在原生控件中。
- [节点和导入](../src/Nodes.tsx) 排列节点工具栏、批量选择、搜索、虚拟列表和二维码分享，并按导入方式挂载链接输入、预览或手动表单。`ManualRow` 排列地址和端口、UUID、名称、配置、传输、SNI 和 REALITY 字段。Rust 负责控件显隐、字段关联、校验、去重、剪贴板和保存，切换视图时保留草稿与筛选。
- [设置](../src/Settings.tsx) 排列导航项与六个分区的内容，声明滚动区和固定保存栏。`renderPage` 按需创建当前分区，`renderTab` 组合规则、分流试算、DNS、解析测试及诊断的四个子页。`SettingsBlock` 的 `kind` 决定挂载时创建的原生控件组。Rust 保留子窗口、选中分区、表单草稿、规则编辑会话和窗口专属通知。诊断概览中的探测、会话与已保存配置使用同一份快照；工具栏和日志视图共用报告预览会话。
- [退出页面](../src/Exit.tsx) 分开显示清理结果和强制退出确认。可用动作、重试和风险来自 Rust 退出状态机。
- [原生控件](../crates/xrz-app/src/ui/mod.rs) 统一处理主题、键盘、焦点、错误关联及减少动态效果。仅把需要展示的状态传给 TSX，避免在两个运行时各存一份可写数据。

## 开发和验收

Linux 使用锁定版本的 NSH、已有 Cargo 缓存和 TypeScript 7。`NSH_TSC` 可指定本机已有的编译器路径。先构建刷新 `.nsh/types`，再检查 TSX 和运行交互测试。Linux 的 `nsh check` 检查默认二进制时没有启用 `platform-linux`，因此脚本分别调用 Cargo 和 TypeScript。

```sh
sh scripts/test-tsx.sh
```

脚本创建临时数据根目录，GNOME 代理使用内存后端。[测试入口](../TestApp.tsx) 要求绝对路径，每次挂载在根目录下新建独立子目录。Linux CI 运行 `sh scripts/test-tsx.sh --ci`，允许 NSH 获取构建依赖并运行相同交互测试；独立 TypeScript 检查在本地运行。正式入口会读取用户数据并执行启动策略。手动验收也要使用独立空目录和隔离桌面，例：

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

原生 `App` 仍供 Rust 集成测试和未开启 `embedded-ui` 的 [Cargo 二进制](../crates/xrz-app/src/main.rs) 使用。Linux 可在上述隔离环境内用 `cargo run --locked --offline -p xrz-app --features platform-linux` 验证。用户数据格式共用。Windows、macOS、Linux 的发布候选仍需各平台单独验收。
