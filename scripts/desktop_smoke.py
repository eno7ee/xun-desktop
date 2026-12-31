"""Exercise the current Linux fast package once in a private X11 session."""

import argparse
from contextlib import ExitStack, suppress
import hashlib
import json
import os
from pathlib import Path
import secrets
import signal
import struct
import subprocess
import tarfile
import tempfile
import time

from probe_process import supervised


ROOT = Path(__file__).resolve().parents[1]
SCREENSHOT_BUDGET = 5 * 1024 * 1024


def unpack(bundle, work, version):
    stem = f"xun-desktop-{version}-linux-x86_64"
    archive = bundle / (stem + ".tar.gz")
    if not (bundle / "FAST-BUILD.txt").is_file():
        raise ValueError("expected a fast build")
    with archive.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    if f"{digest}  {archive.name}" not in (bundle / "SHA256SUMS-linux.txt").read_text().splitlines():
        raise ValueError("archive checksum mismatch")
    with tarfile.open(archive) as package:
        package.extractall(work / "package", filter="data")
    return work / "package" / stem / "AppRun", digest


def environment(work):
    return {
        "PATH": "/usr/bin:/bin", "LANG": "C.UTF-8", "HOME": str(work),
        "XDG_RUNTIME_DIR": str(work), "TMPDIR": str(work),
        "XUN_DESKTOP_DATA_DIR": str(work / "data"), "GSETTINGS_BACKEND": "memory",
        "XAUTHORITY": str(work / ".Xauthority"), "GDK_BACKEND": "x11",
        "GSK_RENDERER": "cairo", "GTK_A11Y": "none", "GDK_SCALE": "1",
    }


def wait_for(check, timeout=5):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if value := check():
            return value
        time.sleep(0.05)
    raise TimeoutError("desktop condition not met")


def desktop(work, out, launcher, report):
    env = environment(work)
    start = time.monotonic()

    def stage(name):
        report["stage"] = name
        report["timeline_ms"][name] = round((time.monotonic() - start) * 1000)

    def run(*command, text=None, optional=False):
        result = subprocess.run(command, env=env, cwd=work, timeout=2, text=True, input=text,
                                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, check=not optional)
        return result.stdout.strip() if result.returncode == 0 else ""

    def launch(*command, watch_exit=False):
        log = work / (Path(command[0]).name + ".log")
        guard = stack.enter_context(supervised(command, log, lifetime=35, grace=2,
                                               env=env, cwd=work, watch_exit=watch_exit))
        return guard, log

    def window(title):
        if app.poll() is not None:
            raise RuntimeError("application exited before quit")
        return run("xdotool", "search", "--onlyvisible", "--name", title, optional=True).splitlines()

    def capture(title, name):
        ids = window(title)
        if len(ids) != 1 or run("xdotool", "getactivewindow", optional=True) != ids[0]:
            return None
        path = work / f"{name}.png"
        run("scrot", "-z", "-o", "-u", path.name)
        data = path.read_bytes()
        width, height = struct.unpack(">II", data[16:24])
        # A mapped GTK surface can still contain just a flat background.
        if width < (560 if name == "main" else 960) or height < 720 or len(data) < 10_000:
            return None
        (out / path.name).write_bytes(data)
        report["windows"][name] = {"width": width, "height": height, "bytes": len(data)}
        return ids[0]

    with ExitStack() as stack:
        stage("display")
        cookie = secrets.token_hex(16)
        run("xauth", "-q", "source", "-", text=f"add :0 . {cookie}\n")
        _, xlog = launch("Xvfb", "-displayfd", "1", "-auth", env["XAUTHORITY"], "-nolisten", "tcp",
                         "-screen", "0", "1440x1000x24", "-noreset")
        number = wait_for(lambda: next((s for s in xlog.read_text().splitlines() if s.isdecimal()), None))
        env["DISPLAY"] = ":" + number
        run("xauth", "-q", "source", "-", text=f"add :{number} . {cookie}\n")
        stage("session")
        # Keep desktop portals and other host session services out of this bus.
        bus_config = work / "session.conf"
        bus_config.write_text(
            '<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen>'
            '<auth>EXTERNAL</auth><policy context="default"><allow own="*"/>'
            '<allow send_destination="*"/><allow receive_sender="*"/></policy></busconfig>')
        _, buslog = launch("dbus-daemon", f"--config-file={bus_config}", "--nofork", "--print-address=1")
        env["DBUS_SESSION_BUS_ADDRESS"] = wait_for(
            lambda: next((s for s in buslog.read_text().splitlines() if s.startswith("unix:")), None))
        launch("openbox", "--sm-disable")
        wait_for(lambda: run("xdotool", "get_desktop", optional=True))
        stage("launch")
        app, app_log = launch(launcher, watch_exit=True)
        try:
            main = wait_for(lambda: capture("^XUN Desktop — 已停止$", "main"), timeout=8)
            stage("open_settings")
            run("xdotool", "key", "ctrl+comma")
            settings = wait_for(lambda: capture("^设置$", "settings"))
            if main == settings or run("xdotool", "getwindowpid", main) != run(
                    "xdotool", "getwindowpid", settings):
                raise RuntimeError("unexpected settings window")
            stage("close_settings")
            run("xdotool", "key", "alt+F4")
            wait_for(lambda: not window("^设置$") and run("xdotool", "getactivewindow", optional=True) == main)
            stage("quit")
            if app.poll() is not None:
                raise RuntimeError("application closed with settings")
            run("xdotool", "key", "ctrl+q")
            if app.wait(timeout=5):
                raise RuntimeError("unclean exit")
            if b"panicked at " in app_log.read_bytes():
                raise RuntimeError("application panic")
            stage("cleanup")
        except Exception:
            with suppress(OSError, subprocess.SubprocessError):
                run("scrot", "-z", "failure.png")
                (out / "failure.png").write_bytes((work / "failure.png").read_bytes())
            raise


def smoke(bundle, out):
    out.mkdir(mode=0o700, parents=True, exist_ok=False)
    start = time.monotonic()
    version = json.loads((ROOT / "nsh.json").read_text())["version"]
    report = {"version": version, "stage": "unpack", "timeline_ms": {}, "windows": {}, "passed": False}
    try:
        with tempfile.TemporaryDirectory(prefix="xun-gui-") as tmp:
            work = Path(tmp).resolve()
            launcher, report["archive_sha256"] = unpack(bundle, work, version)
            report["unpack_ms"] = round((time.monotonic() - start) * 1000)
            desktop(work, out, launcher, report)
        report.update(passed=True, stage="done")
    except (Exception, KeyboardInterrupt) as error:
        report["error"] = type(error).__name__
    finally:
        report["total_ms"] = round((time.monotonic() - start) * 1000)
        report["png_bytes"] = sum(p.stat().st_size for p in out.glob("*.png"))
        within_budget = report["total_ms"] <= 15_000 and report["png_bytes"] <= SCREENSHOT_BUDGET
        report["within_budget"] = within_budget if report["passed"] else None
        (out / "report.json").write_text(json.dumps(report, indent=2) + "\n")
        status = "passed" if report["passed"] else f"failed at {report['stage']} ({report.get('error', 'interrupted')})"
        message = (f"Linux GUI: {status}, {report['total_ms']} ms, "
                   f"PNG {report['png_bytes']} bytes, within budget: {report['within_budget']}")
        print(message)
        if summary := os.getenv("GITHUB_STEP_SUMMARY"):
            with open(summary, "a", encoding="utf-8") as stream:
                print(f"- {message}", file=stream)
    return report["passed"]


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    raise SystemExit(0 if smoke(args.bundle.resolve(), args.out.resolve()) else 1)
