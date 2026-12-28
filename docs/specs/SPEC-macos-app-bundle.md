# 规格：macOS 应用包与标识接入

macOS 原生打包、artifact 往返与真机验收未完成。保留现有 Rust 程序、托盘行为、配置与数据行为；不把图标用作连接状态指示。继承 [SPEC-experience-foundations.md](SPEC-experience-foundations.md) 与其他项目约束。

## 目标

用户可通过 Finder 识别并打开 `XUN Desktop.app`。使用已批准的 N2π「B 微圆」标识；正式包内置固定版本的 XUN 内核。

## 产物契约

- 遵守[打包版本与命名契约](SPEC-nsh-package-migration.md#验证契约)。发布 tag 与应用版本不一致时阻断发布；应用版本不得混用 `KERNEL_VERSION`。
- `Contents/Info.plist` 中的名称、标识、版本与 build 必须匹配 `nsh.json`，引用 `Contents/MacOS/XUNDesktop` 和 `Contents/Resources/AppIcon.icns`。最低 macOS 14.0 是运行时契约，不以未验证的更低版本声称支持。
- 现有 macOS 正式发布为 arm64（产物名使用 `xun-desktop-{version}-macos-aarch64`）；不声称支持 x86_64 或 universal 二进制。
- 正式包内置由 `KERNEL_VERSION` 固定的 XUN 内核：仅放在 `Contents/Helpers/xun`，并附由内核 `--license` 生成的 `Contents/Resources/XUN-LICENSE.txt`；验证内核版本、arm64 架构与可执行权限。除 `Contents/Helpers/xun` 外，`.app` 内不得出现同名内核文件（`xun`、`xun.exe`、`xray-rs`、`xray-rs.exe`）。
- 原始 `nsh package` 输出不含内核；先检查原始结构，再注入 Helper 与许可。
- 与 `.app` 并行发布裸可执行文件 `xun-desktop-{version}-macos-aarch64`（从已签名包的 `Contents/MacOS/XUNDesktop` 复制）与 `xun-desktop-{version}-macos-aarch64.zip`；随包说明写明内置 Helper 位置与许可、应用内安装、数据目录路径与 `XC_KERNEL_BIN` 优先级。
- GeoSite 基础库遵守[产物门禁](SPEC-artifact-gating.md#契约)，签名前注入；`.app` 和 ZIP 不得携带未经确认的数据。
- 图标源为 1024×1024 PNG（`crates/xrz-app/assets/app-icon.png`），由 nsh 生成 icns；源可追溯、生成失败阻止产物上传。

## 产物行为

- 仅发布 tag 或手动 dispatch 构建。`nsh package --target macos --out bundle` 不带 `--sign`，不生成更新归档。仅结构核对步骤可用 `GH_TOKEN` 下载内核，结束时清理临时目录；打包和签名不得获得下载令牌。
- 按[签名与公证规则](../release/signing.md)独立完成 Developer ID 签名、公证与装订。手动构建允许缺凭据，随包说明须如实标注实际状态。
- 应用启动并完成恢复后，仅当按[定位顺序](../release/kernel-releases.md#安装与分发)确认内核缺失且未指定 `XC_KERNEL_BIN` 时，复制 Helper 到数据目录 `bin/xun`。不覆盖已有内核；显式路径无效时不回退。安装和更新只修改可写副本，不修改 `.app` 内 Helper，以免破坏签名。

## 验收

- 在 macOS 构建环境检查原始 `.app` 的 plist、图标资源、可执行权限与实际 arm64 架构；证明封装的是本次构建产物，不以目录存在或命令成功替代内容检查。字段缺失、工具失败或输入无效时明确失败。
- `iconutil -c iconset` 能从 `AppIcon.icns` 取回全部尺寸；各 PNG 为方形且尺寸正确。
- 解压后保留应用包结构与执行权限；裸程序与包内可执行体逐字节一致。Helper 字节与权限、非空许可与原签名包一致，两者均不得是 ZIP 符号链接。
- tag 发布先签并校验 Helper 再签 `.app`，通过 `codesign --verify`、`stapler validate`、`spctl --assess`；缺凭据、签名失败、公证被拒或装订失败都判红。
- macOS 真机独立验收：记录系统版本、架构、缩放与外观，检查 Finder、Dock、托盘、随包内核与许可、应用内文件安装；系统代理与真实内核只在隔离且授权条件下检查。

## 验证方法

- 本机 Linux：对脚本语法（`bash -n` / `sh -n`）、发布校验与脚本离线契约测试做可执行检查；不联网、不使用凭据、不验证 macOS bundle、签名或公证。
- macOS 构建环境：`python3 -B scripts/check_nsh_package.py --target macos --out bundle --cargo-manifest crates/xrz-app/Cargo.toml` 检查原始包。按工作流用 `scripts/macos-check.sh`（`file`、`otool`、`lipo`、`plutil`、`iconutil`）、`scripts/macos-sign.sh`、`scripts/macos-notarize.sh` 与 `scripts/macos-archive.sh` 做平台核对，另验[候选包安装与更新后的签名](../verification.md#正式候选包验收)。
- 远端 CI、应用启动、外部下载、签名、公证与发布须分别授权；不得声称已执行。

## 边界

- **始终：** 保留其他工作区更改；失败可见；不改现有 tag/dispatch 策略、凭据范围与内核定位优先级；保留裸文件与原始预览无内核；标注未验证的平台行为。
- **另行确认：** 更换签名主体或公证账号；改变发布渠道；改变架构策略；触发远程 CI 或发布。
- **不得：** 把密钥提交进仓库；在未隔离或未授权条件下修改真实系统代理及用户数据；将未签名/未公证产物描述为已完成公开分发验收；在 `Contents/Helpers/xun` 之外放置内核或修改 `.app` 内 Helper。
