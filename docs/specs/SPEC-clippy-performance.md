# 规格：构建与检查耗时、覆盖约束（clippy-performance）

能力图：[clippy-performance](../../CAPABILITY-MAP-ci.md)。性能优化不得改变[产物门禁](SPEC-artifact-gating.md)。

## 契约

- **覆盖**：`linux` 与 `windows` 的检查项、crate 与 feature 组合、`--locked` 与 `-D warnings` 门槛逐项保留，不删检查、不降门槛。当前例外：`windows` job 不跑 clippy 与 doc tests；`xrz-app` 的 clippy 面由 `scripts/ci-local.sh` 的 `clippy-gate` 与 `cross-windows` 覆盖。新增或调整检查项须同步本地门禁与映射表。
- **工具链**：CI 钉版；本地用 PATH 中的 `cargo`，解析依赖带 `--locked`；`.fmt-toolchain` 钉 rustfmt 版本。[工具链升级](../verification.md#工具链升级)须先获授权。
- **测量**：基线写入任务清单；改动前后按[本地门禁与 CI](../verification.md#本地门禁与-ci)用同触发类型、同缓存口径对比，无数据不宣布收益。
- **平台**：保留 Linux 原生后端编译、格式和工作流检查，Windows 保留[固定内核冒烟](../verification.md#内核测试)，区分提前返回与实际覆盖。
- **缓存**：key 含工具链版本与 `Cargo.lock` 摘要；缓存命中不得掩盖失败。Windows 门禁仅使用 rust-cache，单独记录缓存键精确命中、Cargo 实际复用和重新编译的产物数、编译和执行耗时。以 `compiler-artifact` 的 `fresh` 字段为准，缓存缺失时由 Cargo 重建。仅 PR 的 Windows 检查允许失败时保存依赖缓存，限该 PR 复用。工具由固定版本的安装步骤提供。
- **第三方 action**：以 commit SHA 固定，来源与用途记录。
- **打包**：`rust-cache` 按平台、原生架构和快速/正式配置隔离打包依赖，与检查任务分开。只在成功后保存，不缓存 `bin`、签名材料或发行包。每次重新运行 `nsh package` 和归档验收。区分缓存键命中与 Cargo 的 `Fresh`、`Compiling` 行数，分别记录 `describe` 和 `runner`；最终 crate 耗时包含代码生成、优化和链接。
- **缓存范围**：恢复前创建空的 `.nsh/rust-describe/`，Cargo 向上查找仓库清单，键显式包含根锁文件摘要。构建后 rust-cache 用此目录内生成的清单筛选根 `target/` 的依赖，包含打包专用的 NSH 平台库。保存前排除嵌入字体的 `xrz-app`，标签只读缓存。生成的锁文件不从缓存恢复。

## 快速反馈与磁盘预算

- [局部测试](../verification.md#日常开发)不替代工作区、平台或推送门禁。
- Linux 与 Windows 检查在不改变断言、优化级别、测试清单和功能组合的前提下关闭测试调试信息。记录缓存命中、Linux 磁盘余量与耗时，区分测试编译和执行；不清理系统工具或复用其他构建配置的缓存。
- 固定内核冒烟先选择契约和控制台两个集成测试目标，再单独运行 `xrz-core` 库中的固定内核扩展契约。两步分别过滤用例，零匹配或失败均阻断。常规全量测试和文档测试不套用此过滤。

- 调整集成测试分组时，按模块还原旧名称，逐项对照测试名及忽略状态。修改全局 panic 钩子的生命周期测试保留独立程序。
- nextest 保持逐用例进程隔离；普通 Cargo 并行运行时，同一程序内操作进程环境和探测后端的用例共用一把锁，退出时恢复数据目录与内核路径。
- 表单、布局和焦点用例可用 `common::manual_ui` 按帧推进 NSH 时钟。依赖真实内核、线程竞态和外部进程耗时的用例保留系统时钟。

## 验证

- 覆盖等价：从 workflow YAML 解析 job/步骤/命令清单对照，改动前后一致（本规格列出的例外除外）。
- 门禁等价：静态核对依赖图；实际调度按 SPEC-artifact-gating 待授权验证。
- 缓存与工具链：工具链升级后旧缓存不得导致假绿；未命中回退全量构建仍须全绿。

## 边界

不减少检查项或放宽门槛；不更换 CI 提供商或改用 self-hosted runner；不用 nightly 或新增 `rust-toolchain.toml`；不用缓存或并行掩盖失败；不提交凭据或把 secrets 落入缓存；不把缓存命中或 job 拆分表述为验证通过；未授权不触发远端运行、不静默删除检查。引入新的第三方 action、改变 runner 用量或并发、修改触发条件/分支保护/token 权限前先询问。
