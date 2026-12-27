import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib
import unittest


ROOT = Path(__file__).resolve().parent.parent


class WorkflowTriggerTests(unittest.TestCase):
    workflow = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")

    def test_push_only_runs_for_release_tags(self):
        triggers = self.workflow.split("\non:\n", 1)[1].split("\npermissions:", 1)[0]
        self.assertEqual(triggers.split("  pull_request:", 1)[0],
                         "  push:\n    tags: ['v*']\n")
        self.assertIn("  pull_request:\n  workflow_dispatch:", triggers)
        self.assertIn("  workflow_dispatch:\n    inputs:", triggers)
        self.assertIn("cancel-in-progress: ${{ github.event_name == 'pull_request' }}", self.workflow)

    def test_unsigned_windows_package_is_manual_only(self):
        windows = self.workflow.split("\n  windows-bundle:", 1)[1].split("\n  macos:", 1)[0]
        self.assertRegex(self.workflow, r"windows_test:\n +description: .+\n +type: boolean\n +default: false")
        self.assertIn("needs: [linux, windows]", windows)
        self.assertIn("github.event_name == 'workflow_dispatch' && inputs.windows)", windows)
        self.assertIn("TEST_ARTIFACT: ${{ github.event_name == 'workflow_dispatch' && inputs.windows_test }}",
                      windows)
        self.assertIn("if: env.TEST_ARTIFACT != 'true'", windows)
        self.assertIn("if: steps.win_sign.outputs.present == 'true'", windows)
        self.assertNotIn("refs/heads/main", windows)

    def test_publish_still_requires_a_release_tag(self):
        publish = self.workflow.split("\n  publish:", 1)[1]
        self.assertIn("needs: [linux-bundle, windows-bundle, macos]", publish)
        self.assertIn("if: success() && github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v')",
                      publish)


class ToolchainChecks(unittest.TestCase):
    def run_gate(self, gate, tools, *args, files=None):
        with tempfile.TemporaryDirectory() as directory:
            if files is not None:
                root = Path(directory) / "project"
                root.mkdir()
                for name, content in files.items():
                    path = root / name
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_text(content)
                    if name.startswith("bin/"):
                        path.chmod(0o755)
                tools = {**tools, "git": f"printf '%s\\n' '{root}'"}
            for name, body in tools.items():
                path = Path(directory) / name
                path.write_text(f"#!/bin/sh\n{body}\n")
                path.chmod(0o755)
            env = os.environ.copy()
            env["PATH"] = f"{directory}:{env['PATH']}"
            return subprocess.run(
                [shutil.which("sh"), "scripts/ci-local.sh", gate, *args],
                cwd=ROOT,
                env=env,
                capture_output=True,
                text=True,
            )

    def test_focus_limits_cargo_targets_and_requires_tests(self):
        for target, expected in [
            ("xrz-core", ["-p", "xrz-core", "--lib"]),
            ("./crates/xrz-app/tests/workspace_lifetime.rs", ["-p", "xrz-app", "--test", "workspace_lifetime"]),
        ]:
            with self.subTest(target=target):
                result = self.run_gate("focus", {"cargo": 'printf "%s\\n" "$@"'}, target, "node")
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.splitlines()[1:], [
                    "nextest", "run", "--locked", "--no-default-features", *expected[:2],
                    "--no-tests", "fail", "--test-threads", "4", *expected[2:], "node",
                ])

    def test_focus_rejects_ambiguous_inputs_before_cargo(self):
        for args in [
            (), ("xrz-unknown",), ("xrz-app", "--ignored"), ("xrz-app", "a", "b"),
            ("crates/xrz-app/src/session.rs",), ("crates/xrz-app/tests/common/mod.rs",),
            ("crates/xrz-app/tests/missing.rs",), ("crates/xrz-app/tests/*.rs",),
        ]:
            with self.subTest(args=args):
                result = self.run_gate("focus", {"cargo": "exit 88"}, *args)
                self.assertEqual(result.returncode, 2, result.stderr)

    def test_app_test_modules_are_registered(self):
        tests = ROOT / "crates/xrz-app/tests"
        for module in tests.glob("*/*.rs"):
            if module.parent.name == "common" or module.name == "main.rs":
                continue
            with self.subTest(module=module):
                entry = module.with_name("main.rs").read_text(encoding="utf-8")
                self.assertIn(f"mod {module.stem};", entry.splitlines())

    def test_focus_group_modules_and_main(self):
        files = {
            "crates/xrz-app/Cargo.toml": "",
            "crates/xrz-app/tests/console/main.rs": "",
            "crates/xrz-app/tests/console/console_stage.rs": "",
            "crates/xrz-app/tests/workspace_lifetime.rs": "",
            "crates/xrz-app/tests/common/main.rs": "",
            "crates/xrz-app/tests/console/nested/module.rs": "",
        }
        for path, expected in [
            ("console/console_stage.rs", ["--test", "console", "-E", "test(/^console_stage::/)"]),
            ("console/main.rs", ["--test", "console"]),
            ("workspace_lifetime.rs", ["--test", "workspace_lifetime"]),
        ]:
            with self.subTest(path=path):
                result = self.run_gate("focus", {"cargo": 'printf "%s\\n" "$@"'},
                                       f"crates/xrz-app/tests/{path}", "node", files=files)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.splitlines()[1:], [
                    "nextest", "run", "--locked", "--no-default-features", "-p", "xrz-app",
                    "--no-tests", "fail", "--test-threads", "4", *expected, "node",
                ])
        for path in ["common/main.rs", "console/nested/module.rs", "console/../workspace_lifetime.rs",
                     "console/missing.rs", "console/*.rs"]:
            with self.subTest(path=path):
                result = self.run_gate("focus", {"cargo": "exit 88"},
                                       f"crates/xrz-app/tests/{path}", files=files)
                self.assertEqual(result.returncode, 2, result.stderr)

    def test_workflows_checks_both_kernel_scripts(self):
        result = self.run_gate("workflows", {
            "actionlint": ":", "rustc": ":",
            "sh": 'echo "sh $*"',
            "shellcheck": 'echo "shellcheck $*"',
        })
        self.assertEqual(result.returncode, 0, result.stderr)
        for script in ("scripts/build-kernel.sh", "scripts/fetch-kernel.sh"):
            self.assertIn(f"sh -n {script}", result.stdout.splitlines())
            self.assertIn(f"shellcheck {script}", result.stdout.splitlines())

    def test_kernel_smoke_selects_exact_grouped_tests(self):
        files = {"KERNEL_VERSION": "v1.2.3\n", "bin/xun": "#!/bin/sh\necho 'xun 1.2.3'\n"}
        result = self.run_gate("kernel-smoke", {
            "cargo": 'printf "%s\\n" "$@"', "uname": "echo Linux",
        }, files=files)
        self.assertEqual(result.returncode, 0, result.stderr)
        args = result.stdout.splitlines()
        self.assertIn("console", args)
        self.assertIn("contract", args)
        expression = args[args.index("-E") + 1]
        self.assertEqual(expression, "binary(=contract) | (binary(=console) & "
                         "(test(=console_stage::stage_connects_current_node_with_real_kernel) | "
                         "test(=console_stage::previous_running_node_can_be_selected_again_without_reordering_the_library)))")
        self.assertIn("--no-tests", args)
        self.assertEqual(args[args.index("--no-tests") + 1], "fail")

    def test_kernel_smoke_requires_separate_pinned_inspection(self):
        for system, binary, features in [
            ("Linux", "bin/xun", "--no-default-features "),
            ("MINGW64_NT", "bin/xun.exe", ""),
        ]:
            with self.subTest(system=system):
                result = self.run_gate("kernel-smoke", {
                    "uname": f"echo {system}",
                    "cygpath": 'echo "C:/test root/$2"',
                    "cargo": """
                        case " $* " in
                          *" --lib "*) echo "$XUN_INSPECTION_CONTRACT_KERNEL"; echo "$*"; exit 42 ;;
                        esac
                    """,
                }, files={"KERNEL_VERSION": "0.6.0", binary: "#!/bin/sh\necho 'xun 0.6.0'\n"})
                self.assertEqual(result.returncode, 42, result.stderr)
                path, args = result.stdout.splitlines()
                if system == "Linux":
                    self.assertTrue(Path(path).is_absolute() and path.endswith("/project/bin/xun"))
                else:
                    self.assertEqual(path, "C:/test root/bin/xun.exe")
                self.assertEqual(args, f"nextest run --locked {features}-p xrz-core --lib "
                                 "--run-ignored only -E test(=inspection::tests::pinned_kernel_contract) "
                                 "--no-tests fail --test-threads 1")

    def test_kernel_smoke_rejects_missing_or_wrong_version_before_cargo(self):
        for files in [{}, {"bin/xun": "#!/bin/sh\necho 'xun 0.5.0'\n"}]:
            result = self.run_gate("kernel-smoke", {
                "uname": "echo Linux", "cargo": "echo unexpected",
            }, files={"KERNEL_VERSION": "0.6.0", **files})
            self.assertNotEqual(result.returncode, 0)
            self.assertNotIn("unexpected", result.stdout)

    def test_focus_does_not_mask_nextest_failures(self):
        result = self.run_gate("focus", {"cargo": "exit 42"}, "xrz-app")
        self.assertEqual(result.returncode, 42)

    def test_rustc_version_drift_is_advisory(self):
        result = self.run_gate("check-mapping", {"rustc": "echo 'rustc 99.0.0'"})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("本机 rustc 99.0.0", result.stderr)

    def test_rustfmt_uses_default_rust_2024_style(self):
        with (ROOT / "rustfmt.toml").open("rb") as config:
            self.assertEqual(
                tomllib.load(config),
                {"edition": "2024", "style_edition": "2024"},
                '请在 rustfmt.toml 中仅保留 edition 和 style_edition，均设为 "2024"。',
            )

    def test_rustfmt_version_drift_does_not_hide_format_failure(self):
        result = self.run_gate(
            "fmt-check",
            {"rustfmt": "echo 'rustfmt 99.0.0 (abcdef1234)'", "cargo": "exit 1"},
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("rustfmt 版本不符", result.stderr)
        self.assertIn("fmt 检查失败", result.stderr)

    def test_rustfmt_version_drift_allows_clean_format(self):
        result = self.run_gate(
            "fmt-check",
            {"rustfmt": "echo 'rustfmt 99.0.0 (abcdef1234)'", "cargo": "exit 0"},
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("rustfmt 版本不符", result.stderr)
        self.assertIn("fmt 零差异", result.stdout)

    def test_rustfmt_commit_drift_is_advisory(self):
        version = next(
            line.split("=", 1)[1].strip()
            for line in (ROOT / ".fmt-toolchain").read_text().splitlines()
            if line.startswith("rustfmt")
        )
        result = self.run_gate(
            "fmt-check",
            {"rustfmt": f"echo 'rustfmt {version} (ffffffffffff)'", "cargo": "exit 0"},
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("rustfmt commit 不符", result.stderr)


if __name__ == "__main__":
    unittest.main()
