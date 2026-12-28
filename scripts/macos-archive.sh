#!/usr/bin/env bash
set -euo pipefail

app="bundle/XUN Desktop.app"
zip="$RUNNER_TEMP/xun-desktop-app.zip"
if [ ! -f "$zip" ]; then
  ditto -c -k --keepParent "$app" "$zip"
fi
cp "$zip" bundle/
check="$RUNNER_TEMP/xun-desktop-zip-check"
rm -rf "$check"
mkdir -p "$check"
ditto -x -k "$zip" "$check"
check_app="$check/XUN Desktop.app"
test -x "$check_app/Contents/MacOS/XUNDesktop"
plutil -lint "$check_app/Contents/Info.plist"
cmp "$app/Contents/MacOS/XUNDesktop" "$check_app/Contents/MacOS/XUNDesktop"

helper="$app/Contents/Helpers/xun"
check_helper="$check_app/Contents/Helpers/xun"
license="$app/Contents/Resources/XUN-LICENSE.txt"
check_license="$check_app/Contents/Resources/XUN-LICENSE.txt"
test -f "$helper"
test ! -L "$helper"
test -x "$helper"
test -f "$check_helper"
test ! -L "$check_helper"
test -x "$check_helper"
cmp "$helper" "$check_helper"
test -f "$license"
test ! -L "$license"
test -s "$license"
test -f "$check_license"
test ! -L "$check_license"
test -s "$check_license"
cmp "$license" "$check_license"

for root in "$app" "$check_app"; do
  if find "$root" \( -name xun -o -name xun.exe -o -name xray-rs -o -name xray-rs.exe \) \
      ! -path "$root/Contents/Helpers/xun" | grep .; then
    echo 'unexpected kernel in app bundle' >&2
    exit 1
  fi
done

geo="resources/geo"
app_geo="$app/Contents/Resources/geo"
check_geo="$check_app/Contents/Resources/geo"
if [ -e "$geo" ] || [ -L "$geo" ]; then
  if [ ! -d "$geo" ] || [ -L "$geo" ]; then
    echo "error: geo 资源路径必须是目录：$geo" >&2
    exit 1
  fi
  geo_files=(geosite.dat NOTICE.txt)
  if [ -f "$geo/domains.txt" ] && [ ! -L "$geo/domains.txt" ]; then
    for directory in "$geo" "$app_geo" "$check_geo"; do
      if [ -e "$directory/geoip.dat" ] || [ -L "$directory/geoip.dat" ]; then
        echo "error: 基础域名库不能混入 geoip.dat：$directory" >&2
        exit 1
      fi
    done
  else
    geo_files+=(geoip.dat)
  fi
  for directory in "$app_geo" "$check_geo"; do
    if [ ! -d "$directory" ] || [ -L "$directory" ]; then
      echo "error: 缺少 geo 资源目录：$directory" >&2
      exit 1
    fi
    for name in "${geo_files[@]}"; do
      file="$directory/$name"
      if [ ! -f "$file" ] || [ -L "$file" ] || [ ! -s "$file" ]; then
        echo "error: geo 资源缺失或无效：$file" >&2
        exit 1
      fi
    done
    if find "$directory" -mindepth 1 -maxdepth 1 \
        ! -name geoip.dat ! -name geosite.dat ! -name NOTICE.txt | grep .; then
      echo "error: geo 资源目录含额外文件：$directory" >&2
      exit 1
    fi
  done
  for name in "${geo_files[@]}"; do
    cmp "$geo/$name" "$app_geo/$name"
    cmp "$app_geo/$name" "$check_geo/$name"
  done
elif [ -e "$app_geo" ] || [ -L "$app_geo" ] || [ -e "$check_geo" ] || [ -L "$check_geo" ]; then
  echo "error: 未提供 resources/geo，但应用包含未审批 geo 资源" >&2
  exit 1
fi

cp docs/release/macos-app-readme.txt bundle/README.txt
cp "$app/Contents/MacOS/XUNDesktop" bundle/XUNDesktop
cmp "$app/Contents/MacOS/XUNDesktop" bundle/XUNDesktop
if [ "$SIGNED" = true ]; then
  codesign --verify --strict --verbose=2 "$check_helper"
  codesign --verify --strict --verbose=2 bundle/XUNDesktop
fi
if [ "$SIGNED" = true ] && [ "$NOTARIZED" = true ]; then
  codesign --verify --deep --strict --verbose=2 "$check_app"
  spctl --assess --type execute --verbose=2 "$check_app"
  printf '%s\n' \
    '签名状态：应用包与裸可执行文件都用 Developer ID 签名并带时间戳；应用包已通过 Apple 公证与装订，首次打开前系统可离线验证。' \
    >> bundle/README.txt
elif [ "$SIGNED" = true ]; then
  codesign --verify --deep --strict --verbose=2 "$check_app"
  printf '%s\n' \
    '签名状态：应用包与裸可执行文件都用 Developer ID 签名并带时间戳；本次构建未公证，Gatekeeper 仍可能阻止首次打开。' \
    >> bundle/README.txt
else
  printf '%s\n' \
    '签名状态：本次构建未做代码签名、未公证；Gatekeeper 会阻止首次打开，需在系统设置的隐私与安全性里手动允许。这一手动批准每次重装都需重做。' \
    >> bundle/README.txt
fi
version=$(python3 -c 'import json; print(json.load(open("nsh.json"))["version"])')
arch=aarch64
stem="xun-desktop-$version-macos-$arch"
mv bundle/XUNDesktop "bundle/$stem"
mv bundle/xun-desktop-app.zip "bundle/$stem.zip"
rm -rf "$app"
