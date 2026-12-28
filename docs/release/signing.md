# 发布物签名与公证

Windows 与 macOS 发布物的签名、公证由 `.github/workflows/ci.yml` 的两个产物 job 执行。凭据只放在仓库 Actions secrets 里，不进仓库、不进缓存、不写日志。

## 1. 触发与硬规则

- [同次双平台门禁](../specs/SPEC-artifact-gating.md#契约)通过后，只有推送 `vX.Y.Z` 才发布全部平台。Linux 包提供 SHA-256 清单，未做发行版签名。手动 dispatch 只上传选定的 artifact。勾选 `windows_test` 时 Windows 测试包不读取签名凭据、不签名、不发布。
- `vX.Y.Z-preview.N` 仅发布 Windows x64 预览版。使用完整编译配置与固定内核，不读取签名凭据。随包说明和发布页均明示未签名。`publish-preview` 在 `release` 环境校验预览标签、`main`、产物及草稿，公开为 prerelease，`make_latest=false`。
- `fast` 仅供手动开发测试，强制 Windows 测试包并跳过 macOS 签名与公证凭据步骤。所有快速包均不得用于发行验收。
- 预检：`python3 -B scripts/release.py --tag vX.Y.Z` 核对应用、Cargo 版本和内核版本格式。签名与公证条件由对应平台在编译前检查。
- 正式版由 `publish` 写入。所有平台成功后，验证本次下载的四份 artifact、八个 Linux 包的摘要、两套桌面资产和说明，共发布 15 个文件。三个平台的完整安装包均附客户端 MIT 许可和 Geist 字体许可。创建草稿前和公开前都要确认标签与 `main` 指向本次提交；草稿的文件名、大小、上传状态及 SHA-256 通过核验才公开为 latest。已有同标签草稿或发行版会阻止覆盖；中断后先人工核查草稿与标签，清理或发布须单独授权。
- **正式版发布必须有凭据**：macOS 缺签名或公证凭据直接判红，不产出发布物；Windows 同理，`vX.Y.Z` 缺签名证书判红。
- 手动 dispatch 允许缺凭据：产物照常上传，随包说明末尾如实标注「未签名 / 未公证」，不暗示已通过系统验证。
- 配置了凭据却签名失败、验签失败、公证被拒或装订失败，一律判红——不存在「配了证书但悄悄产出未签名产物」的路径。

## 2. Windows

| Secret | 内容 |
|---|---|
| `WINDOWS_CERT_PFX_B64` | 代码签名证书 `.pfx`（含私钥）的 base64 |
| `WINDOWS_CERT_PASSWORD` | 上述 `.pfx` 的密码 |

注入 sidecar 与说明后，仅签 `bundle/XUN Desktop/XUN Desktop.exe`，不签 DLL 或内核，以保持内核发行摘要。签名参数为 `signtool sign /fd SHA256 /d 'XUN Desktop' /tr <RFC3161 时间戳> /td SHA256`，随后用 `signtool verify /pa /v "bundle/XUN Desktop/XUN Desktop.exe"` 验签。签名后重建 ZIP 并复制同一份裸 EXE。在文件属性里核对证书、时间戳与描述。

本地 `windows-resources` 验证 `cargo build -p xrz-app` 的 `build.rs` 资源，不能替代[发布用 NSH 可执行体与最终归档检查](../verification.md#windows-与-macos)。

## 3. macOS

| Secret | 内容 |
|---|---|
| `MACOS_CERT_P12_B64` | Developer ID Application 证书 `.p12`（含私钥）的 base64 |
| `MACOS_CERT_PASSWORD` | 上述 `.p12` 的密码 |
| `MACOS_APPLE_ID` | 公证用的 Apple ID |
| `MACOS_TEAM_ID` | 公证用的团队 ID |
| `MACOS_NOTARY_PASSWORD` | 公证用的 app-specific password |

`nsh package --target macos` 不带 `--sign`，由项目独立签名与公证。

1. 注入并校验固定版本的 `Contents/Helpers/xun`，放入许可与 GeoSite 基础库。随后向临时钥匙串导入 `.p12`，用 `security find-identity` 取签名身份；找不到可用身份即失败。
2. 用 `codesign --force --timestamp --options runtime` 先签内核并验签，再签 `XUN Desktop.app` 并递归验签。裸 `XUNDesktop` 从已签名包的 `Contents/MacOS/XUNDesktop` 复制，不再单独签名。
3. `ditto` 压缩后用 `xcrun notarytool submit --wait` 提交公证；成功后 `xcrun stapler staple` 装订，`stapler validate` 与 `spctl --assess --type execute` 复核，再重新压缩上传。
4. 无论成败都删除临时钥匙串。

## 4. 说明文件

随包 README 末尾由 CI 追加实际状态：发布与手动产物沿用已签名并公证装订、已签名未公证、未签名未公证及 Windows 未配置签名证书的表述；未签名 Windows 测试包单独写明「本产物为手动构建的测试包，不用于发布，未做代码签名」，不沿用未配置证书措辞。下载者以该段为准，不以「构建成功」推断签名状态。

## 5. 未验证边界

- 本机是 Linux，Windows 签名、macOS 签名/公证、Gatekeeper 与 SmartScreen 的真实行为都未在本机验证；只有对应平台的 CI 运行或真机验收能给出结论。PE 资源的存在与版本号可在本机核对，但图标在资源管理器里的实际观感、属性页排版属真机验收。
- 首次在仓库配置 secrets 后的首个 tag 发布，需要人工核对：签名主体显示、公证回执、装订后离线可验证、SmartScreen 信誉积累情况。
- 证书轮换、吊销与过期不在本文范围内；更换签名主体属于需要用户确认的发布渠道变更。
