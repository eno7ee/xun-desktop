"""Bound each probe's process group even if the probe itself is killed."""
import os
import select
import signal
import subprocess
import sys
import time
from contextlib import contextmanager


@contextmanager
def supervised(command, log, *, lifetime=90, grace=8, env=None, cwd=None, watch_exit=False):
    with open(log, "w") as output:
        guard = subprocess.Popen(
            [sys.executable, "-B", os.path.abspath(__file__), str(lifetime), str(grace),
             str(int(watch_exit)), *command],
            stdin=subprocess.PIPE, stdout=output, stderr=subprocess.STDOUT,
            start_new_session=True, env=env, cwd=cwd,
        )
        try:
            yield guard
        finally:
            guard.stdin.close()
            if guard.wait(timeout=grace + 5):
                raise RuntimeError(f"probe supervisor failed; see {log}")


def supervise(command, lifetime, grace, watch_exit):
    # An inherited SIG_IGN would allow automatic reaping and PID reuse.
    signal.signal(signal.SIGCHLD, signal.SIG_DFL)
    child = subprocess.Popen(command, stdin=subprocess.DEVNULL, start_new_session=True)
    try:
        # Only the probe holds the write end. EOF covers even SIGKILL of the probe.
        if watch_exit:
            with os.fdopen(os.pidfd_open(child.pid), "rb", buffering=0) as pidfd:
                ready = select.select([sys.stdin, pidfd], [], [], lifetime)[0]
                if pidfd in ready:
                    status = os.waitid(os.P_PID, child.pid, os.WEXITED | os.WNOWAIT)
                    if status.si_code != os.CLD_EXITED or status.si_status:
                        raise RuntimeError("application did not exit cleanly")
        else:
            ready = select.select([sys.stdin], [], [], lifetime)[0]
        if not ready:
            raise TimeoutError("probe lifetime exceeded")
    finally:
        try:
            os.killpg(child.pid, signal.SIGTERM)
            deadline = time.monotonic() + grace
            # Keep the leader unreaped until the final group signal to prevent PID reuse.
            while not os.waitid(os.P_PID, child.pid, os.WEXITED | os.WNOHANG | os.WNOWAIT):
                if time.monotonic() >= deadline:
                    raise TimeoutError("process ignored termination")
                time.sleep(0.025)
        finally:
            try:
                os.killpg(child.pid, signal.SIGKILL)
            finally:
                status = child.wait()
    if status not in (0, -signal.SIGTERM):
        raise RuntimeError(f"process exited with status {status}")


if __name__ == "__main__":
    supervise(sys.argv[4:], float(sys.argv[1]), float(sys.argv[2]), bool(int(sys.argv[3])))
