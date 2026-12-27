#!/usr/bin/env python3
"""Assemble an unsigned macOS bundle from explicit inputs; never build or run the app.

Requires Python 3 and macOS sips, iconutil and plutil on PATH. Example:
  python3 scripts/macos_bundle.py --config nsh.json --binary target/release/xrz-app \
    --icon crates/xrz-app/assets/app-icon.ico --output 'dist/XUN Desktop.app' --tag v0.1.0
The output parent must exist. The ICO must contain a square PNG of at least
256 pixels; iconset sizes above that source's resolution are upscaled. No kernel,
signing, notarization, archive, architecture or tray-feature verification is done.
"""

import argparse
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import zlib


def fail(message):
    raise ValueError(message)


def read_config(path):
    with path.open('r', encoding='utf-8') as stream:
        config = json.load(stream)
    if not isinstance(config, dict):
        fail('config must be a JSON object')
    name, identifier, version, build = (config.get(k) for k in ('name', 'id', 'version', 'build'))
    if not isinstance(name, str) or not name.strip() or any(ord(c) < 32 for c in name):
        fail('invalid name')
    if not isinstance(identifier, str) or not re.fullmatch(r'[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+', identifier):
        fail('invalid bundle id')
    if not isinstance(version, str) or not re.fullmatch(r'(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){1,2}', version):
        fail('version must contain two or three numeric components')
    if type(build) is not int or not 1 <= build <= 999999999999999999:
        fail('build must be a positive integer')
    schemes = config.get('schemes', [])
    if not isinstance(schemes, list) or any(
            not isinstance(scheme, str) or not re.fullmatch(r'[A-Za-z][A-Za-z0-9+.-]*', scheme)
            for scheme in schemes):
        fail('schemes must be a list of URL schemes')
    return name, identifier, version, str(build), schemes


def png_dimensions(data):
    if not data.startswith(b'\x89PNG\r\n\x1a\n'):
        fail('icon image is not PNG')
    offset, dimensions, ended, idat = 8, None, False, False
    while offset + 12 <= len(data):
        length = struct.unpack_from('>I', data, offset)[0]
        end = offset + 12 + length
        if end > len(data):
            fail('truncated PNG chunk')
        kind = data[offset + 4:offset + 8]
        payload = data[offset + 8:offset + 8 + length]
        crc = struct.unpack_from('>I', data, offset + 8 + length)[0]
        if zlib.crc32(kind + payload) & 0xffffffff != crc:
            fail('invalid PNG checksum')
        if dimensions is None:
            if kind != b'IHDR' or length != 13:
                fail('invalid PNG header')
            dimensions = struct.unpack_from('>II', payload)
        if kind == b'IDAT':
            idat = True
        if kind == b'IEND':
            ended = length == 0 and end == len(data)
            break
        offset = end
    if not dimensions or not idat or not ended or not all(dimensions):
        fail('incomplete PNG')
    return dimensions


def extract_icon(path):
    data = path.read_bytes()
    if len(data) < 6:
        fail('invalid ICO header')
    reserved, kind, count = struct.unpack_from('<HHH', data)
    if reserved != 0 or kind != 1 or count == 0 or len(data) < 6 + count * 16:
        fail('invalid ICO directory')
    candidates = []
    for index in range(count):
        width, height, _, _, _, _, size, offset = struct.unpack_from('<BBBBHHII', data, 6 + 16 * index)
        width, height = width or 256, height or 256
        if offset < 6 + count * 16 or size == 0 or offset + size > len(data):
            fail('invalid ICO image bounds')
        image = data[offset:offset + size]
        if image.startswith(b'\x89PNG\r\n\x1a\n'):
            actual = png_dimensions(image)
            if actual != (width, height):
                fail('ICO and PNG dimensions disagree')
            if width == height and width >= 256:
                candidates.append((width, image))
    if not candidates:
        fail('ICO must contain a square PNG of at least 256 pixels')
    return max(candidates, key=lambda item: item[0])[1]


def run(*args):
    subprocess.run(args, check=True)


def assemble(args):
    name, identifier, version, build, schemes = read_config(args.config)
    if args.tag is not None and args.tag not in (version, 'v' + version):
        print(f'warning: tag {args.tag!r} differs from app version {version}', file=sys.stderr)
    if not args.binary.is_file() or not os.access(args.binary, os.X_OK):
        fail('binary must be an existing executable file')
    image = extract_icon(args.icon)
    output = args.output.absolute()
    if output.suffix != '.app' or not output.parent.is_dir():
        fail('output must be an .app path with an existing parent directory')
    if os.path.lexists(output):
        fail('output already exists')
    for tool in ('sips', 'iconutil', 'plutil'):
        if not shutil.which(tool):
            fail(f'required tool not found: {tool}')
    with tempfile.TemporaryDirectory(prefix='.xun-desktop-bundle-', dir=output.parent) as temporary:
        root = Path(temporary)
        source = root / 'source.png'
        source.write_bytes(image)
        iconset = root / 'AppIcon.iconset'
        iconset.mkdir()
        for size in (16, 32, 128, 256, 512):
            for scale in (1, 2):
                filename = f'icon_{size}x{size}' + ('@2x' if scale == 2 else '') + '.png'
                target = iconset / filename
                pixels = str(size * scale)
                run('sips', '-s', 'format', 'png', '--resampleHeightWidth', pixels, pixels,
                    str(source), '--out', str(target))
                if png_dimensions(target.read_bytes()) != (int(pixels), int(pixels)):
                    fail(f'incorrect icon canvas: {filename}')
        contents = root / 'Contents'
        macos, resources = contents / 'MacOS', contents / 'Resources'
        macos.mkdir(parents=True)
        resources.mkdir()
        shutil.copy2(args.binary, macos / 'xrz-app')
        if not os.access(macos / 'xrz-app', os.X_OK):
            fail('copied binary is not executable')
        icon = resources / 'AppIcon.icns'
        run('iconutil', '-c', 'icns', '-o', str(icon), str(iconset))
        icns = icon.read_bytes()
        if len(icns) < 16 or icns[:4] != b'icns' or struct.unpack_from('>I', icns, 4)[0] != len(icns):
            fail('invalid icns output')
        offset = 8
        while offset < len(icns):
            if offset + 8 > len(icns):
                fail('invalid icns element')
            size = struct.unpack_from('>I', icns, offset + 4)[0]
            if size < 8 or offset + size > len(icns):
                fail('invalid icns element')
            offset += size
        info = {'CFBundleName': name, 'CFBundleDisplayName': name,
                'CFBundleIdentifier': identifier, 'CFBundleShortVersionString': version,
                'CFBundleVersion': build, 'CFBundleExecutable': 'xrz-app',
                'CFBundleIconFile': 'AppIcon.icns', 'CFBundlePackageType': 'APPL',
                'CFBundleInfoDictionaryVersion': '6.0'}
        if schemes:
            info['CFBundleURLTypes'] = [{'CFBundleURLName': identifier,
                                         'CFBundleURLSchemes': schemes}]
        plist = contents / 'Info.plist'
        with plist.open('wb') as stream:
            plistlib.dump(info, stream, sort_keys=True)
        run('plutil', '-lint', str(plist))
        # mkdir is exclusive; unlike rename it cannot replace an existing empty directory.
        output.mkdir()
        try:
            contents.rename(output / 'Contents')
        except OSError:
            output.rmdir()
            raise
    print(f'Created {output}')


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--config', type=Path, required=True)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--icon', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--tag', help='optional release tag; mismatch only warns')
    args = parser.parse_args()
    try:
        assemble(args)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f'error: {error}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
