# XUN Desktop 发版流程

适用于 `eno7ee/xun-desktop`。发版负责人记录渠道、版本、构建号、PR、合并提交、标签、工作流与下载验收结果。推送分支、合并和公开发布分别确认授权。只做测试包时止于手动构建。

## 1. 确认渠道

| 用途 | 触发条件 | 交付结果 |
| --- | --- | --- |
| 内部测试 | 手动运行 `ci.yml`，选择平台 | Actions artifact；`fast` 与 `windows_test` 仅供测试 |
| Windows x64 预览 | `vX.Y.Z-preview.N`，N 从 1 递增，无前导零 | 未签名，GitHub Pre-release，不设为 Latest |
| 多平台正式版 | `vX.Y.Z` | Linux 双架构、Windows x64、macOS Apple silicon，公开为 Latest |

正式版先完成[候选包验收](../verification.md#正式候选包验收)和[签名与公证检查](signing.md)。预览版只覆盖 Windows，不能作为其他平台的验收证据。

### 版本号与构建号

客户端采用 [SemVer](https://semver.org/lang/zh-CN/) 的三段版本号。先按用户可见变化确定目标版本，再选发布渠道。内核、NSH 和客户端各自编号。

| 变化 | 编号规则 | 示例 |
| --- | --- | --- |
| 兼容修复、性能或细节调整 | 补丁号加一 | `0.3.0` → `0.3.1` |
| 新增兼容功能 | 次版本加一，补丁归零 | `0.3.1` → `0.4.0` |
| 不兼容变更 | 稳定期升主版本，其余归零；`0.x` 开发期至少升次版本，并说明迁移与回退方式 | `1.4.2` → `2.0.0` |
| 同一目标的预览迭代 | 从 `preview.1` 开始，按数字递增；新目标重新从 1 起算 | `0.3.0-preview.9` → `0.3.0-preview.10` |
| 预览转正式 | 去掉预览后缀，保留三段版本号 | `0.3.0-preview.10` → `0.3.0` |

`build` 是跨渠道递增的整数，包含转正式的构建。换版本时不重置，不写入标签。版本各段与构建号须能写入 Windows 文件版本（每段最大 65535）。例如 `v0.3.0-preview.1` 的产品版本为 `0.3.0-preview.1`，构建号 9 对应发行包文件版本 `0.3.0.9`。

变更日志按新到旧排列，以 `## 版本号` 开头，首条说明中写 `(build N)`。`scripts/release.py` 核对最新一节与应用配置、Cargo 清单和锁文件，并检查版本和构建号均高于上一节。已用标签不再分配；失败占用的编号可跳过。

## 2. 准备版本 PR

1. 核对 `git status -sb`、`git remote -v`、提交身份、GitHub 登录账号及有效的 [Git Hook](../verification.md#本地门禁与-ci)。从最新 `origin/main` 建短分支。前一分支若已 Squash Merge，只移入尚未合并的提交。
2. 对照本地和远端标签、GitHub 上的草稿及已发布版本，选择未占用的版本。同步 `nsh.json` 的 `version`、`crates/xrz-app/Cargo.toml` 与 `Cargo.lock` 的 `xrz-app` 版本，递增 `nsh.json` 的 `build`。版本字段不带 `v`，标签带 `v`。在 [CHANGELOG.md](../../CHANGELOG.md) 写明平台、签名状态、构建号、内核和用户可见变化。更新内核另按[内核发布源](kernel-releases.md)核对。
3. 运行下面的版本和资源检查，核对差异后提交。推送版本分支时由 `pre-push` 执行 `sh scripts/ci-local.sh all`。记录测试通过和跳过数量、原生验收缺口。

```sh
tag="v$(python3 -c 'import json; print(json.load(open("nsh.json"))["version"])')"
python3 -B scripts/release.py --tag "$tag"
sh scripts/ci-local.sh check-nsh
sh scripts/ci-local.sh windows-resources
git diff --check origin/main
```

4. 创建目标为 `main` 的 PR。核对最新提交的同一次 `ci.yml` 中 Linux、Windows 两项检查均成功。任何追加提交都要重新核对。用 `gh pr merge "$pr" --squash --match-head-commit "$head"` 合并，其中 `pr` 是 PR 编号，`head` 是已通过检查的完整 PR 提交号。禁止跳过保护规则。

## 3. 从合并提交发版

记录 `gh pr view "$pr" --json mergeCommit --jq .mergeCommit.oid` 的结果。确认已获发布授权，且没有其他发版或合并正在进行。以下命令在干净的发布工作区执行；`sha` 为该合并提交，`tag` 为已确认的完整标签。任何检查失败立即停止。

```sh
(
  set -eu
  : "${sha:?缺少合并提交}" "${tag:?缺少发布标签}"
  test -z "$(git status --porcelain)"
  git fetch origin main --no-tags
  test "$(git rev-parse FETCH_HEAD)" = "$sha"
  git switch --detach "$sha"
  python3 -B scripts/release.py --tag "$tag"
  test -z "$(git tag --list "$tag")"
  remote=$(git ls-remote --refs origin "refs/tags/$tag")
  test -z "$remote"
  releases=$(gh api --paginate repos/eno7ee/xun-desktop/releases --jq '.[].tag_name')
  if printf '%s\n' "$releases" | grep -Fxq "$tag"; then exit 1; fi
  git tag -a "$tag" "$sha" -m "XUN Desktop $tag"
  git push origin "refs/tags/$tag"
)
```

标签推送会再次运行全量本地门禁。发布期间保持 `main` 指向该提交，直到工作流完成。仅推送目标标签，保留原有标签和发行文件。

## 4. 验收与交接

- 用 `gh run list --workflow ci.yml --event push --branch "$tag" --commit "$sha"` 定位标签运行，核对事件、标签与提交，再用 `gh run watch "$run" --exit-status` 等待。按[产物门禁](../specs/SPEC-artifact-gating.md)确认同次双平台检查、对应打包和发布任务成功。
- 用 `gh release view "$tag" --json url,isDraft,isPrerelease,assets` 检查公开状态、渠道、文件名、大小和摘要。预览版应有 ZIP、独立 EXE、`README-windows.txt` 与 `SHA256SUMS-windows.txt` 四件；正式版按[签名与公证规则](signing.md)核对 15 件。
- 在空目录匿名下载并核对文件。Windows 预览版执行 `sha256sum -c SHA256SUMS-windows.txt`，确认 ZIP 内的主程序、说明与独立文件一致，并含固定内核和基础域名库。向测试者提供完整 ZIP、SHA-256、未签名提示和真机检查项。分别记录自动检查、实际下载和真机结果。
- 若标签推送或发布中断，先核对远端标签、工作流和草稿。已有草稿或摘要不符时保留现场，另行授权处理。不得强推、移动标签或拼接不同运行的文件。已公开版本需要修复时，使用新版本和新构建号重新走 PR。
