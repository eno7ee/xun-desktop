"""Read-only stable release check. Exit 0: current, 1: check failed, 2: update."""

import json
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
REPO = "eno7ee/xun"
PLATFORMS = ("linux-x86_64", "linux-aarch64", "windows-x86_64.exe", "macos-aarch64")
VERSION = re.compile(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}")


def version_key(text):
    if not VERSION.fullmatch(text):
        raise ValueError(f"无效版本：{text}")
    return tuple(map(int, text.split(".")))


def check(pinned, releases):
    current = version_key(pinned)
    stable = {}
    for release in releases:
        tag = release["tag_name"]
        if release["draft"] or release["prerelease"] or not tag.startswith("v"):
            continue
        if VERSION.fullmatch(tag[1:]):
            stable[version_key(tag[1:])] = release
    if not stable:
        raise ValueError("未找到 XUN 稳定发行版")
    latest = max(stable)
    release = stable[latest]
    tag = release["tag_name"]
    url = f"https://github.com/{REPO}/releases/tag/{tag}"
    available = {a["name"] for a in release["assets"] if a["state"] == "uploaded" and a["size"] > 0}
    required = {f"xun-{tag[1:]}-{p}{suffix}" for p in PLATFORMS for suffix in ("", ".sha256")}
    if missing := required - available:
        raise ValueError(f"{url} 缺少完整资产：{', '.join(sorted(missing))}")
    if current > latest:
        raise ValueError(f"固定版本 {pinned} 高于可见的最新稳定版 {tag}，请核对发布通道")
    if current == latest:
        return 0, f"XUN 已同步：{tag}"
    return 2, f"XUN 可更新：v{pinned} → {tag}，请核验兼容性后更新 KERNEL_VERSION。{url}"


def main():
    pinned = (ROOT / "KERNEL_VERSION").read_text().strip()
    data = subprocess.check_output(
        ["gh", "api", "--paginate", "--slurp", f"repos/{REPO}/releases?per_page=100"],
        text=True, timeout=45,
    )
    code, message = check(pinned, (release for page in json.loads(data) for release in page))
    print(message)
    return code


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError) as error:
        sys.exit(f"XUN 检查失败：{error}")
