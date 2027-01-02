"""Fetch one complete main candidate for repeated verification, without publishing."""

import argparse
from datetime import datetime, timedelta, timezone
import json
from pathlib import Path
import re
import shutil
import stat
import subprocess
import tempfile
import zipfile

import release

REPO = "eno7ee/xun-desktop"
REPO_ID = 1513478049
API = f"repos/{REPO}"
WINDOWS = "windows（release 产物 + bundle）"
MACOS = "macos（bin 构建 + bundle，按需）"
PUBLISH_JOBS = {"汇总校验并发布", "校验并发布 Windows 未签名预览版"}
PLATFORMS = {"windows", "macos", *("linux-" + arch for arch in release.LINUX_ARCHES)}
JOBS = {
    "快门（lint + test + wasm）", "windows（测试，门禁）", WINDOWS, MACOS, *PUBLISH_JOBS,
    *(f"linux {arch}（DEB + RPM + AppImage + tar.gz）" for arch in release.LINUX_ARCHES),
}


def api(path):
    return json.loads(subprocess.check_output(["gh", "api", "--hostname", "github.com", API + path], timeout=30))


def check(condition, message):
    if not condition:
        raise ValueError(message)


def main_sha():
    return api("/git/ref/heads/main")["object"]["sha"]


def checkout_sha():
    status = subprocess.check_output(["git", "status", "--porcelain"], cwd=release.ROOT)
    check(not status, "candidate verification requires a clean checkout")
    return subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=release.ROOT, text=True).strip()


def inspect_run(run_id, sha, *, capacity=False):
    base = f"/actions/runs/{run_id}"
    run = api(base)
    for repo in (run["repository"], run["head_repository"]):
        check(repo["id"] == REPO_ID and repo["full_name"] == REPO, "unexpected repository")
    check(run["id"] == run_id and run["head_branch"] == "main" and run["head_sha"] == sha
          and run["event"] == "workflow_dispatch" and run["path"] == ".github/workflows/ci.yml"
          and run["run_attempt"] == 1 and run["status"] == "completed", "unexpected run source or attempt")
    check(run["conclusion"] == ("failure" if capacity else "success"), "unexpected run conclusion")
    age = datetime.now(timezone.utc) - datetime.fromisoformat(run["created_at"])
    check(timedelta() <= age < timedelta(hours=24), "run outside 24-hour window")
    check(main_sha() == sha, "run does not match current main")
    result = api(base + "/attempts/1/jobs")
    jobs = {j["name"]: j for j in result["jobs"]}
    check(result["total_count"] == len(result["jobs"]) == len(JOBS) and jobs.keys() == JOBS,
          "incomplete or ambiguous job list")
    for name, job in jobs.items():
        expected = "skipped" if name in PUBLISH_JOBS else "success"
        if capacity and name == MACOS:
            expected = "cancelled"
        check(job["run_id"] == run_id and job["run_attempt"] == 1 and job["head_sha"] == sha
              and job["status"] == "completed" and job["conclusion"] == expected, f"unexpected job: {name}")
    if capacity:
        mac = jobs[MACOS]
        check(mac["labels"] == ["macos-latest"] and mac["runner_id"] == 0 and mac["steps"] == [],
              "macOS runner started or unknown runner")
        messages = [a["message"] for a in api(f"/check-runs/{int(mac['id'])}/annotations")]
        check(any("not acquired by Runner of type hosted" in m for m in messages)
              and any("capacity constraints" in m and "macOS arm64" in m for m in messages),
              "no confirmed macOS ARM64 capacity incident")
        return mac["id"]
    for name, required in (
        (WINDOWS, {"代码签名（配置了证书时）", "重建归档并核对最终产物"}),
        (MACOS, {"代码签名（配置了证书时）", "压缩、公证与装订（配置了公证凭据时）", "打包产物与状态说明"}),
    ):
        passed = {step["name"] for step in jobs[name]["steps"] if step["conclusion"] == "success"}
        check(required <= passed, f"missing signing or archive checks: {name}")


def inventory(run_id, sha):
    data = api(f"/actions/runs/{run_id}/artifacts")
    items = data["artifacts"]
    check(data["total_count"] == len(items) == len(PLATFORMS)
          and {a["name"] for a in items} == {"xun-desktop-" + p for p in PLATFORMS}
          and len({a["id"] for a in items}) == len(items), "expected four distinct platform artifacts")
    result = {}
    for item in items:
        origin = item["workflow_run"]
        check(origin["repository_id"] == origin["head_repository_id"] == REPO_ID
              and origin["id"] == run_id and origin["head_sha"] == sha and origin["head_branch"] == "main"
              and item["expired"] is False and 0 < item["size_in_bytes"] <= 512 * 1024**2
              and re.fullmatch("sha256:[0-9a-f]{64}", item["digest"]), "invalid artifact provenance")
        result[item["name"]] = (int(item["id"]), item["size_in_bytes"], item["digest"])
    return result


def download(asset_id, archive):
    with archive.open("wb") as stream:
        subprocess.run(["gh", "api", "--hostname", "github.com", "--allow-escape-sequences",
                        f"{API}/actions/artifacts/{asset_id}/zip"], stdout=stream, check=True, timeout=180)


def fetch(run_id, sha, version, out):
    check(not out.exists() and not out.is_symlink(), "output already exists")
    inspect_run(run_id, sha)
    assets = inventory(run_id, sha)
    with tempfile.TemporaryDirectory(dir=out.parent) as tmp:
        root = Path(tmp) / "artifacts"
        archive = Path(tmp) / "download.zip"
        for name, (asset_id, size, digest) in assets.items():
            download(asset_id, archive)
            check(archive.stat().st_size == size and "sha256:" + release.digest(archive) == digest,
                  f"artifact size or digest mismatch: {name}")
            folder = root / name
            folder.mkdir(parents=True)
            with zipfile.ZipFile(archive) as bundle:
                entries = bundle.infolist()
                check(len(entries) <= 5 and sum(i.file_size for i in entries) <= 512 * 1024**2,
                      "unexpected artifact size")
                for entry in entries:
                    check(re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]*", entry.filename)
                          and stat.S_IFMT(entry.external_attr >> 16) in (0, stat.S_IFREG),
                          "unexpected archive entry")
                    with bundle.open(entry) as src, (folder / entry.filename).open("xb") as dest:
                        shutil.copyfileobj(src, dest)
            print(name, asset_id, digest)
        files, _ = release.verify_candidate(root, version)
        for filename, statement in (("README-windows.txt", "本产物已做代码签名并带时间戳"),
                                    ("README.txt", "应用包已通过 Apple 公证与装订")):
            notice = files[filename].read_text(encoding="utf-8").rstrip().splitlines()
            check(notice and statement in notice[-1], f"missing signed status in {filename}")
        inspect_run(run_id, sha)
        check(inventory(run_id, sha) == assets, "artifact inventory changed")
        check(not out.exists() and not out.is_symlink(), "output already exists")
        root.rename(out)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=int)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--out", type=Path)
    mode.add_argument("--diagnose-macos", action="store_true")
    args = parser.parse_args()
    try:
        if args.diagnose_macos:
            job = inspect_run(args.run, main_sha(), capacity=True)
            print(f"macOS ARM64 capacity: run {args.run}, job {job}; no retry requested")
        else:
            sha = checkout_sha()
            fetch(args.run, sha, release.preflight(release.ROOT, ""), args.out)
            print(f"Verified candidate for {sha}; native signature checks still required")
    except (ValueError, KeyError, TypeError, OSError, subprocess.SubprocessError, zipfile.BadZipFile) as exc:
        parser.error(str(exc))
