# 贡献指南

从 `main` 创建短分支，一个 PR 聚焦一项改动。提交前按[验证说明](docs/verification.md)安装 `.githooks` 并完成对应门禁。PR 通过 Linux 与 Windows 检查后 Squash Merge。按[桌面端发版流程](docs/release/desktop.md)准备版本、推送标签并核验下载。版本标签只能指向验收通过的 `main` 提交，正式发行遵守[签名与公证要求](docs/release/signing.md)。

## OpenCode（可选）

单代理和 Chief 共用[分工与授权规则](AGENTS.md)。

## 提交

提交信息采用 [Conventional Commits](https://www.conventionalcommits.org/) 风格：

```text
<type>[(<scope>)]: <说明>
```

使用 `feat`、`fix`、`docs`、`refactor`、`test`、`perf`、`build`、`ci` 或 `chore`。主题采用中文，不加句号。正文包含 `行为变化：` 和 `验收：`，记录实际运行的命令、通过数量和未验证项。

选择与改动性质相符的类型，范围按需填写，说明简洁地描述结果；破坏性变更按规范标记。必要时在正文补充动机、行为变化和验证情况，包括未运行的检查及其原因。一个提交尽量聚焦一项逻辑改动。
