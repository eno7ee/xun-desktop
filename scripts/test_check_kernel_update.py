import unittest

from check_kernel_update import check


def release(version, **flags):
    assets = [
        {"name": f"xun-{version}-{platform}{suffix}", "state": "uploaded", "size": 1}
        for platform in ("linux-x86_64", "linux-aarch64", "windows-x86_64.exe", "macos-aarch64")
        for suffix in ("", ".sha256")
    ]
    return dict(tag_name=f"v{version}", assets=assets, draft=False, prerelease=False) | flags


class KernelUpdateTests(unittest.TestCase):
    def test_stable_only(self):
        releases = [release("0.5.0"), release("0.6.0-rc.1"), release("0.7.0", draft=True),
                    release("0.8.0", prerelease=True), release("nightly")]
        self.assertEqual(check("0.5.0", releases)[0], 0)

    def test_highest_numeric_version(self):
        code, message = check("0.9.0", [release("0.10.0"), release("0.9.0")])
        self.assertEqual(code, 2)
        self.assertIn("/releases/tag/v0.10.0", message)

    def test_incomplete_latest_never_falls_back_to_old_release(self):
        for index in range(8):
            latest = release("0.6.0")
            asset = latest["assets"][index]
            asset["size"] = 0
            with self.assertRaises(ValueError) as error:
                check("0.5.0", [release("0.5.0"), latest])
            self.assertIn(asset["name"], str(error.exception))

    def test_unverified_or_ahead_is_not_current(self):
        for pinned, releases in [("0.5.0", []), ("0.6.0", [release("0.5.0")]),
                                 ("0.5", [release("0.5.0")])]:
            with self.assertRaises(ValueError):
                check(pinned, releases)
