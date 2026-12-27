"""Prepare the unmodified MiSans variable font for embedding in XUN Desktop only."""

import hashlib
from pathlib import Path
import shutil
import sys
import tempfile
import urllib.request
import zipfile

SOURCE = "https://hyperos.mi.com/font-download/MiSans.zip"
DIGEST = "0ddef90648998900175cfdca9a6f087a2544c182f130b0ad4f7e94a03a115e79"
OUTPUT = Path(__file__).resolve().parents[1] / "bin" / "MiSansVF.ttf"


def extract(archive):
    with zipfile.ZipFile(archive) as bundle:
        (entry,) = [item for item in bundle.infolist() if item.filename.endswith("/MiSansVF.ttf")]
        if entry.file_size > 32 * 1024 * 1024:
            raise ValueError("Unexpected MiSans font size")
        data = bundle.read(entry)
    if hashlib.sha256(data).hexdigest() != DIGEST:
        raise ValueError("MiSans checksum mismatch; review the official font and license before updating")
    return data


def main():
    if len(sys.argv) == 2:
        data = extract(sys.argv[1])
    elif len(sys.argv) == 1:
        with tempfile.TemporaryFile() as archive:
            with urllib.request.urlopen(SOURCE, timeout=90) as response:
                shutil.copyfileobj(response, archive)
            data = extract(archive)
    else:
        raise SystemExit("usage: prepare_misans.py [MiSans.zip]")
    OUTPUT.parent.mkdir(exist_ok=True)
    OUTPUT.write_bytes(data)
    print(f"Verified MiSans VF: {OUTPUT}")


if __name__ == "__main__":
    main()
