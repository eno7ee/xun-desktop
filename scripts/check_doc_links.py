#!/usr/bin/env python3
"""Usage: check_doc_links.py [root]

Scan existing tracked and non-ignored untracked Markdown in the working tree.
"""
import os
import re
import subprocess
import sys
import urllib.parse

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CAPABILITY_MAPS = ("CAPABILITY-MAP.md", "CAPABILITY-MAP-ci.md")
SPEC = re.compile(r"docs/specs/SPEC-[^/]*\.md")

INLINE_LINK = re.compile(r"!?\[[^\]]*\]\(\s*(<[^>]*>|[^)\s]+)(?:\s+[^)]*)?\)")
REFERENCE_LINK = re.compile(r"^\s{0,3}\[([^\]]+)\]:\s*(<[^>]*>|\S+)")
REFERENCE_USE = re.compile(r"(?<!!)\[[^\]]*\]\[([^\]]+)\]")
FENCE = re.compile(r"^\s{0,3}(`{3,}|~{3,})")
INLINE_CODE = re.compile(r"`+[^`]*`+")


def markdown_files(root):
    result = subprocess.run(
        ["git", "-C", root, "ls-files", "-z", "--cached", "--others",
         "--exclude-standard", "--", "*.md"],
        capture_output=True,
        check=True,
    )
    return sorted({name for name in result.stdout.decode().split("\0") if name})


def targets(line):
    for match in INLINE_LINK.finditer(line):
        yield match.group(1), match.group().startswith("!"), None
    reference = REFERENCE_LINK.match(line)
    if reference:
        yield reference.group(2), False, reference.group(1).casefold()


def is_external(target):
    return target.startswith("#") or bool(
        re.match(r"^[a-zA-Z][a-zA-Z0-9+.-]*:", target)
    )


def resolve(source, target):
    target = target.strip()
    if target.startswith("<") and target.endswith(">"):
        target = target[1:-1]
    target = urllib.parse.unquote(target.split("#", 1)[0])
    if not target:
        return None
    return os.path.normpath(os.path.join(os.path.dirname(source), target))


def main(argv):
    root = argv[1] if len(argv) > 1 else ROOT
    broken = []
    specs = set()
    linked_specs = set()
    for name in markdown_files(root):
        path = os.path.join(root, name)
        if not os.path.isfile(path):
            continue
        if SPEC.fullmatch(name):
            specs.add(name)
        is_map = name in CAPABILITY_MAPS
        definitions = {}
        used = set()
        with open(path, encoding="utf-8") as handle:
            in_fence = None
            for number, line in enumerate(handle, 1):
                fence = FENCE.match(line)
                if fence:
                    marker = fence.group(1)
                    if in_fence is None:
                        in_fence = marker
                    elif marker[0] == in_fence[0] and len(marker) >= len(in_fence):
                        in_fence = None
                    continue
                if in_fence is not None:
                    continue
                line = INLINE_CODE.sub("", line)
                if is_map:
                    used.update(label.casefold() for label in REFERENCE_USE.findall(line))
                for target, is_image, label in targets(line):
                    if is_external(target):
                        continue
                    relative = resolve(name, target)
                    if relative is None:
                        continue
                    if not os.path.exists(os.path.join(root, relative)):
                        broken.append(f"{name}:{number}: {target}")
                    elif is_map and not is_image:
                        destination = relative.replace(os.sep, "/")
                        if label is None:
                            linked_specs.add(destination)
                        else:
                            definitions.setdefault(label, destination)
        linked_specs.update(definitions[label] for label in used if label in definitions)
    if broken:
        print("[link-check] 相对链接不可达：", file=sys.stderr)
        for entry in broken:
            print(f"  {entry}", file=sys.stderr)
    missing = specs - linked_specs
    if missing:
        print(f"[link-check] 规格缺少能力图链接，请在 {' 或 '.join(CAPABILITY_MAPS)} "
              "中添加直接链接：", file=sys.stderr)
        for name in sorted(missing):
            print(f"  [规格]({name})", file=sys.stderr)
    if broken or missing:
        return 1
    print("[link-check] Markdown 相对链接全部可达")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
