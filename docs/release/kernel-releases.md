# XUN 内核发布通道

客户端只消费 [XUN 公开发行版](https://github.com/eno7ee/xun/releases)，不依赖内核源码。仓库根 `KERNEL_VERSION` 固定 Linux 门禁以及 Linux、Windows、macOS 正式包内置内核的版本；客户端更新器独立选择稳定版，允许安装高于打包版本的内核。

## 发布契约

- 仓库为 `eno7ee/xun`，标签为 `v{semver}`。`KERNEL_VERSION` 只写三段数字版本，各段无前导零，不带 `v` 或预发布后缀。下载脚本的默认仓库与 `xrz_core::KERNEL_REPO` 保持一致。
- 资产名为 `xun-{semver}-{os}-{arch}[.exe]`。目标为 Windows x86_64、macOS aarch64、Linux x86_64 和 aarch64。
- 每个二进制附有同名 `.sha256`，内容为 `<hex>  <filename>`。先校验摘要，再执行 `--version`，输出应为 `xun {semver}`。运行 `--license` 可查看 MIT 许可全文。
- 客户端分页读取 GitHub Releases，忽略草稿、预发布和非版本标签，优先选取当前平台二进制及校验文件齐全的最新稳定版。无需令牌；可选 GitHub 令牌用于提高请求限额。

## 跟进上游稳定版

在仓库根运行 `python3 -B scripts/check_kernel_update.py`。使用已登录的 GitHub CLI 分页读取公开发行版，按版本号选择最高稳定版，不依赖发布时间。退出码 `0` 表示与 `KERNEL_VERSION` 一致，`2` 表示有更新，`1` 表示检查失败或发布不完整。可由开发机定时调用，不加入日常构建门禁。检查只核对四个平台的二进制和摘要文件已上传且非空，不下载或执行新版本。

跟进时先检查发布说明，在独立目录验证候选版；确认后修改 `KERNEL_VERSION`，按下方命令安装并运行 `sh scripts/ci-local.sh all` 和 `sh scripts/ci-local.sh kernel-smoke`。最低兼容版本单独由 `MIN_SUPPORTED_KERNEL` 定义，仅在确认旧版不再兼容时调整。定时检查不改仓库、不触发发布。

## 安装与分发

开发机使用已登录的 GitHub CLI，CI 使用运行时 `GH_TOKEN`：

```sh
sh scripts/fetch-kernel.sh
sh scripts/fetch-kernel.sh --dest ./staging
```

- Linux 集成测试和 Windows 固定内核冒烟见[内核测试](../verification.md#内核测试)。Windows 常规测试的 SKIP 不代表冒烟结果。
- [正式包](../specs/SPEC-nsh-package-migration.md#验收)内核位置：Linux `bin/xun`、Windows `bin/xun.exe`、macOS `Contents/Helpers/xun`。Windows 标签预览 ZIP 也含内核，独立 NSH 预览不含内核。Linux 只读安装目录随包更新，不直接覆盖；macOS 只更新可写副本，不能修改[签名包内的 Helper](../specs/SPEC-macos-app-bundle.md#产物行为)。
- `resources/geo/` 中的 `domains.txt` 由项目维护，许可为 MIT，按发行提交固定版本。修改后用 `python3 -B scripts/build_geosite.py` 离线生成 `geosite.dat` 和 `SHA256SUMS`。`NOTICE.txt` 记录来源、生成命令及完整许可。运行 `sh scripts/ci-local.sh scripts-tests` 校验，另做[断网首启验收](../verification.md#正式候选包验收)。
- 定位顺序为非空 `XC_KERNEL_BIN`、可执行文件同级 `bin/`、应用数据目录 `bin/`、工作目录 `bin/`。显式路径无效时直接报错。默认文件名为 `xun` 或 `xun.exe`，旧版文件不会自动改名。升级后请更新或取消指向旧内核的环境变量。
- 从源码构建时用 `XRZ_KERNEL_SRC` 指向包含 `xray-bin` 的源码工作区，运行 `sh scripts/build-kernel.sh`。发布仓库仅提供制品及部署资源。

## Geo 数据再分发检查

默认只分发自维护基础域名库，不引入第三方聚合列表。外部双库基线仍须同时提供两份 `.dat`、对应的 `SHA256SUMS` 与 `NOTICE.txt`，不得与基础库源文件混用。应用内可下载不代表允许随包分发。当前两套下载源均未作为发行基线批准：

- [Loyalsoldier 的构建流程](https://github.com/Loyalsoldier/v2ray-rules-dat/blob/master/.github/workflows/run.yml)与 [MetaCubeX 的构建流程](https://github.com/MetaCubeX/meta-rules-dat/blob/master/.github/workflows/run.yml)都使用 [Loyalsoldier/geoip](https://github.com/Loyalsoldier/geoip/blob/master/config.json) 的 IP 数据。该配置包含 GeoLite2 输入，须对照 [MaxMind 现行条款](https://www.maxmind.com/en/geolite2/eula)核实再分发、署名、更新和旧版留存要求。
- 两者的域名数据也来自多份列表。选择前者时需核实 [Dan Pollock 的 hosts](https://someonewhocares.org/hosts/) 的非商业使用限制；选择后者时需确认 [xishang0128/rules](https://github.com/xishang0128/rules) 的再分发授权。不能仅凭汇总仓库的许可证判定全部输入可用。

引入基线前，固定上游版本与生成方式，逐项记录来源、授权依据、署名、许可全文及适用的源码获取方式，核对 Linux 包的许可元数据。无法确认的输入应替换或排除。`SHA256SUMS` 和 `NOTICE.txt` 检查只验证数据完整性与声明格式，不替代授权审核。
