#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
export GSETTINGS_BACKEND=memory
unset XC_KERNEL_BIN
data=$(mktemp -d "${TMPDIR:-/tmp}/xun-tsx.XXXXXXXX")
trap 'rm -rf -- "$data"' EXIT
trap 'exit 1' HUP INT TERM
XUN_DESKTOP_DATA_DIR=$(cd "$data" && pwd -P)
export XUN_DESKTOP_DATA_DIR
sh scripts/ci-local.sh check-nsh
check_embedded_ui() (
  export XRZ_UI_SOURCE="$PWD/target/tsx/bundle/bundle.js"
  export XRZ_UI_POLICY="$PWD/target/tsx/bundle/capabilities.json"
  cargo check --locked -p xrz-app --bin xrz-app --features embedded-ui,platform-linux
  TMPDIR="$XUN_DESKTOP_DATA_DIR" cargo test --locked -p xrz-app --no-default-features \
    --features hybrid-tests --test hybrid -- --test-threads=1
)
case "$*" in
  --ci)
    nsh build --release . --out target/tsx/bundle
    check_embedded_ui
    nsh test App.test.tsx
    ;;
  '')
    export CARGO_NET_OFFLINE=true
    cargo check --locked --offline -p xrz-app --all-targets --features platform-linux
    nsh build --release --offline . --out target/tsx/bundle
    check_embedded_ui
    "${NSH_TSC:-tsc}" -p tsconfig.json
    nsh test --offline App.test.tsx
    ;;
  *) echo 'usage: sh scripts/test-tsx.sh [--ci]' >&2; exit 2 ;;
esac
