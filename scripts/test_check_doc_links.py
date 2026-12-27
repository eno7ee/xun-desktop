"""Exercise the Markdown link gate in disposable Git repositories."""

import contextlib
import io
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import check_doc_links


class DocLinkTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
        patcher = patch.dict(os.environ, self.env, clear=True)
        patcher.start()
        self.addCleanup(patcher.stop)
        self.git("init", "-q")

    def git(self, *args):
        return subprocess.check_output(
            ["git", *args], cwd=self.root, env=self.env, text=True,
        ).strip()

    def write(self, name, content):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")
        return path

    def stage(self, *names):
        self.git("add", "--", *names)

    def run_gate(self):
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            code = check_doc_links.main(["check_doc_links.py", str(self.root)])
        return code, stdout.getvalue(), stderr.getvalue()

    def test_lists_tracked_and_non_ignored_untracked_markdown(self):
        self.write("README.md", "# tracked\n")
        self.write("docs/tracked.md", "# tracked\n")
        self.stage("README.md", "docs/tracked.md")
        self.write("notes/untracked.md", "# untracked\n")
        self.write(".gitignore", "ignored/\n")
        self.write("ignored/skip.md", "[broken](missing.md)\n")
        self.assertEqual(
            set(check_doc_links.markdown_files(str(self.root))),
            {"README.md", "docs/tracked.md", "notes/untracked.md"},
        )

    def test_untracked_markdown_broken_link_fails_gate(self):
        self.write("README.md", "[ok](target.txt)\n")
        self.write("target.txt", "data\n")
        self.stage("README.md", "target.txt")
        self.write("notes/untracked.md", "[broken](missing.md)\n")
        code, _, stderr = self.run_gate()
        self.assertEqual(code, 1)
        self.assertIn("notes/untracked.md:1: missing.md", stderr)

    def test_tracked_markdown_broken_link_fails_gate(self):
        self.write("README.md", "[broken](missing.md)\n")
        self.stage("README.md")
        code, _, stderr = self.run_gate()
        self.assertEqual(code, 1)
        self.assertIn("README.md:1: missing.md", stderr)

    def test_either_root_map_covers_existing_specs(self):
        self.write("docs/specs/SPEC-product.md", "# Product\n")
        deleted = self.write("docs/specs/SPEC-old.md", "")
        self.write("CAPABILITY-MAP.md", "[product](./docs/specs/SPEC-product.md#details)\n")
        self.stage("docs", "CAPABILITY-MAP.md")
        deleted.unlink()
        self.write("docs/specs/SPEC-ci.md", "")
        self.write("CAPABILITY-MAP-ci.md", "[ci]: docs/specs/SPEC-ci.md\n\n[ci][ci]\n")
        self.write("docs/specs/notes.md", "")
        self.write("docs/specs/archive/SPEC-old.md", "")
        self.write(".gitignore", "/docs/specs/SPEC-local.md\n")
        self.write("docs/specs/SPEC-local.md", "")
        code, _, stderr = self.run_gate()
        self.assertEqual(code, 0, stderr)

    def test_unused_reference_definition_does_not_cover_spec(self):
        self.write("docs/specs/SPEC-new.md", "")
        self.write("CAPABILITY-MAP.md", "[unused]: docs/specs/SPEC-new.md\n\n"
                   "`[new][unused]`\n![image][unused]\n```\n[new][unused]\n```\n")
        self.write("CAPABILITY-MAP-ci.md", "[new][unused]\n")
        code, _, stderr = self.run_gate()
        self.assertEqual(code, 1)
        self.assertIn("[规格](docs/specs/SPEC-new.md)", stderr)

    def test_only_direct_map_links_count_and_all_gaps_are_reported(self):
        spec = "docs/specs/SPEC-new.md"
        self.write(spec, "")
        self.write("docs/specs/SPEC-other.md", "")
        self.stage("docs/specs/SPEC-other.md")
        link = f"[new]({spec})"
        self.write("CAPABILITY-MAP.md", f"{spec}\n`{link}`\n~~~\n{link}\n~~~\n!{link}\n")
        self.write("README.md", link)
        self.write("docs/CAPABILITY-MAP.md", "[new](specs/SPEC-new.md)")
        self.write("CAPABILITY-MAP-ci.md", "[old](docs/specs/SPEC-old.md)")
        code, _, stderr = self.run_gate()
        self.assertEqual(code, 1)
        self.assertIn("CAPABILITY-MAP-ci.md:1: docs/specs/SPEC-old.md", stderr)
        self.assertIn("CAPABILITY-MAP.md 或 CAPABILITY-MAP-ci.md", stderr)
        self.assertIn(f"[规格]({spec})", stderr)
        self.assertIn("[规格](docs/specs/SPEC-other.md)", stderr)

    def test_deleting_only_covering_map_leaves_untracked_spec_uncovered(self):
        self.write("docs/specs/SPEC-new.md", "")
        capability_map = self.write("CAPABILITY-MAP.md", "[new](docs/specs/SPEC-new.md)")
        self.stage("CAPABILITY-MAP.md")
        capability_map.unlink()
        code, _, stderr = self.run_gate()
        self.assertEqual(code, 1)
        self.assertIn("[规格](docs/specs/SPEC-new.md)", stderr)

    def test_ignored_and_deleted_markdown_are_skipped(self):
        self.write(".gitignore", "ignored/\n")
        self.write("ignored/broken.md", "[broken](missing.md)\n")
        self.write("deleted.md", "[broken](missing.md)\n")
        self.stage(".gitignore", "deleted.md")
        (self.root / "deleted.md").unlink()
        self.write("ok.md", "[ok](present.txt)\n")
        self.write("present.txt", "data\n")
        code, stdout, stderr = self.run_gate()
        self.assertEqual(code, 0, stderr)
        self.assertIn("全部可达", stdout)


if __name__ == "__main__":
    unittest.main()
