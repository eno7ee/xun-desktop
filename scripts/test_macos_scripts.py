#!/usr/bin/env python3
"""Offline checks for macOS packaging shell scripts using synthetic tools."""

import base64
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CHECK = ROOT / "scripts/macos-check.sh"
SIGN = ROOT / "scripts/macos-sign.sh"
ARCHIVE = ROOT / "scripts/macos-archive.sh"
PYTHON = sys.executable


def write_tool(path, body):
    path.write_text(f"#!{PYTHON}\n{body}")
    path.chmod(0o755)


class MacosCheckTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.bin = self.root / "tools"
        self.bin.mkdir()
        self.runner_temp = self.root / "runner-temp"
        self.runner_temp.mkdir()
        self.log = self.root / "calls.log"
        scripts = self.root / "scripts"
        scripts.mkdir()
        (self.root / "KERNEL_VERSION").write_text("0.5.0\n")
        (self.root / "LICENSE").write_text("desktop license")
        fonts = self.root / "crates/xrz-app/assets/fonts"
        fonts.mkdir(parents=True)
        (fonts / "Geist-OFL.txt").write_text("font license")
        (scripts / "check_nsh_package.py").write_text(f"""#!{PYTHON}
import os, pathlib, sys
with open(os.environ["CALL_LOG"], "a") as log:
    log.write("check_nsh_package\\n")
if os.environ.get("FAIL_CHECK") == "1":
    sys.exit(1)
if pathlib.Path("bundle/XUN Desktop.app/Contents/Helpers/xun").exists():
    sys.stderr.write("helper existed before original structure check\\n")
    sys.exit(1)
sys.exit(0)
""")
        (scripts / "check_nsh_package.py").chmod(0o755)
        (scripts / "fetch-kernel.sh").write_text("""#!/bin/sh
set -eu
printf 'fetch_kernel %s\\n' "$*" >> "$CALL_LOG"
dest=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --dest) dest=$2; shift 2 ;;
    *) echo "unexpected fetch-kernel arg: $1" >&2; exit 2 ;;
  esac
done
[ -n "$dest" ]
mkdir -p "$dest/bin"
cat > "$dest/bin/xun" <<'EOF'
#!/usr/bin/env bash
if [ "${1:-}" = "--version" ]; then
  printf '%s\\n' "$FAKE_KERNEL_VERSION"
elif [ "${1:-}" = "--license" ]; then
  printf 'MIT License\\n'
else
  exit 3
fi
EOF
printf '# %s\\n' "$FAKE_KERNEL_ARCH" >> "$dest/bin/xun"
chmod +x "$dest/bin/xun"
""")
        (scripts / "fetch-kernel.sh").chmod(0o755)
        app = self.root / "bundle/XUN Desktop.app"
        (app / "Contents/MacOS").mkdir(parents=True)
        (app / "Contents/Resources").mkdir(parents=True)
        exe = app / "Contents/MacOS/XUNDesktop"
        exe.write_text("#!/bin/sh\n# GOOD_ARCH\n")
        exe.chmod(0o755)
        (app / "Contents/Info.plist").write_text("plist")
        (app / "Contents/Resources/AppIcon.icns").write_text("icns")
        write_tool(self.bin / "file", """
import sys
print(sys.argv[-1], "Mach-O 64-bit executable arm64")
""")
        write_tool(self.bin / "otool", """
print("EXECUTE")
""")
        write_tool(self.bin / "lipo", """
import pathlib, sys
args = sys.argv[1:]
if "-verify_arch" not in args:
    sys.exit(2)
index = args.index("-verify_arch")
if index == 0 or index + 1 >= len(args) or args[index + 1] != "arm64":
    sys.exit(3)
data = pathlib.Path(args[index - 1]).read_text()
if "WRONG_ARCH" in data:
    sys.exit(1)
""")
        write_tool(self.bin / "plutil", "import sys; sys.exit(0)")
        write_tool(self.bin / "sips", "import sys; sys.exit(0)")
        write_tool(self.bin / "iconutil", """
import pathlib, struct, sys
out = pathlib.Path(sys.argv[sys.argv.index("-o") + 1])
out.mkdir(parents=True, exist_ok=True)
for size in (16, 32, 128, 256, 512):
    for scale in (1, 2):
        suffix = "@2x" if scale == 2 else ""
        pixels = size * scale
        data = (b"\\x89PNG\\r\\n\\x1a\\n" + b"\\x00\\x00\\x00\\rIHDR"
                + struct.pack(">II", pixels, pixels))
        (out / f"icon_{size}x{size}{suffix}.png").write_bytes(data)
""")

    def run_check(self, **env_overrides):
        env = os.environ.copy()
        env.update({
            "PATH": f"{self.bin}:{os.environ['PATH']}",
            "RUNNER_TEMP": str(self.runner_temp),
            "CALL_LOG": str(self.log),
            "FAKE_KERNEL_VERSION": "xun 0.5.0",
            "FAKE_KERNEL_ARCH": "GOOD_ARCH",
        })
        env.update(env_overrides)
        return subprocess.run(["bash", str(CHECK)], cwd=self.root, env=env,
                              capture_output=True, text=True)

    def test_checks_original_structure_then_fetches_pinned_arm64_kernel(self):
        result = self.run_check()
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = self.log.read_text().splitlines()
        self.assertEqual(calls[0], "check_nsh_package")
        self.assertTrue(calls[1].startswith("fetch_kernel --dest "))
        self.assertNotIn(str(self.root / "bin"), calls[1])
        app = self.root / "bundle/XUN Desktop.app"
        helper = app / "Contents/Helpers/xun"
        self.assertTrue(helper.is_file())
        self.assertTrue(os.access(helper, os.X_OK))
        self.assertIn("GOOD_ARCH", helper.read_text())
        self.assertEqual((app / "Contents/Resources/XUN-LICENSE.txt").read_text(), "MIT License\n")

    def test_rejects_wrong_version_before_copying_helper(self):
        result = self.run_check(FAKE_KERNEL_VERSION="xun 9.9.9")
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.root / "bundle/XUN Desktop.app/Contents/Helpers/xun").exists())
        self.assertFalse((self.root / "bundle/XUN Desktop.app/Contents/Resources/XUN-LICENSE.txt").exists())

    def test_rejects_wrong_architecture_before_copying_helper(self):
        result = self.run_check(FAKE_KERNEL_ARCH="WRONG_ARCH")
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.root / "bundle/XUN Desktop.app/Contents/Helpers/xun").exists())

    def test_structure_failure_stops_before_kernel_fetch(self):
        result = self.run_check(FAIL_CHECK="1")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.log.read_text().splitlines(), ["check_nsh_package"])


class MacosSignTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.bin = self.root / "tools"
        self.bin.mkdir()
        self.runner_temp = self.root / "runner-temp"
        self.runner_temp.mkdir()
        self.log = self.root / "codesign.log"
        app = self.root / "bundle/XUN Desktop.app"
        (app / "Contents/Helpers").mkdir(parents=True)
        helper = app / "Contents/Helpers/xun"
        helper.write_bytes(b"helper")
        helper.chmod(0o755)
        write_tool(self.bin / "security", """
import sys
if sys.argv[1] == "find-identity":
    print('1) ABCDEF "Developer ID Application: Test (TEAM)"')
""")
        write_tool(self.bin / "codesign", """
import os, sys
with open(os.environ["CODESIGN_LOG"], "a") as log:
    log.write(" ".join(sys.argv[1:]) + "\\n")
""")

    def run_sign(self):
        env = os.environ.copy()
        env.update({
            "PATH": f"{self.bin}:{os.environ['PATH']}",
            "RUNNER_TEMP": str(self.runner_temp),
            "CODESIGN_LOG": str(self.log),
            "MACOS_CERT_P12_B64": base64.b64encode(b"fake-p12").decode(),
            "MACOS_CERT_PASSWORD": "password",
        })
        return subprocess.run(["bash", str(SIGN)], cwd=self.root, env=env,
                              capture_output=True, text=True)

    def test_helper_is_signed_and_verified_before_app(self):
        result = self.run_sign()
        self.assertEqual(result.returncode, 0, result.stderr)
        lines = self.log.read_text().splitlines()
        helper = "bundle/XUN Desktop.app/Contents/Helpers/xun"
        app = "bundle/XUN Desktop.app"
        self.assertIn(f"--sign Developer ID Application: Test (TEAM) {helper}", lines[0])
        self.assertEqual(lines[1], f"--verify --strict --verbose=2 {helper}")
        self.assertIn(f"--sign Developer ID Application: Test (TEAM) {app}", lines[2])
        self.assertEqual(lines[3], f"--verify --deep --strict --verbose=2 {app}")

    def test_missing_or_non_executable_helper_is_rejected(self):
        helper = self.root / "bundle/XUN Desktop.app/Contents/Helpers/xun"
        helper.chmod(0o644)
        self.assertNotEqual(self.run_sign().returncode, 0)
        self.assertFalse(self.log.exists())
        helper.chmod(0o755)
        helper.unlink()
        self.assertNotEqual(self.run_sign().returncode, 0)
        self.assertFalse(self.log.exists())


class MacosArchiveTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.bin = self.root / "tools"
        self.bin.mkdir()
        self.runner_temp = self.root / "runner-temp"
        self.runner_temp.mkdir()
        (self.root / "docs/release").mkdir(parents=True)
        (self.root / "docs/release/macos-app-readme.txt").write_text("readme\n")
        (self.root / "nsh.json").write_text(json.dumps({"version": "1.2.3"}))
        app = self.app()
        (app / "Contents/MacOS").mkdir(parents=True)
        (app / "Contents/Resources").mkdir(parents=True)
        (app / "Contents/Helpers").mkdir(parents=True)
        exe = app / "Contents/MacOS/XUNDesktop"
        exe.write_bytes(b"app-executable")
        exe.chmod(0o755)
        (app / "Contents/Info.plist").write_text("plist")
        (app / "Contents/Resources/AppIcon.icns").write_text("icns")
        helper = app / "Contents/Helpers/xun"
        helper.write_bytes(b"helper-binary")
        helper.chmod(0o755)
        (app / "Contents/Resources/XUN-LICENSE.txt").write_text("license-text\n")
        write_tool(self.bin / "plutil", "import sys; sys.exit(0)")
        write_tool(self.bin / "spctl", "import sys; sys.exit(0)")
        write_tool(self.bin / "codesign", """
import os, sys
with open(os.environ["CODESIGN_LOG"], "a") as log:
    log.write(" ".join(sys.argv[1:]) + "\\n")
""")
        write_tool(self.bin / "ditto", """
import os, pathlib, shutil, sys, tarfile
args = sys.argv[1:]
if "-c" in args:
    source, archive = args[-2], args[-1]
    with tarfile.open(archive, "w") as bundle:
        bundle.add(source, arcname=pathlib.Path(source).name)
elif "-x" in args:
    archive, dest = args[-2], args[-1]
    with tarfile.open(archive, "r") as bundle:
        bundle.extractall(dest, filter="fully_trusted")
    relative = os.environ.get("DITTO_TAMPER_REL")
    if relative:
        target = pathlib.Path(dest) / "XUN Desktop.app" / relative
        if os.environ.get("DITTO_TAMPER_DELETE"):
            target.unlink()
        else:
            target.write_bytes(target.read_bytes() + b"tampered")
            if os.environ.get("DITTO_TAMPER_CHMOD"):
                target.chmod(0o644)
else:
    sys.exit(2)
""")

    def app(self):
        return self.root / "bundle/XUN Desktop.app"

    def add_geo(self, *, source=True, app=True):
        files = {
            "geoip.dat": b"geoip",
            "geosite.dat": b"geosite",
            "NOTICE.txt": b"notice\n",
        }
        if source:
            source_dir = self.root / "resources/geo"
            source_dir.mkdir(parents=True)
            for name, data in files.items():
                (source_dir / name).write_bytes(data)
        if app:
            app_dir = self.app() / "Contents/Resources/geo"
            app_dir.mkdir(parents=True)
            for name, data in files.items():
                (app_dir / name).write_bytes(data)

    def run_archive(self, signed="false", notarized="false", **env_overrides):
        env = os.environ.copy()
        env.update({
            "PATH": f"{self.bin}:{os.environ['PATH']}",
            "RUNNER_TEMP": str(self.runner_temp),
            "CODESIGN_LOG": str(self.root / "codesign.log"),
            "SIGNED": signed,
            "NOTARIZED": notarized,
        })
        env.update(env_overrides)
        return subprocess.run(["bash", str(ARCHIVE)], cwd=self.root, env=env,
                              capture_output=True, text=True)

    def test_unsigned_archive_keeps_helper_license_and_outputs(self):
        result = self.run_archive()
        self.assertEqual(result.returncode, 0, result.stderr)
        bundle = self.root / "bundle"
        self.assertTrue((bundle / "xun-desktop-1.2.3-macos-aarch64").is_file())
        self.assertTrue((bundle / "xun-desktop-1.2.3-macos-aarch64.zip").is_file())
        self.assertEqual((bundle / "xun-desktop-1.2.3-macos-aarch64").read_bytes(), b"app-executable")
        readme = (bundle / "README.txt").read_text()
        self.assertIn("readme\n", readme)
        self.assertIn("未做代码签名", readme)
        self.assertFalse(self.app().exists())

    def test_signed_archive_verifies_helper_and_app(self):
        result = self.run_archive(signed="true")
        self.assertEqual(result.returncode, 0, result.stderr)
        log = (self.root / "codesign.log").read_text().splitlines()
        check = f"{self.runner_temp}/xun-desktop-zip-check/XUN Desktop.app"
        self.assertIn(f"--verify --strict --verbose=2 {check}/Contents/Helpers/xun", log)
        self.assertIn(f"--verify --deep --strict --verbose=2 {check}", log)
        self.assertIn("--verify --strict --verbose=2 bundle/XUNDesktop", log)

    def test_missing_or_invalid_helper_and_license_are_rejected(self):
        helper = self.app() / "Contents/Helpers/xun"
        license_file = self.app() / "Contents/Resources/XUN-LICENSE.txt"
        cases = [
            ("missing helper", lambda: helper.unlink()),
            ("non-executable helper", lambda: helper.chmod(0o644)),
            ("empty license", lambda: license_file.write_text("")),
            ("missing license", lambda: license_file.unlink()),
        ]
        for label, mutate in cases:
            with self.subTest(label=label), tempfile.TemporaryDirectory() as backup:
                saved = Path(backup) / "bundle"
                shutil.copytree(self.root / "bundle", saved)
                mutate()
                self.assertNotEqual(self.run_archive().returncode, 0)
                shutil.rmtree(self.root / "bundle")
                shutil.copytree(saved, self.root / "bundle")

    def test_extracted_helper_or_license_must_match_original(self):
        for relative in ("Contents/Helpers/xun", "Contents/Resources/XUN-LICENSE.txt"):
            with self.subTest(relative=relative), tempfile.TemporaryDirectory() as backup:
                saved = Path(backup) / "bundle"
                shutil.copytree(self.root / "bundle", saved)
                result = self.run_archive(DITTO_TAMPER_REL=relative)
                self.assertNotEqual(result.returncode, 0)
                shutil.rmtree(self.root / "bundle")
                shutil.copytree(saved, self.root / "bundle")

    def test_extra_kernel_at_other_location_is_rejected(self):
        extra = self.app() / "Contents/Resources/xun"
        extra.write_bytes(b"kernel")
        extra.chmod(0o755)
        result = self.run_archive()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("unexpected kernel", result.stderr)

    def test_geo_assets_without_source_are_rejected(self):
        self.add_geo(source=False, app=True)
        result = self.run_archive()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("未审批 geo 资源", result.stderr)

    def test_starter_archive(self):
        source = self.root / "resources/geo"
        shutil.copytree(ROOT / "resources/geo", source)
        dest = self.app() / "Contents/Resources/geo"
        dest.mkdir()
        for name in ("geosite.dat", "NOTICE.txt"):
            shutil.copy2(source / name, dest / name)
        result = self.run_archive()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_geo_assets_are_checked_when_present(self):
        self.add_geo()
        with tempfile.TemporaryDirectory() as backup:
            saved = Path(backup) / "tree"
            shutil.copytree(self.root / "bundle", saved / "bundle")
            shutil.copytree(self.root / "resources", saved / "resources")
            result = self.run_archive()
            self.assertEqual(result.returncode, 0, result.stderr)
            for label, mutate in [
                ("missing geo file", lambda: (self.app() / "Contents/Resources/geo/geoip.dat").unlink()),
                ("extra geo file", lambda: (self.app() / "Contents/Resources/geo/extra.dat").write_bytes(b"x")),
                ("source mismatch", lambda: (self.root / "resources/geo/NOTICE.txt").write_bytes(b"changed")),
            ]:
                with self.subTest(label=label):
                    if (self.root / "bundle").exists():
                        shutil.rmtree(self.root / "bundle")
                    if (self.root / "resources").exists():
                        shutil.rmtree(self.root / "resources")
                    shutil.copytree(saved / "bundle", self.root / "bundle")
                    shutil.copytree(saved / "resources", self.root / "resources")
                    mutate()
                    self.assertNotEqual(self.run_archive().returncode, 0)


if __name__ == "__main__":
    unittest.main()
