import contextlib
import io
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import nsh_package


class NshPackageTests(unittest.TestCase):
    def test_release_embeds_current_tsx_before_signing(self):
        for platform in ("windows", "macos"):
            with self.subTest(platform=platform), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                config = json.loads(Path("nsh.json").read_text())
                if platform == "windows":
                    dest = root / "XUN Desktop/XUN Desktop.exe"
                    resources = dest.parent / "nsh"
                    binary = "xrz-app.exe"
                else:
                    dest = root / "XUN Desktop.app/Contents/MacOS/XUNDesktop"
                    resources = dest.parent.parent / "Resources/nsh"
                    binary = "xrz-app"
                dest.parent.mkdir(parents=True)
                dest.write_bytes(b"runner")
                resources.mkdir(parents=True)
                (resources / "app.json").write_text(json.dumps(config))
                (resources / "bundle.nshc").write_bytes(b"bytecode")
                policy = json.dumps(config["capabilities"]).encode()
                (resources / "capabilities.json").write_bytes(policy)
                ui = root / "ui"
                ui.mkdir()
                (ui / "bundle.js").write_bytes(b"import 'nsh';")
                (ui / "capabilities.json").write_bytes(policy)
                runner = root / "runner" / binary
                runner.parent.mkdir()
                env = {"CARGO_TARGET_DIR": str(root)}
                with patch.object(nsh_package, "package") as build:
                    runner.write_bytes(b"previous build")
                    with self.assertRaisesRegex(nsh_package.checker.CheckError, "bundle.js"):
                        nsh_package.install_embedded_runner(platform, root, ui, env)
                    self.assertEqual(dest.read_bytes(), b"runner")
                    runner.write_bytes(b"import 'nsh';" + policy)
                    nsh_package.install_embedded_runner(platform, root, ui, env)
                    self.assertEqual(dest.read_bytes(), runner.read_bytes())
                    self.assertIn("--release", build.call_args_list[-2].args[0])
                    command, variables = build.call_args.args
                    self.assertIn("--locked", command)
                    self.assertIn("embedded-ui", command)
                    self.assertEqual(variables["XRZ_UI_SOURCE"], str(ui / "bundle.js"))
                    (ui / "capabilities.json").write_bytes(b"{}")
                    with self.assertRaisesRegex(nsh_package.checker.CheckError, "capabilities"):
                        nsh_package.install_embedded_runner(platform, root, ui, env)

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
                 "Compiling nsh-app-xrz-app-a6c2ee1d-linux-app v0.0.0\n",
                 "Finished `runner` profile [optimized] target(s) in 2m 12s\n"]
        with contextlib.redirect_stdout(io.StringIO()) as out:
            first, second = nsh_package.report(lines, "true")
        self.assertNotIn("rustc", out.getvalue())
        self.assertIn("describe: cache exact=true, Fresh=1, Compiling=1, total=1.2s", first)
        self.assertIn("runner: cache exact=true, Fresh=0, Compiling=1, total=2m 12s", second)

    def test_report_tracks_hashed_generated_crates_and_standalone_runner(self):
        for role in ("describe", "linux-app", "macos-app", "windows-app", "standalone"):
            with self.subTest(role=role), contextlib.redirect_stdout(io.StringIO()), \
                    patch.object(nsh_package.time, "monotonic", side_effect=[3.0, 4.5]):
                profile = "describe" if role == "describe" else "runner"
                standalone = role == "standalone"
                crate = "xrz-app" if standalone else f"nsh-app-xrz-app-a6c2ee1d-{role}"
                lines = [f"Compiling {crate} v0.0.0\n",
                         f"Finished `{profile}` profile [unoptimized] target(s) in 3s\n"]
                result, = nsh_package.report(lines, "false", standalone=standalone)
                self.assertIn(f"{profile}: cache exact=false, Fresh=0, Compiling=1, total=3s", result)
                self.assertIn("final crate to finish=1.5s", result)

    def test_report_ignores_legacy_and_similar_crate_names(self):
        with contextlib.redirect_stdout(io.StringIO()):
            lines = ["Compiling nsh-app-xrz-app-describe v0.0.0\n",
                     "Compiling nsh-app-xrz-app-rust-linux v0.0.0\n",
                     "Compiling nsh-app-xrz-app-a6c2ee1d-linux-app-helper v0.0.0\n",
                     "Compiling xrz-app v0.0.0\n",
                     "Finished `describe` profile [unoptimized] target(s) in 1.0s\n",
                     "Finished `runner` profile [optimized] target(s) in 2.0s\n"]
            results = list(nsh_package.report(lines, "false"))
        self.assertIn("describe: cache exact=false, Fresh=0, Compiling=4, total=1.0s", results[0])
        self.assertIn("final crate to finish=-", results[0])
        self.assertIn("runner: cache exact=false, Fresh=0, Compiling=0, total=2.0s", results[1])
        self.assertIn("final crate to finish=-", results[1])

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
