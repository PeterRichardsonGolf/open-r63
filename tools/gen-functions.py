#!/usr/bin/env python3
"""Writes data/functions-1.60.csv: function starts of the game's DLLs, named (facts only).

Usage: gen-functions.py [GAME_DIR] [OUT_CSV] [--dll NAME]...
       (defaults: $RS3_GAME_DIR or ./game, data/functions-1.60.csv, the DLLs the game runs)

Needs rizin (run it on the dev machine, once per game build; the report then needs no rizin).
Function starts come from rizin's analysis (`aaa`) plus every code export. Each start is named:
  export   the export at that RVA (MSVC-mangled, as exported)
  guard    the UE2 guard string the function's code references (`guard(Class::Method)` keeps
           the name as a UTF-16 string that the function's unwind handler pushes)
Starts that the analysis misses are added from MSVC's 16-byte alignment after int3 padding.
  (empty)  neither: tools/samples-report.py shows it as `sub_<rva>`
Columns: dll, rva (hex), end (hex: the next start or the end of its code section), name,
src (export | guard | sub). The first line is a `#` comment naming the rizin version used.
"""

import bisect
import collections
import csv
import json
import os
import re
import struct
import subprocess
import sys

import importlib.util

_spec = importlib.util.spec_from_file_location(
    "gen_exports", os.path.join(os.path.dirname(os.path.abspath(__file__)), "gen-exports.py"))
gen_exports = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(gen_exports)

DEFAULT_DLLS = ["Core", "Engine", "D3DDrv", "WinDrv", "Window", "IpDrv", "Fire", "R6Abstract",
                "R6Engine", "R6Game", "R6GameService", "R6Weapons", "msvcr71", "msvcp71",
                "SNDDSound3DDLL_ret", "SNDext_ret", "DareAudio", "DareAudioRelease",
                "DareAudioScript", "binkw32", "ogg", "vorbis", "vorbisfile"]
GUARD = re.compile(r"[A-Za-z_][A-Za-z0-9_]*(::~?[A-Za-z_][A-Za-z0-9_]*)+")


def rz(path, cmd):
    out = subprocess.run(["rizin", "-2", "-qc", cmd, path], capture_output=True, text=True).stdout
    return json.loads(out or "[]")


def sections(data):
    """[(va_rva, size, raw, executable)] of a PE image."""
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    nsec, = struct.unpack_from("<H", data, pe + 6)
    opt_size, = struct.unpack_from("<H", data, pe + 20)
    base, = struct.unpack_from("<I", data, pe + 24 + 28)
    out = []
    for i in range(nsec):
        o = pe + 24 + opt_size + 40 * i
        vsize, va, rawsize, raw = struct.unpack_from("<IIII", data, o + 8)
        chars, = struct.unpack_from("<I", data, o + 36)
        out.append((va, min(vsize or rawsize, rawsize), raw, bool(chars & 0x20000000)))
    return base, out


def guard_refs(data, strings):
    """{rva of a code word that holds a guard string's address: name}."""
    base, secs = sections(data)
    want = {struct.pack("<I", va): name for va, name in strings}
    hits = {}
    for va, size, raw, x in secs:
        if not x:
            continue
        code = data[raw:raw + size]
        for i in range(len(code) - 3):
            name = want.get(code[i:i + 4])
            if name:
                hits[va + i] = name
    return hits


def padded_starts(data):
    """Function starts that rizin's analysis misses (code reached only through vtables): MSVC
    starts 99% of functions on 16 bytes, after int3 padding (or nop padding, then accepted only
    before a frame or SEH prologue)."""
    _, secs = sections(data)
    prologue = re.compile(rb"\x55\x8b\xec|\x6a\xff\x68", re.S)
    out = []
    for va, size, raw, x in secs:
        if not x:
            continue
        code = data[raw:raw + size]
        for i in range(16 - va % 16 if va % 16 else 16, size, 16):
            b, prev = code[i], code[i - 1]
            if prev == 0xCC and b != 0xCC:
                out.append(va + i)
            elif prev == 0x90 and b != 0x90 and prologue.match(code, i):
                out.append(va + i)
    return out


def with_ends(starts, secs):
    """[(start, end)] for sorted starts: the end is the next start or the end of the executable
    section holding the start, whichever comes first. Starts outside one are dropped."""
    code = sorted((va, va + size) for va, size, _, x in secs if x)
    starts = sorted(set(starts))
    out = []
    for i, s in enumerate(starts):
        sec = next((e for b, e in code if b <= s < e), None)
        if sec is None:
            continue
        nxt = starts[i + 1] if i + 1 < len(starts) else sec
        out.append((s, min(nxt, sec)))
    return out


def rizin_version():
    out = subprocess.run(["rizin", "-v"], capture_output=True, text=True).stdout
    return out.splitlines()[0].strip() if out else "rizin ?"


def name_starts(starts, exports, refs):
    """[(rva, name, src)] for sorted function starts, given {rva: export}, {ref rva: guard}."""
    starts = sorted(set(starts) | set(exports))
    guard = collections.defaultdict(collections.Counter)
    for at, name in refs.items():
        k = bisect.bisect_right(starts, at) - 1
        if k >= 0:
            guard[starts[k]][name] += 1
    out = []
    for s in starts:
        if s in exports:
            out.append((s, exports[s], "export"))
        elif guard[s]:
            out.append((s, guard[s].most_common(1)[0][0], "guard"))
        else:
            out.append((s, "", "sub"))
    return out


def self_test():
    starts = [0x100, 0x200, 0x300]
    exports = {0x100: "?Tick@AActor@@UAEHMW4ELevelTick@@@Z", 0x180: "?Foo@A@@QAEXXZ"}
    refs = {0x2f0: "ULevel::Hidden", 0x350: "ULevel::Other", 0x360: "ULevel::Other"}
    got = name_starts(starts, exports, refs)
    want = [(0x100, exports[0x100], "export"), (0x180, exports[0x180], "export"),
            (0x200, "ULevel::Hidden", "guard"), (0x300, "ULevel::Other", "guard")]
    img = bytearray(0x400)
    img[0:2] = b"MZ"
    struct.pack_into("<I", img, 0x3C, 0x40)
    img[0x40:0x44] = b"PE\0\0"
    struct.pack_into("<HH", img, 0x44, 0x14C, 1)
    struct.pack_into("<H", img, 0x54, 0xE0)
    sec = 0x58 + 0xE0
    struct.pack_into("<8sIIII", img, sec, b".text", 0x100, 0x1000, 0x100, 0x200)
    struct.pack_into("<I", img, sec + 36, 0x60000020)
    code = 0x200
    img[code:code + 0x100] = b"\x8b" * 0x100           # filler: not padding
    img[code + 0x1f] = 0xCC                             # int3 before 0x1020: a start
    img[code + 0x2f] = 0x90                             # nop before 0x1030, no prologue: not
    img[code + 0x3f] = 0x90                             # nop before 0x1040, push ebp; mov ebp, esp
    img[code + 0x40:code + 0x43] = b"\x55\x8b\xec"
    pads = padded_starts(bytes(img))
    ends = with_ends([0x1000, 0x1040, 0x3000], [(0x1000, 0x100, 0, True), (0x3000, 0x80, 0, True)])
    ok = ends == [(0x1000, 0x1040), (0x1040, 0x1100), (0x3000, 0x3080)] and got == want and pads == [0x1020, 0x1040] and GUARD.fullmatch("UObject::~UObject") and not GUARD.fullmatch("Hello world")
    print(f"self-test: {'ok' if ok else f'FAIL got {got}'}")
    return 0 if ok else 1


def main():
    if "--self-test" in sys.argv:
        return self_test()
    argv = sys.argv[1:]
    dlls = []
    while "--dll" in argv:
        i = argv.index("--dll")
        dlls.append(argv[i + 1])
        del argv[i:i + 2]
    here = os.path.dirname(os.path.abspath(__file__))
    game = argv[0] if argv else os.environ.get("RS3_GAME_DIR", "game")
    out = argv[1] if len(argv) > 1 else os.path.join(here, "..", "data", "functions-1.60.csv")
    files = {f.lower(): f for f in os.listdir(os.path.join(game, "system"))}
    rows = []
    for stem in dlls or DEFAULT_DLLS:
        f = files.get(stem.lower() + ".dll")
        if not f:
            continue
        path = os.path.join(game, "system", f)
        data = open(path, "rb").read()
        base, _ = sections(data)
        fns = rz(path, "aaa; aflj")
        starts = [fn["offset"] - base for fn in fns if fn.get("offset", 0) >= base]
        starts += padded_starts(data)
        exports = {rva: name for rva, name, code in gen_exports.exports(data) if code}
        strings = [(s["vaddr"], s["string"]) for s in rz(path, "izj")
                   if s.get("type") == "utf16le" and GUARD.fullmatch(s["string"])]
        named = name_starts(starts, exports, guard_refs(data, strings))
        ends = dict(with_ends([r for r, _, _ in named], sections(data)[1]))
        for rva, name, src in named:
            if rva in ends:
                rows.append((f, f"{rva:08x}", f"{ends[rva]:08x}", name, src))
        print(f"{f}: {sum(1 for r in rows if r[0] == f)} functions", file=sys.stderr)
    with open(out, "w", newline="") as fh:
        fh.write(f"# tools/gen-functions.py, {rizin_version()}\n")
        w = csv.writer(fh, lineterminator="\n")
        w.writerow(("dll", "rva", "end", "name", "src"))
        w.writerows(rows)
    c = collections.Counter(r[4] for r in rows)
    print(f"{len(rows)} functions ({dict(c)}) -> {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
