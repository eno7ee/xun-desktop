#!/usr/bin/env python3
"""Check the output of `nsh package` against the app's nsh.json.

The expected layout follows nsh 0.12.0: Windows writes `<name>/<name>.exe`,
`nsh/icon.ico` and `<name>.zip`; Linux writes `<name>/<executable>`,
desktop/AppStream metadata and `<name>.tar.gz`.

Usage:
  python3 scripts/check_nsh_package.py --target linux --out .nsh/out
"""

import argparse
import json
import os
from pathlib import Path
import plistlib
import sys
import tarfile
import tomllib
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_windows_resources

MACOS_MINIMUM = '14.0'


class CheckError(Exception):
    pass


def executable_name(name):
    value = ''.join(character for character in name if character.isascii() and character.isalnum())
    return value or 'App'


def windows_stem(name):
    value = ''.join(
        character for character in name
        if ord(character) >= 32 and ord(character) != 127
        and character not in '<>:"/\\|?*')
    value = value.rstrip('. ').lstrip()
    return value or 'App'


def load_config(path):
    try:
        data = json.loads(Path(path).read_text(encoding='utf-8'))
    except (OSError, json.JSONDecodeError) as error:
        raise CheckError(f'cannot read {path}: {error}')
    if not isinstance(data, dict):
        raise CheckError(f'{path} is not a JSON object')
    for key in ('name', 'id', 'version'):
        if not isinstance(data.get(key), str) or not data[key]:
            raise CheckError(f'{path} lacks a non-empty {key!r}')
    build = data.get('build', 1)
    if isinstance(build, bool) or not isinstance(build, int) or build < 1:
        raise CheckError(f'{path} has an invalid build: {build!r}')
    schemes = data.get('schemes', [])
    if not isinstance(schemes, list) or any(
            not isinstance(scheme, str) or not scheme for scheme in schemes):
        raise CheckError(f'{path} has invalid schemes: {schemes!r}')
    return data


def require_directory(path, label):
    if not path.is_dir():
        raise CheckError(f'missing {label}: {path}')
    return path


def require(path, label):
    if path.is_symlink() or not path.is_file() or not path.stat().st_size:
        raise CheckError(f'missing or empty {label}: {path}')
    return path


def check_app_info(info, label, config):
    if not isinstance(info, dict):
        raise CheckError(f'{label} is not a JSON object')
    for key in ('name', 'id', 'version'):
        if info.get(key) != config[key]:
            raise CheckError(
                f'{label} {key} is {info.get(key)!r}, expected {config[key]!r}')
    expected = config.get('schemes', [])
    actual = info.get('schemes', [])
    if actual != expected:
        raise CheckError(
            f'{label} schemes {actual!r} != nsh.json schemes {expected!r}')
    window = config.get('window', {})
    packaged = info.get('window', {})
    if not isinstance(window, dict) or not isinstance(packaged, dict):
        raise CheckError(f'{label} invalid window configuration')
    for key in ('titleBar', 'defaultPosition', 'restoreBounds', 'defaultSize', 'minSize', 'maxSize',
                'resizable', 'maximizable', 'closeOnPress'):
        if key in window and (type(packaged.get(key)) is not type(window[key])
                              or packaged.get(key) != window[key]):
            raise CheckError(f'{label} window.{key} differs from nsh.json')


def check_app_json(nsh_dir, config, *, macos=False):
    path = require(nsh_dir / 'app.json', 'nsh/app.json')
    try:
        info = json.loads(path.read_text(encoding='utf-8'))
    except (OSError, json.JSONDecodeError) as error:
        raise CheckError(f'cannot read {path}: {error}')
    check_app_info(info, path, config)
    if not macos and 'singleInstance' in config and info.get('singleInstance') is not config['singleInstance']:
        raise CheckError(f'{path} singleInstance differs from nsh.json')
    if config.get('entry'):
        require(nsh_dir / 'bundle.nshc', 'nsh/bundle.nshc')
        policy = require(nsh_dir / 'capabilities.json', 'nsh/capabilities.json')
        try:
            grants = json.loads(policy.read_text(encoding='utf-8'))
        except (OSError, json.JSONDecodeError) as error:
            raise CheckError(f'cannot read {policy}: {error}') from error
        declared = config.get('capabilities', {})
        if not isinstance(declared, dict) or not isinstance(grants, dict):
            raise CheckError(f'{policy} expected a capabilities object')
        defaults = {
            'network': {'hosts': [], 'http': []},
            'process': {'execute': [], 'exit': False, 'env': []},
            'fs': {'read': [], 'write': []},
            'statusBar': False, 'picker': False,
        }
        for key in grants.keys() | declared.keys():
            expected = declared.get(key, defaults.get(key))
            if (key not in grants or key not in declared and key not in defaults
                    or json.dumps(grants[key], sort_keys=True) != json.dumps(expected, sort_keys=True)):
                raise CheckError(f'{policy} capability {key} differs from nsh.json')
    return info


def check_embedded_ui(exe, ui):
    data = require(exe, 'standalone executable').read_bytes()
    for name in ('bundle.js', 'capabilities.json'):
        if require(ui / name, name).read_bytes() not in data:
            raise CheckError(f'{exe} lacks embedded {name}')


def manifest_version(path):
    try:
        with Path(path).open('rb') as stream:
            data = tomllib.load(stream)
    except (OSError, tomllib.TOMLDecodeError) as error:
        raise CheckError(f'cannot read {path}: {error}')
    version = data.get('package', {}).get('version')
    if not isinstance(version, str) or not version:
        raise CheckError(f'{path} lacks package.version')
    return version


def reject_kernel(root, allowed=()):
    allowed = {path.resolve() for path in allowed}
    for path in root.rglob('*'):
        if path.is_file() and path.name in ('xun', 'xun.exe', 'xray-rs', 'xray-rs.exe'):
            if path.resolve() not in allowed:
                raise CheckError(f'unexpected kernel in package: {path}')


def check_archive(package, archive, entries):
    expected = {
        path.relative_to(package.parent).as_posix(): path
        for path in package.rglob('*') if path.is_file()
    }
    for name, packed in entries:
        path = expected.pop(name, None)
        if path is None:
            raise CheckError(f'{archive.name}: unexpected or duplicate file {name}')
        with path.open('rb') as source:
            while chunk := source.read(1024 * 1024):
                if packed.read(len(chunk)) != chunk:
                    raise CheckError(f'{archive.name}: content mismatch for {name}')
            if packed.read(1):
                raise CheckError(f'{archive.name}: content mismatch for {name}')
    if expected:
        raise CheckError(f'{archive.name} lacks {", ".join(sorted(expected))}')


def zip_entries(bundle):
    for entry in bundle.infolist():
        if not entry.is_dir():
            with bundle.open(entry) as packed:
                yield entry.filename, packed


def tar_entries(bundle, executable):
    for entry in bundle:
        if entry.isdir():
            continue
        if not entry.isfile():
            raise CheckError(f'unexpected archive entry: {entry.name}')
        if entry.name == executable and not entry.mode & 0o111:
            raise CheckError(f'archive executable is not executable: {entry.name}')
        with bundle.extractfile(entry) as packed:
            yield entry.name, packed


def check_windows(out, config, require_sidecar=False, embedded_ui=None):
    name = config['name']
    package = require_directory(out / name, 'package directory')
    exe = require(package / f'{windows_stem(name)}.exe', 'application executable')
    check_app_json(package / 'nsh', config)
    if embedded_ui is not None:
        check_embedded_ui(exe, embedded_ui)
    require(package / 'nsh' / 'icon.ico', 'nsh/icon.ico')
    sidecar = package / 'bin' / 'xun.exe'
    if require_sidecar:
        require(sidecar, 'kernel sidecar')
        require(package / 'README.txt', 'package README')
    archive = require(out / f'{name}.zip', 'zip archive')
    with zipfile.ZipFile(archive) as bundle:
        check_archive(package, archive, zip_entries(bundle))
    report = check_windows_resources.check(
        exe.read_bytes(), config['version'], name, windows_stem(name), file_build=config.get('build', 1))
    reject_kernel(package, (sidecar,) if require_sidecar else ())
    return f'windows: {exe.name}; {report}'


def check_linux(out, config):
    name = config['name']
    identifier = config['id']
    package = require_directory(out / name, 'package directory')
    exe = require(package / executable_name(name), 'application executable')
    if not os.access(exe, os.X_OK):
        raise CheckError(f'application executable is not executable: {exe}')
    require(package / f'{identifier}.desktop', 'desktop entry')
    require(package / f'{identifier}.metainfo.xml', 'AppStream metadata')
    require(package / f'{identifier}.png', 'package icon')
    check_app_json(package / 'nsh', config)
    archive = require(out / f'{name}.tar.gz', 'tar.gz archive')
    with tarfile.open(archive, 'r:gz') as bundle:
        check_archive(package, archive, tar_entries(bundle, f'{name}/{exe.name}'))
    reject_kernel(package)
    return f'linux: {exe.name}'


def check_macos(out, config, embedded_ui=None):
    name = config['name']
    executable = executable_name(name)
    app = require_directory(out / f'{name}.app', 'app bundle')
    exe = require(app / 'Contents' / 'MacOS' / executable, 'app executable')
    if not os.access(exe, os.X_OK):
        raise CheckError(f'app executable is not executable: {exe}')
    plist_path = require(app / 'Contents' / 'Info.plist', 'Info.plist')
    try:
        with plist_path.open('rb') as stream:
            info = plistlib.load(stream)
    except (OSError, plistlib.InvalidFileException) as error:
        raise CheckError(f'cannot read {plist_path}: {error}')
    expected = {
        'CFBundleExecutable': executable,
        'CFBundleIdentifier': config['id'],
        'CFBundleShortVersionString': config['version'],
        'CFBundleVersion': str(config.get('build', 1)),
        'CFBundlePackageType': 'APPL',
    }
    for key, value in expected.items():
        if info.get(key) != value:
            raise CheckError(f'Info.plist {key} is {info.get(key)!r}, expected {value!r}')
    if info.get('CFBundleIconFile') not in ('AppIcon', 'AppIcon.icns'):
        raise CheckError(f'Info.plist CFBundleIconFile is {info.get("CFBundleIconFile")!r}')
    if info.get('LSMinimumSystemVersion') != MACOS_MINIMUM:
        raise CheckError(
            f'Info.plist LSMinimumSystemVersion is {info.get("LSMinimumSystemVersion")!r}, '
            f'expected {MACOS_MINIMUM!r}')
    check_app_json(app / 'Contents' / 'Resources' / 'nsh', config, macos=True)
    if embedded_ui is not None:
        check_embedded_ui(exe, embedded_ui)
    require(app / 'Contents' / 'Resources' / 'AppIcon.icns', 'app icon')
    reject_kernel(app)
    return f'macos: {exe.name}; version {config["version"]}'


def check(target, out, config_path, require_sidecar=False, cargo_manifest=None, embedded_ui=None):
    config = load_config(config_path)
    if embedded_ui is not None and (not config.get('entry') or target not in ('windows', 'macos')):
        raise CheckError('embedded UI requires a Windows or macOS mixed package')
    if cargo_manifest is not None:
        version = manifest_version(cargo_manifest)
        if config['version'] != version:
            raise CheckError(
                f"nsh.json version {config['version']!r} != {cargo_manifest} version {version!r}")
    if target == 'windows':
        return check_windows(out, config, require_sidecar, embedded_ui)
    if target == 'linux':
        return check_linux(out, config)
    if target == 'macos':
        return check_macos(out, config, embedded_ui)
    raise CheckError(f'unsupported target: {target}')


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--target', required=True, choices=('linux', 'macos', 'windows'))
    parser.add_argument('--out', required=True, type=Path)
    parser.add_argument('--config', default='nsh.json', type=Path)
    parser.add_argument('--embedded-ui', type=Path,
                        help='verify embedded UI against the output of nsh build --release')
    parser.add_argument('--require-sidecar', action='store_true',
                        help='windows: require the kernel sidecar and README in the package and zip')
    parser.add_argument('--cargo-manifest', type=Path,
                        help='compare nsh.json version with this Cargo.toml package.version')
    args = parser.parse_args()
    try:
        report = check(args.target, args.out, args.config, args.require_sidecar,
                       args.cargo_manifest, args.embedded_ui)
    except (OSError, CheckError, check_windows_resources.CheckError, zipfile.BadZipFile, tarfile.TarError) as error:
        print(f'error: {error}', file=sys.stderr)
        return 1
    print(f'==> {report}')
    return 0


if __name__ == '__main__':
    sys.exit(main())
