#!/usr/bin/env bash
set -euo pipefail

keychain="$RUNNER_TEMP/xun-desktop-signing.keychain-db"
keychain_password=$(python3 -c 'import secrets; print(secrets.token_hex(16))')
security create-keychain -p "$keychain_password" "$keychain"
security set-keychain-settings -lut 21600 "$keychain"
security unlock-keychain -p "$keychain_password" "$keychain"
cert="$RUNNER_TEMP/xun-desktop-cert.p12"
printf '%s' "$MACOS_CERT_P12_B64" |
  python3 -c 'import base64, sys; open(sys.argv[1], "wb").write(base64.b64decode(sys.stdin.read()))' "$cert"
security import "$cert" -k "$keychain" -P "$MACOS_CERT_PASSWORD" -T /usr/bin/codesign
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$keychain_password" "$keychain"
security list-keychains -d user -s "$keychain" login.keychain-db
identity=$(security find-identity -v -p codesigning "$keychain" |
  sed -n 's/.*"\(.*\)"/\1/p' | sed -n '1p')
if [ -z "$identity" ]; then
  echo '::error::导入的 P12 里没有可用的代码签名身份'
  exit 1
fi
echo "签名身份：$identity"
app="bundle/XUN Desktop.app"
helper="$app/Contents/Helpers/xun"
if [ ! -x "$helper" ]; then
  echo '::error::应用包缺少可执行的内核 Helper'
  exit 1
fi
codesign --force --timestamp --options runtime --sign "$identity" "$helper"
codesign --verify --strict --verbose=2 "$helper"
codesign --force --timestamp --options runtime --sign "$identity" "$app"
codesign --verify --deep --strict --verbose=2 "$app"
rm -f "$cert"
