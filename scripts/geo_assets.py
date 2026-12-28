#!/usr/bin/env python3
"""Validate optional repository geo assets and inject them into a package.

The project starter is reproducible from domains.txt. External baselines must
still contain both files. The NOTICE check does not establish legal sufficiency.
"""

import argparse
import hashlib
import os
from pathlib import Path
import re
import shutil
import sys

import build_geosite

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_SOURCE = ROOT / "resources/geo"
FILES = ("geosite.dat", "geoip.dat")
NOTICE = "NOTICE.txt"
SUMS = "SHA256SUMS"
WHITELIST = (*FILES, NOTICE)
SUM_LINE = re.compile(r"([0-9a-fA-F]{64}) [ *](\S+)")
LICENSE_MARKER = re.compile(r"(?i)(?:licen[cs]e|许可)")
SOURCE_MARKER = re.compile(r"(?i)(?:\bsourc|来源)")


class GeoError(Exception):
    pass


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def require_regular(path, label):
    if path.is_symlink():
        raise GeoError(f"{label} 不能是符号链接: {path}")
    if not path.is_file():
        raise GeoError(f"{label} 必须是普通文件: {path}")
    return path


def require_nonempty(path, label):
    require_regular(path, label)
    if not path.stat().st_size:
        raise GeoError(f"{label} 不能为空: {path}")
    return path


def read_text(path, label):
    require_nonempty(path, label)
    try:
        return path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError) as error:
        raise GeoError(f"无法读取 {label}: {error}")


def data_files(directory):
    if os.path.lexists(directory / "domains.txt"):
        return ("geosite.dat",)
    return FILES


def bundled_files(directory):
    return (*data_files(directory), NOTICE)


def validate_sums(directory):
    files = data_files(directory)
    text = read_text(directory / SUMS, SUMS)
    entries = {}
    for number, line in enumerate(text.splitlines(), 1):
        if not line.strip():
            raise GeoError(f"{SUMS} 第 {number} 行为空")
        match = SUM_LINE.fullmatch(line)
        if not match:
            raise GeoError(f"{SUMS} 第 {number} 行格式无效")
        digest, name = match.groups()
        if name not in files:
            raise GeoError(f"{SUMS} 含未知文件: {name}")
        if name in entries:
            raise GeoError(f"{SUMS} 重复条目: {name}")
        entries[name] = digest.lower()
    missing = [name for name in files if name not in entries]
    if missing:
        raise GeoError(f"{SUMS} 缺少: {', '.join(missing)}")
    for name in files:
        if sha256(directory / name) != entries[name]:
            raise GeoError(f"{SUMS} 摘要不符: {name}")


def validate_notice(directory):
    text = read_text(directory / NOTICE, NOTICE)
    if not text.strip():
        raise GeoError(f"{NOTICE} 不能仅含空白")
    if not LICENSE_MARKER.search(text) or not SOURCE_MARKER.search(text):
        raise GeoError(f"{NOTICE} 必须说明许可与来源信息")


def validate_source(source):
    source = Path(source)
    if not os.path.lexists(source):
        return False
    if source.is_symlink():
        raise GeoError(f"geo 资源目录不能是符号链接: {source}")
    if not source.is_dir():
        raise GeoError(f"geo 资源路径必须是目录: {source}")
    for name in data_files(source):
        require_nonempty(source / name, name)
    if "geoip.dat" not in data_files(source):
        if os.path.lexists(source / "geoip.dat"):
            raise GeoError("基础域名库不能混入 geoip.dat")
        text = read_text(source / "domains.txt", "domains.txt")
        try:
            starter = build_geosite.build(text)
        except ValueError as error:
            raise GeoError(f"domains.txt 格式无效: {error}") from error
        if (source / "geosite.dat").read_bytes() != starter:
            raise GeoError("域名库与 domains.txt 不一致，请重新生成")
    validate_sums(source)
    validate_notice(source)
    return True


def stage(source, dest):
    source = Path(source)
    dest = Path(dest)
    if os.path.lexists(dest):
        if dest.is_symlink() or not dest.is_dir():
            raise GeoError(f"geo 目标路径无效: {dest}")
        if any(dest.iterdir()):
            raise GeoError(f"geo 目标目录非空，拒绝混入已有资源: {dest}")
    if not validate_source(source):
        print(f"[geo] 未提供 {source}，跳过注入：本次产物保持无 geo 数据", flush=True)
        return False
    dest.mkdir(parents=True, exist_ok=True)
    for name in bundled_files(source):
        shutil.copyfile(source / name, dest / name)
    print(
        f"[geo] 已注入 {', '.join(bundled_files(source))} 至 {dest}；"
        f"{NOTICE} 的许可与来源内容需人工核对，脚本不认定其合法性",
        flush=True,
    )
    return True


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, default=DEFAULT_SOURCE)
    parser.add_argument("--dest", type=Path, required=True)
    args = parser.parse_args(argv)
    try:
        stage(args.source, args.dest)
    except (GeoError, OSError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
