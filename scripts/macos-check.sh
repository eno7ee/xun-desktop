#!/usr/bin/env bash
set -euo pipefail

python3 -B scripts/check_nsh_package.py --target macos --out bundle --embedded-ui .nsh/desktop-ui \
  --cargo-manifest crates/xrz-app/Cargo.toml
app="bundle/XUN Desktop.app"
file "$app/Contents/MacOS/XUNDesktop" | grep 'Mach-O'
otool -hv "$app/Contents/MacOS/XUNDesktop" | grep 'EXECUTE'
lipo "$app/Contents/MacOS/XUNDesktop" -verify_arch arm64
plutil -lint "$app/Contents/Info.plist"
iconset="$RUNNER_TEMP/verified.iconset"
rm -rf "$iconset"
iconutil -c iconset -o "$iconset" \
  "$app/Contents/Resources/AppIcon.icns"
for size in 16 32 128 256 512; do
  for scale in 1 2; do
    suffix=""
    if [ "$scale" = 2 ]; then suffix="@2x"; fi
    icon="$iconset/icon_${size}x${size}${suffix}.png"
    test -s "$icon"
    sips -g pixelWidth -g pixelHeight "$icon"
    pixels=$((size * scale))
    python3 -c 'import struct, sys; p = open(sys.argv[1], "rb").read(24); n = int(sys.argv[2]); assert p[:8] == b"\x89PNG\r\n\x1a\n" and struct.unpack(">II", p[16:24]) == (n, n)' "$icon" "$pixels"
  done
done

kernel_version=$(tr -d '[:space:]' < KERNEL_VERSION)
expected_version=${kernel_version#v}
if [ -z "$expected_version" ]; then
  echo 'error: KERNEL_VERSION is empty' >&2
  exit 1
fi
kernel_dir=$(mktemp -d)
trap 'rm -rf "$kernel_dir"' EXIT
sh scripts/fetch-kernel.sh --dest "$kernel_dir"
kernel="$kernel_dir/bin/xun"
test -f "$kernel"
test -x "$kernel"
actual_version=$("$kernel" --version | tr -d '\r')
if [ "$actual_version" != "xun $expected_version" ]; then
  echo "error: fetched kernel is $actual_version, expected xun $expected_version" >&2
  exit 1
fi
file "$kernel" | grep 'Mach-O'
lipo "$kernel" -verify_arch arm64
helper="$app/Contents/Helpers/xun"
mkdir -p "$app/Contents/Helpers"
cp "$kernel" "$helper"
chmod +x "$helper"
test -x "$helper"
file "$helper" | grep 'Mach-O'
lipo "$helper" -verify_arch arm64
license="$app/Contents/Resources/XUN-LICENSE.txt"
"$helper" --license > "$license"
test -s "$license"
cp LICENSE "$app/Contents/Resources/LICENSE.txt"
cp crates/xrz-app/assets/fonts/Geist-OFL.txt "$app/Contents/Resources/"
