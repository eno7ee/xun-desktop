#!/usr/bin/env python3
"""Check the pinned XUN transparent proxy configuration contract offline.

Usage: python3 scripts/check_transparent_proxy.py
Only validates temporary configurations; does not test traffic capture.
"""

import json
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent.parent
KERNEL = ROOT / "bin/xun"
UDP_REASON = 'transparent UDP requires tproxy "tproxy"'


def cases():
    for mode in ("redirect", "tproxy"):
        for network in ("tcp", "udp", "tcp,udp"):
            settings = {"network": network, "followRedirect": True, "tproxy": mode}
            reason = UDP_REASON if mode == "redirect" and "udp" in network else None
            yield f"{mode} {network}", {"settings": settings}, reason

    yield "missing mode", {"settings": {"followRedirect": True}}, (
        'followRedirect requires tproxy "redirect" or "tproxy"'
    )
    yield "invalid mode", {"settings": {"followRedirect": True, "tproxy": "invalid"}}, (
        "unknown variant `invalid`, expected one of `off`, `redirect`, `tproxy`"
    )
    yield "invalid followRedirect", {"settings": {"followRedirect": "invalid"}}, (
        'invalid type: string "invalid", expected a boolean'
    )
    yield "misplaced sockopt.tproxy", {
        "settings": {"followRedirect": True},
        "streamSettings": {"sockopt": {"tproxy": "tproxy"}},
    }, "unknown field `tproxy`, expected `v6only`"
    for protocol in ("tun", "transparent"):
        yield protocol, {"protocol": protocol}, f'unsupported inbound protocol "{protocol}"'


def run_kernel(*args):
    return subprocess.run(
        [KERNEL, *args], capture_output=True, text=True, timeout=10, check=False
    )


def matches(verdict, reason):
    if not isinstance(verdict, dict):
        return False
    if reason is None:
        return (
            verdict.get("valid") is True
            and verdict.get("inbounds") == 1
            and verdict.get("outbounds") == 1
        )
    issues = verdict.get("issues")
    return (
        verdict.get("valid") is False
        and isinstance(issues, list)
        and len(issues) == 1
        and isinstance(issues[0], dict)
        and isinstance(issues[0].get("message"), str)
        and reason in issues[0]["message"]
    )


def main():
    expected = "xun " + (ROOT / "KERNEL_VERSION").read_text().strip()
    version = run_kernel("--version")
    if version.returncode != 0 or version.stdout.strip() != expected:
        print(f"Expected {expected}, got {version.stdout!r} {version.stderr!r}", file=sys.stderr)
        return 1

    print(f"{expected}: offline configuration validation only")
    failures = 0
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / "config.json"
        for name, fields, reason in cases():
            inbound = {
                "listen": "127.0.0.1",
                "port": 1080,
                "protocol": "dokodemo-door",
                "settings": {},
                **fields,
            }
            config = {"inbounds": [inbound], "outbounds": [{"protocol": "freedom"}]}
            path.write_text(json.dumps(config), encoding="utf-8")
            result = run_kernel("validate", "--json", "-c", path)
            try:
                verdict = json.loads(result.stdout)
            except json.JSONDecodeError:
                verdict = None
            expected_code = 0 if reason is None else 1
            if result.returncode == expected_code and matches(verdict, reason):
                print(f"PASS {name}: {reason or 'accepted'}")
            else:
                failures += 1
                print(
                    f"FAIL {name}: expected {reason or 'acceptance'}, "
                    f"got exit {result.returncode}: {result.stdout!r} {result.stderr!r}",
                    file=sys.stderr,
                )
    return 1 if failures else 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, subprocess.TimeoutExpired) as error:
        sys.exit(f"XUN check failed: {error}")
