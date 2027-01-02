"""Run the pinned NSH packager and summarize each Cargo profile separately."""

import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time

import check_nsh_package as checker


def build_env(source):
    env = dict(source, CARGO_TERM_COLOR="never", CARGO_TERM_VERBOSE="true")
    if source.get("FAST_BUILD") == "true":
        if (source.get("GITHUB_EVENT_NAME", "workflow_dispatch") != "workflow_dispatch"
                or source.get("XRZ_RELEASE_TAG")):
            raise ValueError("fast builds are for manual testing only")
        env.update(CARGO_PROFILE_RUNNER_LTO="off", CARGO_PROFILE_RUNNER_CODEGEN_UNITS="16",
                   CARGO_PROFILE_RUNNER_OPT_LEVEL="2", CARGO_PROFILE_RUNNER_DEBUG="0")
    return env


NSH_CRATE = re.compile(r"nsh-app-xrz-app-[0-9a-f]{8}-(?:describe|(?:linux|windows|macos)-app)")


def report(lines, cache_hit, *, standalone=False):
    fresh = rebuilt = 0
    final_start = None
    for line in lines:
        text = line.strip()
        if text.startswith("Fresh "):
            fresh += 1
            continue
        if text.startswith("Compiling "):
            rebuilt += 1
            crate = text.split()[1]
            if (crate == "xrz-app" if standalone else NSH_CRATE.fullmatch(crate)):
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


def install_embedded_runner(platform, out, ui, env):
    config = checker.load_config("nsh.json")
    name = config["name"]
    if platform == "windows":
        dest = out / name / f"{checker.windows_stem(name)}.exe"
        resources = dest.parent / "nsh"
        binary = "xrz-app.exe"
    else:
        contents = out / f"{name}.app" / "Contents"
        dest = contents / "MacOS" / checker.executable_name(name)
        resources = contents / "Resources" / "nsh"
        binary = "xrz-app"
    checker.require(dest, "NSH executable")
    checker.check_app_json(resources, config, macos=platform == "macos")
    package(["nsh", "-v", "build", "--release", "--out", ui], env)
    source = checker.require(ui / "bundle.js", "TSX source bundle")
    policy = checker.require(ui / "capabilities.json", "TSX capabilities")
    if policy.read_bytes() != (resources / "capabilities.json").read_bytes():
        raise checker.CheckError("embedded capabilities differ from NSH package")
    target = Path(env.get("CARGO_TARGET_DIR", "target")).resolve()
    package(["cargo", "build", "--locked", "--profile", "runner", "--target-dir", target,
             "-p", "xrz-app", "--bin", "xrz-app", "--features", "embedded-ui"],
            dict(env, XRZ_UI_SOURCE=str(source.resolve()), XRZ_UI_POLICY=str(policy.resolve())))
    runner = target / "runner" / binary
    checker.check_embedded_ui(runner, ui)
    with tempfile.TemporaryDirectory(dir=dest.parent) as staging:
        replacement = Path(staging) / dest.name
        shutil.copy(runner, replacement)
        replacement.replace(dest)


def package(command, env):
    with subprocess.Popen(command, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                          text=True, encoding="utf-8", errors="replace") as process:
        for message in report(process.stdout, env.get("CACHE_HIT") or "false", standalone=command[0] == "cargo"):
            print(message, flush=True)
            if summary := env.get("GITHUB_STEP_SUMMARY"):
                with open(summary, "a", encoding="utf-8") as output:
                    print(f"- {message}", file=output)
    if process.returncode:
        raise SystemExit(process.returncode)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("platform", choices=["linux", "windows", "macos"])
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    env = build_env(os.environ)
    command = ["nsh", "-v", "package", "--target", args.platform, "--out", args.out.resolve()]
    package(command, env)
    if args.platform in ("windows", "macos"):
        install_embedded_runner(args.platform, args.out, Path(".nsh/desktop-ui"), env)
    if env.get("FAST_BUILD") == "true":
        (args.out / "FAST-BUILD.txt").write_text(
            "仅供开发测试，未签名、未公证，禁止发布。Fast development build only.\n", encoding="utf-8")


if __name__ == "__main__":
    main()
