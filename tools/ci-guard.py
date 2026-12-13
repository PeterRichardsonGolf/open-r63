#!/usr/bin/env python3
"""Keeps game files out of git. CI runs it over every tracked file (`git ls-files`).

A tracked file fails when it starts with the Unreal package magic (`C1 83 2A 9E`), has a game-file
extension (`.u .utx .uax .usx .ukx .rsm .dll .int .exe .bik .rar .zip`, any case), or is larger than
1,048,576 bytes. Each failure prints `guard: <path>: <reason>` and the exit code is 1.

`tools/ci-guard-allow.txt` lists the exempt files: one path or glob per line, `#` starts a comment.
A glob matches one path segment per segment (`*` never crosses a `/`), so keep each entry narrow.

    ci-guard.py   # run from anywhere inside the repo
"""

import fnmatch
import os
import subprocess
import sys

MAGIC = b"\xc1\x83\x2a\x9e"
EXTENSIONS = {
    ".u", ".utx", ".uax", ".usx", ".ukx", ".rsm", ".dll", ".int", ".exe", ".bik", ".rar", ".zip",
}
MAX_SIZE = 1_048_576
ALLOW_FILE = os.path.join("tools", "ci-guard-allow.txt")


def load_allow(root):
    path = os.path.join(root, ALLOW_FILE)
    if not os.path.isfile(path):
        return []
    patterns = []
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.split("#", 1)[0].strip()
            if line:
                patterns.append(line)
    return patterns


def allowed(rel, patterns):
    parts = rel.split("/")
    for pattern in patterns:
        pparts = pattern.split("/")
        if len(pparts) == len(parts) and all(fnmatch.fnmatchcase(p, g) for p, g in zip(parts, pparts)):
            return True
    return False


def reasons(path):
    found = []
    if os.path.splitext(path)[1].lower() in EXTENSIONS:
        found.append("game-file extension")
    if os.path.islink(path) or not os.path.isfile(path):
        return found
    with open(path, "rb") as f:
        if f.read(4) == MAGIC:
            found.append("Unreal package magic")
    size = os.path.getsize(path)
    if size > MAX_SIZE:
        found.append(f"{size} bytes, over {MAX_SIZE}")
    return found


def main(argv=None):
    root = subprocess.run(
        ["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True, check=True
    ).stdout.strip()
    listed = subprocess.run(["git", "ls-files", "-z"], cwd=root, capture_output=True, check=True).stdout
    patterns = load_allow(root)
    failed = False
    for rel in sorted(p for p in listed.decode("utf-8").split("\0") if p):
        if allowed(rel, patterns):
            continue
        for reason in reasons(os.path.join(root, *rel.split("/"))):
            print(f"guard: {rel}: {reason}")
            failed = True
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
