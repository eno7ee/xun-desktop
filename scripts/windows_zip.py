"""Rebuild the final Windows archive without changing the signed payload."""

from pathlib import Path
import shutil
import time
import zipfile

from package_time import source_epoch


def write_zip(package, archive, epoch):
    timestamp = time.gmtime(epoch)[:6]
    with zipfile.ZipFile(archive, "x") as bundle:
        for path in [package, *sorted(package.rglob("*"), key=Path.as_posix)]:
            if path.is_symlink() or not (path.is_dir() or path.is_file()):
                raise ValueError(f"unexpected package entry: {path}")
            name = path.relative_to(package.parent).as_posix()
            if path.is_dir():
                info = zipfile.ZipInfo(name + "/", timestamp)
                info.create_system = 3
                info.external_attr = (0o40755 << 16) | 0x10
                bundle.writestr(info, b"")
            else:
                info = zipfile.ZipInfo(name, timestamp)
                info.create_system = 3
                info.external_attr = 0o100644 << 16
                info.compress_type = zipfile.ZIP_DEFLATED
                with path.open("rb") as src, bundle.open(info, "w") as dst:
                    shutil.copyfileobj(src, dst)


if __name__ == "__main__":
    write_zip(Path("bundle/XUN Desktop"), Path("bundle/XUN Desktop.zip"), source_epoch())
