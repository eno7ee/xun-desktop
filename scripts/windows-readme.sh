#!/usr/bin/env bash
set -euo pipefail

kernel_version=$(tr -d '[:space:]' < KERNEL_VERSION)
cp LICENSE "bundle/XUN Desktop/LICENSE.txt"
cp crates/xrz-app/assets/fonts/Geist-OFL.txt "bundle/XUN Desktop/"
printf '%s\n' \
  "XUN Desktop 应用本体 + 内置 XUN 内核 $kernel_version（sidecar）。" \
  '内核位于可执行文件同级的 bin/xun.exe（定位器：XC_KERNEL_BIN > exe 同级 bin/ > 数据目录 bin/ > 工作目录 bin/）。' \
  'XUN 来源：https://github.com/eno7ee/xun，MIT 许可全文见 bin/xun.exe --license。' \
  '替换内核：用新版本覆盖 bin/xun.exe。' \
  'ZIP 还包含 nsh 运行时文件（如 dxcompiler.dll）；只使用裸 exe 时不带这些文件。' \
  > "bundle/XUN Desktop/README.txt"
