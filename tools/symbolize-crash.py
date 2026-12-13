#!/usr/bin/env python3
"""Annotates the guest addresses in a crash.txt with 1.60 DLL export names.

Usage: symbolize-crash.py CRASH_TXT [MODULES_TXT] [EXPORTS_CSV]

MODULES_TXT defaults to the modules.txt next to the crash file (lines: base size name, hex).
EXPORTS_CSV defaults to data/exports-1.60.csv (dll,rva,name,code: names are facts about the
1.60 binaries). Only the `error`, `recent blocks` and `threads` sections are touched. An address
inside a module becomes `dll!export+0xoff` when an export starts within 64 KiB below it,
otherwise `dll+0xrva`. Addresses outside every module, and thread lines that already carry a name
in parentheses, are left alone.
"""

import bisect
import os
import re
import sys

WINDOW = 0x10000
SECTIONS = ("error", "recent blocks", "threads")
HEX = re.compile(r"(?<![0-9A-Za-z_])(?:0x)?([0-9a-f]{8})(?![0-9A-Za-z_])")


def parse_modules(text):
    """[(base, size, lowercase name)] from modules.txt."""
    out = []
    for line in text.splitlines():
        parts = line.split()
        if len(parts) >= 3:
            try:
                out.append((int(parts[0], 16), int(parts[1], 16), parts[2].lower()))
            except ValueError:
                pass
    return out


def parse_exports(text):
    """{dll: ([sorted rvas], [names])} from exports-1.60.csv."""
    raw = {}
    for line in text.splitlines()[1:]:
        parts = line.split(",")
        if len(parts) >= 3:
            raw.setdefault(parts[0].lower(), []).append((int(parts[1], 16), parts[2]))
    out = {}
    for dll, rows in raw.items():
        rows.sort()
        out[dll] = ([r for r, _ in rows], [n for _, n in rows])
    return out


def symbolize(addr, modules, exports):
    for base, size, name in modules:
        if base <= addr < base + size:
            rva = addr - base
            rvas, names = exports.get(name, ([], []))
            i = bisect.bisect_right(rvas, rva) - 1
            if i >= 0 and rva - rvas[i] < WINDOW:
                off = rva - rvas[i]
                return f"{name}!{names[i]}" + (f"+{off:#x}" if off else "")
            return f"{name}+{rva:#x}"
    return None


def annotate(text, modules, exports):
    out = []
    section = None
    for line in text.splitlines(keepends=True):
        if line.startswith("== "):
            section = line[3:].split(" ==")[0].strip()
        elif section in SECTIONS:
            line = _annotate_line(line, modules, exports)
        out.append(line)
    return "".join(out)


def _annotate_line(line, modules, exports):
    def sub(m):
        if line[m.end():].startswith(" ("):
            return m.group(0)
        sym = symbolize(int(m.group(1), 16), modules, exports)
        return f"{m.group(0)} [{sym}]" if sym else m.group(0)

    return HEX.sub(sub, line)


def main(argv):
    if not 2 <= len(argv) <= 4:
        print(__doc__, file=sys.stderr)
        return 2
    crash = argv[1]
    here = os.path.dirname(os.path.abspath(__file__))
    mods = argv[2] if len(argv) > 2 else os.path.join(os.path.dirname(os.path.abspath(crash)), "modules.txt")
    exps = argv[3] if len(argv) > 3 else os.path.join(here, "..", "data", "exports-1.60.csv")
    sys.stdout.write(annotate(open(crash).read(), parse_modules(open(mods).read()), parse_exports(open(exps).read())))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
