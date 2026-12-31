import os
from pathlib import Path
import sys
import tempfile
import time
import unittest

from probe_process import supervised


@unittest.skipUnless(sys.platform == "linux", "Linux process group checks")
class ProbeProcessTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.log = Path(directory.name) / "kernel.log"

    def kernel(self, *, lifetime=5, ignore_term=False):
        setup = "signal.signal(signal.SIGTERM, signal.SIG_IGN);" if ignore_term else ""
        code = f"import signal,os,time;{setup}print(os.getpid(),flush=True);time.sleep(8)"
        return supervised([sys.executable, "-c", code], self.log,
                          lifetime=lifetime, grace=0.3)

    def ready(self):
        deadline = time.monotonic() + 3
        while time.monotonic() < deadline:
            value = self.log.read_text().strip()
            if value.isdecimal():
                return int(value)
            time.sleep(0.01)
        self.fail(self.log.read_text())

    def assert_stopped(self, pid):
        with self.assertRaises(ProcessLookupError):
            os.killpg(pid, 0)

    def test_normal(self):
        with self.kernel():
            pid = self.ready()
        self.assert_stopped(pid)

    def test_desktop_exit_is_observed_without_disposing_the_guard(self):
        with supervised([sys.executable, "-c", "import os;print(os.getpid())"], self.log,
                        lifetime=5, watch_exit=True) as guard:
            self.assertEqual(guard.wait(timeout=3), 0)
            self.assert_stopped(self.ready())

    def test_desktop_signalled_or_nonzero_exit_fails(self):
        for command in ("raise SystemExit(2)", "import os,signal;os.kill(os.getpid(),signal.SIGTERM)"):
            with self.subTest(command=command), self.assertRaises(RuntimeError):
                with supervised([sys.executable, "-c", command], self.log,
                                lifetime=5, watch_exit=True) as guard:
                    self.assertNotEqual(guard.wait(timeout=3), 0)

    def test_missing_kernel_is_reported(self):
        with self.assertRaises(RuntimeError):
            with supervised([self.log.parent / "missing"], self.log):
                pass

    def test_second_log_open_fails(self):
        with self.assertRaises(FileNotFoundError):
            with self.kernel():
                pid = self.ready()
                with supervised(["unused"], self.log.parent / "missing" / "log"):
                    self.fail("unexpected launch")
        self.assert_stopped(pid)

    def test_interrupt_and_failure(self):
        for error in (KeyboardInterrupt, ValueError):
            with self.assertRaises(error):
                with self.kernel():
                    pid = self.ready()
                    raise error()
            self.assert_stopped(pid)

    def test_independent_deadline(self):
        with self.assertRaises(RuntimeError):
            with self.kernel(lifetime=1) as guard:
                pid = self.ready()
                self.assertNotEqual(guard.wait(timeout=4), 0)
                self.assert_stopped(pid)

    def test_forced_stop_is_reported(self):
        with self.assertRaises(RuntimeError):
            with self.kernel(ignore_term=True):
                pid = self.ready()
        self.assert_stopped(pid)
