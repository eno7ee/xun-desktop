"""Exercise package selection and reporting without a graphical session."""

from contextlib import redirect_stdout
import io
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import desktop_smoke as gui


class DesktopSmokeTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.base = Path(temporary.name)
        self.out = self.base / "evidence"
        self.summary = self.base / "summary"
        self.enterContext(patch.dict(os.environ, GITHUB_STEP_SUMMARY=str(self.summary)))
        self.enterContext(redirect_stdout(io.StringIO()))

    def test_host_environment_is_not_forwarded(self):
        with patch.dict(os.environ, DISPLAY=":99", GH_TOKEN="private", HOME="/old",
                        XUN_DESKTOP_DATA_DIR="/old/data", DBUS_SESSION_BUS_ADDRESS="old"):
            env = gui.environment(self.base)
        self.assertEqual(env["HOME"], str(self.base))
        self.assertEqual(env["XUN_DESKTOP_DATA_DIR"], str(self.base / "data"))
        self.assertEqual(env["GSETTINGS_BACKEND"], "memory")
        self.assertFalse({"DISPLAY", "GH_TOKEN", "DBUS_SESSION_BUS_ADDRESS"}.intersection(env))

    def test_rejects_non_fast_stale_version_and_changed_archive_before_launch(self):
        archive = self.base / "xun-desktop-1.2.3-linux-x86_64.tar.gz"
        archive.write_bytes(b"changed")
        (self.base / "SHA256SUMS-linux.txt").write_text(f"wrong  {archive.name}\n")
        with self.assertRaisesRegex(ValueError, "fast build"):
            gui.unpack(self.base, self.base, "1.2.3")
        (self.base / "FAST-BUILD.txt").touch()
        with self.assertRaises(FileNotFoundError):
            gui.unpack(self.base, self.base, "1.2.4")
        with self.assertRaisesRegex(ValueError, "checksum"):
            gui.unpack(self.base, self.base, "1.2.3")

    def test_failure_report_contains_stage_without_private_details(self):
        def failed(work, out, launcher, report):
            report["stage"] = "open_settings"
            raise TimeoutError("private path or token")

        with patch.object(gui, "unpack", return_value=("unused", "hash")), \
                patch.object(gui, "desktop", side_effect=failed):
            self.assertFalse(gui.smoke(self.base, self.out))
        data = (self.out / "report.json").read_text()
        report = json.loads(data)
        self.assertFalse(report["passed"])
        self.assertIsNone(report["within_budget"])
        self.assertEqual(report["stage"], "open_settings")
        self.assertEqual(report["error"], "TimeoutError")
        self.assertNotIn("private", data + self.summary.read_text())
        self.assertEqual(list(self.out.iterdir()), [self.out / "report.json"])

    def test_never_reuses_an_output_directory(self):
        self.out.mkdir()
        with self.assertRaises(FileExistsError):
            gui.smoke(self.base, self.out)

    def test_interrupt_leaves_a_failure_report(self):
        with patch.object(gui, "unpack", side_effect=KeyboardInterrupt):
            self.assertFalse(gui.smoke(self.base, self.out))
        self.assertIn("failed at unpack (KeyboardInterrupt)", self.summary.read_text())
