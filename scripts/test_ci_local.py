import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib
import unittest


ROOT = Path(__file__).resolve().parent.parent


class WorkflowTriggerTests(unittest.TestCase):
    workflow = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
    preview = (ROOT / ".github/workflows/nsh-package-preview.yml").read_text(encoding="utf-8")

    def test_parallel_checks_block_all_packages(self):
        jobs = self.workflow.split("\njobs:\n", 1)[1]
        sections = re.split(r"^  ([\w-]+):\n", jobs, flags=re.MULTILINE)
        jobs = dict(zip(sections[1::2], sections[2::2]))
        for check in ("linux", "windows"):
            self.assertNotRegex(jobs[check], r"(?m)^    (needs|if|continue-on-error):")
        for bundle in ("linux-bundle", "windows-bundle", "macos"):
            gate = jobs[bundle].split("\n    steps:", 1)[0]
            self.assertIn("    needs: [linux, windows]\n", gate)
            self.assertIn("    if: >-\n      success() &&", gate)
            self.assertNotIn("always()", gate)
        self.assertIn("cache-on-failure: ${{ github.event_name == 'pull_request' }}", jobs["windows"])

    def test_pinned_actions_and_tools_agree_across_workflows(self):
        pins = {}
        for workflow in (self.workflow, self.preview):
            for action, ref in re.findall(r"uses: ([^@\s]+)@(\S+)", workflow):
                self.assertRegex(ref, r"^[a-f0-9]{40}$", action)
                self.assertEqual(pins.setdefault(action, ref), ref, action)
            self.assertIn("uses: native-shell/setup-nsh@", workflow)
        both = self.workflow + "\n" + self.preview
        for key in ("toolchain:", "tool:"):
            values = re.findall(r"(?m)^ +" + key + r" (\S+)", both)
            self.assertEqual(len(set(values)), 1, key)

    def test_nsh_cli_matches_direct_and_locked_crates(self):
        with (ROOT / "crates/xrz-app/Cargo.toml").open("rb") as manifest:
            app = tomllib.load(manifest)
        version = app["dependencies"]["nsh-core"].removeprefix("=")
        for section in (app, *app["target"].values()):
            for kind in ("dependencies", "dev-dependencies", "build-dependencies"):
                for name, dep in section.get(kind, {}).items():
                    if name.startswith("nsh-") and name != "nsh-ui":
                        self.assertEqual(dep if isinstance(dep, str) else dep["version"], "=" + version, name)
        with (ROOT / "Cargo.lock").open("rb") as lock:
            packages = tomllib.load(lock)["package"]
        framework = [p for p in packages if p["name"].startswith("nsh-") and p["name"] != "nsh-ui"]
        self.assertEqual({p["version"] for p in framework}, {version})
        self.assertEqual(len({p["name"] for p in framework}), len(framework))
        ui = app["dependencies"]["nsh-ui"]
        self.assertEqual(ui["git"], "https://github.com/native-shell/nsh-ui")
        self.assertRegex(ui["rev"], r"^[a-f0-9]{40}$")
        [locked_ui] = [p for p in packages if p["name"] == "nsh-ui"]
        self.assertEqual(ui["version"], "=" + locked_ui["version"])
        self.assertEqual(locked_ui["source"], f"git+{ui['git']}?rev={ui['rev']}#{ui['rev']}")
        self.assertTrue({"nsh-core", "nsh-base"}.issubset(locked_ui["dependencies"]))
        for workflow in (self.workflow, self.preview):
            self.assertEqual(re.findall(r"setup-nsh@\S+.*\n +with:\n +version: v(\S+)", workflow), [version])
        self.assertEqual(self.workflow.count("- *setup-nsh"), 3)

    def test_linux_gate_runs_isolated_mixed_ui_before_packaging(self):
        linux = self.workflow.split("\n  linux:\n", 1)[1].split("\n  windows:\n", 1)[0]
        self.assertLess(linux.index("- &setup-nsh"), linux.index("run: sh scripts/test-tsx.sh --ci"))
        self.assertNotIn("continue-on-error:", linux)
        self.assertEqual(self.workflow.count("run: sh scripts/test-tsx.sh --ci"), 1)

    def test_push_only_runs_for_release_tags(self):
        triggers = self.workflow.split("\non:\n", 1)[1].split("\npermissions:", 1)[0]
        self.assertEqual(triggers.split("  pull_request:", 1)[0],
                         "  push:\n    tags: ['v*']\n")
        self.assertIn("  pull_request:\n  workflow_dispatch:", triggers)
        self.assertIn("  workflow_dispatch:\n    inputs:", triggers)
        self.assertIn("cancel-in-progress: ${{ github.event_name == 'pull_request' }}", self.workflow)

    def test_windows_test_package_is_manual_only(self):
        windows = self.workflow.split("\n  windows-bundle:", 1)[1].split("\n  macos:", 1)[0]
        self.assertRegex(self.workflow, r"windows_test:\n +description: .+\n +type: boolean\n +default: false")
        self.assertIn("needs: [linux, windows]", windows)
        self.assertIn("github.event_name == 'workflow_dispatch' && inputs.windows)", windows)
        self.assertIn("TEST_ARTIFACT: ${{ github.event_name == 'workflow_dispatch' && (inputs.windows_test || inputs.fast) }}",
                      windows)
        self.assertIn("if: env.TEST_ARTIFACT != 'true'", windows)
        self.assertIn("if: steps.win_sign.outputs.present == 'true'", windows)
        self.assertNotIn("refs/heads/main", windows)

    def test_desktop_upload_checks_inventory_after_archiving(self):
        for platform, job in (("windows", "windows-bundle"), ("macos", "macos")):
            section = self.workflow.split(f"\n  {job}:\n", 1)[1].split("\n\n  ", 1)[0]
            prepare = section.index(f"run: python3 -B scripts/release.py --prepare-upload {platform}")
            self.assertLess(section.index(f"bash scripts/{platform}-archive.sh"), prepare)
            self.assertLess(prepare, section.index("uses: actions/upload-artifact@"))

    def test_preview_requires_both_gates_and_does_not_enter_signed_release(self):
        jobs = self.workflow.split("\njobs:\n", 1)[1]
        sections = re.split(r"^  ([\w-]+):\n", jobs, flags=re.MULTILINE)
        jobs = dict(zip(sections[1::2], sections[2::2]))
        self.assertLess(jobs["linux"].index('scripts/release.py --tag "$RELEASE_TAG"'),
                        jobs["linux"].index('if [[ "$RELEASE_TAG" == v*-preview.* ]]'))
        for job in ("linux-bundle", "macos"):
            self.assertIn("success() && needs.linux.outputs.windows_preview != 'true'", jobs[job])
        win = jobs["windows-bundle"]
        self.assertIn("if: env.TEST_ARTIFACT != 'true' && env.WINDOWS_PREVIEW != 'true'", win)
        self.assertIn("WINDOWS_PREVIEW: ${{ github.event_name == 'push' && needs.linux.outputs.windows_preview == 'true' }}", win)
        self.assertIn("Windows x64 未签名预览版", win)
        self.assertIn('发布 tag 必须配置 WINDOWS_CERT_PFX_B64', win)
        self.assertEqual({name for name, job in jobs.items() if "contents: write" in job},
                         {"publish", "publish-preview"})
        preview = jobs["publish-preview"]
        self.assertIn("environment: release", preview)
        self.assertIn("needs: [linux, windows, windows-bundle]", preview)
        self.assertIn("if: success() && github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v') && needs.linux.outputs.windows_preview == 'true'", preview)
        self.assertIn("name: xun-desktop-windows", preview)
        self.assertIn('--publish-preview artifacts', preview)
        self.assertNotIn('--publish-preview', jobs["publish"])

    def test_fast_build_is_manual_unsigned_and_isolated(self):
        self.assertRegex(self.workflow, r"fast:\n +description: .+\n +type: boolean\n +default: false")
        self.assertIn("FAST_BUILD: ${{ github.event_name == 'workflow_dispatch' && inputs.fast }}", self.workflow)
        self.assertIn("检查签名与公证凭据\n        if: env.FAST_BUILD != 'true'", self.workflow)
        for name in ("linux-bundle", "windows-bundle", "macos"):
            job = self.workflow.split(f"\n  {name}:\n", 1)[1].split("\n\n  ", 1)[0]
            ref = "&" if name == "linux-bundle" else "*"
            self.assertLess(job.index(ref + "prepare-package-cache"), job.index(ref + "package-cache"))
            self.assertLess(job.index(ref + "package-cache"), job.index("steps.package-cache.outputs.cache-hit"))
            self.assertLess(job.index("steps.package-cache.outputs.cache-hit"), job.index(ref + "clean-package-cache"))
            self.assertIn("steps.package-cache.outputs.cache-hit", job)
            self.assertIn("name: ${{ env.FAST_BUILD == 'true' && 'fast-' || '' }}xun-desktop-", job)
        self.assertIn("pattern: xun-desktop-*", self.workflow)

    def test_windows_python_encoding_and_geo_preflight(self):
        for workflow in (self.workflow, self.preview):
            env = workflow.split("\nenv:\n", 1)[1].split("\n\n", 1)[0]
            self.assertIn('  PYTHONUTF8: "1"', env)
            self.assertIn('  PYTHONIOENCODING: utf-8', env)
        gate = self.workflow.split("\n  windows:\n", 1)[1].split("\n  linux-bundle:", 1)[0]
        self.assertLess(gate.index('scripts/geo_assets.py --source resources/geo --dest "$RUNNER_TEMP/geo-preflight"'),
                        gate.index("bash scripts/windows-tests.sh"))

    def test_package_cache_uses_nsh_dependencies_and_isolates_architectures(self):
        job = self.workflow.split("\n  linux-bundle:", 1)[1].split("\n  windows-bundle:", 1)[0]
        self.assertIn("mkdir -p .nsh/rust-describe", job)
        self.assertIn('workspaces: ".nsh/rust-describe -> ../../target"', job)
        self.assertIn("key: nsh-${{ runner.os }}-${{ runner.arch }}-", job)
        self.assertIn("env.FAST_BUILD == 'true' && 'fast-v1' || 'release'", job)
        self.assertIn("hashFiles('Cargo.lock')", job)
        self.assertIn("save-if: ${{ github.ref_type != 'tag' }}", job)
        self.assertIn("cargo clean --locked --manifest-path .nsh/rust-describe/Cargo.toml", job)
        self.assertIn('--profile "$profile" -p xrz-app', job)
        self.assertIn('cache-bin: false', job)
        self.assertIn('cache-on-failure: false', job)
        self.assertLess(job.index("Swatinem/rust-cache@"), job.index("sh scripts/ci-local.sh linux-bundle"))

    def test_publish_still_requires_a_release_tag(self):
        publish = self.workflow.split("\n  publish:", 1)[1]
        self.assertIn("needs: [linux-bundle, windows-bundle, macos]", publish)
        self.assertIn("if: success() && github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v')",
                      publish)


class ToolchainChecks(unittest.TestCase):
    def test_tsx_gate_isolates_data_and_propagates_failures(self):
        with tempfile.TemporaryDirectory() as folder:
            with (ROOT / "crates/xrz-app/Cargo.toml").open("rb") as manifest:
                version = tomllib.load(manifest)["dependencies"]["nsh-core"].removeprefix("=")
            nsh = Path(folder) / "nsh"
            nsh.write_text("""#!/bin/sh
set -eu
test "$GSETTINGS_BACKEND" = memory
test -z "${XC_KERNEL_BIN-}"
test -d "$XUN_DESKTOP_DATA_DIR"
case "$XUN_DESKTOP_DATA_DIR" in "$TMPDIR"/xun-tsx.*) ;; *) exit 7 ;; esac
if [ "$1" = --version ]; then echo "nsh $VERSION"; exit 0; fi
echo "$*"
if [ "$1" = "$FAIL" ]; then exit 51; fi
""")
            nsh.chmod(0o755)
            cargo = Path(folder) / "cargo"
            cargo.write_text("""#!/bin/sh
set -eu
test "$XRZ_UI_SOURCE" = "$PWD/target/tsx/bundle/bundle.js"
test "$XRZ_UI_POLICY" = "$PWD/target/tsx/bundle/capabilities.json"
test "$GSETTINGS_BACKEND" = memory
test -z "${XC_KERNEL_BIN-}"
if [ "$1" = test ]; then
    test "$TMPDIR" = "$XUN_DESKTOP_DATA_DIR"
    test -d "$TMPDIR"
fi
echo "$*"
case "$FAIL:$1" in check:check|hybrid:test) exit 51 ;; esac
""")
            cargo.chmod(0o755)
            for fail in ("build", "check", "hybrid", "test", "none"):
                env = dict(os.environ, TMPDIR=folder, PATH=f"{folder}:{os.environ['PATH']}",
                           XC_KERNEL_BIN="unused", VERSION=version, FAIL=fail)
                result = subprocess.run(["sh", "scripts/test-tsx.sh", "--ci"], cwd=ROOT,
                                        env=env, capture_output=True, text=True)
                with self.subTest(fail=fail):
                    self.assertEqual(result.returncode, 0 if fail == "none" else 51, result.stderr)
                    self.assertIn("build --release . --out target/tsx/bundle", result.stdout)
                    self.assertEqual("check --locked -p xrz-app --bin xrz-app --features embedded-ui,platform-linux"
                                     in result.stdout, fail != "build")
                    self.assertEqual("--features hybrid-tests --test hybrid -- --test-threads=1"
                                     in result.stdout, fail in ("hybrid", "none", "test"))
                    self.assertEqual("test App.test.tsx" in result.stdout, fail in ("none", "test"))
                    self.assertEqual(list(Path(folder).glob("xun-tsx.*")), [])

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

    def test_nsh_binary_must_match_manifest(self):
        files = {"crates/xrz-app/Cargo.toml": '[dependencies]\nnsh-core = "=1.2.3"\n'}
        for version, success in (("1.2.3", True), ("1.2.4", False)):
            result = self.run_gate("check-nsh", {"nsh": f"echo 'nsh {version} (abc)'"},
                                   files=files)
            self.assertEqual(result.returncode == 0, success, result.stderr)

    def test_cross_windows_checks_core_in_isolation_before_app(self):
        result = self.run_gate("cross-windows", {
            "rustup": "echo x86_64-pc-windows-gnu", "cargo": 'echo "$*"; exit 42',
        })
        self.assertEqual(result.returncode, 42)
        self.assertEqual(result.stdout.strip(), "check --locked -p xrz-core --tests --target x86_64-pc-windows-gnu")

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
        install = args.index("test(=updater::tests::pinned_kernel_file_install)")
        self.assertEqual(args[install - 5:install], ["xrz-app", "--lib", "--run-ignored", "only", "-E"])
        self.assertEqual(args[install + 1:], ["--no-tests", "fail", "--test-threads", "1"])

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
