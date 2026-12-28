"""Timestamp shared by the Linux packages and Windows ZIP."""

import os
from pathlib import Path
import subprocess


def source_epoch():
    value = os.getenv("SOURCE_DATE_EPOCH")
    if value is None:
        value = subprocess.check_output(
            ["git", "log", "-1", "--format=%ct"], cwd=Path(__file__).resolve().parents[1], text=True
        ).strip()
    # ZIP starts in 1980; gzip and SquashFS use unsigned 32-bit seconds.
    if not value.isascii() or not value.isdecimal() or not 315532800 <= int(value) <= 0xffffffff:
        raise ValueError("invalid SOURCE_DATE_EPOCH for package timestamps")
    return int(value)
