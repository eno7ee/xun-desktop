#!/usr/bin/env python3
"""Offline contract tests for check-windows-resources.py using synthesized PEs."""
import struct
import subprocess
import sys
from pathlib import Path
import tempfile
import unittest

SCRIPT = Path(__file__).with_name('check_windows_resources.py')
sys.path.insert(0, str(SCRIPT.parent))
import check_windows_resources as checker  # noqa: E402

SECTION_RVA = 0x1000


def version_blob(file_version, product_version, strings):
    blob = bytearray(struct.pack('<II', 0xFEEF04BD, 0x00010000))
    blob.extend(struct.pack('<II', file_version[0] << 16 | file_version[1],
                            file_version[2] << 16 | file_version[3]))
    blob.extend(struct.pack('<II', product_version[0] << 16 | product_version[1],
                            product_version[2] << 16 | product_version[3]))
    for text in strings:
        blob.extend(text.decode('utf-8').encode('utf-16-le') + b'\0\0')
    return bytes(blob)


def build_resources(kinds):
    count = len(kinds)
    cursor = 16 + 8 * count
    type_directories = []
    for _, payloads in kinds:
        type_directories.append(cursor)
        cursor += 16 + 8 * len(payloads)
    language_directories = []
    for _, payloads in kinds:
        for _ in payloads:
            language_directories.append(cursor)
            cursor += 24
    data_entry_base = cursor
    cursor += 16 * sum(len(payloads) for _, payloads in kinds)
    data_offsets = []
    for _, payloads in kinds:
        for payload in payloads:
            while cursor % 4:
                cursor += 1
            data_offsets.append(cursor)
            cursor += len(payload)

    section = bytearray(cursor)
    struct.pack_into('<HHH', section, 0, 0, 0, 0)
    struct.pack_into('<HH', section, 12, 0, count)
    entry = data_entry = language = 0
    for type_index, (kind, payloads) in enumerate(kinds):
        struct.pack_into('<II', section, 16 + 8 * type_index, kind,
                         0x80000000 | type_directories[type_index])
        base = type_directories[type_index]
        struct.pack_into('<HH', section, base + 12, 0, len(payloads))
        for item, payload in enumerate(payloads):
            struct.pack_into('<II', section, base + 16 + 8 * item, item + 1,
                             0x80000000 | language_directories[language])
            lang = language_directories[language]
            struct.pack_into('<HH', section, lang + 12, 0, 1)
            struct.pack_into('<II', section, lang + 16, 1033, data_entry_base + 16 * data_entry)
            struct.pack_into('<II', section, data_entry_base + 16 * data_entry,
                             SECTION_RVA + data_offsets[entry], len(payload))
            struct.pack_into('<II', section, data_entry_base + 16 * data_entry + 8, 0, 0)
            section[data_offsets[entry]:data_offsets[entry] + len(payload)] = payload
            entry += 1
            data_entry += 1
            language += 1
    return bytes(section)


def build_pe(icon_count=2, group_count=None, file_version=(0, 1, 0, 0),
             product_version=None, strings=(b'VS_VERSION_INFO', b'XUN Desktop', b'0.1.0', b'xrz-app.exe'),
             include_version=True, include_group=True):
    if group_count is None:
        group_count = icon_count
    if product_version is None:
        product_version = file_version
    group = struct.pack('<HHH', 0, 1, group_count) + bytes(14 * group_count)
    kinds = [(checker.RT_ICON, [b'\x89PNG' + bytes(8) for _ in range(icon_count)])]
    if include_group:
        kinds.append((checker.RT_GROUP_ICON, [group]))
    if include_version:
        kinds.append((checker.RT_VERSION, [version_blob(file_version, product_version, strings)]))
    resources = build_resources(kinds)

    headers = bytearray(0x40)
    headers[0:2] = b'MZ'
    struct.pack_into('<I', headers, 0x3C, 0x40)
    headers.extend(b'PE\0\0')
    coff = bytearray(20)
    struct.pack_into('<HH', coff, 0, 0x8664, 1)
    struct.pack_into('<H', coff, 16, 240)
    headers.extend(coff)
    optional = bytearray(240)
    struct.pack_into('<H', optional, 0, 0x20B)
    struct.pack_into('<I', optional, 112 + 16, SECTION_RVA)
    headers.extend(optional)
    section_offset = len(headers)
    section = bytearray(40)
    section[0:5] = b'.rsrc'
    struct.pack_into('<II', section, 8, len(resources), SECTION_RVA)
    struct.pack_into('<II', section, 16, len(resources), 0)
    headers.extend(section)
    while len(headers) % 0x200:
        headers.append(0)
    struct.pack_into('<I', headers, section_offset + 20, len(headers))
    return bytes(headers + resources)


class CheckerTests(unittest.TestCase):
    def test_preview_requires_full_product_string_and_numeric_patch_and_build(self):
        exe = build_pe(file_version=(0, 2, 1, 6), product_version=(0, 2, 1, 0),
                       strings=(b'VS_VERSION_INFO', b'XUN Desktop', b'0.2.1-preview.10', b'xrz-app.exe'))
        checker.check(exe, '0.2.1-preview.10', 'XUN Desktop', 'xrz-app', file_build=6)
        for version, build in [('0.2.1-preview.1', 6), ('0.2.1', 6), ('0.2.1-preview.10', 5),
                               ('0.2.0-preview.10', 6), ('0.2.1-preview.01', 6)]:
            with self.subTest(version=version, build=build), self.assertRaises(checker.CheckError):
                checker.check(exe, version, 'XUN Desktop', 'xrz-app', file_build=build)

    def test_accepts_matching_resources(self):
        report = checker.check(build_pe(), '0.1.0', 'XUN Desktop', 'xrz-app')
        self.assertIn('icon images 2', report)
        self.assertIn('0.1.0.0', report)

    def test_accepts_build_only_difference_when_ignoring_build(self):
        report = checker.check(
            build_pe(file_version=(0, 1, 0, 1), product_version=(0, 1, 0, 0)),
            '0.1.0', 'XUN Desktop', 'xrz-app', ignore_build=True)
        self.assertIn('0.1.0.1', report)

    def test_ignore_build_only_applies_to_file_version(self):
        with self.assertRaisesRegex(checker.CheckError, 'product version'):
            checker.check(build_pe(product_version=(0, 1, 0, 9)),
                          '0.1.0', 'XUN Desktop', 'xrz-app', ignore_build=True)

    def test_rejects_build_difference_by_default(self):
        with self.assertRaises(checker.CheckError):
            checker.check(
                build_pe(file_version=(0, 1, 0, 1), product_version=(0, 1, 0, 0)),
                '0.1.0', 'XUN Desktop', 'xrz-app')

    def test_rejects_missing_version(self):
        with self.assertRaises(checker.CheckError):
            checker.check(build_pe(include_version=False), '0.1.0', 'XUN Desktop', 'xrz-app')

    def test_rejects_missing_group(self):
        with self.assertRaises(checker.CheckError):
            checker.check(build_pe(include_group=False), '0.1.0', 'XUN Desktop', 'xrz-app')

    def test_rejects_group_that_skips_images(self):
        with self.assertRaises(checker.CheckError):
            checker.check(build_pe(icon_count=3, group_count=2), '0.1.0', 'XUN Desktop', 'xrz-app')

    def test_rejects_version_mismatch(self):
        with self.assertRaises(checker.CheckError):
            checker.check(build_pe(), '0.2.0', 'XUN Desktop', 'xrz-app')

    def test_rejects_product_version_mismatch(self):
        with self.assertRaises(checker.CheckError):
            checker.check(build_pe(product_version=(9, 9, 9, 9)), '0.1.0', 'XUN Desktop', 'xrz-app')

    def test_rejects_missing_product_name(self):
        with self.assertRaises(checker.CheckError):
            checker.check(build_pe(strings=(b'VS_VERSION_INFO', b'xrz-app.exe')), '0.1.0', 'XUN Desktop', 'xrz-app')

    def test_rejects_non_pe(self):
        with self.assertRaises(checker.CheckError):
            checker.check(b'not a pe file', '0.1.0', 'XUN Desktop', 'xrz-app')

    def test_cli_reports_success_and_failure(self):
        with tempfile.TemporaryDirectory() as temporary:
            exe = Path(temporary) / 'xrz-app.exe'
            exe.write_bytes(build_pe())
            ok = subprocess.run([sys.executable, str(SCRIPT), str(exe), '--version', '0.1.0'],
                                capture_output=True, text=True)
            self.assertEqual(ok.returncode, 0, ok.stderr)
            self.assertIn('icon images 2', ok.stdout)
            bad = subprocess.run([sys.executable, str(SCRIPT), str(exe), '--version', '0.9.9'],
                                 capture_output=True, text=True)
            self.assertNotEqual(bad.returncode, 0)
            self.assertIn('app version', bad.stderr)


if __name__ == '__main__':
    unittest.main()
