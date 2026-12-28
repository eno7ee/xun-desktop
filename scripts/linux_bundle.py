#!/usr/bin/env python3
"""Build and inspect native Linux distributions from one NSH package."""

import argparse
from dataclasses import dataclass
import gzip
import hashlib
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import tarfile
import tempfile
import xml.etree.ElementTree as ET

import check_nsh_package as nsh
import geo_assets
import prepare_misans
from package_time import source_epoch

ROOT = Path(__file__).resolve().parents[1]
APP = Path("usr/lib/xun-desktop")


@dataclass(frozen=True)
class Architecture:
    name: str
    deb: str
    machine: int
    runtime_sha256: str


ARCHITECTURES = {
    "x86_64": Architecture("x86_64", "amd64", 62,
                           "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d"),
    "aarch64": Architecture("aarch64", "arm64", 183,
                            "00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444"),
}


def run(*args, **kwargs):
    subprocess.run(args, check=True, **kwargs)


def output(*args):
    return subprocess.check_output(args, text=True).strip()


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def validate_version(version, tag):
    if not re.fullmatch(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}(?:-preview\.[1-9][0-9]*)?", version):
        raise ValueError(f"invalid release version: {version!r}")
    if tag and tag != f"v{version}":
        raise ValueError(f"release tag {tag} does not match v{version}")


def verify_executable(path, arch, *, executable=True):
    with path.open("rb") as file:
        header = file.read(20)
    if (header[:6] != b"\x7fELF\x02\x01" or int.from_bytes(header[18:], "little") != arch.machine
            or (executable and not os.access(path, os.X_OK))):
        raise ValueError(f"expected a matching {arch.name} ELF: {path}")


def verify_fonts(executable):
    fonts = ROOT / "crates/xrz-app/assets/fonts"
    if sha(prepare_misans.OUTPUT) != prepare_misans.DIGEST:
        raise ValueError("unexpected MiSans VF checksum")
    binary = executable.read_bytes()
    for font in (prepare_misans.OUTPUT, fonts / "Geist.ttf", fonts / "GeistMono.ttf"):
        if nsh.require(font, "font").read_bytes() not in binary:
            raise ValueError(f"{font.name} not embedded in {executable}")


def stage(source, kernel, config, root, arch):
    package = source / config["name"]
    app_id = config["id"]
    exe = package / "XUNDesktop"
    verify_executable(exe, arch)
    verify_executable(kernel, arch)
    verify_fonts(exe)
    expected = (ROOT / "KERNEL_VERSION").read_text().strip().removeprefix("v")
    if output(kernel, "--version") != f"xun {expected}":
        raise ValueError(f"expected XUN {expected}")
    app = root / APP
    shutil.copytree(package, app)
    (app / "bin").mkdir(exist_ok=True)
    shutil.copy2(kernel, app / "bin/xun")
    geo_assets.stage(ROOT / "resources/geo", app / "bin/geo")
    shutil.copy2(ROOT / "crates/xrz-app/assets/fonts/Geist-OFL.txt", app)
    shutil.copy2(ROOT / "LICENSE", app / "LICENSE.txt")
    (app / "README.txt").write_text(
        f"XUN Desktop {config['version']} · XUN {expected} (MIT)\n"
        "https://github.com/eno7ee/xun-desktop\n"
        "内核：bin/xun，随客户端更新。请在目标应用设置本地代理端口。\n")
    (app / "XUN-LICENSE.txt").write_text(output(kernel, "--license") + "\n")
    desktop = app / f"{app_id}.desktop"
    icon = app / f"{app_id}.png"
    meta = app / f"{app_id}.metainfo.xml"
    # NSH resizes the original 1024px icon for the Linux desktop.
    original = ROOT / config["icon"]
    for path, size in [(icon, 256), (original, 1024)]:
        header = path.read_bytes()[:24]
        if header[:8] != b"\x89PNG\r\n\x1a\n" or header[16:] != size.to_bytes(4, "big") * 2:
            raise ValueError(f"invalid {size}px icon: {path}")
    large = root / "usr/share/icons/hicolor/1024x1024/apps"
    large.mkdir(parents=True)
    shutil.copyfile(original, large / icon.name)
    xml = ET.parse(meta)
    if (xml.findtext("id") != app_id or xml.findtext("launchable") != desktop.name
            or xml.find(f"releases/release[@version='{config['version']}']") is None):
        raise ValueError("AppStream id, launcher or version mismatch")
    desktop.write_text(f"""[Desktop Entry]
Type=Application
Name=XUN Desktop
Comment=Manage local XUN proxy connections
Comment[zh_CN]=管理本地 XUN 代理连接
StartupWMClass={app_id}
Exec=xun-desktop %u
Icon={app_id}
Terminal=false
Categories=Network;
MimeType={''.join('x-scheme-handler/' + s + ';' for s in config['schemes'])}
""")
    run("desktop-file-validate", desktop)
    for path, directory in [(desktop, "applications"), (icon, "icons/hicolor/256x256/apps"),
                            (meta, "metainfo")]:
        target = root / "usr/share" / directory
        target.mkdir(parents=True, exist_ok=True)
        if path == icon:
            shutil.copyfile(path, target / path.name)
        else:
            path.rename(target / path.name)
    launcher = root / "usr/bin/xun-desktop"
    launcher.parent.mkdir(parents=True)
    launcher.write_text('#!/bin/sh\nexec "$(dirname "$0")/../lib/xun-desktop/XUNDesktop" "$@"\n')
    launcher.chmod(0o755)


def inventory(root):
    result = {}
    for path in root.rglob("*"):
        if path.is_symlink():
            raise ValueError(f"unexpected symlink: {path}")
        if path.is_file():
            result[path.relative_to(root)] = (sha(path), path.stat().st_mode & 0o111)
    return result


def verify_tree(expected, root):
    actual = inventory(root)
    if actual != expected:
        wrong = [str(p) for p in expected.keys() | actual.keys() if expected.get(p) != actual.get(p)]
        raise ValueError(f"package contents or executable bits changed: {wrong}")
    launchers = [APP / "XUNDesktop", APP / "bin/xun", Path("usr/bin/xun-desktop")]
    if Path("AppRun") in expected:
        launchers.append(Path("AppRun"))
    for path in launchers:
        if not actual[path][1]:
            raise ValueError(f"not executable: {path}")


def required_glibc(root, maximum=None):
    versions = [(2, 39)]
    for path in (root / APP / "XUNDesktop", root / APP / "bin/xun"):
        data = output("readelf", "--version-info", "--wide", path)
        versions.extend((int(a), int(b)) for a, b in re.findall(r"GLIBC_(\d+)\.(\d+)", data))
    required = max(versions)
    if maximum and required > tuple(map(int, maximum.split("."))):
        raise ValueError(f"glibc {required[0]}.{required[1]} exceeds target {maximum}")
    return ".".join(map(str, required))


def stamp_tree(root, epoch):
    for path in [root, *root.rglob("*")]:
        if path.is_symlink():
            raise ValueError(f"unexpected symlink: {path}")
        os.utime(path, (epoch, epoch))


def make_deb(root, expected, version, work, out, glibc, arch, epoch):
    archive = out / f"xun-desktop-{version}-linux-{arch.name}.deb"
    version = version.replace("-preview.", "~preview.")
    control = root / "DEBIAN"
    control.mkdir()
    (control / "control").write_text(f"""Package: xun-desktop
Version: {version}
Architecture: {arch.deb}
Section: net
Priority: optional
Maintainer: XUN Desktop <371765039+eno7ee@users.noreply.github.com>
Depends: libc6 (>= {glibc}), libgtk-4-1 (>= 4.14), libwebkitgtk-6.0-4, libgcc-s1, xdg-utils
Description: XUN Desktop client with the XUN kernel
""")
    stamp_tree(root, epoch)
    run("dpkg-deb", "-Zzstd", "--root-owner-group", "--build", root, archive,
        env={**os.environ, "SOURCE_DATE_EPOCH": str(epoch)})
    shutil.rmtree(control)
    for field, value in [("Package", "xun-desktop"), ("Version", version), ("Architecture", arch.deb)]:
        if output("dpkg-deb", "-f", archive, field) != value:
            raise ValueError(f"invalid DEB {field}")
    run("dpkg-deb", "-x", archive, work / "deb")
    verify_tree(expected, work / "deb")


def make_rpm(root, expected, version, work, out, arch, epoch):
    archive = out / f"xun-desktop-{version}-linux-{arch.name}.rpm"
    version = version.replace("-preview.", "~preview.")
    stamp_tree(root, epoch)
    top = work / "rpm"
    top.mkdir()
    spec = top / "xun-desktop.spec"
    spec.write_text(f"""%global debug_package %{{nil}}
%global _build_id_links none
%global __os_install_post %{{nil}}
%global _buildhost xun-desktop
%global use_source_date_epoch_as_buildtime 1
%global source_date_epoch_from_changelog 0
Name: xun-desktop
Version: {version}
Release: 1
Summary: XUN Desktop client with the XUN kernel
License: MIT AND OFL-1.1 AND LicenseRef-MiSans
Requires: gtk4 >= 4.14, webkitgtk6.0
Recommends: xdg-utils

%description
Desktop client for managing local XUN proxy connections.

%install
mkdir -p "%{{buildroot}}"
cp -a "$XRZ_ROOT/usr" "%{{buildroot}}/"

%files
%defattr(-,root,root,-)
/usr/bin/xun-desktop
/usr/lib/xun-desktop
/usr/share/applications/*.desktop
/usr/share/icons/hicolor/256x256/apps/*.png
/usr/share/icons/hicolor/1024x1024/apps/*.png
/usr/share/metainfo/*.xml
""")
    run("rpmbuild", "-bb", "--target", arch.name, "--define", f"_topdir {top}", "--define", "_binary_payload w6.zstdio", spec,
        env={**os.environ, "XRZ_ROOT": str(root), "SOURCE_DATE_EPOCH": str(epoch)})
    name = f"xun-desktop-{version}-1.{arch.name}.rpm"
    shutil.copyfile(top / "RPMS" / arch.name / name, archive)
    if output("rpm", "-qp", "--qf", "%{NAME}-%{VERSION}-%{RELEASE}.%{ARCH}.rpm", archive) != name:
        raise ValueError("invalid RPM metadata")
    extracted = work / "rpm-unpacked"
    extracted.mkdir()
    with tempfile.TemporaryFile() as stream:
        run("rpm2cpio", archive, stdout=stream)
        stream.seek(0)
        run("cpio", "-idm", "--no-absolute-filenames", cwd=extracted, stdin=stream)
    verify_tree(expected, extracted)


def archive_metadata(info, epoch):
    info.uid = info.gid = 0
    info.uname = info.gname = "root"
    info.mtime = epoch
    return info


def write_tar(root, archive, stem, epoch):
    with archive.open("wb") as dest, gzip.GzipFile(
            filename="", mode="wb", fileobj=dest, compresslevel=6, mtime=epoch) as stream:
        with tarfile.open(fileobj=stream, mode="w") as bundle:
            bundle.add(root, arcname=stem, filter=lambda info: archive_metadata(info, epoch))


def portable(root, config, runtime, work, out, arch, epoch):
    if sha(runtime) != arch.runtime_sha256:
        raise ValueError("unexpected AppImage runtime checksum")
    verify_executable(runtime, arch, executable=False)
    app_id = config["id"]
    for path in [root / f"usr/share/applications/{app_id}.desktop",
                 root / f"usr/share/icons/hicolor/256x256/apps/{app_id}.png"]:
        shutil.copy2(path, root)
    shutil.copy2(root / f"{app_id}.png", root / ".DirIcon")
    launcher = root / "AppRun"
    launcher.write_text('#!/bin/sh\nexec "$(dirname "$0")/usr/bin/xun-desktop" "$@"\n')
    launcher.chmod(0o755)
    expected = inventory(root)
    stem = f"xun-desktop-{config['version']}-linux-{arch.name}"
    archive = out / f"{stem}.tar.gz"
    stamp_tree(root, epoch)
    write_tar(root, archive, stem, epoch)
    with tarfile.open(archive) as bundle:
        bundle.extractall(work / "tar", filter="data")
    verify_tree(expected, work / "tar" / stem)

    image = out / f"{stem}.AppImage"
    fs = work / "app.squashfs"
    run("mksquashfs", root, fs, "-noappend", "-all-root", "-comp", "zstd", "-no-progress",
        "-mkfs-time", str(epoch), env={k: v for k, v in os.environ.items() if k != "SOURCE_DATE_EPOCH"})
    with image.open("wb") as dest:
        for part in (runtime, fs):
            with part.open("rb") as source:
                shutil.copyfileobj(source, dest)
    image.chmod(0o755)
    run(image, "--appimage-extract", cwd=work, stdout=subprocess.DEVNULL)
    verify_tree(expected, work / "squashfs-root")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("source", "kernel", "runtime", "out"):
        parser.add_argument("--" + arg, type=Path, required=True)
    parser.add_argument("--tag")
    args = parser.parse_args()
    arch = ARCHITECTURES.get(platform.machine())
    if platform.system() != "Linux" or arch is None:
        parser.error("requires Linux x86_64 or aarch64")
    config = nsh.load_config(ROOT / "nsh.json")
    epoch = source_epoch()
    validate_version(config["version"], args.tag)
    nsh.check("linux", args.source, ROOT / "nsh.json",
              cargo_manifest=ROOT / "crates/xrz-app/Cargo.toml")
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if any(out.iterdir()):
        parser.error("output directory must be empty")
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp).resolve()
        root = work / "root"
        stage(args.source, args.kernel, config, root, arch)
        expected = inventory(root)
        glibc = required_glibc(root, os.getenv("XRZ_MAX_GLIBC"))
        make_deb(root, expected, config["version"], work, out, glibc, arch, epoch)
        make_rpm(root, expected, config["version"], work, out, arch, epoch)
        portable(root, config, args.runtime, work, out, arch, epoch)
    checksums = "".join(f"{sha(p)}  {p.name}\n" for p in sorted(out.iterdir()))
    (out / "SHA256SUMS-linux.txt").write_text(checksums)
    print(checksums)


if __name__ == "__main__":
    main()
