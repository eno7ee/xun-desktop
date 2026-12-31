"""Offline contract checks for the lightweight Linux desktop smoke."""

from pathlib import Path
import re
import unittest


WORKFLOW = Path(__file__).resolve().parents[1] / ".github/workflows/ci.yml"
GUI = {"xvfb", "xauth", "xdotool", "scrot", "openbox", "dbus-daemon"}
SMOKE = ('python3 -B scripts/desktop_smoke.py --bundle .nsh/linux-fast '
         '--out "$evidence"')


class DesktopWorkflowTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.workflow = WORKFLOW.read_text(encoding="utf-8")
        jobs = cls.workflow.split("\njobs:\n", 1)[1]
        cls.jobs = dict(re.findall(r"(?ms)^  ([\w-]+):\n(.*?)(?=^  [\w-]+:|\Z)", jobs))
        cls.bundle = cls.jobs["linux-bundle"]
        cls.steps = re.split(r"(?m)^      - ", cls.bundle.split("\n    steps:\n", 1)[1])[1:]
        cls.dependency = next(s for s in cls.steps if "sudo apt-get install" in s)
        cls.smoke = next(s for s in cls.steps if "scripts/desktop_smoke.py" in s)
        cls.upload = next(s for s in cls.steps if "actions/upload-artifact@" in s
                          and "desktop-smoke-evidence-linux-x86_64" in s)

    def test_only_existing_linux_bundle_job_and_inputs(self):
        self.assertEqual(set(self.jobs), {"linux", "windows", "linux-bundle", "windows-bundle",
                                          "macos", "publish", "publish-preview"})
        inputs = self.workflow.split("    inputs:\n", 1)[1].split("\n\n", 1)[0]
        self.assertEqual(re.findall(r"(?m)^      ([\w-]+):", inputs),
                         ["fast", "linux", "windows", "windows_test", "macos"])
        self.assertEqual(sum("sh scripts/ci-local.sh linux-bundle" in s for s in self.steps), 1)

    def test_gui_packages_are_manual_fast_x86_64_only(self):
        self.assertIn("FAST_BUILD: ${{ github.event_name == 'workflow_dispatch' && inputs.fast }}", self.workflow)
        condition = re.search(r"(?m)^          DESKTOP_SMOKE: (.+)$", self.dependency).group(1)
        self.assertEqual(condition, "${{ matrix.arch == 'x86_64' && env.FAST_BUILD == 'true' }}")
        guard = re.search(r'if \[ "\$DESKTOP_SMOKE" = true \]; then\n\s*packages\+=\(([^)]*)\)',
                          self.dependency)
        self.assertIsNotNone(guard)
        self.assertEqual(set(guard.group(1).split()), GUI)

    def test_smoke_and_failure_evidence_run_after_bundle(self):
        bundle = next(i for i, s in enumerate(self.steps) if "sh scripts/ci-local.sh linux-bundle" in s)
        smoke = self.steps.index(self.smoke)
        upload = self.steps.index(self.upload)
        self.assertLess(bundle, smoke)
        self.assertLess(smoke, upload)
        self.assertEqual(sum("scripts/desktop_smoke.py" in s for s in self.steps), 1)
        self.assertIn('mktemp -d "$RUNNER_TEMP/desktop.', self.smoke)
        self.assertIn('echo "evidence=$evidence" >> "$GITHUB_OUTPUT"', self.smoke)
        self.assertIn(f"\n          {SMOKE}\n", self.smoke)
        self.assertIn("\n        if: matrix.arch == 'x86_64' && env.FAST_BUILD == 'true'\n", self.smoke)
        self.assertNotIn("env:", self.smoke)
        self.assertNotIn("continue-on-error:", self.smoke)
        self.assertRegex(self.upload, r"uses: actions/upload-artifact@[0-9a-f]{40} #")
        condition = " ".join(self.upload.split("if: >-", 1)[1].split("uses:", 1)[0].split())
        self.assertEqual(condition, "!cancelled() && steps.desktop-smoke.outputs.evidence != '' && "
                                    "(steps.desktop-smoke.outcome == 'success' || "
                                    "steps.desktop-smoke.outcome == 'failure')")

    def test_evidence_contains_report_and_screenshots_for_three_days_without_token(self):
        paths = self.upload.split("path: |\n", 1)[1].split("          retention-days:", 1)[0]
        self.assertEqual([p.strip() for p in paths.splitlines()],
                         ["${{ steps.desktop-smoke.outputs.evidence }}/*.png",
                          "${{ steps.desktop-smoke.outputs.evidence }}/report.json"])
        self.assertRegex(self.upload, r"(?m)^          retention-days: 3$")
        self.assertNotRegex(self.smoke + "\n" + self.upload,
                            r"(?i)secrets\.|github\.token|\b[A-Z_]*TOKEN\b|^\s+env:")


if __name__ == "__main__":
    unittest.main()
