#!/usr/bin/env python3
"""Offline contract tests using fake macOS tools; not a native macOS validation."""
import json
import os
from pathlib import Path
import plistlib
import struct
import subprocess
import sys
import tempfile
import unittest
import zlib

SCRIPT = Path(__file__).with_name('macos_bundle.py')


def png(size):
    def chunk(kind, data):
        return struct.pack('>I', len(data)) + kind + data + struct.pack('>I', zlib.crc32(kind + data))
    header = struct.pack('>IIBBBBB', size, size, 8, 6, 0, 0, 0)
    rows = (b'\x00' + b'\xff\x00\x00\xff' * size) * size
    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', header)
            + chunk(b'IDAT', zlib.compress(rows)) + chunk(b'IEND', b''))


def ico(size=256):
    data = png(size)
    return struct.pack('<HHH', 0, 1, 1) + struct.pack(
        '<BBBBHHII', size % 256, size % 256, 0, 0, 1, 32, len(data), 22) + data


class BundleTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.bin = self.root / 'tools'
        self.bin.mkdir()
        self.config = self.root / 'nsh.json'
        self.config.write_text(json.dumps({'name': 'XUN Desktop', 'id': 'io.example.xun-desktop', 'version': '0.1.0',
                                            'build': 1, 'schemes': ['xun-desktop']}))
        self.binary = self.root / 'xrz-app'
        self.binary.write_bytes(b'fake executable, never run')
        self.binary.chmod(0o755)
        self.icon = self.root / 'icon.ico'
        self.icon.write_bytes(ico())
        self.output = self.root / 'XUN Desktop.app'
        tool = '''#!{python}
import os, pathlib, struct, sys, zlib
name = pathlib.Path(sys.argv[0]).name
if os.environ.get('FAIL_TOOL') == name:
    sys.exit(9)
if name == 'sips':
    size = int(sys.argv[sys.argv.index('--resampleHeightWidth') + 1])
    if os.environ.get('BAD_CANVAS'): size = 1
    def chunk(k, d): return struct.pack('>I', len(d)) + k + d + struct.pack('>I', zlib.crc32(k+d))
    data = b'\\x89PNG\\r\\n\\x1a\\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', size, size, 8, 6, 0, 0, 0)) + chunk(b'IDAT', zlib.compress((b'\\x00'+b'\\xff\\x00\\x00\\xff'*size)*size)) + chunk(b'IEND', b'')
    pathlib.Path(sys.argv[sys.argv.index('--out')+1]).write_bytes(data)
elif name == 'iconutil':
    directory = pathlib.Path(sys.argv[-1])
    assert len(list(directory.glob('*.png'))) == 10
    data = b'icns\\x00\\x00\\x00\\x11ic07\\x00\\x00\\x00\\x09x'
    if os.environ.get('BAD_ICNS'): data = b'icns\\x00\\x00\\x00\\x08'
    pathlib.Path(sys.argv[sys.argv.index('-o')+1]).write_bytes(data)
elif name == 'plutil':
    assert sys.argv[1] == '-lint'
'''.format(python=sys.executable)
        for name in ('sips', 'iconutil', 'plutil'):
            path = self.bin / name
            path.write_text(tool)
            path.chmod(0o755)

    def run_bundle(self, *extra, env=None):
        environment = os.environ.copy()
        environment['PATH'] = str(self.bin)
        if env:
            environment.update(env)
        return subprocess.run([sys.executable, str(SCRIPT), '--config', str(self.config),
                               '--binary', str(self.binary), '--icon', str(self.icon),
                               '--output', str(self.output), *extra], env=environment,
                              capture_output=True, text=True)

    def assert_failed_cleanly(self, result):
        self.assertNotEqual(result.returncode, 0, result.stderr)
        self.assertFalse(self.output.exists())
        self.assertFalse(list(self.root.glob('.xun-desktop-bundle-*')))

    def test_success_and_tag_warning(self):
        result = self.run_bundle('--tag', 'v9.0.0')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('warning:', result.stderr)
        contents = self.output / 'Contents'
        with (contents / 'Info.plist').open('rb') as stream:
            info = plistlib.load(stream)
        self.assertEqual(info['CFBundleIdentifier'], 'io.example.xun-desktop')
        self.assertEqual(info['CFBundleShortVersionString'], '0.1.0')
        self.assertEqual(info['CFBundleVersion'], '1')
        self.assertEqual(info['CFBundleName'], 'XUN Desktop')
        self.assertEqual(info['CFBundleExecutable'], 'xrz-app')
        self.assertEqual(info['CFBundleIconFile'], 'AppIcon.icns')
        self.assertEqual(info['CFBundleURLTypes'],
                         [{'CFBundleURLName': 'io.example.xun-desktop',
                           'CFBundleURLSchemes': ['xun-desktop']}])
        self.assertEqual((contents / 'MacOS/xrz-app').read_bytes(), self.binary.read_bytes())
        self.assertTrue(os.access(contents / 'MacOS/xrz-app', os.X_OK))
        self.assertEqual(sorted(p.relative_to(contents).as_posix() for p in contents.rglob('*') if p.is_file()),
                         ['Info.plist', 'MacOS/xrz-app', 'Resources/AppIcon.icns'])
        self.assertFalse(list(self.root.glob('.xun-desktop-bundle-*')))

    def test_matching_tag_no_warning(self):
        result = self.run_bundle('--tag', 'v0.1.0')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn('warning:', result.stderr)

    def test_invalid_configs(self):
        original = json.loads(self.config.read_text())
        for key, value in [('version', '1.2.3-rc1'), ('version', '01.2'), ('build', True),
                           ('build', 0), ('name', ''), ('id', 'invalid id'),
                           ('schemes', 'xun-desktop'), ('schemes', ['1bad']), ('schemes', [3])]:
            with self.subTest(key=key, value=value):
                config = dict(original, **{key: value})
                self.config.write_text(json.dumps(config))
                self.assert_failed_cleanly(self.run_bundle())
        self.config.write_text('{')
        self.assert_failed_cleanly(self.run_bundle())

    def test_config_without_schemes_has_no_url_types(self):
        config = json.loads(self.config.read_text())
        del config['schemes']
        self.config.write_text(json.dumps(config))
        result = self.run_bundle()
        self.assertEqual(result.returncode, 0, result.stderr)
        with (self.output / 'Contents' / 'Info.plist').open('rb') as stream:
            info = plistlib.load(stream)
        self.assertNotIn('CFBundleURLTypes', info)

    def test_bad_inputs(self):
        self.binary.chmod(0o644)
        self.assert_failed_cleanly(self.run_bundle())
        self.binary.chmod(0o755)
        for data in (b'bad', ico(128), ico()[:-1]):
            self.icon.write_bytes(data)
            self.assert_failed_cleanly(self.run_bundle())

    def test_external_failures_and_wrong_canvas(self):
        for tool in ('sips', 'iconutil', 'plutil'):
            with self.subTest(tool=tool):
                self.assert_failed_cleanly(self.run_bundle(env={'FAIL_TOOL': tool}))
        self.assert_failed_cleanly(self.run_bundle(env={'BAD_CANVAS': '1'}))
        self.assert_failed_cleanly(self.run_bundle(env={'BAD_ICNS': '1'}))
        (self.bin / 'sips').unlink()
        self.assert_failed_cleanly(self.run_bundle())

    def test_existing_output_is_never_modified(self):
        self.output.mkdir()
        marker = self.output / 'keep'
        marker.write_text('unchanged')
        result = self.run_bundle()
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(marker.read_text(), 'unchanged')
        self.assertEqual(list(self.output.iterdir()), [marker])


if __name__ == '__main__':
    unittest.main()
