"""Run the pinned NSH packager and summarize each Cargo profile separately."""

import argparse
import os
from pathlib import Path
import re
import subprocess
import time


def build_env(source):
    env = dict(source, CARGO_TERM_COLOR="never", CARGO_TERM_VERBOSE="true")
    if source.get("FAST_BUILD") == "true":
        if (source.get("GITHUB_EVENT_NAME", "workflow_dispatch") != "workflow_dispatch"
                or source.get("XRZ_RELEASE_TAG")):
            raise ValueError("fast builds are for manual testing only")
        env.update(CARGO_PROFILE_RUNNER_LTO="off", CARGO_PROFILE_RUNNER_CODEGEN_UNITS="16",
                   CARGO_PROFILE_RUNNER_OPT_LEVEL="2", CARGO_PROFILE_RUNNER_DEBUG="0")
    return env


def report(lines, cache_hit):
    fresh = rebuilt = 0
    final_start = None
    for line in lines:
        text = line.strip()
        if text.startswith("Fresh "):
            fresh += 1
            continue
        if text.startswith("Compiling "):
            rebuilt += 1
            if text.startswith(("Compiling nsh-app-xrz-app-describe ", "Compiling nsh-app-xrz-app-rust-")):
                final_start = time.monotonic()
            continue
        if text.startswith(("Running `", "Dirty ")):
            continue
        print(line, end="", flush=True)
        match = re.match(r"Finished `(describe|runner)` profile .* in (.+)$", text)
        if match:
            final = "-" if final_start is None else f"{time.monotonic() - final_start:.1f}s"
            yield (f"NSH {match[1]}: cache exact={cache_hit}, Fresh={fresh}, "
                   f"Compiling={rebuilt}, total={match[2]}, final crate to finish={final}")
            fresh = rebuilt = 0
            final_start = None


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("platform", choices=["linux", "windows", "macos"])
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    env = build_env(os.environ)
    command = ["nsh", "-v", "package", "--target", args.platform, "--out", args.out]
    with subprocess.Popen(command, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                          text=True, encoding="utf-8", errors="replace") as process:
        for message in report(process.stdout, env.get("CACHE_HIT") or "false"):
            print(message, flush=True)
            if summary := env.get("GITHUB_STEP_SUMMARY"):
                with open(summary, "a", encoding="utf-8") as output:
                    print(f"- {message}", file=output)
    if process.returncode:
        raise SystemExit(process.returncode)
    if env.get("FAST_BUILD") == "true":
        (args.out / "FAST-BUILD.txt").write_text(
            "仅供开发测试，未签名、未公证，禁止发布。Fast development build only.\n", encoding="utf-8")


if __name__ == "__main__":
    main()
