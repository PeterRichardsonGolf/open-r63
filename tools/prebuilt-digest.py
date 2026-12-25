#!/usr/bin/env python3
"""Records and checks the source digest of our prebuilt UnrealScript packages.

`data/prebuilt/sources.digest` holds one line per package,
`<package-file> sha256:<sources> sha256:<package>`.

- The sources digest is SHA-256 over every input file of the package's `mods-src/<mod>` folder,
  sorted by path relative to that folder (with `/`): the relative path, a NUL byte, the file bytes
  and a NUL byte. The inputs are `Classes/*.uc` for both mods, plus `Textures/*.dds`,
  `StaticMeshes/*.ase` and `SmartTarget.int` for smart-target and `stubs/**/*.uc` for ect-fix. It covers our own source only.
- The package digest is SHA-256 over the committed `data/prebuilt/<package-file>` bytes (our own
  compiled package).

`--check` fails when the sources or the package bytes differ from the recorded digests, and when
`data/prebuilt/SmartTarget.int` differs from `mods-src/smart-target/SmartTarget.int`.

    prebuilt-digest.py --write   # record the digests of the current sources and packages
    prebuilt-digest.py --check   # exit 1 with `stale: <file>` when a prebuilt file is out of date

A maintainer rebuilds a package and runs `--write` in the same commit as its source change; CI runs
`--check`, so a stale package fails it.
"""

import argparse
import glob
import hashlib
import os
import sys

# Package file -> the mods-src folder it is built from.
PACKAGES = {"SmartTarget.u": "smart-target", "ECTFix.u": "ect-fix"}
# Each mod's input files, as globs relative to its mods-src folder.
INPUTS = {
    "smart-target": ["Classes/*.uc", "Textures/*.dds", "StaticMeshes/*.ase", "SmartTarget.int"],
    "ect-fix": ["Classes/*.uc", "stubs/**/*.uc"],
}
# Prebuilt files copied as-is from mods-src: data/prebuilt/<name> -> mods-src/<path>.
COPIES = {"SmartTarget.int": "smart-target/SmartTarget.int"}
DIGEST_FILE = os.path.join("data", "prebuilt", "sources.digest")


def inputs(root, mod):
    base = os.path.join(root, "mods-src", mod)
    rels = set()
    for pattern in INPUTS[mod]:
        for path in glob.glob(os.path.join(base, pattern), recursive=True):
            if os.path.isfile(path):
                rels.add(os.path.relpath(path, base).replace(os.sep, "/"))
    return base, sorted(rels)


def digest(root, mod):
    base, rels = inputs(root, mod)
    h = hashlib.sha256()
    for rel in rels:
        h.update(rel.encode("utf-8") + b"\0")
        with open(os.path.join(base, *rel.split("/")), "rb") as f:
            h.update(f.read())
        h.update(b"\0")
    return "sha256:" + h.hexdigest()


def read_bytes(path):
    try:
        with open(path, "rb") as f:
            return f.read()
    except FileNotFoundError:
        return None


def current(root):
    return {pkg: digest(root, mod) for pkg, mod in PACKAGES.items()}


def package_digest(root, pkg):
    data = read_bytes(os.path.join(root, "data", "prebuilt", pkg))
    return None if data is None else "sha256:" + hashlib.sha256(data).hexdigest()


def read_recorded(root):
    path = os.path.join(root, DIGEST_FILE)
    if not os.path.isfile(path):
        return {}
    recorded = {}
    with open(path) as f:
        for line in f:
            parts = line.split()
            if len(parts) == 3:
                recorded[parts[0]] = (parts[1], parts[2])
    return recorded


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    mode = ap.add_mutually_exclusive_group(required=True)
    mode.add_argument("--write", action="store_true", help="record the current source and package digests")
    mode.add_argument("--check", action="store_true", help="fail if a package's sources or bytes changed")
    ap.add_argument("--root", default=os.path.dirname(os.path.dirname(os.path.abspath(__file__))),
                    help="repository root (default: this script's repository)")
    args = ap.parse_args(argv)

    now = current(args.root)
    if args.write:
        built = {pkg: package_digest(args.root, pkg) for pkg in now}
        missing = [pkg for pkg, b in built.items() if b is None]
        for pkg in missing:
            print(f"missing: {pkg}")
        if missing:
            return 1
        os.makedirs(os.path.dirname(os.path.join(args.root, DIGEST_FILE)), exist_ok=True)
        with open(os.path.join(args.root, DIGEST_FILE), "w") as f:
            for pkg, d in now.items():
                f.write(f"{pkg} {d} {built[pkg]}\n")
        return 0

    recorded = read_recorded(args.root)
    bad = False
    for pkg, d in now.items():
        built = package_digest(args.root, pkg)
        if built is None:
            print(f"missing: {pkg}")
            bad = True
        elif recorded.get(pkg) != (d, built):
            print(f"stale: {pkg}")
            bad = True
    for name, src in COPIES.items():
        copy = read_bytes(os.path.join(args.root, "data", "prebuilt", name))
        if copy is None:
            print(f"missing: {name}")
            bad = True
        elif copy != read_bytes(os.path.join(args.root, "mods-src", *src.split("/"))):
            print(f"stale: {name}")
            bad = True
    if not bad:
        print("prebuilt packages match their sources")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
