# 规格：nsh package 打包迁移

三平台共用锁定版本的 `nsh package`，遵守[产物门禁](SPEC-artifact-gating.md)。

## 产品标识与数据目录

- 显示名为 XUN Desktop，应用标识为 `io.github.eno7ee.xun-desktop`，Linux 命令与软件包为 `xun-desktop`。
- 仅注册 `xun-desktop://`。数据目录使用平台数据根目录下的 `xun-desktop`，可用 `XUN_DESKTOP_DATA_DIR` 覆盖。
- NSH 原始输出保留显示名；发行文件使用 `xun-desktop-{version}-{os}-{arch}` 前缀，架构为 x86_64 或 aarch64。DEB 和 RPM 内部仍用原生元数据。签名和归档内容检查完成后才重命名 Windows、macOS 对外文件。

## 验证契约

- 版本锁定：`native-shell/setup-nsh` 按提交 SHA 固定，`version: v0.12.0`；应用、测试与各平台的 NSH 框架依赖精确锁定同一版本，不跟随
  `stable`。三平台共用安装步骤，预览与正式打包前均核对实际 CLI 版本与 `nsh-core`。离线脚本测试核对两个工作流的 Action 提交、工具版本和 Cargo 锁文件。`nsh.json` 的 `entry` 指向 [App.tsx](../../App.tsx)，`rust` 指向 `crates/xrz-app`。混合包必须包含非空 `nsh/bundle.nshc` 和匹配清单的 `nsh/capabilities.json`。
- NSH 0.12 的混合程序从相邻资源目录读取字节码。三平台预览和 Linux 发行包使用标准 runner。Windows 和 macOS 还提供与归档内程序逐字节相同的独立文件；签名前用仓库锁文件构建 `embedded-ui`，将 `nsh build --release` 生成的 JS 和能力清单嵌入程序，使用同一 `App.tsx`。校验嵌入内容和原始资源，独立程序须单独验收。
- 官方组件库 `nsh-ui` 独立发布，使用与 NSH 0.12 兼容的 0.3.0，固定官方仓库 `v0.3.0` 的完整提交。应用与组件库共用同一份 `nsh-core` 和 `nsh-base`。
- 预览工作流 `.github/workflows/nsh-package-preview.yml` 仅手动 dispatch，不随
  push、PR 或 tag 运行；不上传 GitHub Release，不改现有 artifact 名称与发布流程。
- 图标源为 `crates/xrz-app/assets/app-icon.svg`；`generate-app-icon.py` 同时生成
  Windows ICO 与 1024×1024 PNG，`nsh.json` 的 `icon` 指向 PNG。
- 应用版本、build、名称与 bundle identifier 取自 `nsh.json`；Windows 文件版本的
  第四段来自 `build`。发布 tag 必须为 `v{应用版本}`，不一致时阻断发布，不静默改写。
- `nsh.json` 的 `version` 必须与 `crates/xrz-app/Cargo.toml` 的
  `package.version` 一致；发布检查带 `--cargo-manifest`，不一致时失败。
- 混合应用由 `nsh package` 在 `.nsh/rust-describe` 生成独立 workspace 并解析自己的锁文件，不消费
  仓库的 `Cargo.lock`；依赖版本由该次解析与钉版 nsh 共同决定。
- 产物检查读取实际文件：目录、可执行体、`nsh/app.json` 的 name/id/version/schemes 和主窗策略（居中、禁止恢复位置、默认及最小和最大尺寸、调整大小、最大化和关闭行为须与 `nsh.json` 一致）、
  图标、压缩包条目、Windows 图标组与 VERSIONINFO、macOS `Info.plist`。命令退出 0
  不能替代内容检查。必需文件须为非空普通文件；Windows ZIP 和 Linux tar.gz 的文件清单、内容须与包目录一致，Linux 归档内的应用还须可执行。
- 预览产物只作为短期 artifact 上传。

## 产物命名

下表为 NSH 原始输出，不能与重命名后的发布资产混用：

| 平台 | 目录 | 可执行体 | 归档 |
| --- | --- | --- | --- |
| Windows | `XUN Desktop/` | `XUN Desktop.exe` | `XUN Desktop.zip` |
| Linux（NSH 原始输出） | `XUN Desktop/` | `XUNDesktop` | `XUN Desktop.tar.gz` |
| macOS | `XUN Desktop.app/` | `Contents/MacOS/XUNDesktop` | 无（发布 job 用 `ditto` 生成 `xun-desktop-{version}-macos-{arch}.zip`） |

## 归档可复现性

- Linux 四种发行包与 Windows 最终 ZIP 使用同一个时间基准：`SOURCE_DATE_EPOCH`，默认取检出提交的提交时间。Linux 只调整临时目录的时间与归档元数据；Windows 按路径排序、使用 UTC 时间写 ZIP，不改动签名后的文件。macOS 保留原生签名、公证、装订与 `ditto` 流程。
- 对同一批已验证输入、相同工具版本和时间基准，重复封装并核对原始 SHA-256。不同编译输出、签名时间戳、工具链或独立解析的 NSH 锁文件仍可能造成差异。不得修改已生成的二进制或忽略差异以通过验收。

## Linux 发布契约

- CI 以 Ubuntu 24.04 为基线，检查应用与 XUN 的 ELF 架构和 glibc 符号版本，任一高于 2.39 时阻止发布。开发机构建的 DEB 依赖随实际符号需求提高。
- x86_64 与 aarch64 各用一次原生 NSH 构建，同架构四种格式共用同一应用与内核。DEB 架构分别为 amd64、arm64，RPM、AppImage 和 tar.gz 使用 x86_64、aarch64；原始目录、tar.gz、应用标识、协议、图标和版本先通过预览检查。发布时嵌入 MiSans VF、Geist、Geist Mono，注入按 KERNEL_VERSION 下载并核对摘要与版本的 bin/xun。
- Fedora RPM 与 Debian 系 DEB 在 /usr/lib/xun-desktop 安装应用，通过 /usr/bin/xun-desktop 启动，提供桌面入口、图标和 AppStream 元数据。AppImage 与 tar.gz 以 AppRun 启动，内核与资源相对应用定位。依赖宿主 GTK 4.14+、WebKitGTK 6.0。
- 四种格式均解包核对文件、内容与启动权限，校验包版本、架构和桌面入口；AppImage runtime 分架构固定版本和 SHA-256。应用、XUN 和 runtime 必须为同架构的 ELF64。各 artifact 内输出 SHA256SUMS-linux.txt，发布时合并为同名总清单。正式发布不等于已在各桌面验收。

## Windows 发布契约

- Windows 预览 runner 从 `nsh/app.json` 注册协议，独立程序使用编译时嵌入的 `nsh.json`；不得手动补写 `schemes` 掩盖偏差。
- 在 `XUN Desktop/` 内注入内核 sidecar：`bin/xun.exe`，并写入 `README.txt`。
- nsh 可能生成 `XUN Desktop-setup.exe` 与 `.iss`；安装器不包含后注入的 sidecar，
  在验证前删除这两个文件，不发布。
- nsh 会按 native feature 附带运行时文件（当前为 `dxcompiler.dll` 与许可证）；重建归档时保留它们，不能只保留可执行体。
- 只签 `XUN Desktop/XUN Desktop.exe`；sidecar 与内核 release 资产逐字节一致，不签名；随包 DLL 也不签名。
- 签名完成后重建 `XUN Desktop.zip`，并复制裸 `XUN Desktop.exe`；归档与独立文件必须包含
  同一份签名产物。
- 发布资产为 `xun-desktop-{version}-windows-x86_64.exe`、`xun-desktop-{version}-windows-x86_64.zip` 与 `README-windows.txt`；说明文件写明
  sidecar 位置、替换方法与签名状态。

## macOS 发布契约

遵守[应用包与内核副本契约](SPEC-macos-app-bundle.md)和[签名与公证规则](../release/signing.md)。
先签 Helper 再签 `.app`，裸程序继承包内签名。不得将未签名产物称为已公证。

## 阶段

先验证原始输出，再验证签名归档与[正式候选包](../verification.md#正式候选包验收)。
完成对应平台真机验收后才可删除旧手工组装；`scripts/check_windows_resources.py` 保留到新产物满足同一 PE 契约。

## 验收

- 预览 job 在 Linux 与 Windows runner 上产出预期目录与归档，结构检查通过。
- [Windows 发布资源](../verification.md#windows-与-macos)的图标组须覆盖全部图标，VERSIONINFO 的产品名、版本与可执行体名与 `nsh.json` 一致；签名后再核对归档。
- 独立 NSH 预览工作流的包内不含 `xun`。发布流程显式注入内核：Linux、Windows 为 `bin/`，macOS 为 `.app/Contents/Helpers/xun`。Windows 预发布标签也使用完整 ZIP 与内核；数字文件版本为 `X.Y.Z.build`，产品版本字符串保留 `-preview.N`。
- macOS 发布运行另行授权，按[专项验收](SPEC-macos-app-bundle.md#验收)核对签名与公证装订。
- 未在对应平台真机验收前，不声称产物可用或迁移完成。

## 边界

- 不把未验证的命名、图标或资源行为写进发布规格；发现偏差先修规格。
- 不在未验证时删除旧打包脚本；`macos_bundle.py` 保留到 macOS 真机验收完成。
- 不提交签名密钥；不在未授权时触发远端 CI、发布或公证。
- 不把 `nsh package` 的独立锁文件解析描述成与 `cargo --locked` 等价；依赖
  变更需另行确认。
