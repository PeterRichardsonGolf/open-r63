#!/usr/bin/env python3
"""Writes THIRD-PARTY-LICENSES.txt: the licences of everything linked into the two programs of a
release, rs3 and open-r63.

The crates come from `cargo metadata` (their folders and licences) and `cargo tree` (which of them
this target and these features really link in). Crates used only by tests, build scripts and
procedural macros are left out, because their code is not in the binary. `sdl3-src` is a build
dependency too, but its C code (SDL) is linked in, so it is listed.

Each crate's own licence files are copied. A crate that ships none needs a text in
`tools/release/licenses/`: `<crate>.txt`, or `<licence id>.txt` for a licence whose text names no
copyright holder. Anything else fails, with every such crate named. Licence files inside our own
crates (code ported from other projects) are listed as well.

    third-party-licenses.py --target x86_64-unknown-linux-gnu --features steam-controller-bundled \\
        --out THIRD-PARTY-LICENSES.txt [--rust-notices COPYRIGHT-library.html] [--extra "TITLE=FILE"]
"""

import argparse
import html.parser
import json
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TEXTS = os.path.join(ROOT, "tools", "release", "licenses")
# The packages of the two programs.
PACKAGES = ("rs3-tools", "rs3-launcher")
# Build dependencies whose code ends up in the binary.
LINKED_BUILD_DEPS = {"sdl3-src"}
# Slint offers a choice of licences: we use it under this one, and its text alone is copied.
SLINT = ("LicenseRef-Slint-", "GPL-3.0-only")
LICENCE_NAME = re.compile(r"(^|[-_. ])(un)?(licen[sc]e|copying|copyright|notice)s?([-_. ]|$)", re.I)
LICENCE_DIR = re.compile(r"^licen[sc]es?$", re.I)
CODE_EXTENSIONS = {
    ".c", ".cc", ".cpp", ".cs", ".h", ".hpp", ".html", ".java", ".js", ".json", ".m", ".pl", ".py",
    ".rs", ".sh", ".toml", ".yml", ".yaml",
}


class LicenceError(Exception):
    pass


def linked_names(tree):
    """`(name, version)` of every crate in `cargo tree --prefix none -f "{p}"` output."""
    names = set()
    for line in tree.splitlines():
        parts = line.split()
        if len(parts) >= 2:
            names.add((parts[0], parts[1].removeprefix("v")))
    return names


def is_linked_dep(dep, by_id):
    package = by_id[dep["pkg"]]
    if any("proc-macro" in t["kind"] for t in package["targets"]):
        return False
    kinds = {k["kind"] for k in dep["dep_kinds"]}
    return None in kinds or ("build" in kinds and package["name"] in LINKED_BUILD_DEPS)


def select(metadata, tree, program=PACKAGES[0]):
    """The packages linked into `program`, sorted by name and version."""
    by_id = {p["id"]: p for p in metadata["packages"]}
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    names = linked_names(tree)
    todo = [p["id"] for p in metadata["packages"] if p["name"] == program and p["source"] is None]
    if not todo:
        raise LicenceError(f"{program} is not in the cargo metadata")
    seen = set()
    while todo:
        at = todo.pop()
        if at in seen:
            continue
        seen.add(at)
        for dep in nodes[at]["deps"]:
            package = by_id[dep["pkg"]]
            # `cargo metadata` also turns on features that only test programs use; `cargo tree`
            # does not, so it has the last word.
            wanted = (package["name"], package["version"]) in names or package["name"] in LINKED_BUILD_DEPS
            if wanted and is_linked_dep(dep, by_id):
                todo.append(dep["pkg"])
    found = [by_id[i] for i in seen]
    missing = names - {(p["name"], p["version"]) for p in found}
    if missing:
        listed = ", ".join(f"{n} {v}" for n, v in sorted(missing))
        raise LicenceError(f"cargo tree lists crates that cargo metadata does not link: {listed}")
    return sorted(found, key=lambda p: (p["name"], p["version"]))


def licence_files(package):
    """Every licence file in the crate's folder, nested ones included (bundled C code has its own)."""
    folder = os.path.dirname(package["manifest_path"])
    found = set()
    for at, dirs, files in os.walk(folder):
        dirs[:] = sorted(d for d in dirs if d not in {".git", "target"})
        for name in files:
            if os.path.splitext(name)[1].lower() in CODE_EXTENSIONS:
                continue
            if LICENCE_NAME.search(name) or LICENCE_DIR.match(os.path.basename(at)):
                found.add(os.path.join(at, name))
    if package.get("license_file"):
        named = os.path.join(folder, package["license_file"])
        if os.path.isfile(named):
            found.add(os.path.normpath(named))
    return sorted(found)


def known_text(package, texts):
    """Our copy of the licence text of a crate that ships none, or `None`."""
    names = [package["name"]]
    expression = (package.get("license") or "").replace("/", " OR ")
    # Only a plain choice between licences: any one of them will do.
    if not re.search(r"\bAND\b|[()]", expression):
        names += ["-".join(choice.split()) for choice in expression.split(" OR ") if choice.strip()]
    for name in names:
        path = os.path.join(texts, name + ".txt")
        if os.path.isfile(path):
            return path
    return None


def read(path):
    with open(path, "rb") as f:
        text = f.read().decode("utf-8", errors="replace")
    return text.replace("\r\n", "\n").replace("\f", "").strip("\n")


class Pool:
    """The licence texts, each kept once and numbered in the order they are first used."""

    def __init__(self):
        self.numbers = {}
        self.texts = []

    def add(self, text):
        key = " ".join(text.split())
        if not key:
            raise LicenceError("a licence file is empty")
        if key not in self.numbers:
            self.texts.append(text.strip("\n"))
            self.numbers[key] = len(self.texts)
        return self.numbers[key]


class Notices(html.parser.HTMLParser):
    """Turns the Rust toolchain's COPYRIGHT-library.html into text; its licence texts go to the pool."""

    BLOCKS = {"p", "div", "h1", "h2", "h3", "li", "ul", "details", "summary", "br"}

    def __init__(self, pool):
        super().__init__(convert_charrefs=True)
        self.pool, self.out, self.pre, self.skip = pool, [], None, 0

    def handle_starttag(self, tag, attrs):
        if tag in {"head", "script", "style"}:
            self.skip += 1
        elif tag == "pre":
            self.pre = []
        elif tag in self.BLOCKS:
            self.out.append("\n")

    def handle_endtag(self, tag):
        if tag in {"head", "script", "style"}:
            self.skip -= 1
        elif tag == "pre" and self.pre is not None:
            self.out.append(f" text {self.pool.add(''.join(self.pre))}\n")
            self.pre = None
        elif tag in self.BLOCKS:
            self.out.append("\n")

    def handle_data(self, data):
        if self.pre is not None:
            self.pre.append(data)
        elif not self.skip:
            self.out.append(re.sub(r"\s+", " ", data))

    def text(self):
        lines = (" ".join(line.split()) for line in "".join(self.out).split("\n"))
        return "\n".join(line for line in lines if line)


def render(packages, texts, rust_notices=None, extras=()):
    """The whole file's text. Raises `LicenceError` naming every crate without a licence."""
    pool = Pool()
    crates, ported, missing = [], [], []
    for p in packages:
        files = licence_files(p)
        if p["source"] is None:
            folder = os.path.dirname(p["manifest_path"])
            for path in files:
                where = f"crates/{os.path.basename(folder)}/{os.path.relpath(path, folder).replace(os.sep, '/')}"
                ported.append(f"{where}: text {pool.add(read(path))}")
            continue
        if not files:
            known = known_text(p, texts)
            if known is None:
                missing.append(f"{p['name']} {p['version']} ({p.get('license') or 'no licence named'})")
                continue
            files = [known]
        licence = p.get("license") or "see the text"
        if SLINT[0] in licence and SLINT[1] in licence.split(" OR "):
            licence = SLINT[1]
            files = [f for f in files if os.path.basename(f).startswith(licence)]
            if not files:
                raise LicenceError(f"{p['name']} {p['version']} has no text of {licence}")
        numbers = sorted({pool.add(read(path)) for path in files})
        line = f"{p['name']} {p['version']} ({licence}): text " + ", ".join(map(str, numbers))
        if p.get("repository"):
            line += f"\n    {p['repository']}"
        crates.append(line)
    if missing:
        raise LicenceError(
            "no licence file and no known licence text (add one to tools/release/licenses/): " + ", ".join(missing)
        )
    out = [
        "Third-party licences",
        "====================",
        "",
        "The programs rs3 and open-r63 contain code from the projects below. Each entry names the numbered",
        "licence texts that apply to it; the texts follow the lists. Where an entry offers a choice of",
        "licences, any one of them may be used.",
        "",
        "Rust crates (SDL's own code is in sdl3-src)",
        "-------------------------------------------",
        *crates,
    ]
    if ported:
        out += ["", "Code and fonts from other projects (see CREDITS.md)", "-" * 51, *ported]
    for title, path in extras:
        out += ["", title, "-" * len(title), f"text {pool.add(read(path))}"]
    if rust_notices:
        parser = Notices(pool)
        parser.feed(read(rust_notices))
        parser.close()
        out += ["", "The Rust standard library", "-------------------------", parser.text()]
    for n, text in enumerate(pool.texts, 1):
        out += ["", "=" * 80, f"Text {n}", "=" * 80, "", text]
    return "\n".join(out) + "\n"


def cargo(*args):
    p = subprocess.run([os.environ.get("CARGO", "cargo"), *args], cwd=ROOT, stdout=subprocess.PIPE, check=True)
    return p.stdout.decode("utf-8")


def main(argv=None):
    ap = argparse.ArgumentParser(description="Collect the licences of everything linked into rs3 and open-r63.")
    ap.add_argument("--target", required=True)
    ap.add_argument("--features", default="")
    ap.add_argument("--out", required=True)
    ap.add_argument("--rust-notices", help="the toolchain's share/doc/rust/COPYRIGHT-library.html")
    ap.add_argument("--extra", action="append", default=[], metavar="TITLE=FILE")
    args = ap.parse_args(argv)
    try:
        extras = [tuple(e.split("=", 1)) for e in args.extra]
        if any(len(e) != 2 for e in extras):
            raise LicenceError("--extra needs TITLE=FILE")
        found = {}
        for program in PACKAGES:
            manifest = os.path.join("crates", program, "Cargo.toml")
            options = ["--manifest-path", manifest, "--locked", "--features", args.features]
            metadata = cargo("metadata", "--format-version", "1", "--filter-platform", args.target, *options)
            tree = cargo(
                "tree", "--target", args.target, "-e", "normal,no-proc-macro", "--prefix", "none", "-f", "{p}", *options
            )
            found.update((p["id"], p) for p in select(json.loads(metadata), tree, program))
        packages = sorted(found.values(), key=lambda p: (p["name"], p["version"]))
        text = render(packages, TEXTS, args.rust_notices, extras)
    except (LicenceError, OSError, subprocess.CalledProcessError) as e:
        print(f"third-party-licenses: {e}", file=sys.stderr)
        return 1
    with open(args.out, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)
    print(f"third-party-licenses: {sum(p['source'] is not None for p in packages)} crates")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
