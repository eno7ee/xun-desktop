"""Keep a manual probe's kernel bounded even if the probe itself is killed."""
import os
import select
import signal
import subprocess
import sys
import time
from contextlib import contextmanager


@contextmanager
def supervised(command, log, *, lifetime=90, grace=8):
    with open(log, "w") as output:
        guard = subprocess.Popen(
            [sys.executable, "-B", __file__, str(lifetime), str(grace), *command],
            stdin=subprocess.PIPE, stdout=output, stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        try:
            yield guard
        finally:
            guard.stdin.close()
            if guard.wait(timeout=grace + 5):
                raise RuntimeError(f"probe supervisor failed; see {log}")


def supervise(command, lifetime, grace):
    # An inherited SIG_IGN would allow automatic reaping and PID reuse.
    signal.signal(signal.SIGCHLD, signal.SIG_DFL)
    child = subprocess.Popen(command, stdin=subprocess.DEVNULL, start_new_session=True)
    try:
        # Only the probe holds the write end. EOF covers even SIGKILL of the probe.
        if not select.select([sys.stdin], [], [], lifetime)[0]:
            raise TimeoutError("probe lifetime exceeded")
    finally:
        try:
            os.killpg(child.pid, signal.SIGTERM)
            deadline = time.monotonic() + grace
            # Keep the leader unreaped until the final group signal to prevent PID reuse.
            while not os.waitid(os.P_PID, child.pid, os.WEXITED | os.WNOHANG | os.WNOWAIT):
                if time.monotonic() >= deadline:
                    raise TimeoutError("kernel ignored termination")
                time.sleep(0.025)
        finally:
            try:
                os.killpg(child.pid, signal.SIGKILL)
            finally:
                status = child.wait()
    if status not in (0, -signal.SIGTERM):
        raise RuntimeError(f"kernel exited with status {status}")


if __name__ == "__main__":
    supervise(sys.argv[3:], float(sys.argv[1]), float(sys.argv[2]))
