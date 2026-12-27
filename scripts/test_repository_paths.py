"""Keep local planning and layout files out of the repository index."""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parent.parent


class RepositoryPathTests(unittest.TestCase):
    def assert_local_paths_untracked(self, root):
        tracked = subprocess.check_output(
            ["git", "-C", str(root), "ls-files", "--cached", "-z", "--", "tasks/", ".gridlines/"],
        )
        if tracked:
            paths = os.fsdecode(tracked.rstrip(b"\0")).split("\0")
            self.fail(f"请用 git rm --cached -- <路径> 将以下文件移出索引：{paths}")

    def test_repository_index_excludes_local_paths(self):
        self.assert_local_paths_untracked(ROOT)

    def test_force_added_local_paths_fail_even_after_worktree_deletion(self):
        env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
        with patch.dict(os.environ, env, clear=True), tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            subprocess.run(["git", "init", "-q"], cwd=root, check=True)
            (root / ".gitignore").write_text("/tasks/\n/.gridlines/\n", encoding="utf-8")
            for name in ("tasks/todo.md", ".gridlines/view.json"):
                path = root / name
                path.parent.mkdir()
                path.touch()
                subprocess.run(["git", "add", "-f", "--", name], cwd=root, check=True)
                path.unlink()
            with self.assertRaisesRegex(AssertionError, "移出索引") as error:
                self.assert_local_paths_untracked(root)
            self.assertIn("tasks/todo.md", str(error.exception))
            self.assertIn(".gridlines/view.json", str(error.exception))


if __name__ == "__main__":
    unittest.main()
