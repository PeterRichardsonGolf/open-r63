#!/usr/bin/env python3
"""Writes data/exports-1.60.csv: every named export of the game's DLLs (facts only).

Usage: gen-exports.py [GAME_DIR] [OUT_CSV]      (defaults: $RS3_GAME_DIR or ./game, data/exports-1.60.csv)
       gen-exports.py --self-test

Columns: dll, rva (hex), name (as exported, MSVC-mangled), code (1 when the RVA is in an
executable section, 0 for data such as vftables). Forwarded exports are skipped. Ordinal-only
exports are written as `#<ordinal>`. tools/samples-report.py names translated blocks with it.
"""

import csv
import glob
import os
import struct
import sys


def exports(data):
    """[(rva, name, code)] of a PE image's export table."""
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    if data[pe:pe + 4] != b"PE\0\0":
        raise ValueError("not a PE file")
    nsec, = struct.unpack_from("<H", data, pe + 6)
    opt_size, = struct.unpack_from("<H", data, pe + 20)
    opt = pe + 24
    magic, = struct.unpack_from("<H", data, opt)
    dd = opt + (96 if magic == 0x10B else 112)
    exp_rva, exp_size = struct.unpack_from("<II", data, dd)
    secs = []
    for i in range(nsec):
        o = opt + opt_size + 40 * i
        vsize, va, rawsize, raw = struct.unpack_from("<IIII", data, o + 8)
        chars, = struct.unpack_from("<I", data, o + 36)
        secs.append((va, max(vsize, rawsize), raw, bool(chars & 0x20000000)))

    def off(rva):
        for va, size, raw, _ in secs:
            if va <= rva < va + size:
                return rva - va + raw
        raise ValueError(f"rva {rva:#x} outside the sections")

    def is_code(rva):
        return any(va <= rva < va + size and x for va, size, _, x in secs)

    if not exp_rva:
        return []
    d = off(exp_rva)
    base, nfun, nname, afun, aname, aord = struct.unpack_from("<IIIIII", data, d + 16)
    funcs = struct.unpack_from(f"<{nfun}I", data, off(afun)) if nfun else ()
    names = struct.unpack_from(f"<{nname}I", data, off(aname)) if nname else ()
    ords = struct.unpack_from(f"<{nname}H", data, off(aord)) if nname else ()
    named = {}
    for n, o in zip(names, ords):
        s = off(n)
        named.setdefault(o, data[s:data.index(b"\0", s)].decode("latin-1"))
    out = []
    for i, rva in enumerate(funcs):
        if not rva or exp_rva <= rva < exp_rva + exp_size:  # unused slot, or a forwarder
            continue
        out.append((rva, named.get(i, f"#{base + i}"), int(is_code(rva))))
    return sorted(out)


def self_test():
    """A synthetic PE with one code and one data export, one forwarder, one ordinal-only."""
    img = bytearray(0x400)
    img[0:2] = b"MZ"
    struct.pack_into("<I", img, 0x3C, 0x40)
    img[0x40:0x44] = b"PE\0\0"
    struct.pack_into("<HH", img, 0x44, 0x14C, 2)        # machine, 2 sections
    struct.pack_into("<H", img, 0x54, 0xE0)              # optional header size
    struct.pack_into("<H", img, 0x58, 0x10B)             # PE32
    struct.pack_into("<II", img, 0x58 + 96, 0x2000, 0x100)  # export directory
    sec = 0x58 + 0xE0
    struct.pack_into("<8sIIII", img, sec, b".text", 0x100, 0x1000, 0x100, 0x200)
    struct.pack_into("<I", img, sec + 36, 0x60000020)
    struct.pack_into("<8sIIII", img, sec + 40, b".rdata", 0x200, 0x2000, 0x200, 0x300)
    struct.pack_into("<I", img, sec + 40 + 36, 0x40000040)
    e = 0x300  # file offset of rva 0x2000
    struct.pack_into("<IIIIII", img, e + 16, 1, 4, 3, 0x2040, 0x2050, 0x2060)
    struct.pack_into("<4I", img, e + 0x40, 0x1010, 0x2180, 0x2090, 0x1020)  # code, data, forwarder, code
    struct.pack_into("<3I", img, e + 0x50, 0x20A0, 0x20B0, 0x20C0)
    struct.pack_into("<3H", img, e + 0x60, 0, 1, 2)
    img[e + 0xA0:e + 0xA5] = b"Tick\0"
    img[e + 0xB0:e + 0xB6] = b"VTbl_\0"
    img[e + 0xC0:e + 0xC4] = b"Fwd\0"
    got = exports(bytes(img))
    want = [(0x1010, "Tick", 1), (0x1020, "#4", 1), (0x2180, "VTbl_", 0)]
    ok = got == want
    print(f"self-test: {'ok' if ok else f'FAIL got {got}'}")
    return 0 if ok else 1


def main():
    if "--self-test" in sys.argv:
        return self_test()
    here = os.path.dirname(os.path.abspath(__file__))
    game = sys.argv[1] if len(sys.argv) > 1 else os.environ.get("RS3_GAME_DIR", "game")
    out = sys.argv[2] if len(sys.argv) > 2 else os.path.join(here, "..", "data", "exports-1.60.csv")
    rows = []
    for path in sorted(glob.glob(os.path.join(game, "system", "*.dll")), key=str.lower):
        dll = os.path.basename(path)
        for rva, name, code in exports(open(path, "rb").read()):
            rows.append((dll, f"{rva:08x}", name, code))
    with open(out, "w", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(("dll", "rva", "name", "code"))
        w.writerows(rows)
    print(f"{len(rows)} exports from {len({r[0] for r in rows})} DLLs -> {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
