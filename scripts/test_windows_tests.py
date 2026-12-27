import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts/windows-tests.sh"


class WindowsTestsScriptTests(unittest.TestCase):
    def run_script(self, nextest_output, nextest_exit=0, tee_exit=0, *, cache_hit=False,
                   compile_output="", compile_exit=0):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            bindir = root / "bin"
            bindir.mkdir()
            summary = root / "summary.md"
            summary.write_text("")
            args_log = root / "args.log"
            args_log.write_text("")
            output = root / "nextest.out"
            output.write_text(nextest_output)
            real_tee = shutil.which("tee") or "/usr/bin/tee"

            def stub(name, body):
                path = bindir / name
                path.write_text(f"#!/bin/sh\n{body}\n")
                path.chmod(0o755)

            stub("cargo", """
printf '%s\\n' "$*" >> "$CARGO_ARGS"
case " $* " in
  *" --no-run "*) printf '%s' "$COMPILE_OUTPUT"; exit "$COMPILE_EXIT" ;;
esac
cat "$NEXTEST_OUTPUT"
exit "$NEXTEST_EXIT"
""".strip())
            stub("tee", f"""
if [ "$TEE_EXIT" -ne 0 ] && [ "$1" != "-a" ]; then
  cat >/dev/null
  echo "tee: simulated write failure" >&2
  exit "$TEE_EXIT"
fi
exec "{real_tee}" "$@"
""".strip())

            env = os.environ.copy()
            env.update({
                "PATH": f"{bindir}:{env['PATH']}",
                "COMPILE_OUTPUT": compile_output,
                "COMPILE_EXIT": str(compile_exit),
                "CACHE_HIT": str(cache_hit).lower(),
                "CARGO_ARGS": str(args_log),
                "NEXTEST_OUTPUT": str(output),
                "NEXTEST_EXIT": str(nextest_exit),
                "TEE_EXIT": str(tee_exit),
                "GITHUB_STEP_SUMMARY": str(summary),
            })
            result = subprocess.run(
                ["bash", str(SCRIPT)],
                cwd=ROOT,
                env=env,
                capture_output=True,
                text=True,
            )
            return result, summary.read_text(), args_log.read_text()

    def test_cache_report_uses_cargo_artifacts(self):
        built = '{"reason":"compiler-artifact","fresh":false}\n'
        reused = '{"reason":"compiler-artifact","fresh":true}\n'
        messages = built + reused * 2 + '{"reason":"build-finished","success":true}\n'
        result, summary, args = self.run_script("", cache_hit=True, compile_output=messages)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("--no-run --cargo-message-format json-render-diagnostics", args)
        self.assertIn("exact=true, fresh=2, rebuilt=1", summary)
        self.assertNotIn("::warning::", result.stderr)
        result, summary, _ = self.run_script("", cache_hit=True, compile_output=built)
        self.assertIn("exact=true, fresh=0, rebuilt=1", summary)
        self.assertIn("::warning::", result.stderr)

    def test_compile_failure_blocks_execution(self):
        result, _, args = self.run_script("", compile_exit=101)
        self.assertEqual(result.returncode, 101)
        self.assertEqual(len(args.splitlines()), 1)

    def test_success_keeps_skip_summary_and_no_fail_fast(self):
        result, summary, args = self.run_script(
            "PASS [ 0.001s] xrz-core tests::passes\n"
            "SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN），跳过校验测试\n"
            "Summary [ 0.020s] 1 test run: 1 passed, 0 skipped\n"
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        invocations = args.splitlines()
        self.assertEqual(len(invocations), 2)
        self.assertIn("--no-run", invocations[0])
        self.assertIn("--no-fail-fast", invocations[1])
        self.assertIn("--success-output final", invocations[1])
        self.assertNotIn("--retries", args)
        self.assertIn("- MSVC 编译：", summary)
        self.assertIn("- 常规测试：", summary)
        self.assertIn("SKIP: 未找到内核二进制", summary)
        self.assertIn("提示数：1", summary)
        self.assertNotIn("失败诊断", summary)

    def test_failure_keeps_exit_code_and_writes_sanitized_diagnostics(self):
        first = "xrz-app::console console_panel::filtered_edit_falls_back_to_search_and_last_deletion_to_import"
        second = "xrz-core tests::second_failure"
        result, summary, args = self.run_script(
            "PASS [ 0.001s] xrz-core tests::passes\n"
            f"\x1b[31m        FAIL\x1b[0m [   2.299s] (408/796) \x1b[35mxrz-app::console\x1b[0m "
            "console_panel::filtered_edit_falls_back_to_search_and_last_deletion_to_import\n"
            f"        FAIL [   2.299s] {first}\n"
            f"\x1b[31mFAIL [ 0.500s] (409/796) {second}\x1b[0m\n"
            "        FAIL [ 9.999s] xrz-core raw secret-line-with-extra-field\n"
            "\n"
            "--- STDOUT: xrz-app::console console_panel::filtered_edit_falls_back_to_search_and_last_deletion_to_import ---\n"
            "TOKEN=secret-raw-log\n"
            "error: test run failed\n"
            "SKIP: 未找到内核，跳过快速切回\n"
            "\x1b[1;31m     Summary\x1b[0m [  33.057s] 409/796 tests run: 408 passed, 1 failed, 0 skipped\n",
            nextest_exit=7,
        )
        self.assertEqual(result.returncode, 7, result.stderr)
        self.assertIn("--no-fail-fast", args)
        self.assertIn("失败诊断", summary)
        self.assertEqual(summary.count("console_panel::filtered_edit_falls_back_to_search_and_last_deletion_to_import"), 1)
        self.assertEqual(summary.count("tests::second_failure"), 1)
        self.assertIn("409/796 tests run: 408 passed, 1 failed, 0 skipped", summary)
        self.assertEqual(summary.count("409/796 tests run:"), 1)
        self.assertIn("SKIP: 未找到内核，跳过快速切回", summary)
        for hidden in [
            "FAIL [", "33.057s", "2.299s", "xrz-app::console",
            "secret-raw-log", "secret-line-with-extra-field", "--- STDOUT", "error: test run failed",
        ]:
            self.assertNotIn(hidden, summary)

    def test_completed_suite_reports_failures_without_a_partial_count(self):
        stats = "796 tests run: 794 passed, 2 failed, 0 skipped"
        result, summary, _ = self.run_script(f"Summary [ 45.010s] {stats}\n", nextest_exit=100)
        self.assertEqual(result.returncode, 100)
        self.assertIn(stats, summary)

    def test_tee_failure_is_not_swallowed(self):
        result, summary, _ = self.run_script(
            "Summary [ 0.020s] 1 test run: 1 passed, 0 skipped\n",
            nextest_exit=0,
            tee_exit=5,
        )
        self.assertEqual(result.returncode, 5)
        self.assertIn("tee: simulated write failure", result.stderr)
        self.assertIn("- 常规测试：", summary)
        result, _, _ = self.run_script("", nextest_exit=100, tee_exit=5)
        self.assertEqual(result.returncode, 100)
        self.assertIn("tee: simulated write failure", result.stderr)


if __name__ == "__main__":
    unittest.main()
