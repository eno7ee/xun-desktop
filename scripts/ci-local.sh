#!/bin/sh
# 本地 CI 同口径验证的唯一命令源。
#
# 子命令与 .github/workflows/ci.yml 的对应关系：结构化映射表只在下方
# mapping_rows 里维护一份，check-mapping 自检表内引用的 CI 步骤/job 名
# 在 ci.yml 中真实存在（改名或裁撤 CI 步骤而没同步映射时先红）。
# docs：文档；push：常规验证；all：另含 Windows 发行资源交叉构建。
# Linux 手动打包独立运行 linux-bundle。详见 docs/verification.md。

set -e

cd "$(git rev-parse --show-toplevel)"

CROSS_TARGET=x86_64-pc-windows-gnu

clippy_workspace() {
  cargo clippy --locked --workspace --all-targets --no-default-features -- -D warnings
}

focus() {
  if [ "$#" -lt 1 ] || [ "$#" -gt 2 ]; then
    echo '用法：sh scripts/ci-local.sh focus <crate 名或 crates/.../tests/目标.rs> [测试名子串]' >&2
    return 2
  fi
  target=${1#./}
  filter=${2:-}
  case "$filter" in
    -*) echo 'focus 仅接受测试名子串，不接受额外选项' >&2; return 2 ;;
  esac
  case "$target" in
    crates/xrz-*/tests/*.rs)
      crate=${target#crates/}
      crate=${crate%%/*}
      path=${target#crates/"$crate"/tests/}
      case "$path" in
        */*)
          group=${path%%/*}
          name=${path#*/}
          name=${name%.rs}
          case "$group" in
            common|''|[0-9]*|*[!a-zA-Z0-9_]*) echo "无效测试组：$group" >&2; return 2 ;;
          esac
          case "$name" in
            ''|[0-9]*|*[!a-zA-Z0-9_]*) echo "无效测试模块：$path" >&2; return 2 ;;
          esac
          if [ ! -f "crates/$crate/tests/$group/main.rs" ] || [ ! -f "$target" ]; then
            echo "不是集成测试模块：$target" >&2; return 2
          fi
          set -- --test "$group"
          if [ "$name" != main ]; then set -- "$@" -E "test(/^${name}::/)"; fi
          ;;
        *)
          name=${path%.rs}
          case "$name" in
            ''|-*|*[!a-zA-Z0-9_-]*) echo "无效测试目标：$name" >&2; return 2 ;;
          esac
          if [ ! -f "$target" ]; then echo "不是独立集成测试目标：$target" >&2; return 2; fi
          set -- --test "$name"
          ;;
      esac
      ;;
    xrz-*) crate=$target; set -- --lib ;;
    *) echo "无法识别测试目标：$target" >&2; return 2 ;;
  esac
  case "$crate" in
    *[!a-z0-9-]*) echo "无效 crate：$crate" >&2; return 2 ;;
  esac
  if [ ! -f "crates/$crate/Cargo.toml" ]; then
    echo "找不到 crate：$crate" >&2
    return 2
  fi
  if [ -n "$filter" ]; then set -- "$@" "$filter"; fi
  echo "[focus] $crate $*（局部验证，未覆盖其余目标及 doc tests）"
  cargo nextest run --locked --no-default-features -p "$crate" --no-tests fail --test-threads 4 "$@"
}

tests_linux() {
  if [ "$(uname -s)" = Linux ] && [ -x bin/xun ]; then
    python3 -B scripts/check_transparent_proxy.py
  else
    echo '[ci-local] SKIP 透明代理配置契约：需要 Linux 与 bin/xun'
  fi
  tests_workspace
}

tests_workspace() {
  # --test-threads 4 镜像 CI runner 的 4 vCPU 并行度；交互测试在 nsh
  # 文本栈上较慢（等待预算 10s），固定 4 可先暴露 CI 的竞争面。
  cargo nextest run --locked --workspace --no-default-features --test-threads 4
  # nextest 不跑 doc tests，显式补位；当前为 0 个，保留是为了新增
  # doc test 不会静默漏跑。
  cargo test --locked --workspace --no-default-features --doc
}

wasm() {
  cargo check --locked -p xrz-app --lib --target wasm32-unknown-unknown --no-default-features
}

linux_native() {
  cargo check --locked -p xrz-app --features platform-linux
}

kernel_smoke() (
  set -eu
  case "$(uname -s)" in
    MINGW*|MSYS*|CYGWIN*) binary=bin/xun.exe; set -- ;;
    Linux) binary=$PWD/bin/xun; set -- --no-default-features ;;
    *) echo 'kernel-smoke requires Windows or Linux' >&2; exit 1 ;;
  esac
  expected=$(tr -d '[:space:]' < KERNEL_VERSION)
  actual=$("$binary" --version)
  [ "$(printf '%s' "$actual" | tr -d '\r')" = "xun ${expected#v}" ] || exit 1
  case "$binary" in *.exe) binary=$(cygpath -am "$binary") ;; esac
  unset XC_KERNEL_BIN
  cargo nextest run --locked "$@" -p xrz-core -p xrz-sysproxy -p xrz-model -p xrz-app \
    --test contract --test console \
    -E 'binary(=contract) | (binary(=console) & (test(=console_stage::stage_connects_current_node_with_real_kernel) | test(=console_stage::previous_running_node_can_be_selected_again_without_reordering_the_library)))' \
    --no-tests fail --test-threads 1
  XUN_INSPECTION_CONTRACT_KERNEL="$binary" cargo nextest run --locked "$@" -p xrz-core --lib \
    --run-ignored only -E 'test(=inspection::tests::pinned_kernel_contract)' \
    --no-tests fail --test-threads 1
  XUN_INSPECTION_CONTRACT_KERNEL="$binary" cargo nextest run --locked "$@" -p xrz-app --lib \
    --run-ignored only -E 'test(=updater::tests::pinned_kernel_file_install)' \
    --no-tests fail --test-threads 1
)

workflows() {
  check_mapping
  actionlint
  for script in scripts/ci-local.sh scripts/build-kernel.sh scripts/fetch-kernel.sh scripts/test-tsx.sh .githooks/pre-push; do
    sh -n "$script"
    shellcheck "$script"
  done
  for script in scripts/windows-*.sh scripts/macos-*.sh; do
    bash -n "$script"
    shellcheck "$script"
  done
}

clippy_gate() {
  if [ "$(uname -s)" = Linux ]; then
    linux_native
  else
    cargo clippy --locked -p xrz-app -p xrz-sysproxy --all-targets -- -D warnings
  fi
}

windows_resources() {
  cargo build --locked --release -p xrz-app --target "$CROSS_TARGET" >/dev/null
  python3 -B scripts/check_windows_resources.py \
    "target/$CROSS_TARGET/release/xrz-app.exe"
  if [ "$1" = standalone ]; then
    python3 -B -m unittest discover -s scripts -p test_check_windows_resources.py
  fi
}

cross_windows() {
  rustup target list --installed | grep -q "^$CROSS_TARGET$" || {
    echo "[ci-local] 缺 target，先安装：rustup target add $CROSS_TARGET" >&2
    exit 1
  }
  cargo check --locked -p xrz-core --tests --target "$CROSS_TARGET"
  cargo clippy --locked -p xrz-app -p xrz-sysproxy --all-targets \
    --target "$CROSS_TARGET" -- -D warnings
}

# 映射表行（唯一维护处）：3 列 = 检查 | CI 对应 | 本地命令。
# 第 2 列用反引号括起 ci.yml 的步骤/job 名；无对应的写 `无 CI 对应`。
# check-mapping 逐行自检反引号内的名字在 ci.yml 中存在（防改名/裁撤 CI
# 步骤后映射漂移：过期映射会进每次 run summary）。
mapping_rows() {
  cat <<'TABLE'
| 指定库单测或单个集成目标/模块 | 无 CI 对应（仅用于开发） | `sh scripts/ci-local.sh focus xrz-app` 或 `sh scripts/ci-local.sh focus crates/xrz-app/tests/console/console_stage.rs`（`main.rs` 选择整组），末尾可加测试名子串 |
| workspace clippy（无平台后端） | 步骤 `clippy（workspace，无平台后端）` | `sh scripts/ci-local.sh clippy-workspace` |
| 安装固定内核（KERNEL_VERSION，仅 linux 档） | 步骤 `安装固定内核（KERNEL_VERSION）` | `sh scripts/fetch-kernel.sh`（落仓库根 bin/，通过 gh 读取 XUN 公开发行版） |
| 透明代理配置契约 | 步骤 `透明代理配置契约` | `python3 -B scripts/check_transparent_proxy.py`（Linux 的 tests-linux 档存在 bin/xun 时执行） |
| linux 测试（nextest + doc tests，CI 实跑真实内核） | 步骤 `测试（真实内核，集成测试实跑）` | `CARGO_PROFILE_TEST_DEBUG=0 sh scripts/ci-local.sh tests-linux`（先装好内核，否则内核门控测试 SKIP） |
| wasm 编译检查 | 步骤 `wasm 编译检查` | `sh scripts/ci-local.sh wasm` |
| Linux 原生后端 | 步骤 `Linux 原生后端编译` | `sh scripts/ci-local.sh linux-native` |
| TSX 构建与隔离交互 | 步骤 `TSX 混合界面交互` | `sh scripts/test-tsx.sh --ci`（允许 NSH 获取依赖）；离线含本机 TypeScript 检查用 `sh scripts/test-tsx.sh` |
| 真实内核冒烟 | 步骤 `Windows 真实内核契约与节点切换` | `sh scripts/ci-local.sh kernel-smoke`（需要固定版本内核） |
| 工作流 | 步骤 `工作流检查` | `sh scripts/ci-local.sh workflows` |
| Windows Geo 预检与测试（含 xrz-model 文件替换） | job `windows（测试，门禁）` | `PYTHONUTF8=1 PYTHONIOENCODING=utf-8 python3 -B scripts/geo_assets.py --source resources/geo --dest "${RUNNER_TEMP:?}/geo-preflight"`；MSVC 测试需 Windows runner |
| xrz-app clippy | 无 CI 对应（原生默认 feature 仅在本地验证） | Windows/macOS 宿主：`sh scripts/ci-local.sh clippy-gate` |
| Windows GNU 独立检查 xrz-core 测试及交叉 Clippy（push 预检） | 无 CI 对应 | Linux 宿主：`sh scripts/ci-local.sh cross-windows` |
| Linux x86_64、ARM64 发行包 | 步骤 `构建并验收 Linux 发行包` | `sh scripts/ci-local.sh linux-bundle` |
| Linux x86_64 快速包图形验收 | 步骤 `桌面 smoke（手动 fast x86_64）` | `python3 -B scripts/desktop_smoke.py --bundle .nsh/linux-fast --out target/desktop-evidence`（输出目录须不存在） |
| Windows 图标 + VERSIONINFO（产物资源） | 步骤 `核对产物（sidecar 与资源）` | `sh scripts/ci-local.sh windows-resources` |
| 离线脚本契约测试 | 步骤 `离线脚本契约测试` | `sh scripts/ci-local.sh scripts-tests` |
| fmt 零漂移 + rustfmt 版本提示 | 步骤 `Rust 格式` | `sh scripts/ci-local.sh fmt-check` |
| 零注释（.rs 词法扫描） | 无 CI 对应（成本决策，本地即门禁） | `sh scripts/ci-local.sh comment-zero` |
| 当前状态文档与规格零日期 | 无 CI 对应（本地门禁） | `sh scripts/ci-local.sh date-zero` |
| Markdown 相对链接存在性 | 无 CI 对应（本地门禁） | `sh scripts/ci-local.sh link-check` |
TABLE
}

check_mapping() {
  fail=0
  while IFS= read -r row; do
    # shellcheck disable=SC2016 # Markdown 反引号是映射表的字面分隔符。
    name=$(printf '%s\n' "$row" | sed -n 's/^[^|]*|[^|]*|[^|`]*`\([^`|]*\)`.*/\1/p')
    [ -n "$name" ] || continue
    if ! grep -qF -- "$name" .github/workflows/ci.yml; then
      echo "[ci-local] 映射漂移：ci.yml 中不存在 $name，repro 映射表须与 ci.yml 同改" >&2
      fail=1
    fi
  done <<EOF
$(mapping_rows)
EOF
  if [ "$fail" -ne 0 ]; then
    exit 1
  fi
  ci_toolchain=$(sed -n 's/.*toolchain: "\([0-9.]*\)".*/\1/p' .github/workflows/ci.yml | head -n1)
  local_rustc=$(rustc --version 2>/dev/null | grep -oE '[0-9]+\.[0-9]+\.[0-9]+' | head -n1)
  if [ -n "$ci_toolchain" ] && [ -n "$local_rustc" ] && [ "$local_rustc" != "$ci_toolchain" ]; then
    echo "[ci-local] 提示：本机 rustc $local_rustc 与 CI $ci_toolchain 不同；CI 结果需另行验证" >&2
  fi
  echo "[ci-local] 映射自检通过：repro 表引用的 CI 步骤名均存在于 ci.yml"
}

# fmt 门禁：全仓零差异。本地与 CI 共用。
#
# 用 `cargo fmt --all` 而非裸 `rustfmt`：cargo fmt 从各 crate 的
# Cargo.toml 读 edition/style_edition（=2024），裸 rustfmt 靠仓库根的
# rustfmt.toml 兜底。--all 显式覆盖全部 workspace 成员。
FMT_COUNT_CMD='cargo fmt --all -- --check'
FMT_TOOLCHAIN_FILE=.fmt-toolchain

# 读 .fmt-toolchain 的键值（<键> = <值>；井号是注释）
fmt_toolchain_value() {
  [ -f "$FMT_TOOLCHAIN_FILE" ] || return 1
  sed -n "s/^[[:space:]]*$1[[:space:]]*=[[:space:]]*\(.*[^[:space:]]\)[[:space:]]*$/\1/p" \
    "$FMT_TOOLCHAIN_FILE" | head -n1
}

# rustfmt 版本差异提示可能的格式变化，实际格式检查仍须通过。
fmt_version_check() {
  want=$(fmt_toolchain_value rustfmt) || {
    echo "[ci-local] fmt 版本钉版缺失：$FMT_TOOLCHAIN_FILE 不存在或无 rustfmt 键" >&2
    exit 1
  }
  got=$(rustfmt --version 2>/dev/null | grep -oE '[0-9]+\.[0-9]+\.[0-9]+' | head -n1)
  if [ -z "$got" ]; then
    echo "[ci-local] 读不到 rustfmt 版本（rustfmt 不在 PATH？）" >&2
    exit 1
  fi
  if [ "$got" != "$want" ]; then
    echo "[ci-local] rustfmt 版本不符：当前 $got ≠ 钉版 $want" >&2
    echo "[ci-local] rustfmt 版本漂移会改变格式化输出——先确认新版本是否改变全仓格式：" >&2
    echo "[ci-local]   cargo fmt --all -- --check   # 看是否产生新 diff" >&2
    echo "[ci-local] 当前版本的格式检查仍须通过；CI 版本需另行验证" >&2
    return 0
  fi
  # commit 校验：rustc 与 rustfmt 同 commit 发布，比版本号更可靠的关联
  want_commit=$(fmt_toolchain_value commit)
  if [ -n "$want_commit" ]; then
    got_commit=$(rustfmt --version 2>/dev/null | grep -oE '\(([0-9a-f]+)' | tr -d '(' | head -n1)
    case "$got_commit" in
      "$want_commit"*) ;;
      *)
        echo "[ci-local] rustfmt commit 不符：当前 ${got_commit:-未知} ≠ 钉版 $want_commit" >&2
        return 0
        ;;
    esac
  fi
  echo "[ci-local] rustfmt 版本 $got（commit $want_commit）与钉版一致"
}

fmt_check() {
  fmt_version_check
  if ! $FMT_COUNT_CMD; then
    echo "[ci-local] fmt 检查失败：全仓须零差异" >&2
    echo "[ci-local] 修法：cargo fmt（或只格式化你改过的文件）" >&2
    echo "[ci-local] 用 cargo fmt 而非裸 rustfmt——后者不走 Cargo.toml 的 edition" >&2
    exit 1
  fi
  echo "[ci-local] fmt 零差异"
}

# 当前状态文档与规格不写日期戳。
CURRENT_STATE_DOCS='AGENTS.md README.md CAPABILITY-MAP.md CAPABILITY-MAP-ci.md docs/design-standards.md'

date_zero() {
  fail=0
  for f in $CURRENT_STATE_DOCS docs/specs/*.md; do
    [ -f "$f" ] || continue
    hits=$(grep -nE '20[0-9]{2}-[0-9]{2}-[0-9]{2}' "$f" || true)
    if [ -n "$hits" ]; then
      echo "[ci-local] $f 含日期戳——当前状态文档与规格须无日期戳：" >&2
      echo "$hits" >&2
      fail=1
    fi
  done
  if [ "$fail" -ne 0 ]; then
    exit 1
  fi
  echo "[ci-local] 当前状态文档与规格零日期（AGENTS.md、README、能力图、design-standards、docs/specs）"
}

# Markdown 相对链接门禁：仓内链接与图片目标必须可达。
# 外部 URL、纯锚点、代码块与行内代码不在检查范围。
link_check() {
  python3 -B scripts/check_doc_links.py
}

scripts_tests() {
  python3 -B -m unittest discover -s scripts -p 'test_*.py'
}

# 零注释门禁：全仓 .rs 零注释（代码自解释纪律）。
# 词法扫描保真字符串/裸字符串/字符字面量/生命周期，"vless://" 这类
# 协议串不误报；粘贴的外部代码带注释时在此判红。
comment_zero() {
  python3 scripts/comment-zero.py
}

repro() {
  echo "## 本地复现（唯一命令源：\`scripts/ci-local.sh\`）"
  echo '| 检查 | CI 对应（ci.yml） | 本地命令 |'
  echo '|---|---|---|'
  mapping_rows
  echo
  echo "- commit: \`${GITHUB_SHA:-（本地）}\`"
  toolchain=$(sed -n 's/.*toolchain: "\([0-9.]*\)".*/\1/p' .github/workflows/ci.yml | head -n1)
  action_sha=$(sed -n 's/.*dtolnay\/rust-toolchain@\([0-9a-f]*\).*/\1/p' .github/workflows/ci.yml | head -n1)
  echo "- 工具链: 钉版 ${toolchain:-未知}（dtolnay/rust-toolchain@${action_sha:-未知}，从 ci.yml 提取）"
  rustc --version | sed 's/^/- rustc: /'
  rustfmt --version 2>/dev/null | sed 's/^/- rustfmt: /'
  echo "- fmt 钉版: rustfmt $(fmt_toolchain_value rustfmt) / commit $(fmt_toolchain_value commit)（.fmt-toolchain）"
  cargo nextest --version | sed 's/^/- nextest: /'
}

check_nsh() {
  python3 -B - <<'PY'
import subprocess
import tomllib

with open("crates/xrz-app/Cargo.toml", "rb") as manifest:
    required = tomllib.load(manifest)["dependencies"]["nsh-core"]
actual = subprocess.check_output(["nsh", "--version"], text=True).split()
if len(actual) < 2 or actual[0] != "nsh" or f"={actual[1]}" != required:
    raise SystemExit(f"requires nsh{required}, got {' '.join(actual)}")
PY
}

linux_bundle() (
  set -eu
  case "$(uname -sm)" in
    'Linux x86_64') runtime_id=326011592 ;;
    'Linux aarch64') runtime_id=326011362 ;;
    *) echo 'linux-bundle requires Linux x86_64 or aarch64' >&2; exit 1 ;;
  esac
  check_nsh
  mkdir -p .nsh
  work=$(mktemp -d "$PWD/.nsh/linux-build.XXXXXX")
  trap 'rm -rf "$work"' EXIT
  python3 -B scripts/prepare_misans.py
  sh scripts/fetch-kernel.sh --dest "$work"
  gh api -H 'Accept: application/octet-stream' \
    "repos/AppImage/type2-runtime/releases/assets/$runtime_id" > "$work/runtime"
  unset GH_TOKEN
  XRZ_MISANS_PATH="$PWD/bin/MiSansVF.ttf" python3 -B scripts/nsh_package.py linux "$work/nsh"
  python3 -B scripts/linux_bundle.py --source "$work/nsh" --kernel "$work/bin/xun" \
    --runtime "$work/runtime" --out "$work/dist" --tag "${XRZ_RELEASE_TAG:-}"
  dest=.nsh/linux-release
  if [ "${FAST_BUILD:-false}" = true ]; then
    dest=.nsh/linux-fast
    cp "$work/nsh/FAST-BUILD.txt" "$work/dist/"
  fi
  rm -rf "$dest"
  mv "$work/dist" "$dest"
)

case "${1:-}" in
  focus) shift; focus "$@" ;;
  check-nsh) check_nsh ;;
  linux-bundle) linux_bundle ;;
  clippy-workspace) clippy_workspace ;;
  tests-linux) tests_linux ;;
  tests-workspace) tests_workspace ;;
  kernel-smoke) kernel_smoke ;;
  linux-native) linux_native ;;
  workflows) workflows ;;
  docs)
    date_zero
    link_check
    python3 -B scripts/test_repository_paths.py RepositoryPathTests.test_repository_index_excludes_local_paths
    ;;
  wasm) wasm ;;
  clippy-gate) clippy_gate ;;
  cross-windows) cross_windows ;;
  windows-resources) windows_resources standalone ;;
  tests-windows)
    echo "tests-windows 仅 CI（Windows runner）可跑，无本地镜像" >&2
    exit 1
    ;;
  repro) repro ;;
  check-mapping) check_mapping ;;
  fmt-check) fmt_check ;;
  comment-zero) comment_zero ;;
  date-zero) date_zero ;;
  link-check) link_check ;;
  scripts-tests) scripts_tests ;;
  push|all)
    workflows
    fmt_check
    date_zero
    link_check
    scripts_tests
    comment_zero
    clippy_workspace
    clippy_gate
    cross_windows
    if [ "$1" = all ]; then windows_resources suite; fi
    wasm
    tests_linux
    ;;
  *)
    echo "usage: ci-local.sh <focus|docs|push|workflows|check-nsh|linux-native|kernel-smoke|tests-workspace|linux-bundle|check-mapping|fmt-check|comment-zero|date-zero|link-check|clippy-workspace|tests-linux|wasm|clippy-gate|cross-windows|windows-resources|tests-windows|scripts-tests|repro|all>" >&2
    exit 2
    ;;
esac
