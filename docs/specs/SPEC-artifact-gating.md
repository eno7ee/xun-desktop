# 规格：桌面产物门禁（artifact-gating）

能力图：[artifact-gating](../../CAPABILITY-MAP-ci.md)。适用于 `.github/workflows/ci.yml`，不含独立 NSH 预览。

## 契约

- `linux` 与 `windows` 在 PR、手动运行和标签推送时独立并行检查。`linux-bundle`、`windows-bundle` 与按需运行的 `macos` 仅在同一次工作流的 `linux` 与 `windows` 两个 job 均成功结束后开始；任一失败、取消或跳过时不构建、不下载 sidecar、不上传正式产物。
- 推送 `vX.Y.Z` 构建全部平台。`vX.Y.Z-preview.N`（N 为无前导零的正整数）只构建 Windows x64 未签名预览版。标签必须与应用版本完全一致。手动 dispatch 只上传 artifact，默认 Linux 双架构和 Windows，可选单个平台或 Linux 单架构，macOS 需勾选。没有选中任何平台时拒绝运行。每次候选构建均重跑检查，不复用同名历史 check-run。不得用 `always()` 绕过依赖失败。
- [桌面版本规则](../release/desktop.md#版本号与构建号)：发布预检要求 `nsh.json`、应用清单、锁文件和变更日志首节版本一致，构建号与首节一致。版本和构建号均须高于上个日志版本，预览序号按数字比较，同版本正式版排在预览之后。Windows 数字文件版本四段不得溢出。
- 分支 push 不触发远程 CI。PR 仍按 `pull_request` 事件检查，包括纯文档改动，同一 PR 的新运行取消进行中的旧运行，不打包。
- 手动构建 Windows 时可勾选 `windows_test` 生成未签名测试包，不读取 Windows 签名凭据、不签名、不发布。默认关闭，不影响发布标签的签名要求。
- 手动 `fast` 默认关闭。开启后对所选平台仅更改 NSH runner 的编译配置，强制测试包，不读取签名和公证凭据。保留两个检查、内核、资源与平台归档验收。artifact 名加 `fast-` 前缀并附 `FAST-BUILD.txt`，不符合候选清单。标签始终使用正式配置。
- 手动 `fast` 的 Linux x86_64 在 `linux-bundle` 内复用已验收的 tar.gz，合并安装虚拟桌面依赖。独立 X11 会话中验证主窗呈现、设置打开与关闭、正常退出；失败阻断本架构快速包上传。成功或失败均单独上传 PNG 与 `report.json`，保留三天。禁止向图形进程传递令牌、读取用户配置或改写宿主代理。PR、标签、正式配置与其他架构不运行此步骤。
- 保留 `linux` 的 clippy 与 Wasm 检查、`linux`/`windows` 的测试与错误门槛、`windows` 的 feature 组合；`windows` 同时运行 `xrz-model` 文件替换测试；保留 `windows-bundle` 的 artifact 名称 `xun-desktop-windows` 与 14 天保留期。
- Linux 检查使用与打包相同的 NSH 版本，构建 `App.tsx` 并检查 `embedded-ui` 编译。`hybrid-tests` 加载同次构建的脚本与能力清单，使用固定内核副本串行验证正式入口；`App.test.tsx` 逐次挂载独立目录。两组测试共用内存代理后端，构建、编译或任一组测试失败时阻止打包。独立 TypeScript 类型检查见[本地验证](../desktop-ui.md)。
- `windows` 常规测试在 nextest 实际执行阶段启用 `--no-fail-fast`，无重试，完整保留首个及其他失败，并继续以非零退出阻止后续打包。无论成功或失败都写入 Step Summary：失败时只记录失败测试名与汇总，不写入原始未脱敏日志；保留原退出码、tee 错误与现有 SKIP 提示。
- 正式工作流与独立预览使用 Python UTF-8 模式及 UTF-8 标准流。Windows 在 MSVC 编译前向运行器临时目录实跑 Geo 脚本，以验证基础库和中文输出；打包仍独立校验并注入。传给 Bash 的 Windows 版本号不带换行。
- Windows 与 macOS 归档后、上传前核对 `bundle/`，只保留本平台独立程序、ZIP 和说明，快速包另须保留 `FAST-BUILD.txt`。NSH 在包旁生成的 `XUN Desktop-windows.map` 或 `XUN Desktop-macos.map` 含应用源码，仅移除对应平台的映射。其他多余文件、缺件或无效文件阻断上传；发布时仍按原清单独立复核。
- Linux 两种架构的 artifact 分别为 `xun-desktop-linux-x86_64` 和 `xun-desktop-linux-aarch64`，保留 14 天。版本标签在全部平台成功后合并校验清单并发布八个 Linux 包。
- 不替换打包器，遵守[三平台打包契约](SPEC-nsh-package-migration.md)及[签名与公证规则](../release/signing.md)。macOS 的 `GH_TOKEN` 仅给「核对应用包结构」步骤下载固定内核，不向打包或签名提供全局令牌。
- 正式包和 Windows 标签预览使用[获准再分发的 Geo 基线](../release/kernel-releases.md#geo-数据再分发检查)。默认校验 `domains.txt` 生成结果、声明与摘要，签名前仅复制 `geosite.dat` 和 `NOTICE.txt` 至 Windows/Linux 的 `bin/geo` 或 macOS 的 `Contents/Resources/geo`。外部双库来源必须另有 `geoip.dat` 及其摘要。归档须与来源逐字节一致且无额外项。独立 NSH 预览不注入外部资源目录。
- 平台构建只读；签名和公证前置条件在对应平台编译前检查。版本标签必须先通过应用版本、Cargo 版本与内核版本格式检查。正式版 `publish` 依赖全部平台成功。`publish-preview` 仅接收本次预览标签构建的 Windows 产物，发布 ZIP、独立 EXE、未签名说明和 SHA-256 清单，必须标记为预发布且不得设为 latest。两者互斥，只有这两个任务可在 `release` 环境写 Release，拒绝缺件、额外文件、错误摘要及已有同标签发行版；创建草稿并逐项核对远端文件、大小、摘要和标签提交后再公开。失败保留草稿供人工核查。
- 门禁通过只证明这些检查通过，不宣称跳过的内核集成测试、真实 sidecar 端到端、其他 job 或真机验收通过。

## 验证

- `scripts/candidate.py` 只读获取可复验的完整候选，独立于标签发布。只接受本仓库 `main` 当前提交、24 小时内手动运行 `ci.yml` 的首次尝试；双检查和所有平台须成功，Windows 签名及 macOS 签名、公证、归档步骤须成功，发布步骤须跳过。核对四份 artifact 的来源、大小、GitHub 摘要、内容与签名状态说明，下载后复查来源。失败不输出候选，不拼包。步骤证据不能代替原生验签，标签仍走全套构建与签名。
- macOS 容量诊断只识别首次尝试、未获托管运行器、无执行步骤、其他门禁及打包成功且有明确容量注释的任务；不触发重试，不把诊断包纳入复用。
- 按[正式候选包验收](../verification.md#正式候选包验收)只读预检同次构建的四个 artifact。Windows 包内说明须与独立说明一致，归档不得含临时安装器。签名、公证、系统安装和退出恢复须另验。
- 静态核对依赖图与触发条件覆盖成功、失败、取消、跳过与 macOS 跳过；本地不能模拟 GitHub 调度时列为平台待验收。
- 检查 diff：现有检查、artifact 契约、sidecar 流程、权限与事件范围未意外变化。
- `sh scripts/ci-local.sh scripts-tests` 离线检查 Windows 失败诊断、Geo 注入与归档、发布预检和推送分档。
- 远端 Actions 调度与 artifact 生命周期须获授权后验证；未授权时明确保留为待验收。

## 边界

不改分支保护、Actions 组织策略或凭据；不在未隔离或未授权条件下运行可能修改真实系统代理的测试；不提交密钥；不自动 commit、push、触发 CI 或发布。
