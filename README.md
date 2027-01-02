# XUN Desktop

[中文](README.zh-CN.md) · [Downloads](https://github.com/eno7ee/xun-desktop/releases) · [XUN core](https://github.com/eno7ee/xun)

XUN Desktop manages local XUN connections on Windows, macOS and Linux. Import nodes, inspect the selected route and review diagnostics in a native [NSH](https://nsh.dev/) application.

## Installation

Choose the Windows x86-64 ZIP, the Apple silicon macOS archive, or a Linux x86-64 or ARM64 package (DEB, RPM, AppImage or tarball). Check the release notes and supplied checksums. The standalone Windows EXE requires a separate core.

Open Settings → Kernel to check the installed core. Import a trusted link, select a node and start the connection. System proxy and login settings are optional. Treat links, QR codes and exported configurations as private.

Fresh installs include a small offline [GeoSite list](resources/geo/domains.txt) covering the 16 categories used by the routing presets. Choose presets in Settings → Routing. The starter list has limited regional and ad coverage. Download a community list or the optional GeoIP database in Settings → Kernel. Updates run on request and take effect on the next connection. Upgrades preserve existing settings and files.

## Development

Use Rust 1.101.0, cargo-nextest 0.9.155 and NSH 0.12.0. Linux development needs GIO and pkg-config. Native windows also require GTK 4.14+, WebKitGTK 6.0 and Clang development packages.

NSH runs [App.tsx](App.tsx) with the native Rust module in `crates/xrz-app`. On Linux, prepare the pinned kernel in `bin/xun` with `sh scripts/fetch-kernel.sh`. With cached dependencies and TypeScript 7 (`NSH_TSC` or `tsc` on PATH), run `sh scripts/test-tsx.sh` to check the mixed UI and the release entry with isolated data and kernel copies. See [desktop UI](docs/desktop-ui.md).

```sh
sh scripts/ci-local.sh focus xrz-app
sh scripts/fetch-kernel.sh
sh scripts/ci-local.sh tests-linux
```

The fetch script uses GitHub CLI to install the [pinned core](KERNEL_VERSION) into `bin/`. For development with a sibling `xun` checkout, use `sh scripts/build-kernel.sh`. Run desktop integration checks in an isolated session.

[Verification](docs/verification.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [MIT](LICENSE)

Geist and Geist Mono are distributed under the [SIL Open Font License](crates/xrz-app/assets/fonts/Geist-OFL.txt). Optional MiSans embedding and third-party data are subject to their own licenses.
