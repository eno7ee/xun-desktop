# CI 改进能力图

CI 与产品能力图分开管理。发布渠道、版本 PR、标签和下载验收见[桌面端发版流程](docs/release/desktop.md)。独立预览只验证包结构，不属于正式产物门禁。

| 能力 ID | 职责 | 能力依赖 | 规格 |
| --- | --- | --- | --- |
| `artifact-gating` | 分支推送不触发 CI；手动构建与发布均需同次 Linux、Windows 检查通过；只有推送 `v*` tag 才写 Release | 无 | [SPEC-artifact-gating.md](docs/specs/SPEC-artifact-gating.md) |
| `clippy-performance` | 基于测量改善跨平台构建、Linux 磁盘占用与本地反馈速度，保持覆盖与门禁语义 | 无；不得破坏 `artifact-gating` | [SPEC-clippy-performance.md](docs/specs/SPEC-clippy-performance.md) |
| `desktop-smoke` | 手动 Linux x86_64 快速包在独立 X11 会话中验证主窗、设置与退出，保留截图及计时 | 复用 `linux-bundle`，不新增 runner 或编译 | [产物门禁](docs/specs/SPEC-artifact-gating.md)、[本地复现](docs/verification.md#linux-快速包图形验收) |
| `nsh-packaging` | 以锁定版本的 `nsh package` 生成 Linux（x86_64、ARM64）、Windows 与 macOS 发布产物 | 不得削弱 `artifact-gating` 的前置检查与签名/验签 | [SPEC-nsh-package-migration.md](docs/specs/SPEC-nsh-package-migration.md)、[macOS 应用包](docs/specs/SPEC-macos-app-bundle.md) |

待验收：[三平台真机行为](docs/verification.md#正式候选包验收)（含 Fedora 与 Debian 系安装）、macOS 产物及[签名与公证](docs/release/signing.md)。
