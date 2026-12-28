"""Exercise the checked-in hook in a disposable Git repository."""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest


HOOK = Path(__file__).resolve().parents[1] / ".githooks/pre-push"


class PushScopeTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.repo = Path(temp.name)
        self.env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
        self.git("init", "-q")
        (self.repo / "scripts").mkdir()
        (self.repo / "scripts/ci-local.sh").write_text('echo "$1"\n')
        self.first = self.commit("README.md")

    def git(self, *args):
        return subprocess.check_output(
            ["git", "-c", "user.name=CI", "-c", "user.email=ci@example.invalid",
             "-c", "commit.gpgSign=false", "-c", "core.hooksPath=/dev/null", *args],
            cwd=self.repo, env=self.env, text=True,
        ).strip()

    def commit(self, filename):
        path = self.repo / filename
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("a") as stream:
            stream.write("change\n")
        self.git("add", ".")
        self.git("commit", "-qm", "fixture")
        return self.git("rev-parse", "HEAD")

    def run_hook(self, tip, base, ref="refs/heads/main"):
        return subprocess.run(
            ["sh", str(HOOK)], cwd=self.repo, env=self.env, text=True,
            input=f"HEAD {tip} {ref} {base}\n", capture_output=True,
        )

    def test_selects_by_changed_files_and_keeps_full_fallback(self):
        docs = self.commit("docs/example.md")
        self.assertEqual(self.run_hook(docs, self.first).stdout.strip(), "docs")
        code = self.commit("crates/xrz-app/src/lib.rs")
        self.assertEqual(self.run_hook(code, docs).stdout.strip(), "push")
        self.assertEqual(self.run_hook(code, "0" * 40).stdout.strip(), "all")
        self.assertEqual(self.run_hook(code, docs, "refs/tags/v1.0.0").stdout.strip(), "all")
        resource = self.commit("crates/xrz-app/assets/icon.png")
        self.assertEqual(self.run_hook(resource, code).stdout.strip(), "all")

    def test_kernel_version_and_release_scripts_require_all(self):
        base = self.commit("scripts/check_doc_links.py")
        self.assertEqual(self.run_hook(base, self.first).stdout.strip(), "push")
        for path in [
            "KERNEL_VERSION",
            "scripts/release.py",
            "scripts/candidate.py",
            "scripts/package_time.py",
            "scripts/windows_zip.py",
            "scripts/linux_bundle.py",
            "scripts/geo_assets.py",
            "resources/geo/geosite.dat",
            "resources/geo/NOTICE.txt",
            "scripts/macos_bundle.py",
            "scripts/macos-check.sh",
            "scripts/macos-archive.sh",
            "scripts/nsh_package.py",
            "scripts/check_nsh_package.py",
            "scripts/check_windows_resources.py",
            "scripts/prepare_misans.py",
            "scripts/fetch-kernel.sh",
        ]:
            with self.subTest(path=path):
                tip = self.commit(path)
                self.assertEqual(self.run_hook(tip, base).stdout.strip(), "all")
                base = tip

    def test_wrong_checkout_and_dirty_tree_do_not_pass(self):
        code = self.commit("lib.rs")
        self.assertNotEqual(self.run_hook(self.first, code).returncode, 0)
        (self.repo / "lib.rs").write_text("dirty\n")
        self.assertNotEqual(self.run_hook(code, self.first).returncode, 0)
