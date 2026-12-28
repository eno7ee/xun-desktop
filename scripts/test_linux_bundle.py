"""Offline failure cases for Linux distribution gates."""
import io
from contextlib import redirect_stdout
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import geo_assets
import linux_bundle as linux


class LinuxReleaseTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.exe = self.root / linux.APP / "XUNDesktop"
        self.kernel = self.exe.parent / "bin/xun"
        for file in [self.exe, self.kernel, self.root / "usr/bin/xun-desktop"]:
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_bytes(b"payload")
            file.chmod(0o755)
        self.expected = linux.inventory(self.root)

    def test_mismatched_tag_cannot_publish(self):
        linux.validate_version("1.2.3", "v1.2.3")
        linux.validate_version("1.2.3", "")
        with self.assertRaises(ValueError):
            linux.validate_version("1.2.3", "v1.2.4")

    def test_newer_glibc_in_either_binary_blocks_release(self):
        for versions in [("GLIBC_2.43", "GLIBC_2.34"), ("GLIBC_2.39", "GLIBC_2.40")]:
            with patch.object(linux, "output", side_effect=versions):
                with self.assertRaisesRegex(ValueError, "exceeds target"):
                    linux.required_glibc(self.root, "2.39")

    def test_elf_must_match_target_in_both_directions(self):
        for name, machine, other in [("aarch64", 183, "x86_64"), ("x86_64", 62, "aarch64")]:
            self.exe.write_bytes(b"\x7fELF\x02\x01" + bytes(12) + machine.to_bytes(2, "little"))
            linux.verify_executable(self.exe, linux.ARCHITECTURES[name])
            with self.assertRaisesRegex(ValueError, other):
                linux.verify_executable(self.exe, linux.ARCHITECTURES[other])

    def test_missing_or_replaced_sidecar_rejected(self):
        self.kernel.write_bytes(b"wrong kernel")
        with self.assertRaisesRegex(ValueError, "bin/xun"):
            linux.verify_tree(self.expected, self.root)
        self.kernel.unlink()
        with self.assertRaisesRegex(ValueError, "bin/xun"):
            linux.verify_tree(self.expected, self.root)

    def test_lost_executable_mode_and_symlink_rejected(self):
        self.kernel.chmod(0o644)
        with self.assertRaisesRegex(ValueError, "bin/xun"):
            linux.verify_tree(self.expected, self.root)
        self.kernel.unlink()
        self.kernel.symlink_to(self.exe)
        with self.assertRaisesRegex(ValueError, "symlink"):
            linux.verify_tree(self.expected, self.root)

    def test_unverified_runtime_is_never_executed(self):
        with patch.object(linux, "run") as run:
            with self.assertRaisesRegex(ValueError, "runtime checksum"):
                linux.portable(self.root, {}, self.exe, self.root, self.root,
                               linux.ARCHITECTURES["aarch64"], 1700000000)
            run.assert_not_called()

    def stage_with_geo(self, geo_present):
        def png_header(size):
            return b"\x89PNG\r\n\x1a\n" + b"\x00" * 8 + size.to_bytes(4, "big") * 2

        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        base = Path(temp.name)
        fake_root = base / "repo"
        fake_root.mkdir()
        (fake_root / "LICENSE").write_text("desktop license")
        (fake_root / "KERNEL_VERSION").write_text("v1.2.3\n", encoding="utf-8")
        fonts = fake_root / "crates/xrz-app/assets/fonts"
        fonts.mkdir(parents=True)
        (fonts / "Geist-OFL.txt").write_text("license", encoding="utf-8")
        config = {
            "name": "XUN Desktop",
            "id": "io.example.xun-desktop",
            "version": "1.2.3",
            "icon": "icon.png",
            "schemes": ["xun-desktop"],
        }
        (fake_root / config["icon"]).write_bytes(png_header(1024))
        if geo_present:
            geo_dir = fake_root / "resources/geo"
            geo_dir.mkdir(parents=True)
            (geo_dir / "geosite.dat").write_bytes(b"geosite")
            (geo_dir / "geoip.dat").write_bytes(b"geoip")
            lines = "".join(
                f"{geo_assets.sha256(geo_dir / name)}  {name}\n"
                for name in ("geosite.dat", "geoip.dat")
            )
            (geo_dir / "SHA256SUMS").write_text(lines, encoding="utf-8")
            (geo_dir / "NOTICE.txt").write_text(
                "Source: upstream\nLicense: MIT\n", encoding="utf-8")
        source = base / "source"
        package = source / config["name"]
        package.mkdir(parents=True)
        (package / "XUNDesktop").write_bytes(b"runner")
        (package / f"{config['id']}.png").write_bytes(png_header(256))
        (package / f"{config['id']}.metainfo.xml").write_text(
            f"<component><id>{config['id']}</id>"
            f"<launchable>{config['id']}.desktop</launchable>"
            f"<releases><release version=\"{config['version']}\"/></releases></component>",
            encoding="utf-8",
        )
        kernel = base / "bin/xun"
        kernel.parent.mkdir()
        kernel.write_bytes(b"kernel")

        def fake_output(*args):
            if args[-1] == "--version":
                return "xun 1.2.3"
            if args[-1] == "--license":
                return "MIT"
            raise AssertionError(args)

        output = io.StringIO()
        with patch.object(linux, "ROOT", fake_root), \
                patch.object(linux, "verify_executable"), \
                patch.object(linux, "verify_fonts"), \
                patch.object(linux, "output", side_effect=fake_output), \
                patch.object(linux, "run"), \
                redirect_stdout(output):
            linux.stage(source, kernel, config, base / "root", linux.ARCHITECTURES["x86_64"])
        self.assertEqual((base / "root" / linux.APP / "LICENSE.txt").read_text(), "desktop license")
        return base / "root" / linux.APP / "bin/geo", output.getvalue()

    def test_stage_injects_present_geo_into_bin_geo(self):
        geo, _ = self.stage_with_geo(geo_present=True)
        self.assertEqual({path.name for path in geo.iterdir()}, set(geo_assets.WHITELIST))
        self.assertEqual((geo / "geosite.dat").read_bytes(), b"geosite")

    def test_stage_keeps_no_geo_flow_when_assets_absent(self):
        geo, output = self.stage_with_geo(geo_present=False)
        self.assertFalse(geo.exists())
        self.assertIn("跳过注入", output)
