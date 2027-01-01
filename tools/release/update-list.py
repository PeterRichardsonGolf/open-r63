#!/usr/bin/env python3
"""update-list.py FOLDER TAG: prints the list of a release (updates.json) from its finished archives.

The launcher reads it before it updates itself (crates/rs3-launch/src/update/list.rs). This refuses an archive that
the launcher would refuse. sign-update.sh runs it."""

import hashlib
import json
import os
import re
import sys
import tarfile
import zipfile

# Platform: the archive's ending, and the ending of its programs.
PLATFORMS = {"linux-x64": (".tar.gz", ""), "windows-x64": (".zip", ".exe")}
# The launcher's own limits: the archive, the number of its files and their size.
LARGEST = 400_000_000
MOST = 1000
UNPACKED = 1_500_000_000


def refuse(why):
    sys.exit(f"update-list.py: {why}")


def files_of(path):
    """The name, size and right to run of each file. Folders have no entry here."""
    if path.endswith(".zip"):
        with zipfile.ZipFile(path) as z:
            if z.testzip():
                refuse(f"{path} is damaged")
            return [(i.filename, i.file_size, True) for i in z.infolist() if not i.is_dir()]
    with tarfile.open(path) as t:
        members = [m for m in t if not m.isdir()]
        for m in members:
            if not m.isreg():
                refuse(f"{m.name} in {path} is no plain file")
        return [(m.name, m.size, bool(m.mode & 0o100)) for m in members]


def entry(folder, tag, platform):
    ending, exe = PLATFORMS[platform]
    top = f"open-r63-{tag}-{platform}"
    path = os.path.join(folder, top + ending)
    if not os.path.isfile(path):
        refuse(f"{path} is missing")
    size = os.path.getsize(path)
    if size > LARGEST:
        refuse(f"{path} is larger than the launcher takes ({LARGEST} bytes)")
    files = files_of(path)
    if len(files) > MOST or sum(f[1] for f in files) > UNPACKED:
        refuse(f"{path} has more in it than the launcher takes")
    names = [f[0].lower() for f in files]
    if len(set(names)) < len(names):
        refuse(f"{path} has a name twice")
    for name in names:
        if not name.startswith(top + "/") or ".." in name.split("/") or re.search(r'[\\:*?"<>|\x00-\x1f]', name):
            refuse(f"{path} has a file with the name {name!r}")
    runs = {f[0] for f in files if f[2]}
    for program in ("open-r63", "rs3"):
        if f"{top}/{program}{exe}" not in runs:
            refuse(f"{path} has no program {program}{exe}")
    with open(path, "rb") as f:
        sha256 = hashlib.file_digest(f, "sha256").hexdigest()
    return {"archive": top + ending, "size": size, "sha256": sha256, "program": "open-r63" + exe}


def main():
    if len(sys.argv) != 3:
        refuse("usage: update-list.py FOLDER TAG")
    folder, tag = sys.argv[1:]
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+(-pre\.[0-9]+)?", tag):
        refuse(f"{tag!r} is no tag of a release")
    platforms = {p: entry(folder, tag, p) for p in PLATFORMS}
    print(json.dumps({"format": 1, "version": tag[1:], "tag": tag, "platforms": platforms}, indent=2))


if __name__ == "__main__":
    main()
