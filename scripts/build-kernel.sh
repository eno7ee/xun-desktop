#!/usr/bin/env sh
# Build the xun kernel and install it as the client's sidecar binary.
#
# Usage: scripts/build-kernel.sh [--debug]
#
# Kernel source resolution order:
#   1. $XRZ_KERNEL_SRC — a checkout of the xun workspace
#   2. ../xun relative to this repository
#
# Output: bin/xun[.exe] at the repository root (gitignored; never committed).
# The locator in xrz-core finds it via the cwd rule during development; the
# packaged app uses the exe-sibling rule with the same layout.
#
# For the pinned release build (client contract K-02), use
# scripts/fetch-kernel.sh instead; keep this script for building from source
# (kernel-side changes, or a platform with no preview asset yet).
set -eu

profile=release
case "${1:-}" in
  "") ;;
  --debug) profile=debug ;;
  *) echo "error: unknown option '$1' (expected nothing or --debug)" >&2; exit 2 ;;
esac

repo_dir=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
kernel_src=${XRZ_KERNEL_SRC:-"$repo_dir/../xun"}

if [ ! -f "$kernel_src/Cargo.toml" ]; then
  echo "error: kernel workspace not found at $kernel_src" >&2
  echo "  set XRZ_KERNEL_SRC to your xun checkout" >&2
  exit 1
fi

echo "==> building xun ($profile) in $kernel_src"
if [ "$profile" = debug ]; then
  (cd -- "$kernel_src" && cargo build --locked -p xray-bin --bin xun)
else
  (cd -- "$kernel_src" && cargo build --locked -p xray-bin --bin xun --release)
fi

src="$kernel_src/target/$profile/xun"
if [ ! -f "$src" ] && [ -f "$src.exe" ]; then src="$src.exe"; fi
if [ ! -f "$src" ]; then
  echo "error: built kernel not found at $kernel_src/target/$profile/xun[.exe]" >&2
  exit 1
fi

dest="$repo_dir/bin/xun"
if [ "$src" = "$kernel_src/target/$profile/xun.exe" ]; then dest="$dest.exe"; fi
mkdir -p -- "$repo_dir/bin"
cp -- "$src" "$dest"
chmod +x -- "$dest" 2>/dev/null || true

echo "==> installed $dest"
"$dest" version | head -n 2
