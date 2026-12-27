#!/usr/bin/env bash
set -euo pipefail

(cd bundle && rm -f "XUN Desktop.zip" && python3 -m zipfile -c "XUN Desktop.zip" "XUN Desktop")
cp "bundle/XUN Desktop/XUN Desktop.exe" "bundle/XUN Desktop.exe"
cmp "bundle/XUN Desktop/XUN Desktop.exe" "bundle/XUN Desktop.exe"
ls -lR bundle
python3 -B scripts/check_nsh_package.py --target windows --out bundle --require-sidecar \
  --cargo-manifest crates/xrz-app/Cargo.toml
version=$(python3 -c 'import json; print(json.load(open("nsh.json"))["version"], end="")')
stem="xun-desktop-$version-windows-x86_64"
mv "bundle/XUN Desktop.exe" "bundle/$stem.exe"
mv "bundle/XUN Desktop.zip" "bundle/$stem.zip"
rm -rf "bundle/XUN Desktop"
ls -lR bundle
