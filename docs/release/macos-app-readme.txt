XUN Desktop macOS 构建产物

本产物包含同名的裸可执行文件和 ZIP（xun-desktop-版本-macos-架构）。解压 ZIP 后可得到
XUN Desktop.app；两者来自同一次 nsh package 构建。GitHub artifact 的外层
下载可能改变裸文件的执行权限；如裸文件无法执行，请检查并按需恢复
执行权限。应用包内执行权限由内层 ZIP 保存，但实际下载和解压结果仍需
在 macOS 上验证。

正式 ZIP 在 XUN Desktop.app/Contents/Helpers/xun 内置按 KERNEL_VERSION 核验的
arm64 内核，许可见 XUN Desktop.app/Contents/Resources/XUN-LICENSE.txt。
启动时若未找到已有内核且未指定 XC_KERNEL_BIN，应用会将内置内核复制到数据目录的
bin/xun。后续更新只修改可写副本，不修改应用包。裸程序与原始 NSH 预览不含内核。

也可通过「设置 → 内核 → 从文件安装…」选择可信、可执行、与本机架构
兼容的内核，或将其放入数据目录的 bin/xun。默认数据目录为
~/Library/Application Support/xun-desktop，可使用 XUN_DESKTOP_DATA_DIR 覆盖。
安装会校验所选内核版本。

内核查找顺序为：非空 XC_KERNEL_BIN 指定的文件；可执行文件所在目录的 bin/；
应用数据目录的 bin/；当前工作目录的 bin/。XC_KERNEL_BIN 指向无效文件时直接
报错，不回退且不会复制内置内核。Finder 启动时不一定继承终端中的环境变量或
工作目录；不要自行向 .app 包内放置或修改内核，修改签名范围内的文件会破坏签名。

若包内有 Geo 资源，应用仅在数据目录不存在或为空时离线导入，不覆盖已有配置和数据。
也可在「设置 → 内核 → 资产目录」指定含 geosite.dat 和 geoip.dat 的目录或选择下载。

签名与公证状态以随包 README 末尾的实际标注为准：配置了 Developer ID 证书与
公证凭据的构建会先签内置 helper 再签应用，并公证、装订；dispatch 未配置凭据时
按未签名产物输出，未签名不等于已公证。构建成功不等于 Gatekeeper 验证通过；
图标、托盘和打开体验仍需在实际 macOS 系统上验收，本说明不代表已完成公开发布
或真机验证。内核版本和平台资产情况见 docs/release/kernel-releases.md。
