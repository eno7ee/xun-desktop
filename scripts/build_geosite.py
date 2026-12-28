"""Rebuild the small, project-authored offline GeoSite database without network access."""
import hashlib
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "resources/geo"


def varint(value):
    result = bytearray()
    while value > 127:
        result.append((value & 127) | 128)
        value >>= 7
    result.append(value)
    return bytes(result)


def field(number, value):
    return varint(number << 3 | 2) + varint(len(value)) + value


def build(source):
    sections = {}
    for line in source.splitlines():
        name, *domains = line.split()
        if not domains or name in sections or not re.fullmatch("[a-z0-9-]+", name):
            raise ValueError(f"invalid or duplicate category: {name}")
        entry = field(1, name.upper().encode("ascii"))
        for domain in domains:
            if not re.fullmatch(r"[a-z0-9-]+(?:\.[a-z0-9-]+)*", domain):
                raise ValueError(f"invalid domain: {domain}")
            # Domain.Type.Domain (2) matches the domain and its subdomains.
            entry += field(2, b"\x08\x02" + field(2, domain.encode("ascii")))
        sections[name] = field(1, entry)
    return b"".join(sections.values())


if __name__ == "__main__":
    data = build((SOURCE / "domains.txt").read_text(encoding="ascii"))
    (SOURCE / "geosite.dat").write_bytes(data)
    (SOURCE / "SHA256SUMS").write_text(
        f"{hashlib.sha256(data).hexdigest()}  geosite.dat\n", encoding="ascii", newline="\n")
