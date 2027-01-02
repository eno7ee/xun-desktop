"""Exercise release gates without credentials, hosted runners or network access."""

import hashlib
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
import zipfile
from unittest.mock import patch

import geo_assets
import release


def zip_info(name, mode=0o644):
    info = zipfile.ZipInfo(name)
    info.external_attr = (0o100000 | mode) << 16
    return info


class CandidateFixture:
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        root_patch = patch.object(release, "ROOT", self.root)
        root_patch.start()
        self.addCleanup(root_patch.stop)

    def mac_members(self):
        return [
            ("XUN Desktop.app/Contents/MacOS/XUNDesktop", b"data", 0o755),
            ("XUN Desktop.app/Contents/Info.plist", b"data", 0o644),
            ("XUN Desktop.app/Contents/Resources/AppIcon.icns", b"data", 0o644),
            ("XUN Desktop.app/Contents/Resources/nsh/app.json", b"data", 0o644),
            ("XUN Desktop.app/Contents/Resources/nsh/bundle.nshc", b"data", 0o644),
            ("XUN Desktop.app/Contents/Resources/nsh/capabilities.json", b"data", 0o644),
            (release.MAC_HELPER, b"data", 0o755),
            (release.MAC_LICENSE, b"license", 0o644),
            ("XUN Desktop.app/Contents/Resources/LICENSE.txt", b"MIT", 0o644),
            ("XUN Desktop.app/Contents/Resources/Geist-OFL.txt", b"OFL", 0o644),
            ("__MACOSX/XUN Desktop.app/Contents/Resources/._xun", b"metadata", 0o644),
        ]

    def write_mac_zip(self, members):
        path = self.mac_zip()
        with zipfile.ZipFile(path, "w") as archive:
            for name, data, mode in members:
                archive.writestr(zip_info(name, mode), data)

    def mac_zip(self):
        return next((self.root / "xun-desktop-macos").glob("*.zip"))

    def read_mac_members(self):
        with zipfile.ZipFile(self.mac_zip()) as archive:
            return [
                (info.filename, archive.read(info), (info.external_attr >> 16) & 0o777)
                for info in archive.infolist()
            ]

    def fixture(self, *, windows_notice=b"data", mac_notice=b"data"):
        for arch in ("x86_64", "aarch64"):
            folder = self.root / f"xun-desktop-linux-{arch}"
            folder.mkdir()
            lines = []
            for ext in ("deb", "rpm", "AppImage", "tar.gz"):
                name = f"xun-desktop-1.2.3-linux-{arch}.{ext}"
                (folder / name).write_bytes(name.encode())
                lines.append(f"{hashlib.sha256(name.encode()).hexdigest()}  {name}\n")
            (folder / "SHA256SUMS-linux.txt").write_text("".join(lines))
        for target, arch, suffix, readme in [
            ("windows", "x86_64", ".exe", "README-windows.txt"),
            ("macos", "aarch64", "", "README.txt"),
        ]:
            folder = self.root / f"xun-desktop-{target}"
            folder.mkdir()
            stem = f"xun-desktop-1.2.3-{target}-{arch}"
            (folder / (stem + suffix)).write_bytes(b"data")
            (folder / readme).write_bytes(windows_notice if target == "windows" else mac_notice)
            members = (["XUN Desktop/XUN Desktop.exe", "XUN Desktop/bin/xun.exe",
                        "XUN Desktop/nsh/bundle.nshc", "XUN Desktop/nsh/capabilities.json",
                        "XUN Desktop/LICENSE.txt", "XUN Desktop/Geist-OFL.txt",
                        "XUN Desktop/nsh/app.json", "XUN Desktop/README.txt"] if target == "windows" else
                       self.mac_members())
            with zipfile.ZipFile(folder / (stem + ".zip"), "w") as archive:
                for member in members:
                    if target == "windows":
                        archive.writestr(member, windows_notice if member.endswith("/README.txt") else b"data")
                    else:
                        name, data, mode = member
                        archive.writestr(zip_info(name, mode), data)


class CandidateTests(CandidateFixture, unittest.TestCase):
    def test_prepare_upload_only_removes_the_platform_source_map(self):
        self.fixture()
        for platform in ("windows", "macos"):
            with self.subTest(platform=platform):
                folder = self.root / f"xun-desktop-{platform}"
                original = {path.name: path.read_bytes() for path in folder.iterdir()}
                source_map = folder / f"XUN Desktop-{platform}.map"
                source_map.write_bytes(b"source")
                with self.assertRaisesRegex(ValueError, "unexpected or missing"):
                    release.verify_candidate(self.root, "1.2.3")
                extra = folder / "unknown.map"
                extra.write_bytes(b"extra")
                with self.assertRaisesRegex(ValueError, "unknown.map"):
                    release.prepare_upload(folder, platform, "1.2.3", fast=False)
                self.assertTrue(source_map.exists())
                extra.unlink()
                release.prepare_upload(folder, platform, "1.2.3", fast=False)
                release.prepare_upload(folder, platform, "1.2.3", fast=False)
                self.assertEqual({p.name: p.read_bytes() for p in folder.iterdir()}, original)
        release.verify_candidate(self.root, "1.2.3")

    def test_prepare_upload_requires_the_exact_build_mode_and_complete_files(self):
        self.fixture()
        for platform in ("windows", "macos"):
            with self.subTest(platform=platform):
                folder = self.root / f"xun-desktop-{platform}"
                marker = folder / "FAST-BUILD.txt"
                with self.assertRaisesRegex(ValueError, "FAST-BUILD"):
                    release.prepare_upload(folder, platform, "1.2.3", fast=True)
                marker.write_bytes(b"fast")
                with self.assertRaisesRegex(ValueError, "FAST-BUILD"):
                    release.prepare_upload(folder, platform, "1.2.3", fast=False)
                release.prepare_upload(folder, platform, "1.2.3", fast=True)
                self.assertEqual(marker.read_bytes(), b"fast")
                next(folder.glob("*.zip")).unlink()
                with self.assertRaisesRegex(ValueError, "unexpected or missing"):
                    release.prepare_upload(folder, platform, "1.2.3", fast=True)

    def test_preview_tag_and_version_must_agree(self):
        release.validate_version("0.2.1-preview.1", "v0.2.1-preview.1")
        for suffix in ("preview", "preview.0", "preview.01", "preview.1.2", "rc.1", "preview.1+build"):
            version = f"0.2.1-{suffix}"
            with self.subTest(suffix=suffix), self.assertRaises(ValueError):
                release.validate_version(version, f"v{version}")
        for tag in ("v0.2.1", "v0.2.1-preview.2"):
            with self.assertRaises(ValueError):
                release.validate_version("0.2.1-preview.1", tag)

    def test_preview_publishes_only_verified_windows_files_and_is_never_latest(self):
        version = "1.2.3-preview.1"
        tag = "v" + version
        self.fixture(windows_notice=f"{tag} · Windows x64 未签名预览版".encode())
        folder = self.root / "xun-desktop-windows"
        for path in folder.glob("xun-desktop-*"):
            path.rename(folder / path.name.replace("1.2.3", version))
        with self.assertRaises(ValueError):
            release.collect_preview(folder, "1.2.3")
        extra = folder / "FAST-BUILD.txt"
        extra.write_text("test")
        with self.assertRaises(ValueError):
            release.collect_preview(folder, version)
        extra.unlink()
        (folder / "XUN Desktop-windows.map").write_bytes(b"source")
        with self.assertRaisesRegex(ValueError, "XUN Desktop-windows.map"):
            release.collect_preview(folder, version)
        release.prepare_upload(folder, "windows", version, fast=False)
        assets = release.collect_preview(folder, version)
        self.assertEqual(len(assets), 4)
        checksums = assets["SHA256SUMS-windows.txt"].read_text().splitlines()
        self.assertEqual(checksums, [f"{release.digest(assets[name])}  {name}"
                                     for name in sorted(assets) if name != "SHA256SUMS-windows.txt"])
        sha = "a" * 40
        draft = {"draft": True, "tag_name": tag, "prerelease": True,
                 "assets": [{"name": name, "state": "uploaded", "size": path.stat().st_size,
                             "digest": "sha256:" + release.digest(path)} for name, path in assets.items()]}
        for flag in (True, False):
            responses = [sha, sha, "", "", "123", json.dumps(dict(draft, prerelease=flag)), sha, sha, "ok"]
            with patch.object(release, "gh", side_effect=responses) as gh:
                if flag:
                    release.publish(tag, sha, assets)
                    self.assertIn("--prerelease", gh.call_args_list[3].args)
                    self.assertIn("make_latest=false", gh.call_args.args)
                    self.assertIn("prerelease=true", gh.call_args.args)
                else:
                    with self.assertRaisesRegex(ValueError, "channel"):
                        release.publish(tag, sha, assets)
                    self.assertFalse(any("PATCH" in call.args for call in gh.call_args_list))

    def test_preview_rejects_unmarked_artifacts(self):
        self.fixture()
        folder = self.root / "xun-desktop-windows"
        for path in folder.glob("xun-desktop-*"):
            path.rename(folder / path.name.replace("1.2.3", "1.2.3-preview.1"))
        with self.assertRaisesRegex(ValueError, "unsigned preview notice"):
            release.collect_preview(folder, "1.2.3-preview.1")

    def test_release_order_and_build_are_independent(self):
        def check(previous, current, build=10):
            text = (f"## {current}\n\n- Windows (build {build}).\n\n"
                    f"## {previous}\n\n- Windows (build 9).\n")
            release.check_changelog(text, current, build)

        check("0.3.0-preview.9", "0.3.0-preview.10")
        check("0.3.0-preview.10", "0.3.0")
        check("0.3.0", "0.4.0-preview.1")
        for current in ("0.3.0-preview.2", "0.3.0-preview.9", "0.2.9"):
            with self.subTest(current=current), self.assertRaisesRegex(ValueError, "increase"):
                check("0.3.0-preview.9", current)
        with self.assertRaisesRegex(ValueError, "increase"):
            check("0.3.0", "0.3.0-preview.10")
        with self.assertRaisesRegex(ValueError, "increase"):
            check("0.3.0", "0.3.1", build=9)

    def release_files(self):
        (self.root / "nsh.json").write_text('{"name":"App","id":"app","version":"1.2.3","build":9}')
        (self.root / "Cargo.lock").write_text('[[package]]\nname="xrz-app"\nversion="1.2.3"\n')
        (self.root / "CHANGELOG.md").write_text("## 1.2.3\n- (build 9)\n## 1.2.2\n- (build 8)\n")
        manifest = self.root / "crates/xrz-app/Cargo.toml"
        manifest.parent.mkdir(parents=True)
        manifest.write_text('[package]\nversion="1.2.3"')
        kernel = self.root / "KERNEL_VERSION"
        kernel.write_text("0.4.0\n")
        return manifest, kernel

    def test_preflight_checks_windows_limits_lockfile_and_changelog(self):
        self.release_files()
        config = self.root / "nsh.json"
        original_config = config.read_text()
        for version, build in (("1.2.3", 65536), ("1.65536.3", 9), ("1.2.3", None)):
            data = {"name": "App", "id": "app", "version": version}
            if build is not None:
                data["build"] = build
            config.write_text(json.dumps(data))
            with self.subTest(data=data), self.assertRaisesRegex(ValueError, "Windows"):
                release.preflight(self.root, "")
        config.write_text(original_config)
        changelog = self.root / "CHANGELOG.md"
        original = changelog.read_text()
        for wrong in ("- (build 10)", "- no build", "- (build 09)"):
            changelog.write_text(original.replace("- (build 9)", wrong))
            with self.assertRaisesRegex(ValueError, "CHANGELOG"):
                release.preflight(self.root, "")
        changelog.write_text(original)
        lock = self.root / "Cargo.lock"
        lock.write_text(lock.read_text().replace("1.2.3", "1.2.2"))
        with self.assertRaisesRegex(ValueError, "Cargo.lock"):
            release.preflight(self.root, "")

    def test_preflight_rejects_wrong_version_tag_and_kernel(self):
        manifest, kernel = self.release_files()
        self.assertEqual(release.preflight(self.root, "v1.2.3"), "1.2.3")
        for tag in ("v1.2.4", "v1.2.3-beta", "vfoo"):
            with self.assertRaises(ValueError):
                release.preflight(self.root, tag)
        for invalid in ("latest", "v0.4.0", "0.04.0", "0.4.0-preview.1"):
            kernel.write_text(invalid + "\n")
            with self.subTest(kernel=invalid), self.assertRaisesRegex(ValueError, "KERNEL_VERSION"):
                release.preflight(self.root, "")
        kernel.write_text("0.4.0")
        manifest.write_text('[package]\nversion="2.0.0"')
        with self.assertRaisesRegex(ValueError, "versions differ"):
            release.preflight(self.root, "v1.2.3")

    def test_verify_is_read_only_and_rejects_mixed_builds(self):
        self.fixture()
        release.verify_candidate(self.root, "1.2.3")
        release.verify_candidate(self.root, "1.2.3")
        self.assertTrue((self.root / "xun-desktop-macos/README.txt").exists())
        self.assertFalse((self.root / release.LINUX_SUMS).exists())
        next(self.root.glob("xun-desktop-windows/*.exe")).write_bytes(b"other build")
        with self.assertRaisesRegex(ValueError, "differs"):
            release.collect(self.root, "1.2.3")

    def test_fast_marker_rejects_even_renamed_artifacts(self):
        self.fixture()
        for folder in self.root.iterdir():
            with self.subTest(platform=folder.name):
                marker = folder / "FAST-BUILD.txt"
                marker.write_text("development only", encoding="utf-8")
                with self.assertRaisesRegex(ValueError, "unexpected or missing"):
                    release.verify_candidate(self.root, "1.2.3")
                marker.unlink()

    def test_ambiguous_architecture_and_corrupt_or_duplicate_members_are_rejected(self):
        self.fixture()
        mac = self.root / "xun-desktop-macos"
        extra = mac / "xun-desktop-1.2.3-macos-x86_64"
        extra.write_bytes(b"data")
        with self.assertRaisesRegex(ValueError, "exactly one macOS"):
            release.verify_candidate(self.root, "1.2.3")
        extra.unlink()
        package = mac / "xun-desktop-1.2.3-macos-aarch64.zip"
        with zipfile.ZipFile(package, "a") as archive, self.assertWarns(UserWarning):
            archive.writestr("XUN Desktop.app/Contents/Info.plist", b"other")
        with self.assertRaisesRegex(ValueError, "duplicate archive"):
            release.verify_candidate(self.root, "1.2.3")
        package.write_bytes(b"truncated")
        with self.assertRaises(zipfile.BadZipFile):
            release.verify_candidate(self.root, "1.2.3")

    def test_unsupported_macos_architecture_is_rejected(self):
        self.fixture()
        mac = self.root / "xun-desktop-macos"
        for name in ("xun-desktop-1.2.3-macos-aarch64", "xun-desktop-1.2.3-macos-aarch64.zip"):
            (mac / name).rename(mac / name.replace("aarch64", "x86_64"))
        with self.assertRaisesRegex(ValueError, "unsupported macOS architecture"):
            release.verify_candidate(self.root, "1.2.3")

    def read_windows_members(self):
        with zipfile.ZipFile(next(self.root.glob("xun-desktop-windows/*.zip"))) as archive:
            return [(info.filename, archive.read(info)) for info in archive.infolist()]

    def write_windows_members(self, members):
        path = next(self.root.glob("xun-desktop-windows/*.zip"))
        with zipfile.ZipFile(path, "w") as archive:
            for name, data in members:
                archive.writestr(name, data)

    def write_geo_source(self, repo):
        source = repo / "resources/geo"
        source.mkdir(parents=True)
        files = {
            "geosite.dat": b"geosite",
            "geoip.dat": b"geoip",
            "NOTICE.txt": b"License: MIT\nSource: test\n",
        }
        for name in geo_assets.WHITELIST:
            (source / name).write_bytes(files[name])
        lines = "".join(
            f"{hashlib.sha256(files[name]).hexdigest()}  {name}\n"
            for name in geo_assets.FILES
        )
        (source / "SHA256SUMS").write_text(lines)
        return files

    def test_windows_requires_mixed_ui_resources(self):
        self.fixture()
        original = self.read_windows_members()
        for resource in ("bundle.nshc", "capabilities.json"):
            with self.subTest(resource=resource):
                self.write_windows_members([
                    (name, data) for name, data in original if name != "XUN Desktop/nsh/" + resource
                ])
                with self.assertRaisesRegex(ValueError, "missing archive member"):
                    release.verify_candidate(self.root, "1.2.3")

    def test_macos_helper_license_and_ui_are_nonempty_required_members(self):
        self.fixture()
        original = self.read_mac_members()
        for required in (release.MAC_HELPER, release.MAC_LICENSE,
                         "XUN Desktop.app/Contents/Resources/nsh/app.json",
                         "XUN Desktop.app/Contents/Resources/nsh/bundle.nshc",
                         "XUN Desktop.app/Contents/Resources/nsh/capabilities.json"):
            with self.subTest(missing=required):
                self.write_mac_zip([
                    (name, data, mode) for name, data, mode in original if name != required
                ])
                with self.assertRaisesRegex(ValueError, "missing archive member"):
                    release.verify_candidate(self.root, "1.2.3")
            with self.subTest(empty=required):
                self.write_mac_zip([
                    (name, b"" if name == required else data, mode)
                    for name, data, mode in original
                ])
                with self.assertRaisesRegex(ValueError, "missing archive member"):
                    release.verify_candidate(self.root, "1.2.3")
        self.write_mac_zip(original)

    def test_macos_helper_must_be_executable(self):
        self.fixture()
        members = self.read_mac_members()
        self.write_mac_zip([
            (name, data, 0o644 if name == release.MAC_HELPER else mode)
            for name, data, mode in members
        ])
        with self.assertRaisesRegex(ValueError, "not executable"):
            release.verify_candidate(self.root, "1.2.3")

    def test_macos_kernel_is_only_allowed_at_the_normative_helper_path(self):
        self.fixture()
        original = self.read_mac_members()
        for location in (
            "XUN Desktop.app/Contents/MacOS/xun",
            "XUN Desktop.app/Contents/Resources/xun",
            "XUN Desktop.app/Contents/Helpers/xray-rs",
            "Other/XUN Desktop.app/Contents/Helpers/xun",
        ):
            with self.subTest(location=location):
                self.write_mac_zip(original + [(location, b"kernel", 0o755)])
                with self.assertRaisesRegex(ValueError, "unexpected bundled executable"):
                    release.verify_candidate(self.root, "1.2.3")
        with self.subTest(location="duplicate helper"):
            package = self.mac_zip()
            with zipfile.ZipFile(package, "a") as archive, self.assertWarns(UserWarning):
                archive.writestr(release.MAC_HELPER, b"duplicate")
            with self.assertRaisesRegex(ValueError, "duplicate archive"):
                release.verify_candidate(self.root, "1.2.3")

    def test_macos_helper_and_license_cannot_be_zip_symlinks(self):
        self.fixture()
        original = self.read_mac_members()
        for target in (release.MAC_HELPER, release.MAC_LICENSE):
            with self.subTest(target=target):
                package = self.mac_zip()
                with zipfile.ZipFile(package, "w") as archive:
                    for name, data, mode in original:
                        if name == target:
                            info = zipfile.ZipInfo(name)
                            info.external_attr = 0o120777 << 16
                            archive.writestr(info, data)
                        else:
                            archive.writestr(zip_info(name, mode), data)
                with self.assertRaisesRegex(ValueError, "invalid archive member"):
                    release.verify_candidate(self.root, "1.2.3")

    def test_geo_assets_are_rejected_when_source_is_missing(self):
        self.fixture()
        for target, prefix in (
            ("mac", release.MAC_GEO_PREFIX),
            ("windows", "XUN Desktop/bin/geo/"),
        ):
            with self.subTest(platform=target):
                if target == "mac":
                    original = self.read_mac_members()
                    self.write_mac_zip(original + [
                        (f"{prefix}{name}", b"data", 0o644) for name in geo_assets.WHITELIST
                    ])
                else:
                    original = self.read_windows_members()
                    self.write_windows_members(original + [
                        (f"{prefix}{name}", b"data") for name in geo_assets.WHITELIST
                    ])
                with self.assertRaisesRegex(ValueError, "unexpected bundled geo asset"):
                    release.verify_candidate(self.root, "1.2.3")
                if target == "mac":
                    self.write_mac_zip(original)
                else:
                    self.write_windows_members(original)

    def test_starter_archives_require_site_and_notice_only(self):
        self.fixture()
        files = {name: (geo_assets.DEFAULT_SOURCE / name).read_bytes()
                 for name in ("geosite.dat", "NOTICE.txt")}
        self.write_mac_zip(self.read_mac_members() + [
            (release.MAC_GEO_PREFIX + name, data, 0o644) for name, data in files.items()
        ])
        prefix = "XUN Desktop/bin/geo/"
        members = self.read_windows_members() + [
            (prefix + name, data) for name, data in files.items()
        ]
        self.write_windows_members(members)
        with patch.object(release, "ROOT", geo_assets.ROOT):
            release.verify_candidate(self.root, "1.2.3")
            self.write_windows_members(members + [(prefix + "geoip.dat", b"extra")])
            with self.assertRaisesRegex(ValueError, "unexpected archive member"):
                release.verify_candidate(self.root, "1.2.3")
            self.write_windows_members(members[:-1])
            with self.assertRaisesRegex(ValueError, "missing archive member"):
                release.verify_candidate(self.root, "1.2.3")

    def test_geo_assets_when_source_is_present_must_match_both_zips(self):
        self.fixture()
        mac_original = self.read_mac_members()
        win_original = self.read_windows_members()
        with TemporaryDirectory() as temporary:
            repo = Path(temporary)
            files = self.write_geo_source(repo)
            mac_geo = [
                (f"{release.MAC_GEO_PREFIX}{name}", files[name], 0o644)
                for name in geo_assets.WHITELIST
            ]
            win_geo = [
                (f"XUN Desktop/bin/geo/{name}", files[name])
                for name in geo_assets.WHITELIST
            ]
            with patch.object(release, "ROOT", repo):
                with self.subTest("missing"):
                    self.write_mac_zip(mac_original)
                    self.write_windows_members(win_original)
                    with self.assertRaisesRegex(ValueError, "missing archive member"):
                        release.verify_candidate(self.root, "1.2.3")
                with self.subTest("complete"):
                    self.write_mac_zip(mac_original + mac_geo)
                    self.write_windows_members(win_original + win_geo)
                    release.verify_candidate(self.root, "1.2.3")
                with self.subTest("extra windows"):
                    self.write_windows_members(
                        win_original + win_geo + [("XUN Desktop/bin/geo/extra.dat", b"x")])
                    with self.assertRaisesRegex(ValueError, "unexpected archive member"):
                        release.verify_candidate(self.root, "1.2.3")
                with self.subTest("archive mismatch"):
                    self.write_mac_zip(mac_original + mac_geo)
                    self.write_windows_members([
                        (name, b"changed" if name.endswith("geosite.dat") else data)
                        for name, data in win_original + win_geo
                    ])
                    with self.assertRaisesRegex(ValueError, "differs from archive"):
                        release.verify_candidate(self.root, "1.2.3")

    def test_appledouble_metadata_is_not_mistaken_for_kernel_but_actual_name_is_rejected(self):
        self.fixture()
        release.verify_candidate(self.root, "1.2.3")
        original = self.read_windows_members()
        self.write_windows_members(original + [("__MACOSX/XUN Desktop/._setup", b"meta")])
        release.verify_candidate(self.root, "1.2.3")
        self.write_windows_members(
            original + [("__MACOSX/XUN Desktop/xun desktop-setup.exe", b"setup")])
        with self.assertRaisesRegex(ValueError, "unexpected bundled executable"):
            release.verify_candidate(self.root, "1.2.3")

    def test_archive_requires_the_bundled_kernel(self):
        self.fixture()
        with zipfile.ZipFile(next(self.root.glob("xun-desktop-windows/*.zip")), "w") as archive:
            archive.writestr("XUN Desktop/XUN Desktop.exe", b"data")
            archive.writestr("XUN Desktop/README.txt", b"data")
        with self.assertRaisesRegex(ValueError, "bin/xun.exe"):
            release.verify_candidate(self.root, "1.2.3")

    def test_complete_release_has_distinct_assets_and_eight_linux_checksums(self):
        self.fixture()
        files = release.collect(self.root, "1.2.3")
        self.assertEqual(len(files), 15)
        self.assertTrue(all(path.name == name for name, path in files.items()))
        self.assertIn("README-macos.txt", files)
        lines = files["SHA256SUMS-linux.txt"].read_text().splitlines()
        self.assertEqual({line.split()[1] for line in lines}, {n for n in files if "-linux-" in n})

    def test_wrong_windows_readme_and_macos_sidecar_are_rejected(self):
        self.fixture()
        readme = self.root / "xun-desktop-windows/README-windows.txt"
        readme.write_bytes(b"another build")
        with self.assertRaisesRegex(ValueError, "README-windows.txt differs"):
            release.verify_candidate(self.root, "1.2.3")
        readme.write_bytes(b"data")
        with zipfile.ZipFile(self.mac_zip(), "a") as archive:
            archive.writestr("XUN Desktop.app/Contents/MacOS/xun", b"sidecar")
        with self.assertRaisesRegex(ValueError, "unexpected bundled"):
            release.verify_candidate(self.root, "1.2.3")

    def test_corrupt_package_and_duplicate_checksum_are_rejected(self):
        self.fixture()
        folder = self.root / "xun-desktop-linux-aarch64"
        sums = folder / "SHA256SUMS-linux.txt"
        original = sums.read_text()
        lines = original.splitlines()
        sums.write_text("\n".join([lines[1], *lines[1:]]))
        with self.assertRaisesRegex(ValueError, "checksums"):
            release.collect(self.root, "1.2.3")
        sums.write_text(original)
        next(folder.glob("*.rpm")).write_bytes(b"not the original")
        with self.assertRaisesRegex(ValueError, "checksums"):
            release.collect(self.root, "1.2.3")

    def test_missing_or_extra_platform_assets_are_rejected(self):
        self.fixture()
        extra = self.root / "xun-desktop-windows/unverified-installer.exe"
        extra.write_bytes(b"installer")
        with self.assertRaisesRegex(ValueError, "unexpected"):
            release.collect(self.root, "1.2.3")
        extra.unlink()
        next((self.root / "xun-desktop-macos").glob("*.zip")).unlink()
        with self.assertRaisesRegex(ValueError, "missing"):
            release.collect(self.root, "1.2.3")

    def test_only_verified_draft_for_unchanged_tag_can_be_published(self):
        asset = self.root / "sample.zip"
        asset.write_bytes(b"payload")
        tag = "v1.2.3"
        sha = "a" * 40
        item = {"state": "uploaded", "name": asset.name, "size": 7,
                "digest": "sha256:" + hashlib.sha256(b"payload").hexdigest()}
        draft = {"draft": True, "tag_name": tag, "assets": [item]}
        for label, responses in [
            ("already exists", [sha, sha, tag]),
            ("tag moved before upload", ["b" * 40]),
            ("wrong main", [sha, "b" * 40]),
            ("main moved before publish", [sha, sha, "", "", "123", json.dumps(draft), sha, "b" * 40]),
            ("tag moved before publish", [sha, sha, "", "", "123", json.dumps(draft), "b" * 40]),
            ("digest mismatch", [sha, sha, "", "", "123", json.dumps(
                dict(draft, assets=[dict(item, digest="sha256:bad")]))]),
            ("not a draft", [sha, sha, "", "", "123", json.dumps(dict(draft, draft=False))]),
            ("wrong tag", [sha, sha, "", "", "123", json.dumps(dict(draft, tag_name="v1.2.4"))]),
            ("incomplete", [sha, sha, "", "", "123", json.dumps(dict(draft, assets=[]))]),
        ]:
            with self.subTest(label=label), patch.object(release, "gh", side_effect=responses) as gh:
                with self.assertRaises(ValueError):
                    release.publish(tag, sha, {asset.name: asset})
                self.assertFalse(any("PATCH" in call.args for call in gh.call_args_list))
        with patch.object(release, "gh", side_effect=[sha, sha, "", "", "123", json.dumps(draft), sha, sha, "ok"]) as gh:
            release.publish(tag, sha, {asset.name: asset})
            self.assertIn("--draft", gh.call_args_list[3].args)
            self.assertIn("make_latest=true", gh.call_args.args)
            self.assertIn("draft=false", gh.call_args.args)
            self.assertTrue(gh.call_args.args[1].endswith("/releases/123"))


if __name__ == "__main__":
    unittest.main()
