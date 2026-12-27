#!/usr/bin/env python3
"""Zero-comment gate for xun-desktop Rust sources.

Repo discipline: .rs files carry no comments -- code is
self-explanatory. This gate lexically asserts that invariant so a merge
from a pre-discipline branch or a pasted snippet cannot reintroduce
comments unnoticed. The lexer is comment-aware, not line-aware: string
literals ("vless://..."), raw strings (r#"..."#), char literals ('/'),
and lifetimes ('a) never register as comments.

Scope: tracked and non-ignored new .rs files present in the working tree.
Exit codes: 0 = clean, 1 = comment found.
"""
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

PREFIX_RE = re.compile(r'(?:br|cr|b|c|r)(#*)"')


def char_literal_at(s, i):
    """s[i] == "'": return end index (inclusive) if a char literal starts here."""
    j = i + 1
    n = len(s)
    if j >= n:
        return None
    if s[j] == "\\":
        j += 1
        if j >= n:
            return None
        c = s[j]
        if c == "u":
            k = s.find("}", j)
            if k == -1:
                return None
            j = k + 1
        elif c == "x":
            j += 2
    j += 1
    if j < n and s[j] == "'":
        return j
    return None


def raw_string_end(s, i, hashes):
    """i at the opening quote; return index just past the closing `"N#`s."""
    close = '"' + "#" * hashes
    k = s.find(close, i + 1)
    if k == -1:
        return len(s)
    return k + len(close)


def comment_lines(src):
    """Return 1-based line numbers where a comment token starts, ignoring
    strings, raw strings, char literals, and lifetimes."""
    hits = []
    line = 1
    i = 0
    n = len(src)
    state = "code"
    depth = 0

    def skip(end):
        nonlocal line, i
        line += src.count("\n", i, end)
        i = end

    while i < n:
        c = src[i]
        if c == "\n":
            if state == "line":
                state = "code"
            line += 1
            i += 1
            continue
        if state == "code":
            if c == "/" and i + 1 < n and src[i + 1] == "/":
                hits.append(line)
                state = "line"
                i += 2
                continue
            if c == "/" and i + 1 < n and src[i + 1] == "*":
                hits.append(line)
                state = "block"
                depth = 1
                i += 2
                continue
            if c == '"':
                state = "str"
                i += 1
                continue
            if c == "'":
                end = char_literal_at(src, i)
                if end is not None:
                    skip(end + 1)
                    continue
                i += 1
                continue
            m = None
            if c in "bcr" and (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == "_")):
                m = PREFIX_RE.match(src, i)
            if m and m.group(0) in ('b"', 'c"'):
                state = "str"
                skip(m.end())
                continue
            if m:
                hashes = len(m.group(1))
                skip(raw_string_end(src, m.end() - 1, hashes))
                continue
            i += 1
            continue
        if state == "line":
            i += 1
            continue
        if state == "block":
            if c == "/" and i + 1 < n and src[i + 1] == "*":
                depth += 1
                i += 2
                continue
            if c == "*" and i + 1 < n and src[i + 1] == "/" and depth > 0:
                depth -= 1
                if depth == 0:
                    state = "code"
                i += 2
                continue
            i += 1
            continue
        if c == "\\":
            skip(min(i + 2, n))
            continue
        if c == '"':
            state = "code"
        i += 1
        continue
    return sorted(set(hits))


def working_tree_rs_files():
    out = subprocess.run(
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", "*.rs"], cwd=ROOT,
        capture_output=True, text=True, check=True)
    return [f for f in out.stdout.split("\0") if f and os.path.isfile(os.path.join(ROOT, f))]


def main():
    findings = []
    files = working_tree_rs_files()
    for rel in files:
        path = os.path.join(ROOT, rel)
        with open(path, encoding="utf-8") as fh:
            src = fh.read()
        for line in comment_lines(src):
            findings.append((rel, line))
    if findings:
        print(f"[comment-zero] 判红：{len(findings)} 处注释", file=sys.stderr)
        for rel, line in findings:
            print(f"  {rel}:{line}", file=sys.stderr)
        return 1
    print(f"[comment-zero] 通过：{len(files)} 个 .rs 文件零注释")
    return 0


if __name__ == "__main__":
    sys.exit(main())
