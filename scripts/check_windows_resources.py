#!/usr/bin/env python3
"""Check the icon and VERSIONINFO resources of a built Windows executable.

Reads the PE resource directory directly, so the same check runs on Linux
against a cross-built exe and on the Windows runner against the shipped one.
It reports RT_ICON, RT_GROUP_ICON and RT_VERSION presence, that the icon group
covers every icon image, and that the fixed file version matches the app version.

Usage:
  python3 scripts/check_windows_resources.py target/x86_64-pc-windows-gnu/release/xrz-app.exe
"""

import argparse
from pathlib import Path
import re
import struct
import sys

RT_ICON = 3
RT_GROUP_ICON = 14
RT_VERSION = 16
MANIFEST = Path(__file__).resolve().parent.parent / 'crates/xrz-app/Cargo.toml'


class CheckError(Exception):
    pass


def u16(data, offset):
    if offset < 0 or offset + 2 > len(data):
        raise CheckError('truncated file')
    return struct.unpack_from('<H', data, offset)[0]


def u32(data, offset):
    if offset < 0 or offset + 4 > len(data):
        raise CheckError('truncated file')
    return struct.unpack_from('<I', data, offset)[0]


def manifest_version():
    try:
        text = MANIFEST.read_text(encoding='utf-8')
    except OSError as error:
        raise CheckError(f'cannot read {MANIFEST}: {error}')
    match = re.search(r'(?m)^version\s*=\s*"([^"]+)"', text)
    if not match:
        raise CheckError(f'no version in {MANIFEST}')
    return match.group(1)


def expected_fixed_version(text):
    parts = re.sub(r'-preview\.[1-9][0-9]*\Z', '', text).split('.')
    if not all(part.isdigit() for part in parts) or len(parts) > 4:
        raise CheckError(f'version {text!r} is not numeric')
    numbers = [int(part) for part in parts] + [0, 0, 0, 0]
    return tuple(numbers[:4])


class Pe:
    def __init__(self, data):
        self.data = data
        if len(data) < 0x40 or data[:2] != b'MZ':
            raise CheckError('not a PE file: missing MZ header')
        pe = u32(data, 0x3C)
        if data[pe:pe + 4] != b'PE\0\0':
            raise CheckError('not a PE file: missing PE signature')
        coff = pe + 4
        sections = u16(data, coff + 2)
        optional_size = u16(data, coff + 16)
        optional = coff + 20
        magic = u16(data, optional)
        if magic == 0x20B:
            directories = optional + 112
        elif magic == 0x10B:
            directories = optional + 96
        else:
            raise CheckError(f'unsupported optional header magic 0x{magic:04x}')
        resource_rva = u32(data, directories + 16)
        if resource_rva == 0:
            raise CheckError('no resource directory')
        self.sections = []
        table = optional + optional_size
        for index in range(sections):
            entry = table + 40 * index
            virtual_size = u32(data, entry + 8)
            virtual_address = u32(data, entry + 12)
            raw_size = u32(data, entry + 16)
            raw_pointer = u32(data, entry + 20)
            self.sections.append((virtual_address, max(virtual_size, raw_size), raw_pointer, raw_size))
        self.base = self.offset(resource_rva)

    def offset(self, rva):
        for virtual_address, span, raw_pointer, raw_size in self.sections:
            if virtual_address <= rva < virtual_address + span:
                delta = rva - virtual_address
                if delta >= raw_size:
                    raise CheckError('resource address outside raw data')
                return raw_pointer + delta
        raise CheckError(f'address 0x{rva:x} is outside every section')

    def entries(self, directory):
        start = self.base + directory
        named = u16(self.data, start + 12)
        ids = u16(self.data, start + 14)
        count = named + ids
        if start + 16 + 8 * count > len(self.data):
            raise CheckError('resource directory truncated')
        found = []
        for index in range(count):
            entry = start + 16 + 8 * index
            name = u32(self.data, entry)
            target = u32(self.data, entry + 4)
            if name & 0x80000000:
                continue
            found.append((name, target & 0x7FFFFFFF, bool(target & 0x80000000)))
        return found

    def blob(self, directory):
        entries = self.entries(directory)
        if not entries:
            raise CheckError('empty resource directory')
        _, target, subdirectory = entries[0]
        if subdirectory:
            return self.blob(target)
        entry = self.base + target
        rva = u32(self.data, entry)
        size = u32(self.data, entry + 4)
        start = self.offset(rva)
        if start + size > len(self.data):
            raise CheckError('resource blob truncated')
        return self.data[start:start + size]

    def type_directory(self, root, kind, label):
        for name, target, subdirectory in root:
            if name != kind:
                continue
            if not subdirectory:
                raise CheckError(f'{label} entry is not a directory')
            return target
        raise CheckError(f'missing {label} resource')


def fixed_versions(blob):
    signature = blob.find(struct.pack('<I', 0xFEEF04BD))
    if signature < 0:
        raise CheckError('VERSIONINFO has no VS_FIXEDFILEINFO')
    file_ms, file_ls, product_ms, product_ls = struct.unpack_from('<IIII', blob, signature + 8)
    return (
        (file_ms >> 16, file_ms & 0xFFFF, file_ls >> 16, file_ls & 0xFFFF),
        (product_ms >> 16, product_ms & 0xFFFF, product_ls >> 16, product_ls & 0xFFFF),
    )


def same_release(actual, expected, ignore_build):
    if ignore_build:
        return actual[:3] == expected[:3]
    return actual == expected


def check(data, version, product_name, binary_name, ignore_build=False, *, file_build=None):
    want = expected_fixed_version(version)
    pe = Pe(data)
    root = pe.entries(0)
    icons = pe.entries(pe.type_directory(root, RT_ICON, 'RT_ICON'))
    groups = pe.entries(pe.type_directory(root, RT_GROUP_ICON, 'RT_GROUP_ICON'))
    version_directory = pe.type_directory(root, RT_VERSION, 'RT_VERSION')
    if not icons:
        raise CheckError('RT_ICON has no images')
    if not groups:
        raise CheckError('RT_GROUP_ICON has no groups')
    group = pe.blob(pe.type_directory(root, RT_GROUP_ICON, 'RT_GROUP_ICON'))
    group_count = u16(group, 4)
    if group_count != len(icons):
        raise CheckError(f'icon group covers {group_count} images but RT_ICON has {len(icons)}')

    blob = pe.blob(version_directory)
    file_version, product_version = fixed_versions(blob)
    want_file = want if file_build is None else (*want[:3], file_build)
    if not same_release(file_version, want_file, ignore_build):
        raise CheckError(f'file version {fmt(file_version)} != app version {fmt(want_file)}')
    if product_version != want:
        raise CheckError(f'product version {fmt(product_version)} != app version {fmt(want)}')
    for text in ('VS_VERSION_INFO', product_name, version, f'{binary_name}.exe'):
        if (text + '\0').encode('utf-16-le') not in blob:
            raise CheckError(f'VERSIONINFO lacks {text!r}')
    return (
        f"icon images {len(icons)}, icon groups {len(groups)}, "
        f"version {fmt(file_version)} {product_name!r}"
    )


def fmt(version):
    return '.'.join(str(part) for part in version)


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('exe', type=Path)
    parser.add_argument('--version', help='expected app version (default: crates/xrz-app/Cargo.toml)')
    parser.add_argument('--product-name', default='XUN Desktop')
    parser.add_argument('--binary-name', default='xrz-app')
    parser.add_argument('--ignore-build', action='store_true',
                        help='ignore only the file version build, not the product version')
    args = parser.parse_args()
    try:
        data = args.exe.read_bytes()
        report = check(data, args.version or manifest_version(), args.product_name,
                       args.binary_name, args.ignore_build)
    except (OSError, CheckError) as error:
        print(f'error: {error}', file=sys.stderr)
        return 1
    print(f'==> {report}')
    return 0


if __name__ == '__main__':
    sys.exit(main())
