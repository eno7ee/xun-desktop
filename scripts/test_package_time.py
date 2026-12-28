"""Test deterministic archive metadata without native packaging tools."""

import os
from pathlib import Path
import tarfile
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
import zipfile

import linux_bundle as linux
from package_time import source_epoch
import windows_zip


EPOCH = 1700000000


class ArchiveTimeTests(unittest.TestCase):
    def test_source_epoch_uses_commit_time_unless_explicitly_set(self):
        with patch.dict(os.environ, clear=True), patch("package_time.subprocess.check_output",
                                                       return_value=f"{EPOCH}\n") as git:
            self.assertEqual(source_epoch(), EPOCH)
            os.environ["SOURCE_DATE_EPOCH"] = str(EPOCH + 1)
            self.assertEqual(source_epoch(), EPOCH + 1)
            for value in ("", "-1", "0", "4294967296", "HEAD"):
                with self.subTest(value=value), self.assertRaisesRegex(ValueError, "SOURCE_DATE_EPOCH"):
                    os.environ["SOURCE_DATE_EPOCH"] = value
                    source_epoch()
            git.assert_called_once()

    def test_timestamps_do_not_change_archive_bytes_or_payload(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp) / "XUN Desktop"
            root.mkdir()
            exe = root / "XUN Desktop.exe"
            exe.write_bytes(b"unchanged payload")
            exe.chmod(0o755)
            (root / "bin").mkdir()
            (root / "bin/xun.exe").write_bytes(b"sidecar")
            for i in (1, 2):
                linux.stamp_tree(root, EPOCH + i * 60)
                self.assertEqual(exe.stat().st_mtime, EPOCH + i * 60)
                windows_zip.write_zip(root, Path(tmp) / f"{i}.zip", EPOCH)
                linux.write_tar(root, Path(tmp) / f"{i}.tar.gz", root.name, EPOCH)
                self.assertEqual(exe.stat().st_mtime, EPOCH + i * 60)
            for ext in ("zip", "tar.gz"):
                self.assertEqual((Path(tmp) / f"1.{ext}").read_bytes(), (Path(tmp) / f"2.{ext}").read_bytes())
            with tarfile.open(Path(tmp) / "1.tar.gz") as tar:
                self.assertTrue(all(i.mtime == EPOCH and i.uid == i.gid == 0 for i in tar))
                self.assertTrue(tar.getmember("XUN Desktop/XUN Desktop.exe").mode & 0o111)
            with zipfile.ZipFile(Path(tmp) / "1.zip") as z:
                self.assertEqual(z.read("XUN Desktop/XUN Desktop.exe"), exe.read_bytes())
                self.assertEqual(z.read("XUN Desktop/bin/xun.exe"), b"sidecar")
                self.assertTrue(all(i.date_time == (2023, 11, 14, 22, 13, 20) for i in z.infolist()))
