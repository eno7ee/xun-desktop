#!/usr/bin/env python3
"""从 app-icon.svg 导出 PNG、ICO；提供 --all 时一并更新单色路径与托盘。"""
import argparse
import struct
import xml.etree.ElementTree as ET
import zlib
from pathlib import Path

from brand_assets import HERE, MASTER, brand_path, rgba, tray_mask

SIZES = (16, 20, 24, 32, 48, 64, 128, 256)


def chunk(tag, data):
    return (struct.pack(">I", len(data)) + tag + data
            + struct.pack(">I", zlib.crc32(tag + data)))


def render(size):
    root = ET.parse(MASTER).getroot()
    if size <= 24:
        root.find("{*}g").set("transform", "translate(-5 -5) scale(1.1)")
    pixels = rgba(root, size)
    step = size * 4
    rows = b"".join(b"\0" + pixels[i:i+step] for i in range(0, len(pixels), step))
    return (b"\x89PNG\r\n\x1a\n"
            + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))


def ico():
    images = [render(size) for size in SIZES]
    offset = 6 + 16 * len(SIZES)
    entries = bytearray()
    for size, image in zip(SIZES, images):
        entries += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0,
                               1, 32, len(image), offset)
        offset += len(image)
    return struct.pack("<HHH", 0, 1, len(SIZES)) + entries + b"".join(images)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", nargs="?", type=Path, help="ICO 路径，默认 app-icon.ico")
    parser.add_argument("--png", type=Path, help="1024×1024 PNG 路径")
    parser.add_argument("--all", action="store_true", help="覆盖仓库内全部派生资源")
    args = parser.parse_args()
    if args.all:
        if args.output or args.png:
            parser.error("--all 不接受自定义输出路径")
        outputs = {
            "app-icon.png": render(1024),
            "app-icon.ico": ico(),
            "brand.path": (brand_path() + "\n").encode(),
            "tray.alpha": tray_mask(),
        }
        for name, data in outputs.items():
            (HERE / name).write_bytes(data)
            print(name, len(data))
        return
    if args.png:
        image = render(1024)
        with args.png.open("xb") as file:
            file.write(image)
    if args.output or not args.png:
        image = ico()
        with (args.output or HERE / "app-icon.ico").open("xb") as file:
            file.write(image)


if __name__ == "__main__":
    main()
