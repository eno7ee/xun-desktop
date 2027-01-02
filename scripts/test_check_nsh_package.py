#!/usr/bin/env python3
"""Offline contract tests for check_nsh_package.py using synthesized packages."""
import json
from pathlib import Path
import plistlib
import sys
import tarfile
import tempfile
import unittest
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_nsh_package as checker  # noqa: E402
import test_check_windows_resources as pe  # noqa: E402

CONFIG = {
    'name': 'XUN Desktop',
    'id': 'io.github.eno7ee.xun-desktop',
    'version': '0.1.0',
    'schemes': ['xun-desktop'],
    'window': {'defaultPosition': 'center', 'restoreBounds': False,
               'defaultSize': {'width': 560, 'height': 720}},
}


def write_app_json(nsh_dir):
    nsh_dir.mkdir(parents=True, exist_ok=True)
    (nsh_dir / 'app.json').write_text(json.dumps(CONFIG), encoding='utf-8')


def write_config(root):
    path = root / 'nsh.json'
    path.write_text(json.dumps(CONFIG), encoding='utf-8')
    return path


def write_cargo_manifest(root, version):
    path = root / 'Cargo.toml'
    path.write_text(
        f'[package]\nname = "xrz-app"\nversion = "{version}"\n', encoding='utf-8')
    return path


def write_linux_package(root):
    package = root / CONFIG['name']
    write_app_json(package / 'nsh')
    (package / 'XUNDesktop').write_bytes(b'runner')
    (package / 'XUNDesktop').chmod(0o755)
    for name in ('io.github.eno7ee.xun-desktop.desktop',
                 'io.github.eno7ee.xun-desktop.metainfo.xml',
                 'io.github.eno7ee.xun-desktop.png'):
        (package / name).write_bytes(b'x')
    archive = root / f"{CONFIG['name']}.tar.gz"
    with tarfile.open(archive, 'w:gz') as bundle:
        bundle.add(package, arcname=CONFIG['name'])
    return package, archive


def write_windows_package(root):
    package = root / CONFIG['name']
    write_app_json(package / 'nsh')
    (package / 'nsh' / 'icon.ico').write_bytes(b'icon')
    exe = package / f"{CONFIG['name']}.exe"
    exe.write_bytes(pe.build_pe(
        file_version=(0, 1, 0, 1), product_version=(0, 1, 0, 0),
        strings=(b'VS_VERSION_INFO', b'XUN Desktop', b'0.1.0', b'XUN Desktop.exe')))
    archive = root / f"{CONFIG['name']}.zip"
    rebuild_zip(package, archive)
    return package, archive


def rebuild_zip(package, archive):
    with zipfile.ZipFile(archive, 'w') as bundle:
        for path in package.rglob('*'):
            bundle.write(path, path.relative_to(package.parent))


def add_windows_sidecar(package, archive):
    (package / 'bin').mkdir()
    (package / 'bin' / 'xun.exe').write_bytes(b'kernel')
    (package / 'README.txt').write_text('readme', encoding='utf-8')
    rebuild_zip(package, archive)


def write_macos_package(root):
    app = root / f"{CONFIG['name']}.app"
    macos = app / 'Contents' / 'MacOS'
    resources = app / 'Contents' / 'Resources'
    macos.mkdir(parents=True)
    resources.mkdir()
    write_app_json(resources / 'nsh')
    exe = macos / 'XUNDesktop'
    exe.write_bytes(b'runner')
    exe.chmod(0o755)
    info = {
        'CFBundleExecutable': 'XUNDesktop',
        'CFBundleIdentifier': CONFIG['id'],
        'CFBundleShortVersionString': CONFIG['version'],
        'CFBundleVersion': '1',
        'CFBundlePackageType': 'APPL',
        'CFBundleIconFile': 'AppIcon',
        'LSMinimumSystemVersion': '14.0',
    }
    with (app / 'Contents' / 'Info.plist').open('wb') as stream:
        plistlib.dump(info, stream)
    (resources / 'AppIcon.icns').write_bytes(b'icns')
    return app, exe


class CheckerTests(unittest.TestCase):
    def test_packaged_and_embedded_single_instance_policy_agree(self):
        config = dict(CONFIG, singleInstance=True)
        with tempfile.TemporaryDirectory() as temporary:
            folder = Path(temporary)
            path = folder / 'app.json'
            path.write_text(json.dumps(config))
            checker.check_app_json(folder, config)
            for info in (CONFIG, dict(config, singleInstance=False), dict(config, singleInstance=1)):
                path.write_text(json.dumps(info))
                with self.assertRaisesRegex(checker.CheckError, 'singleInstance'):
                    checker.check_app_json(folder, config)
            write_app_json(folder)
            checker.check_app_json(folder, config, macos=True)

    def test_mixed_entry_requires_bytecode_and_declared_capabilities(self):
        with tempfile.TemporaryDirectory() as temporary:
            folder = Path(temporary)
            write_app_json(folder)
            config = dict(CONFIG, entry='App.tsx', capabilities={'clipboard': True})
            for body in (None, b''):
                if body is not None:
                    (folder / 'bundle.nshc').write_bytes(body)
                with self.assertRaisesRegex(checker.CheckError, 'bundle.nshc'):
                    checker.check_app_json(folder, config)
            (folder / 'bundle.nshc').write_bytes(b'bytecode')
            with self.assertRaisesRegex(checker.CheckError, 'capabilities.json'):
                checker.check_app_json(folder, config)
            policy = folder / 'capabilities.json'
            policy.write_text('{"clipboard":false}')
            with self.assertRaisesRegex(checker.CheckError, 'clipboard'):
                checker.check_app_json(folder, config)
            policy.write_text('{"clipboard":true}')
            checker.check_app_json(folder, config)
            policy.write_text('{"clipboard":true,"fs":{"read":[],"write":[]}}')
            checker.check_app_json(folder, config)
            for policy_text in ('[]', '{"clipboard":1}', '{"clipboard":true,"picker":true}',
                                '{"clipboard":true,"fs":{"read":["*"],"write":[]}}',
                                '{"clipboard":true,"unexpected":true}'):
                policy.write_text(policy_text)
                with self.subTest(policy=policy_text), self.assertRaises(checker.CheckError):
                    checker.check_app_json(folder, config)

    def test_embedded_ui_requires_both_exact_build_inputs(self):
        with tempfile.TemporaryDirectory() as temporary:
            ui = Path(temporary)
            exe = ui / "app"
            (ui / "bundle.js").write_bytes(b"import 'nsh';")
            (ui / "capabilities.json").write_bytes(b'{"clipboard":true}')
            for data, missing in ((b"runner", "bundle.js"), (b"import 'nsh';", "capabilities.json")):
                exe.write_bytes(data)
                with self.assertRaisesRegex(checker.CheckError, missing):
                    checker.check_embedded_ui(exe, ui)
            exe.write_bytes(b"runner\0import 'nsh';\0{\"clipboard\":true}\0signature")
            checker.check_embedded_ui(exe, ui)

    def test_accepts_linux_package(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            write_linux_package(root)
            report = checker.check('linux', root, write_config(root))
            self.assertIn('XUNDesktop', report)

    def test_rejects_linux_package_without_executable(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            package, _ = write_linux_package(root)
            (package / 'XUNDesktop').unlink()
            with self.assertRaises(checker.CheckError):
                checker.check('linux', root, write_config(root))

    def test_rejects_linux_package_without_executable_bit(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            package, _ = write_linux_package(root)
            (package / 'XUNDesktop').chmod(0o644)
            with self.assertRaises(checker.CheckError):
                checker.check('linux', root, write_config(root))

    def test_rejects_linux_package_with_kernel(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            package, _ = write_linux_package(root)
            (package / 'xun').write_bytes(b'kernel')
            with self.assertRaises(checker.CheckError):
                checker.check('linux', root, write_config(root))

    def test_rejects_linux_archive_without_package(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            config = write_config(root)
            _, archive = write_linux_package(root)
            with tarfile.open(archive, 'w:gz') as bundle:
                bundle.add(config, arcname='nsh.json')
            with self.assertRaises(checker.CheckError):
                checker.check('linux', root, write_config(root))

    def test_rejects_windows_file_version_with_wrong_build(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            write_windows_package(root)
            config = write_config(root)
            config.write_text(json.dumps({**CONFIG, 'build': 2}), encoding='utf-8')
            with self.assertRaisesRegex(checker.check_windows_resources.CheckError, 'file version'):
                checker.check('windows', root, config)

    def test_rejects_invalid_required_sidecar(self):
        for replacement in ('directory', 'empty'):
            with self.subTest(replacement=replacement), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                package, archive = write_windows_package(root)
                add_windows_sidecar(package, archive)
                sidecar = package / 'bin' / 'xun.exe'
                sidecar.unlink()
                if replacement == 'directory':
                    sidecar.mkdir()
                else:
                    sidecar.touch()
                rebuild_zip(package, archive)
                with self.assertRaisesRegex(checker.CheckError, 'kernel sidecar'):
                    checker.check('windows', root, write_config(root), require_sidecar=True)

    def test_rejects_linux_archive_with_stale_executable_or_mode(self):
        for mismatch in ('mode', 'content'):
            with self.subTest(mismatch=mismatch), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                package, archive = write_linux_package(root)
                exe = package / 'XUNDesktop'
                if mismatch == 'mode':
                    exe.chmod(0o644)
                    with tarfile.open(archive, 'w:gz') as bundle:
                        bundle.add(package, arcname=CONFIG['name'])
                    exe.chmod(0o755)
                else:
                    exe.write_bytes(b'new app')
                with self.assertRaisesRegex(checker.CheckError, 'XUNDesktop'):
                    checker.check('linux', root, write_config(root))

    def test_accepts_windows_package(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            write_windows_package(root)
            report = checker.check('windows', root, write_config(root))
            self.assertIn('icon images 2', report)

    def test_rejects_window_policy_drift(self):
        for field, value in [('defaultPosition', 'origin'), ('restoreBounds', True),
                             ('restoreBounds', 0), ('defaultSize', {'width': 960})]:
            with self.subTest(field=field, value=value):
                info = dict(CONFIG, window={**CONFIG['window'], field: value})
                with self.assertRaisesRegex(checker.CheckError, f'window.{field}'):
                    checker.check_app_info(info, 'nsh/app.json', CONFIG)
        with self.assertRaisesRegex(checker.CheckError, 'window.defaultPosition'):
            checker.check_app_info(dict(CONFIG, window={}), 'nsh/app.json', CONFIG)

    def test_rejects_windows_package_without_schemes(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            package, _ = write_windows_package(root)
            info = {key: CONFIG[key] for key in ('name', 'id', 'version')}
            (package / 'nsh' / 'app.json').write_text(
                json.dumps(info), encoding='utf-8')
            with self.assertRaises(checker.CheckError):
                checker.check('windows', root, write_config(root))

    def test_rejects_zip_with_stale_app_json(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            package, archive = write_windows_package(root)
            info = {key: CONFIG[key] for key in ('name', 'id', 'version')}
            with zipfile.ZipFile(archive, 'w') as bundle:
                bundle.write(package / 'XUN Desktop.exe', 'XUN Desktop/XUN Desktop.exe')
                bundle.writestr('XUN Desktop/nsh/app.json', json.dumps(info))
            with self.assertRaises(checker.CheckError):
                checker.check('windows', root, write_config(root))

    def test_rejects_windows_package_without_icon(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            package, _ = write_windows_package(root)
            (package / 'nsh' / 'icon.ico').unlink()
            with self.assertRaises(checker.CheckError):
                checker.check('windows', root, write_config(root))

    def test_rejects_windows_zip_without_executable(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _, archive = write_windows_package(root)
            with zipfile.ZipFile(archive, 'w') as bundle:
                bundle.writestr('README.txt', 'x')
            with self.assertRaises(checker.CheckError):
                checker.check('windows', root, write_config(root))

    def test_accepts_windows_package_with_sidecar(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            package, archive = write_windows_package(root)
            add_windows_sidecar(package, archive)
            report = checker.check('windows', root, write_config(root), require_sidecar=True)
            self.assertIn('icon images 2', report)

    def test_rejects_zip_with_stale_release_files(self):
        for filename in ('XUN Desktop.exe', 'bin/xun.exe', 'README.txt', 'nsh/icon.ico'):
            with self.subTest(filename=filename), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                package, archive = write_windows_package(root)
                add_windows_sidecar(package, archive)
                with (package / filename).open('ab') as output:
                    output.write(b'changed')
                with self.assertRaisesRegex(checker.CheckError, 'content mismatch'):
                    checker.check('windows', root, write_config(root), require_sidecar=True)

    def test_rejects_zip_missing_runtime_dependency(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            package, _ = write_windows_package(root)
            (package / 'dxcompiler.dll').write_bytes(b'runtime')
            with self.assertRaisesRegex(checker.CheckError, 'dxcompiler.dll'):
                checker.check('windows', root, write_config(root))

    def test_rejects_archive_only_kernel(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _, archive = write_windows_package(root)
            with zipfile.ZipFile(archive, 'a') as bundle:
                bundle.writestr('XUN Desktop/xun.exe', b'kernel')
            with self.assertRaisesRegex(checker.CheckError, 'unexpected'):
                checker.check('windows', root, write_config(root))

    def test_rejects_windows_package_without_required_sidecar(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            write_windows_package(root)
            with self.assertRaises(checker.CheckError):
                checker.check('windows', root, write_config(root), require_sidecar=True)

    def test_rejects_windows_sidecar_outside_bin(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            package, archive = write_windows_package(root)
            add_windows_sidecar(package, archive)
            (package / 'xun.exe').write_bytes(b'kernel')
            with self.assertRaises(checker.CheckError):
                checker.check('windows', root, write_config(root), require_sidecar=True)

    def test_accepts_macos_package(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            write_macos_package(root)
            report = checker.check('macos', root, write_config(root))
            self.assertIn('XUNDesktop', report)

    def test_rejects_macos_package_with_wrong_executable(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            app, exe = write_macos_package(root)
            exe.rename(exe.with_name('xrz-app'))
            with self.assertRaises(checker.CheckError):
                checker.check('macos', root, write_config(root))

    def test_rejects_macos_package_with_kernel(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            app, exe = write_macos_package(root)
            (app / 'Contents' / 'Resources' / 'xun').write_bytes(b'kernel')
            with self.assertRaises(checker.CheckError):
                checker.check('macos', root, write_config(root))

    def test_rejects_macos_package_with_wrong_minimum(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            app, _ = write_macos_package(root)
            plist = app / 'Contents' / 'Info.plist'
            with plist.open('rb') as stream:
                info = plistlib.load(stream)
            info['LSMinimumSystemVersion'] = '12.0'
            with plist.open('wb') as stream:
                plistlib.dump(info, stream)
            with self.assertRaises(checker.CheckError):
                checker.check('macos', root, write_config(root))

    def test_accepts_matching_cargo_version(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            write_linux_package(root)
            report = checker.check(
                'linux', root, write_config(root),
                cargo_manifest=write_cargo_manifest(root, CONFIG['version']))
            self.assertIn('XUNDesktop', report)

    def test_rejects_mismatched_cargo_version(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            write_linux_package(root)
            with self.assertRaises(checker.CheckError):
                checker.check(
                    'linux', root, write_config(root),
                    cargo_manifest=write_cargo_manifest(root, '9.9.9'))

    def test_rejects_config_without_name(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            path = root / 'nsh.json'
            path.write_text(json.dumps({'id': 'a', 'version': '1.0.0'}), encoding='utf-8')
            with self.assertRaises(checker.CheckError):
                checker.check('linux', root, path)


if __name__ == '__main__':
    unittest.main()
