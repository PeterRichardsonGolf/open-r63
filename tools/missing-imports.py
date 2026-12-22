#!/usr/bin/env -S python3 -I
"""List what a mod's DLLs import that no hosted DLL offers.

    tools/missing-imports.py [--rs3 PATH | --exports FILE] PACK_DLL...

Prints `dll function` for each such import (`#n` for one by ordinal), sorted. Imports from the game's
or the mod's own DLLs are listed too: those DLLs are loaded, not hosted. The offered names come from
`rs3 host-exports` (default: `target/debug/rs3`), or from a FILE with its output.
"""
import argparse
import struct
import subprocess
import sys
from pathlib import Path


def imports(data):
    """(dll, function) for each entry of a 32-bit PE file's import table."""
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    if data[:2] != b"MZ" or data[pe:pe + 4] != b"PE\0\0":
        raise ValueError("not a PE file")
    sections, opt_size = struct.unpack_from("<H12xH", data, pe + 6)
    opt = pe + 24
    if struct.unpack_from("<H", data, opt)[0] != 0x10B:
        raise ValueError("not a 32-bit PE file")
    table = [struct.unpack_from("<8x4I", data, opt + opt_size + 40 * i) for i in range(sections)]

    def at(rva):
        for size, start, raw_size, raw in table:
            if start <= rva < start + max(size, raw_size):
                return raw + rva - start
        raise ValueError(f"address 0x{rva:x} is in no section")

    def text(rva):
        start = at(rva)
        return data[start:data.index(b"\0", start)].decode("latin-1")

    directory = struct.unpack_from("<I", data, opt + 96 + 8)[0]
    if directory == 0:
        return
    entry = at(directory)
    while True:
        lookup, _, _, name, thunks = struct.unpack_from("<5I", data, entry)
        if name == 0:
            return
        dll, slot = text(name).lower(), at(lookup or thunks)
        while (v := struct.unpack_from("<I", data, slot)[0]) != 0:
            yield dll, f"#{v & 0xFFFF}" if v >> 31 else text(v + 2)
            slot += 4
        entry += 20


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--rs3", default="target/debug/rs3")
    ap.add_argument("--exports", type=Path)
    ap.add_argument("dlls", nargs="+", type=Path, metavar="PACK_DLL")
    a = ap.parse_args()
    listing = a.exports.read_text() if a.exports else subprocess.run(
        [a.rs3, "host-exports"], check=True, stdout=subprocess.PIPE, text=True).stdout
    offered = {tuple(line.split(" ", 1)) for line in listing.splitlines()}
    for dll, name in sorted({i for p in a.dlls for i in imports(p.read_bytes())} - offered):
        print(dll, name)


if __name__ == "__main__":
    sys.exit(main())
