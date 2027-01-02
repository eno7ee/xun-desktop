# TSX 与 Rust 混合界面试点

目标是缩短修改界面到看到结果的时间，同时控制构建缓存、发行包和托盘常驻开销。正式入口继续由 [nsh.json](../nsh.json) 的 `rust` 和 `root` 决定。默认构建、打包和发布仍使用 Rust `App`。试点只通过显式指定 [ConsolePilot.tsx](../ConsolePilot.tsx) 启动。

## 边界与回退

- TSX 声明唯一的主窗口 `main`，通过 `ConsolePilot.firstNode` 提供首个节点引导的布局和文字。[应用入口](../crates/xrz-app/src/lib.rs) 只在纯 Rust 模式创建主窗口。重复声明主窗口会导致部分 GTK 开发宿主在指针移动前空白。
- [控制台](../crates/xrz-app/src/console/stage.rs) 按会话、节点库和分栏状态决定是否放置引导。`ImportNodeButton` 复用应用主按钮和当前 `EditSession`。TSX 不保存第二份节点、草稿、内核或代理状态。高级视图由原节点面板提供导入入口。
- 交互遵循[设计规范](design-standards.md)：沿用按钮的悬停、按下、键盘焦点与减少动态效果策略，沿用导入对话框的进入、取消和草稿保留行为。视图切换不增加过渡。
- 省略 `firstNode` 即使用 Rust 引导。退出试点后从项目根目录走原 `App` 入口即可。无需转换用户数据。试点要求 `XUN_DESKTOP_DATA_DIR` 为绝对路径；调用方须创建独立空目录，不能指向用户资料。

## 本地复验

使用项目锁定的 NSH、已安装的 TypeScript 编译器及本地缓存。下例在 Linux 仓库根目录执行。先运行 `nsh build` 刷新 `.nsh/types`，再检查 TSX 与测试文件。`nsh check` 在 Linux 检查默认二进制时未传 `platform-linux`，因此分别检查 Rust 和 TSX。

```sh
(
  set -eu
  data=$(mktemp -d)
  trap 'rm -rf -- "$data"' EXIT
  export XUN_DESKTOP_DATA_DIR="$data" GSETTINGS_BACKEND=memory
  cargo check --locked --offline -p xrz-app --all-targets --features platform-linux
  nsh build --offline ConsolePilot.tsx --out target/tsx-pilot/bundle
  "${NSH_TSC:-tsc}" -p tsconfig.pilot.json
  nsh test --offline ConsolePilot.test.tsx
  nsh build --offline . --out target/tsx-pilot/rust
)
```

本机没有 PATH 下的 `tsc` 时，将 `NSH_TSC` 指向已有编译器。交互预览用同样的隔离环境，执行 `nsh run --offline --port 0 --auto-reload ConsolePilot.tsx`。退出后确认开发宿主已停止。不要在真实代理或内核会话中运行试点。

[交互测试](../ConsolePilot.test.tsx) 检查中文辅助名称、键盘焦点与激活、取消后草稿、深色放大文字和分栏切换。另用 `nsh test --offline --target linux --headless ConsolePilot.tsx` 在 GTK/Xvfb 中先等待 `id:tsx-import-node`，**在移动指针之前截图**，再检查悬停、打开和取消导入、深色外观。对照 [Rust 应用测试](../crates/xrz-app/tests/console/app.rs) 与[连接工作台规格](specs/SPEC-connection-workspace.md)。

## 分阶段迁移与决策

| 阶段 | 前置与范围 | 验收与停止条件 |
| --- | --- | --- |
| T1 双入口 | 不改发行配置，打通真实控制台首个节点引导 | 两个入口可构建；无输入时主窗有内容；Tab、Enter、取消、草稿与 560/960 点切换通过 |
| T2 等价对照 | T1 后，选同一界面改动，在隔离目录分别构建 Rust 和混合版本 | 分开记录冷构建、增量、保存到可见、缓存字节、压缩包及解包大小、首次可交互和常驻内存。测试热更新是否重建服务或丢草稿。对比结果与开销预算确认后再扩面 |
| T3 控制台 | T2 通过后迁移连通检测、今日流量、端口与版本布局；Rust 提供显示数据和动作 | 对照默认、高级、未运行、运行、错误与隐私状态。核对探测只由用户触发，流量刷新不重建页面，端口与启停可用 |
| T4 节点与导入 | T3 的状态与动作接口稳定后迁移列表、筛选、批量和导入表单 | 对照 `console` 测试；验证跨页选择、受保护节点、错误关联、取消恢复与首次保存。失败时按区域退回 Rust |
| T5 设置与诊断 | T4 的表单与焦点行为可复用后迁移设置、分流、DNS 和诊断 | 对照 `preferences`、`diagnostics` 与退出测试；验证脏草稿、权限失败、脱敏、长日志和双窗焦点。系统代理、存储和内核仍由 Rust 管理 |
| T6 默认入口切换 | 前述行为与性能验收通过后再调整入口、打包与 CI | 按[验证说明](verification.md)完成跨平台原生、读屏、托盘、启动、升级与回退，验证制品和 Rust 回退路径后再切换；发布单独授权 |

T2 用同机、同版本、相同优化配置和空白数据，冷热结果分开。每次只调整同一处可见文字或间距，记录多轮原始值与中位数；一次性构建和持续预览分别计时。窗口显示与隐藏到托盘分别采集内存。将 TSX 字节码、QuickJS 宿主和资源一起计入最终制品。优先本地对照，避免为每次布局试验启动远程构建。
