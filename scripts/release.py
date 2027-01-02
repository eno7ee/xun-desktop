"""Validate a candidate and publish only a complete, verified draft."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import tomllib
import zipfile

import check_nsh_package as nsh
import geo_assets
from check_kernel_update import VERSION as KERNEL_VERSION_PATTERN
from linux_bundle import validate_version

ROOT = Path(__file__).resolve().parents[1]
LINUX_SUMS = "SHA256SUMS-linux.txt"
LINUX_ARCHES = ("x86_64", "aarch64")
MAC_HELPER = "XUN Desktop.app/Contents/Helpers/xun"
MAC_LICENSE = "XUN Desktop.app/Contents/Resources/XUN-LICENSE.txt"
MAC_GEO_PREFIX = "XUN Desktop.app/Contents/Resources/geo/"
KERNEL_NAMES = ("xun", "xun.exe", "xray-rs", "xray-rs.exe")


def version_order(version, tag=None):
    validate_version(version, tag)
    base, _, preview = version.partition("-preview.")
    parts = tuple(map(int, base.split(".")))
    if max(parts) > 65535:
        raise ValueError("Windows file version components must fit in 16 bits")
    return parts, not preview, int(preview or 0)


def check_changelog(text, version, build, tag=None):
    current_order = version_order(version, tag)
    sections = re.split(r"^## +", text, maxsplit=3, flags=re.MULTILINE)[1:3]
    if len(sections) != 2:
        raise ValueError("CHANGELOG.md must include the current and previous releases")
    entries = []
    for section in sections:
        heading, _, body = section.partition("\n")
        number = re.search(r"\(build ([1-9][0-9]*)\)", body.lstrip().partition("\n")[0])
        if not number:
            raise ValueError(f"missing build number in CHANGELOG.md: {heading}")
        entries.append((heading.strip(), int(number[1])))
    current, (previous, previous_build) = entries
    if current != (version, build):
        raise ValueError("CHANGELOG.md version or build differs from nsh.json")
    if current_order <= version_order(previous) or build <= previous_build:
        raise ValueError("version and build must both increase from the previous release")


def preflight(root, tag):
    config = nsh.load_config(root / "nsh.json")
    version = config["version"]
    build = config.get("build")
    if build is None or build > 65535:
        raise ValueError("Windows file version requires an explicit build between 1 and 65535")
    check_changelog((root / "CHANGELOG.md").read_text(encoding="utf-8"), version, build, tag)
    if version != nsh.manifest_version(root / "crates/xrz-app/Cargo.toml"):
        raise ValueError("nsh.json and xrz-app versions differ")
    with (root / "Cargo.lock").open("rb") as stream:
        packages = tomllib.load(stream)["package"]
    if [p["version"] for p in packages if p["name"] == "xrz-app"] != [version]:
        raise ValueError("Cargo.lock must contain the matching xrz-app version exactly once")
    kernel = (root / "KERNEL_VERSION").read_text().strip()
    if not KERNEL_VERSION_PATTERN.fullmatch(kernel):
        raise ValueError("invalid KERNEL_VERSION: expected X.Y.Z without a v prefix or leading zeros")
    return version


def inventory(directory, names):
    paths = {p.name: p for p in directory.iterdir()}
    if paths.keys() != names:
        raise ValueError(f"{directory}: unexpected or missing: {paths.keys() ^ names}")
    for path in paths.values():
        if path.is_symlink() or not path.is_file() or not path.stat().st_size:
            raise ValueError(f"invalid artifact: {path}")
    return paths


def prepare_upload(directory, platform, version, *, fast):
    if platform == "windows":
        stem = f"xun-desktop-{version}-windows-x86_64"
        expected = {stem + ".exe", stem + ".zip", "README-windows.txt"}
    elif platform == "macos":
        stem = f"xun-desktop-{version}-macos-aarch64"
        expected = {stem, stem + ".zip", "README.txt"}
    else:
        raise ValueError(f"unsupported upload platform: {platform}")
    if fast:
        expected.add("FAST-BUILD.txt")
    # NSH writes this optional map beside the package. It contains application sources.
    source_map = directory / f"XUN Desktop-{platform}.map"
    if source_map.exists():
        inventory(directory, expected | {source_map.name})
        source_map.unlink()
    inventory(directory, expected)


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def verify_archive(path, counterparts, required, *, forbidden=(), allowed=()):
    allowed = set(allowed)
    with zipfile.ZipFile(path) as archive:
        infos = archive.infolist()
        names = [info.filename for info in infos]
        if len(set(names)) != len(names):
            raise ValueError(f"duplicate archive members: {path}")
        for info in infos:
            name = info.filename
            if Path(name).name.lower() in forbidden and name not in allowed:
                raise ValueError(f"unexpected bundled executable: {path}")
        by_name = {info.filename: info for info in infos}
        for name in [*counterparts, *required]:
            info = by_name.get(name)
            if info is None or info.is_dir() or not info.file_size:
                raise ValueError(f"missing archive member: {name}")
            if stat.S_ISLNK(info.external_attr >> 16):
                raise ValueError(f"invalid archive member: {name}")
        for member, external in counterparts.items():
            with archive.open(member) as stream:
                if hashlib.file_digest(stream, "sha256").hexdigest() != digest(external):
                    raise ValueError(f"{external.name} differs from archive: {path}")
        if archive.testzip() is not None:
            raise ValueError(f"corrupt archive: {path}")


def geo_source():
    source = ROOT / "resources/geo"
    try:
        return source if geo_assets.validate_source(source) else None
    except geo_assets.GeoError as error:
        raise ValueError(str(error)) from error


def verify_geo_archive(path, prefix, source):
    with zipfile.ZipFile(path) as archive:
        names = {info.filename for info in archive.infolist()}
    if source is None:
        if any(name.startswith(prefix) for name in names):
            raise ValueError(f"unexpected bundled geo asset: {path}")
        return {}
    files = geo_assets.bundled_files(source)
    expected = {prefix + name for name in files}
    present = {name for name in names if name.startswith(prefix) and name != prefix}
    missing = sorted(expected - present)
    if missing:
        raise ValueError(f"missing archive member: {missing[0]}")
    extra = sorted(present - expected)
    if extra:
        raise ValueError(f"unexpected archive member: {extra[0]}")
    return {prefix + name: source / name for name in files}


def verify_windows(directory, version, source_geo):
    win = f"xun-desktop-{version}-windows-x86_64"
    assets = inventory(directory, {win + ".exe", win + ".zip", "README-windows.txt"})
    win_geo = verify_geo_archive(assets[win + ".zip"], "XUN Desktop/bin/geo/", source_geo)
    verify_archive(assets[win + ".zip"], {
        "XUN Desktop/XUN Desktop.exe": assets[win + ".exe"],
        "XUN Desktop/README.txt": assets["README-windows.txt"],
        **win_geo,
    }, ["XUN Desktop/bin/xun.exe", "XUN Desktop/nsh/app.json",
        "XUN Desktop/nsh/bundle.nshc", "XUN Desktop/nsh/capabilities.json",
        "XUN Desktop/LICENSE.txt", "XUN Desktop/Geist-OFL.txt"],
        forbidden={"xun desktop-setup.exe"})
    return assets


def collect_preview(directory, version):
    validate_version(version, None)
    if "-preview." not in version:
        raise ValueError("Windows preview requires a preview version")
    assets = verify_windows(directory, version, geo_source())
    notice = assets["README-windows.txt"].read_text(encoding="utf-8")
    if f"v{version} · Windows x64 未签名预览版" not in notice:
        raise ValueError("missing unsigned preview notice")
    manifest = directory / "SHA256SUMS-windows.txt"
    manifest.write_text("".join(f"{digest(assets[name])}  {name}\n" for name in sorted(assets)))
    assets[manifest.name] = manifest
    return assets


def verify_candidate(root, version):
    prefix = f"xun-desktop-{version}"
    folders = {"xun-desktop-windows", "xun-desktop-macos"}
    folders.update(f"xun-desktop-linux-{arch}" for arch in LINUX_ARCHES)
    if {p.name for p in root.iterdir()} != folders or any(
            p.is_symlink() or not p.is_dir() for p in root.iterdir()):
        raise ValueError("unexpected or missing platform artifacts")
    assets = {}
    linux_lines = []
    for arch in LINUX_ARCHES:
        names = {f"{prefix}-linux-{arch}.{ext}" for ext in ("deb", "rpm", "AppImage", "tar.gz")}
        files = inventory(root / f"xun-desktop-linux-{arch}", names | {LINUX_SUMS})
        manifest = files.pop(LINUX_SUMS)
        lines = [f"{digest(files[name])}  {name}" for name in sorted(names)]
        if sorted(manifest.read_text().splitlines()) != sorted(lines):
            raise ValueError(f"invalid Linux checksums for {arch}")
        linux_lines.extend(lines)
        assets.update(files)
    source_geo = geo_source()
    assets.update(verify_windows(root / "xun-desktop-windows", version, source_geo))
    mac_dir = root / "xun-desktop-macos"
    stems = [f"{prefix}-macos-{arch}" for arch in ("x86_64", "aarch64")]
    candidates = [stem for stem in stems if (mac_dir / stem).is_file()]
    if len(candidates) != 1:
        raise ValueError("expected exactly one macOS architecture")
    mac = candidates[0]
    if not mac.endswith("-aarch64"):
        raise ValueError(f"unsupported macOS architecture: {mac}")
    assets.update(inventory(mac_dir, {mac, mac + ".zip", "README.txt"}))
    mac_geo = verify_geo_archive(assets[mac + ".zip"], MAC_GEO_PREFIX, source_geo)
    verify_archive(assets[mac + ".zip"], {
        "XUN Desktop.app/Contents/MacOS/XUNDesktop": assets[mac],
        **mac_geo,
    }, [
        MAC_HELPER,
        MAC_LICENSE,
        "XUN Desktop.app/Contents/Resources/LICENSE.txt",
        "XUN Desktop.app/Contents/Resources/Geist-OFL.txt",
        "XUN Desktop.app/Contents/Info.plist",
        "XUN Desktop.app/Contents/Resources/AppIcon.icns",
        "XUN Desktop.app/Contents/Resources/nsh/app.json",
        "XUN Desktop.app/Contents/Resources/nsh/bundle.nshc",
        "XUN Desktop.app/Contents/Resources/nsh/capabilities.json",
    ], forbidden=set(KERNEL_NAMES), allowed={MAC_HELPER})
    with zipfile.ZipFile(assets[mac + ".zip"]) as archive:
        if not (archive.getinfo(MAC_HELPER).external_attr >> 16) & 0o111:
            raise ValueError(f"archive member is not executable: {MAC_HELPER}")
    return assets, linux_lines


def collect(root, version):
    assets, linux_lines = verify_candidate(root, version)
    readme = assets.pop("README.txt")
    assets["README-macos.txt"] = readme.rename(readme.with_name("README-macos.txt"))
    assets[LINUX_SUMS] = root / LINUX_SUMS
    assets[LINUX_SUMS].write_text("\n".join(linux_lines) + "\n")
    return assets


def verify_draft(release, tag, expected):
    if not release["draft"] or release["tag_name"] != tag:
        raise ValueError("expected a draft for the requested tag")
    actual = {
        item["name"]: (item["size"], item["digest"])
        for item in release["assets"] if item["state"] == "uploaded"
    }
    if len(release["assets"]) != len(expected) or actual != expected:
        raise ValueError("remote release inventory or digest mismatch")


def gh(*args):
    return subprocess.check_output(["gh", *args], text=True).strip()


def publish(tag, sha, assets):
    version = tag.removeprefix("v")
    validate_version(version, tag)
    preview = "-preview." in version
    repo = "repos/{owner}/{repo}"
    releases = f"{repo}/releases"

    def check_tag():
        if gh("api", f"{repo}/commits/refs/tags/{tag}", "--jq", ".sha") != sha:
            raise ValueError("tag no longer matches the checked commit")
        if gh("api", f"{repo}/commits/main", "--jq", ".sha") != sha:
            raise ValueError("release commit must match main")

    check_tag()
    existing = gh("api", releases, "--paginate", "--jq", ".[].tag_name")
    if tag in existing.splitlines():
        raise ValueError(f"release or draft already exists: {tag}")
    expected = {name: (path.stat().st_size, "sha256:" + digest(path)) for name, path in assets.items()}
    notes = ["--generate-notes"]
    if preview:
        notes = ["--prerelease", "--notes", (
            "**Windows x64 · 未签名预览版 / Unsigned preview**\n\n"
            f"下载 `xun-desktop-{version}-windows-x86_64.zip`，对照 `SHA256SUMS-windows.txt` "
            "核对 SHA-256 后完整解压，运行 `XUN Desktop.exe`。Windows 可能提示未知发布者。"
            "独立 EXE 不含内核和运行时文件。\n\n"
            "Download and extract the full ZIP. Verify its SHA-256 against "
            "`SHA256SUMS-windows.txt` before opening. The standalone EXE omits the core and runtime."
        )]
    gh("release", "create", tag, "--draft", "--verify-tag", *notes,
       "--title", f"XUN Desktop {tag}", *assets.values())
    release_id = gh("release", "view", tag, "--json", "databaseId", "--jq", ".databaseId")
    endpoint = f"{releases}/{int(release_id)}"
    draft = json.loads(gh("api", endpoint))
    verify_draft(draft, tag, expected)
    if draft.get("prerelease", False) is not preview:
        raise ValueError("wrong release channel on draft")
    check_tag()
    print(gh("api", endpoint, "--method", "PATCH", "-F", "draft=false",
             "-F", f"prerelease={str(preview).lower()}",
             "-f", f"make_latest={str(not preview).lower()}", "--jq", ".html_url"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--prepare-upload", choices=("windows", "macos"))
    mode.add_argument("--verify", type=Path, metavar="ARTIFACTS")
    mode.add_argument("--publish", type=Path, metavar="ARTIFACTS")
    mode.add_argument("--publish-preview", type=Path, metavar="WINDOWS")
    args = parser.parse_args()
    version = preflight(ROOT, args.tag)
    print(f"XUN Desktop {version}")
    if args.prepare_upload:
        prepare_upload(ROOT / "bundle", args.prepare_upload, version, fast=os.getenv("FAST_BUILD") == "true")
    if args.verify:
        assets, checksums = verify_candidate(args.verify, version)
        print(f"Verified {len(checksums)} Linux packages and both desktop archives")
    if args.publish or args.publish_preview:
        if (os.getenv("GITHUB_REPOSITORY") != "eno7ee/xun-desktop"
                or args.tag != f"v{version}" or os.getenv("GITHUB_EVENT_NAME") != "push"
                or bool(args.publish_preview) != ("-preview." in version)
                or os.getenv("GITHUB_REF") != f"refs/tags/{args.tag}"):
            parser.error("publishing requires a matching tag push")
        assets = (collect_preview(args.publish_preview, version) if args.publish_preview
                  else collect(args.publish, version))
        publish(args.tag, os.environ["GITHUB_SHA"], assets)
