#!/usr/bin/env bash
set -euo pipefail

app="bundle/XUN Desktop.app"
zip="$RUNNER_TEMP/xun-desktop-app.zip"
rm -f "$zip"
ditto -c -k --keepParent "$app" "$zip"
xcrun notarytool submit "$zip" \
  --apple-id "$MACOS_APPLE_ID" \
  --team-id "$MACOS_TEAM_ID" \
  --password "$MACOS_NOTARY_PASSWORD" \
  --wait
xcrun stapler staple "$app"
xcrun stapler validate "$app"
spctl --assess --type execute --verbose=2 "$app"
rm -f "$zip"
ditto -c -k --keepParent "$app" "$zip"
