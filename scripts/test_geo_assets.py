"""Offline tests for optional repository geo asset validation and staging."""
import hashlib
import io
from contextlib import redirect_stdout
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

import geo_assets

SCRIPT = Path(__file__).with_name("geo_assets.py")
ROOT = Path(__file__).resolve().parents[1]


def digest(data):
    return hashlib.sha256(data).hexdigest()


def sum_line(name, data):
    return f"{digest(data)}  {name}\n"


def write_geo(directory, *, geosite=b"geosite", geoip=b"geoip",
              notice="Source: upstream project\nLicense: MIT\n", sums=None):
    directory.mkdir(parents=True, exist_ok=True)
    (directory / "geosite.dat").write_bytes(geosite)
    (directory / "geoip.dat").write_bytes(geoip)
    (directory / "NOTICE.txt").write_text(notice, encoding="utf-8")
    if sums is None:
        sums = sum_line("geosite.dat", geosite) + sum_line("geoip.dat", geoip)
    (directory / "SHA256SUMS").write_text(sums, encoding="utf-8")
    return directory


class StageTests(unittest.TestCase):
    def test_repository_starter_is_reproducible_and_staged_without_ip(self):
        source = ROOT / "resources/geo"
        self.assertTrue(geo_assets.validate_source(source))
        with redirect_stdout(io.StringIO()):
            self.assertTrue(geo_assets.stage(source, self.dest))
        self.assertEqual({p.name for p in self.dest.iterdir()}, {"geosite.dat", "NOTICE.txt"})
        for path in self.dest.iterdir():
            self.assertEqual(path.read_bytes(), (source / path.name).read_bytes())

    def test_repository_starter_rejects_changed_inputs_and_extra_ip(self):
        shutil.copytree(ROOT / "resources/geo", self.source)
        ip = self.source / "geoip.dat"
        ip.write_bytes(b"extra")
        with self.assertRaisesRegex(geo_assets.GeoError, "geoip.dat"):
            geo_assets.validate_source(self.source)
        ip.unlink()
        for text in ["cn example.cn", "cn", "cn demo.cn\ncn other.cn"]:
            with self.subTest(text=text):
                (self.source / "domains.txt").write_text(text, encoding="ascii")
                with self.assertRaisesRegex(geo_assets.GeoError, "domains.txt"):
                    geo_assets.validate_source(self.source)

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.source = self.root / "resources/geo"
        self.dest = self.root / "out/bin/geo"

    def test_missing_source_prints_notice_and_keeps_package(self):
        stream = io.StringIO()
        with redirect_stdout(stream):
            staged = geo_assets.stage(self.source, self.dest)
        self.assertFalse(staged)
        self.assertFalse(self.dest.exists())
        self.assertIn("跳过注入", stream.getvalue())
        self.assertIn("无 geo", stream.getvalue())
        self.dest.mkdir(parents=True)
        (self.dest / "unknown.dat").write_bytes(b"unexpected")
        with self.assertRaisesRegex(geo_assets.GeoError, "目标目录非空"):
            geo_assets.stage(self.source, self.dest)

    def test_present_source_copies_only_whitelist(self):
        write_geo(self.source)
        (self.source / "extra.dat").write_bytes(b"extra")
        (self.source / "nested").mkdir()
        (self.source / "nested/file").write_text("ignored", encoding="utf-8")
        stream = io.StringIO()
        with redirect_stdout(stream):
            staged = geo_assets.stage(self.source, self.dest)
        self.assertTrue(staged)
        self.assertEqual({path.name for path in self.dest.iterdir()}, set(geo_assets.WHITELIST))
        for name in geo_assets.WHITELIST:
            self.assertEqual((self.dest / name).read_bytes(), (self.source / name).read_bytes())
        self.assertIn("不认定", stream.getvalue())
        self.assertIn("人工核对", stream.getvalue())

    def test_rejects_invalid_sources_without_creating_destination(self):
        def overwrite(name, data):
            return lambda directory: (directory / name).write_bytes(data)

        def overwrite_text(name, text):
            return lambda directory: (directory / name).write_text(text, encoding="utf-8")

        def replace_with_dir(name):
            def mutate(directory):
                path = directory / name
                path.unlink()
                path.mkdir()
            return mutate

        def replace_with_symlink(name):
            def mutate(directory):
                path = directory / name
                path.unlink()
                path.symlink_to(directory / "geoip.dat")
            return mutate

        def missing(name):
            return lambda directory: (directory / name).unlink()

        valid_geosite = b"geosite"
        valid_geoip = b"geoip"
        cases = [
            ("missing geosite.dat", missing("geosite.dat"), "geosite.dat"),
            ("empty geosite.dat", overwrite("geosite.dat", b""), "geosite.dat"),
            ("directory geosite.dat", replace_with_dir("geosite.dat"), "geosite.dat"),
            ("symlink geosite.dat", replace_with_symlink("geosite.dat"), "geosite.dat"),
            ("missing geoip.dat", missing("geoip.dat"), "geoip.dat"),
            ("empty geoip.dat", overwrite("geoip.dat", b""), "geoip.dat"),
            ("missing NOTICE.txt", missing("NOTICE.txt"), "NOTICE.txt"),
            ("empty NOTICE.txt", overwrite("NOTICE.txt", b""), "NOTICE.txt"),
            ("blank NOTICE.txt", overwrite("NOTICE.txt", b" \n"), "NOTICE.txt"),
            ("NOTICE without license", overwrite_text("NOTICE.txt", "Source: upstream\n"), "NOTICE.txt"),
            ("NOTICE without source", overwrite_text("NOTICE.txt", "License: MIT\n"), "NOTICE.txt"),
            ("missing SHA256SUMS", missing("SHA256SUMS"), "SHA256SUMS"),
            ("empty SHA256SUMS", overwrite("SHA256SUMS", b""), "SHA256SUMS"),
            ("wrong digest", overwrite_text(
                "SHA256SUMS",
                sum_line("geosite.dat", b"other") + sum_line("geoip.dat", valid_geoip)), "摘要不符"),
            ("missing digest entry", overwrite_text(
                "SHA256SUMS", sum_line("geosite.dat", valid_geosite)), "缺少"),
            ("extra digest entry", overwrite_text(
                "SHA256SUMS",
                sum_line("geosite.dat", valid_geosite)
                + sum_line("geoip.dat", valid_geoip)
                + sum_line("extra.dat", b"extra")), "未知文件"),
            ("duplicate digest entry", overwrite_text(
                "SHA256SUMS",
                sum_line("geosite.dat", valid_geosite)
                + sum_line("geosite.dat", valid_geosite)), "重复"),
            ("unknown digest path", overwrite_text(
                "SHA256SUMS",
                sum_line("./geosite.dat", valid_geosite)
                + sum_line("geoip.dat", valid_geoip)), "未知文件"),
            ("malformed digest line", overwrite_text(
                "SHA256SUMS", "not-a-digest  geosite.dat\n"), "格式无效"),
            ("blank digest line", overwrite_text(
                "SHA256SUMS",
                sum_line("geosite.dat", valid_geosite)
                + "\n"
                + sum_line("geoip.dat", valid_geoip)), "为空"),
        ]
        for label, mutate, message in cases:
            with self.subTest(label=label), tempfile.TemporaryDirectory() as temporary:
                base = Path(temporary)
                source = write_geo(base / "resources/geo")
                dest = base / "out/bin/geo"
                mutate(source)
                with self.assertRaisesRegex(geo_assets.GeoError, message):
                    geo_assets.stage(source, dest)
                self.assertFalse(dest.exists())

    def test_rejects_linked_or_non_directory_source(self):
        with tempfile.TemporaryDirectory() as temporary:
            base = Path(temporary)
            real = write_geo(base / "real")
            linked = base / "resources/geo"
            linked.parent.mkdir()
            linked.symlink_to(real)
            with self.assertRaisesRegex(geo_assets.GeoError, "符号链接"):
                geo_assets.stage(linked, base / "dest")
            self.assertFalse((base / "dest").exists())
            dangling = base / "dangling"
            dangling.symlink_to(base / "missing")
            with self.assertRaisesRegex(geo_assets.GeoError, "符号链接"):
                geo_assets.stage(dangling, base / "dest")
            plain = base / "plain"
            plain.write_text("not a directory", encoding="utf-8")
            with self.assertRaisesRegex(geo_assets.GeoError, "必须是目录"):
                geo_assets.stage(plain, base / "dest")

    def test_rejects_invalid_destinations_before_partial_copy(self):
        write_geo(self.source)
        self.dest.parent.mkdir(parents=True)
        self.dest.write_text("file", encoding="utf-8")
        with self.assertRaisesRegex(geo_assets.GeoError, "目标路径无效"):
            geo_assets.stage(self.source, self.dest)
        self.dest.unlink()
        real_dest = self.root / "real-dest"
        real_dest.mkdir()
        self.dest.symlink_to(real_dest)
        with self.assertRaisesRegex(geo_assets.GeoError, "目标路径无效"):
            geo_assets.stage(self.source, self.dest)
        self.dest.unlink()
        self.dest.mkdir()
        kept = self.dest / "geosite.dat"
        kept.write_bytes(b"old")
        (self.dest / "geoip.dat").symlink_to(self.source / "geoip.dat")
        with self.assertRaisesRegex(geo_assets.GeoError, "目标目录非空"):
            geo_assets.stage(self.source, self.dest)
        self.assertEqual(kept.read_bytes(), b"old")
        self.assertFalse((self.dest / "NOTICE.txt").exists())

    def test_cli_reports_missing_invalid_and_success(self):
        missing = subprocess.run(
            [sys.executable, "-B", str(SCRIPT), "--source", str(self.source),
             "--dest", str(self.dest)],
            capture_output=True, text=True,
        )
        self.assertEqual(missing.returncode, 0, missing.stderr)
        self.assertIn("跳过注入", missing.stdout)
        self.assertFalse(self.dest.exists())
        write_geo(self.source)
        (self.source / "geoip.dat").write_bytes(b"tampered")
        invalid = subprocess.run(
            [sys.executable, "-B", str(SCRIPT), "--source", str(self.source),
             "--dest", str(self.dest)],
            capture_output=True, text=True,
        )
        self.assertEqual(invalid.returncode, 1)
        self.assertIn("摘要不符", invalid.stderr)
        self.assertFalse(self.dest.exists())
        write_geo(self.source)
        valid = subprocess.run(
            [sys.executable, "-B", str(SCRIPT), "--source", str(self.source),
             "--dest", str(self.dest)],
            capture_output=True, text=True,
        )
        self.assertEqual(valid.returncode, 0, valid.stderr)
        self.assertTrue((self.dest / "geosite.dat").is_file())


class WorkflowTests(unittest.TestCase):
    def test_formal_packages_inject_geo_before_signing_and_archiving(self):
        workflow = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        windows_dest = (
            'python3 -B scripts/geo_assets.py --source resources/geo '
            '--dest "bundle/XUN Desktop/bin/geo"'
        )
        macos_dest = (
            'python3 -B scripts/geo_assets.py --source resources/geo '
            '--dest "bundle/XUN Desktop.app/Contents/Resources/geo"'
        )
        windows_job = workflow.index("\n  windows-bundle:\n")
        macos_job = workflow.index("\n  macos:\n")
        windows_geo = workflow.index(windows_dest, windows_job)
        macos_geo = workflow.index(macos_dest, macos_job)
        windows_sign = workflow.index("- name: 代码签名（配置了证书时）", windows_job)
        windows_archive = workflow.index("- name: 重建归档并核对最终产物", windows_job)
        macos_sign = workflow.index("- name: 代码签名（配置了证书时）", macos_job)
        self.assertLess(windows_job, windows_geo)
        self.assertLess(windows_geo, windows_sign)
        self.assertLess(windows_sign, windows_archive)
        self.assertLess(macos_job, macos_geo)
        self.assertLess(macos_geo, macos_sign)
        preview = (ROOT / ".github/workflows/nsh-package-preview.yml").read_text(encoding="utf-8")
        self.assertNotIn("geo_assets", preview)


if __name__ == "__main__":
    unittest.main()
