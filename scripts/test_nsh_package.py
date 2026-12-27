import contextlib
import io
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import nsh_package


class NshPackageTests(unittest.TestCase):
    def test_only_manual_fast_build_overrides_runner(self):
        for event in ("workflow_dispatch", "push"):
            env = nsh_package.build_env({"GITHUB_EVENT_NAME": event, "FAST_BUILD": "false"})
            self.assertFalse(any(key.startswith("CARGO_PROFILE_") for key in env))
        fast = {"FAST_BUILD": "true", "GITHUB_EVENT_NAME": "workflow_dispatch"}
        env = nsh_package.build_env(fast)
        self.assertEqual(env["CARGO_PROFILE_RUNNER_LTO"], "off")
        self.assertEqual(env["CARGO_PROFILE_RUNNER_CODEGEN_UNITS"], "16")
        self.assertEqual(env["CARGO_PROFILE_RUNNER_OPT_LEVEL"], "2")
        self.assertEqual(env["CARGO_PROFILE_RUNNER_DEBUG"], "0")
        self.assertFalse(any(key.startswith("CARGO_PROFILE_DESCRIBE") for key in env))
        for invalid in (dict(fast, GITHUB_EVENT_NAME="push"), dict(fast, XRZ_RELEASE_TAG="v1")):
            with self.assertRaises(ValueError):
                nsh_package.build_env(invalid)

    def test_profile_counts_are_separate_and_commands_are_not_echoed(self):
        lines = ["  Fresh a v1\n", " Compiling b v1\n", "Running `rustc ...`\n",
                 "Finished `describe` profile [unoptimized] target(s) in 1.2s\n",
                 "Compiling nsh-app-xrz-app-rust-linux v0.0.0\n",
                 "Finished `runner` profile [optimized] target(s) in 2m 12s\n"]
        with contextlib.redirect_stdout(io.StringIO()) as out:
            first, second = nsh_package.report(lines, "true")
        self.assertNotIn("rustc", out.getvalue())
        self.assertIn("describe: cache exact=true, Fresh=1, Compiling=1, total=1.2s", first)
        self.assertIn("runner: cache exact=true, Fresh=0, Compiling=1, total=2m 12s", second)

    def test_build_failure_propagates_and_only_fast_success_writes_marker(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(subprocess, "Popen") as popen:
            marker = Path(directory) / "FAST-BUILD.txt"
            process = popen.return_value.__enter__.return_value
            process.stdout = []
            with patch("sys.argv", ["nsh_package.py", "linux", directory]), patch.dict(os.environ, {}, clear=True):
                process.returncode = 0
                nsh_package.main()
                self.assertFalse(marker.exists())
                os.environ["FAST_BUILD"] = "true"
                process.returncode = 17
                with self.assertRaises(SystemExit) as raised:
                    nsh_package.main()
                self.assertEqual(raised.exception.code, 17)
                self.assertFalse(marker.exists())
                process.returncode = 0
                nsh_package.main()
                self.assertTrue(marker.is_file())
