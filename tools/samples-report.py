#!/usr/bin/env python3
"""Names an `RS3_SAMPLE` run's samples: host functions, translated blocks, guest DLLs.

Usage: samples-report.py SESSION_DIR [PERF_MAP] [--top N] [--callers REGEX] [--exports CSV] [--exports-only]
                         [--inclusive]
       samples-report.py --self-test

Translated blocks are named `Dll!Class::Method+0xoff` by the nearest function start at or below
them: the code exports (`data/exports-1.60.csv`, tools/gen-exports.py) and the function starts
with their guard names (`data/functions-1.60.csv`, tools/gen-functions.py); unnamed starts show
as `sub_<rva>`. No rizin is needed at report time. --exports-only skips the function starts. The report prints
cost groups (translated code, x86-jit runtime and helpers, d3d8, dsound, win-api, libc, ...),
translated time per guest DLL, and the top guest functions by self samples.

With the session's stacks.txt (frame-pointer walks; complete in a build with
RUSTFLAGS="-C force-frame-pointers=yes"), it also prints inclusive time per function and,
for --callers, which callers the samples whose leaf matches REGEX came through.

--inclusive adds the guest functions' inclusive cost from the session's guest-stacks.txt (the
guest's own EBP chain at each sample): the samples with the function anywhere in the stack,
once per sample even under recursion. The chain follows frame-pointer code only.

SESSION_DIR holds samples.txt, maps.txt and modules.txt from the run. PERF_MAP is the
`/tmp/perf-<pid>.map` the run wrote with RS3_PERF_MAP=1 (translated blocks); without it,
translated code shows as anonymous memory. Run it on the machine that ran the game (the
binaries in maps.txt must be the ones that ran).
"""

import bisect
import collections
import os
import re
import subprocess
import sys

EXPORTS_CSV = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "data", "exports-1.60.csv")
FUNCTIONS_CSV = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "data", "functions-1.60.csv")

# MSVC special names: ??<code>Class@@ -> Class::<what>
_SPECIAL = {"0": None, "1": "~", "2": "operator new", "3": "operator delete", "4": "operator=",
            "8": "operator==", "9": "operator!=", "A": "operator[]", "C": "operator->",
            "D": "operator*", "G": "operator-", "H": "operator+", "Y": "operator+=",
            "_G": "`scalar deleting dtor'", "_E": "`vector deleting dtor'", "R": "operator()",
            "X": "operator*=", "_0": "operator/=", "Z": "operator-=", "K": "operator/",
            "M": "operator<", "N": "operator<=", "O": "operator>", "P": "operator>=",
            "7": "operator!", "E": "operator++", "F": "operator--", "I": "operator&",
            "S": "operator~", "T": "operator^", "U": "operator|", "_4": "operator&=",
            "_5": "operator|=", "_6": "operator^=", "B": "operator cast"}


def short(mangled):
    """`Class::Method` from an MSVC-mangled export name (enough to read a profile, not a full
    demangler: no arguments, templates shown as `Name<>`). Plain names come back unchanged."""
    if not mangled.startswith("?"):
        return mangled
    body = mangled[1:]
    special = None
    if body.startswith("?"):
        code = body[1:3] if body[1] == "_" else body[1]
        if code not in _SPECIAL:
            return mangled
        special, body = code, body[1 + len(code):]
    scope = body.split("@@", 1)[0]
    parts, i = [], 0
    while i < len(scope):
        if scope.startswith("?$", i):  # template: ?$Name@args... up to the scope's end
            j = scope.find("@", i + 2)
            parts.append(scope[i + 2:j if j > 0 else len(scope)] + "<>")
            break
        j = scope.find("@", i)
        parts.append(scope[i:] if j < 0 else scope[i:j])
        if j < 0:
            break
        i = j + 1
    parts = [x for x in parts if x]
    if special is not None:
        cls = parts[0] if parts else "?"
        what = _SPECIAL[special]
        name = cls.split("<")[0] if what is None else ("~" + cls.split("<")[0] if what == "~" else what)
        return "::".join(list(reversed(parts)) + [name])
    if not parts:
        return mangled
    return "::".join(reversed(parts[1:])) + ("::" if len(parts) > 1 else "") + parts[0]


class Exports:
    """Function starts of the guest DLLs. Rows are (dll, rva, name, code, end): `code` 0 for data
    exports (never names code), `end` the function's end RVA (the next start, or its code
    section's end) or None when unknown (export rows). Names an address by the nearest start at
    or below it, unless the address is past that start's end."""

    def __init__(self, rows):
        self.by_dll = collections.defaultdict(list)
        self.spelling = {}
        for row in rows:
            dll, rva, name, code = row[:4]
            end = row[4] if len(row) > 4 else None
            self.spelling.setdefault(dll.lower(), dll.rsplit(".", 1)[0])
            if int(code):
                self.by_dll[dll.lower()].append((rva, name, end))
        for v in self.by_dll.values():
            v.sort(key=lambda x: x[0])
        self.keys = {d: [r for r, _, _ in v] for d, v in self.by_dll.items()}

    @classmethod
    def load(cls, exports_csv, functions_csv=None):
        """From the function starts when given (unnamed ones as `sub_<rva>`), and the exports
        for any DLL the starts do not cover. A file that does not load is reported on stderr."""
        import csv
        loaded = {}
        for path, conv in ((exports_csv, export_row), (functions_csv, function_row)):
            if not path:
                continue
            try:
                with open(path, newline="") as f:
                    r = csv.reader(l for l in f if not l.startswith("#"))
                    next(r, None)
                    loaded[conv] = [conv(x) for x in r]
            except (OSError, ValueError, IndexError) as e:
                print(f"samples-report: {path} did not load ({e}); names will be missing",
                      file=sys.stderr)
        funcs = loaded.get(function_row, [])
        covered = {r[0].lower() for r in funcs}
        return cls(funcs + [r for r in loaded.get(export_row, []) if r[0].lower() not in covered])

    def name(self, dll, rva):
        """`Dll!Class::Method+0xoff`; `Dll!?+0x<rva>` below the first start, past a start's
        end (a gap, or after the last function of a code section), or without starts."""
        stem = self.spelling.get(dll.lower(), dll.rsplit(".", 1)[0])
        v = self.by_dll.get(dll.lower(), [])
        k = bisect.bisect_right(self.keys.get(dll.lower(), []), rva) - 1
        if k < 0 or (v[k][2] is not None and rva >= v[k][2]):
            return f"{stem}!?+0x{rva:x}"
        return f"{stem}!{short(v[k][1])}+0x{rva - v[k][0]:x}"


def export_row(r):
    """An exports-1.60.csv row (dll, rva, name, code) as an Exports row (no known end)."""
    return r[0], int(r[1], 16), r[2], int(r[3]), None


def function_row(r):
    """A functions-1.60.csv row (dll, rva, end, name, src) as an Exports row."""
    rva = int(r[1], 16)
    return r[0], rva, r[3] or f"sub_{rva:x}", 1, int(r[2], 16)


def split_name(label):
    """("Dll!Func", offset) from a `Dll!Func+0xoff` label."""
    head, off = label.rsplit("+0x", 1)
    return head, int(off, 16)


def host_group(area, label, exe="rs3"):
    """The host cost group of a non-translated sample: its module, or for our own binary (`exe`,
    the run's executable; bench copies have other names) the crate its function belongs to."""
    if area.startswith("anonymous"):
        return "x86-jit runtime (dispatcher, Machine)"
    if area in ("[vdso]", "[vsyscall]"):
        return "kernel (vdso)"
    if area.startswith("libc.so") or area.startswith("ld-linux"):
        return "libc"
    if area.startswith("libm.so"):
        return "libm"
    if re.match(r"lib(vulkan|nvidia|GLX|EGL|drm)|.*(radeon|amdvlk|intel|lvp|dri)", area):
        return "GPU driver"
    if area != exe and not area.startswith("rs3"):
        return area
    fn = label.split(" ", 1)[1] if " " in label else label
    m = re.match(r"<?(?:<)?([A-Za-z_][A-Za-z0-9_]*)::", fn)
    crate = m.group(1) if m else "?"
    if crate == "x86_jit":
        if re.search(r"x86_jit::(mmx|x87|sse|fpu|helpers?|ops|string|flags)\b", fn):
            return "x86-jit helpers"
        return "x86-jit runtime (dispatcher, Machine)"
    return {"d3d8": "d3d8", "dsound": "dsound", "win_api": "win-api"}.get(crate, f"host {crate}")



def read_maps(path):
    out = []
    for line in open(path):
        parts = line.split(maxsplit=5)
        lo, hi = (int(x, 16) for x in parts[0].split("-"))
        out.append((lo, hi, int(parts[2], 16), parts[5].strip() if len(parts) > 5 else ""))
    return out


def load_segments(path):
    """(file offset, size, vaddr) of each LOAD segment."""
    segs = []
    try:
        text = subprocess.run(["readelf", "-lW", path], capture_output=True, text=True).stdout
    except OSError:
        return segs
    for line in text.splitlines():
        p = line.split()
        if p and p[0] == "LOAD":
            segs.append((int(p[1], 16), int(p[4], 16), int(p[2], 16)))
    return segs


def symbols(path):
    syms = {}
    for flags in (["-C", "--defined-only"], ["-C", "-D", "--defined-only"]):
        try:
            text = subprocess.run(["nm", *flags, path], capture_output=True, text=True).stdout
        except OSError:
            continue
        for line in text.splitlines():
            p = line.split(" ", 2)
            if len(p) == 3 and p[1] in "tTwWiI":
                syms.setdefault(int(p[0], 16), p[2])
    keys = sorted(syms)
    return keys, syms


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    top = 40
    if "--top" in sys.argv:
        top = int(sys.argv[sys.argv.index("--top") + 1])
        args = [a for a in args if a != str(top)]
    exports_csv, functions_csv = EXPORTS_CSV, FUNCTIONS_CSV
    if "--exports" in sys.argv:
        exports_csv = sys.argv[sys.argv.index("--exports") + 1]
        args = [a for a in args if a != exports_csv]
    if "--exports-only" in sys.argv:
        functions_csv = None
    callers = None
    if "--callers" in sys.argv:
        callers = sys.argv[sys.argv.index("--callers") + 1]
        args = [a for a in args if a != callers]
    inclusive = "--inclusive" in sys.argv
    session = args[0]
    perf_map = args[1] if len(args) > 1 else None
    samples = []
    for l in open(f"{session}/samples.txt"):
        p = l.split()
        if len(p) == 3:
            samples.append((int(p[0], 16), int(p[1], 16), int(p[2])))
        elif len(p) == 2:
            samples.append((int(p[0], 16), 0, int(p[1])))
    maps = read_maps(f"{session}/maps.txt")
    # The executable is the first file mapped (the lowest addresses of a non-PIE or PIE image).
    exe = next((p.rsplit("/", 1)[-1] for _, _, _, p in maps if p.startswith("/")), "rs3")
    starts = [m[0] for m in maps]
    mods = []
    for l in open(f"{session}/modules.txt"):
        b, sz, n = l.split(maxsplit=2)
        mods.append((int(b, 16), int(b, 16) + int(sz, 16), n.strip()))
    jit = []
    if perf_map:
        for l in open(perf_map):
            a, sz, n = l.split(maxsplit=2)
            jit.append((int(a, 16), int(sz, 16), n.strip()))
        jit.sort()
    jit_starts = [j[0] for j in jit]
    ex = Exports.load(exports_csv, functions_csv)
    ex_only = Exports.load(exports_csv)
    mod_base = {n.lower(): b for b, e, n in mods}

    def guest_fn(dll, eip):
        base = mod_base.get(dll.lower())
        return None if base is None else ex.name(dll, eip - base)
    sym_cache, seg_cache = {}, {}

    def name(pc):
        """(area, function-or-block label) for a host address."""
        k = bisect.bisect_right(jit_starts, pc) - 1
        if k >= 0 and pc < jit[k][0] + jit[k][1]:
            m = re.fullmatch(r"g([0-9a-f]{8})", jit[k][2])
            eip = int(m.group(1), 16) if m else 0
            dll = next((n for b, e, n in mods if b <= eip < e), "?")
            return f"guest {dll}", f"guest {dll} block {eip:08x}"
        k = bisect.bisect_right(starts, pc) - 1
        if k < 0 or pc >= maps[k][1]:
            return "?", f"? {pc:x}"
        lo, _, off, path = maps[k]
        if not path.startswith("/"):
            area = path or "anonymous (JIT arena: dispatch loop / unnamed code)"
            return area, f"{area} {pc:x}"
        if path not in sym_cache:
            sym_cache[path] = symbols(path)
            seg_cache[path] = load_segments(path)
        file_off = pc - lo + off
        vaddr = next((file_off - fo + va for fo, sz, va in seg_cache[path] if fo <= file_off < fo + sz),
                     file_off)
        keys, syms = sym_cache[path]
        j = bisect.bisect_right(keys, vaddr) - 1
        label = syms[keys[j]] if j >= 0 else f"{vaddr:x}"
        short = path.rsplit("/", 1)[-1]
        return short, f"{short} {label[:110]}"

    total = sum(n for _, _, n in samples)
    by_area = collections.Counter()
    by_fn = collections.Counter()
    libc_callers = collections.Counter()
    by_guest = collections.Counter()
    guest_hot = collections.defaultdict(collections.Counter)  # function -> offset -> samples
    by_dll = collections.Counter()
    by_group = collections.Counter()
    for pc, ret, n in samples:
        area, label = name(pc)
        by_area[area] += n
        by_fn[label] += n
        m = re.fullmatch(r"guest (\S+) block ([0-9a-f]{8})", label)
        if m:
            dll = m.group(1)
            by_dll[dll] += n
            by_group["guest (translated code)"] += n
            g = guest_fn(dll, int(m.group(2), 16))
            if g:
                fn, off = split_name(g)
                by_guest[fn] += n
                guest_hot[fn][off] += n
        else:
            by_group[host_group(area, label, exe)] += n
        if area.startswith("libc"):
            libc_callers[name(ret)[1] if ret else "?"] += n
    pct = lambda v, t=total: f"{100 * v / t:6.2f}%"
    print(f"samples {total}")
    print("--- by cost group")
    for k, v in by_group.most_common():
        print(f"{pct(v)}  {k}")
    print("--- translated time by guest DLL")
    for k, v in by_dll.most_common():
        print(f"{pct(v)}  {k}")
    print("--- by area")
    for k, v in by_area.most_common(15):
        print(f"{pct(v)}  {k}")
    print("--- by function / block")
    for k, v in by_fn.most_common(top):
        print(f"{pct(v)}  {k}")
    if by_guest:
        print("--- translated time by guest function, self (nearest function start at or below; +0x ="
              " the hottest block's offset, max = the largest offset seen; [after X] = the export"
              " below an unnamed function)")
        for k, v in by_guest.most_common(top):
            hot = guest_hot[k].most_common(1)[0][0]
            near = ""
            m = re.fullmatch(r"(\w+)!sub_([0-9a-f]+)", k)
            if m:  # an unnamed function: the export below it (same object file, usually)
                near = f"  [after {ex_only.name(m.group(1) + '.dll', int(m.group(2), 16)).split('+0x')[0]}]"
            print(f"{pct(v)}  {k}+0x{hot:x}  (max +0x{max(guest_hot[k]):x}){near}")
    print("--- host time by function, outside translated code")
    host_fn = collections.Counter({k: v for k, v in by_fn.items() if not k.startswith("guest ")})
    for k, v in host_fn.most_common(top):
        print(f"{pct(v)}  {k}")
    print("--- libc time by the word at the stack pointer (the caller, for leaf functions)")
    for k, v in libc_callers.most_common(15):
        print(f"{pct(v)}  {k}")
    if inclusive:
        try:
            gstacks = parse_guest_stacks(open(f"{session}/guest-stacks.txt").read())
        except OSError:
            print("--- guest inclusive: no guest-stacks.txt in the session")
            gstacks = []
        named = []
        for n, frames in gstacks:
            labels = []
            for eip in frames:
                dll = next((nm for b, e, nm in mods if b <= eip < e), None)
                g = guest_fn(dll, eip) if dll else None
                labels.append(split_name(g)[0] if g else f"? {eip:08x}")
            named.append((n, labels))
        gtotal = sum(n for n, _ in named)
        if gtotal:
            print(f"--- guest functions, inclusive (guest-stacks.txt, {gtotal} samples;"
                  " guest regs = last block exit; may lag one block; EBP-frame code only)")
            for k, v in collections.Counter(inclusive_counts(named)).most_common(top):
                print(f"{100 * v / gtotal:5.1f}%  {k}")
    try:
        lines = open(f"{session}/stacks.txt").read().split("\n")
    except OSError:
        return
    stacks = []
    for l in lines:
        p = l.split()
        if len(p) >= 2:
            stacks.append((int(p[0]), [int(p[1], 16)] + [int(x, 16) - 1 for x in p[2:]]))
    stotal = sum(n for n, _ in stacks)
    if not stotal:
        return
    incl = collections.Counter()
    for n, frames in stacks:
        for label in {name(a)[1] for a in frames}:
            incl[label] += n
    print(f"--- inclusive (stacks.txt, {stotal} samples)")
    for k, v in incl.most_common(top):
        print(f"{100 * v / stotal:5.1f}%  {k}")
    if callers:
        rx = re.compile(callers)
        via = collections.Counter()
        hit = 0
        for n, frames in stacks:
            labels = [name(a)[1] for a in frames]
            if not rx.search(labels[0]):
                continue
            hit += n
            outer = [l for l in labels[1:] if not rx.search(l)][:4]
            via[" <- ".join(outer) or "?"] += n
        print(f"--- callers of /{callers}/ ({100 * hit / stotal:.1f}% of samples)")
        for k, v in via.most_common(top):
            print(f"{100 * v / stotal:5.1f}%  {k}")


def inclusive_counts(stacks):
    """Samples per function with the function anywhere in the stack, once per sample even when it
    recurses. `stacks`: (count, [function, ...]) pairs."""
    incl = collections.Counter()
    for n, frames in stacks:
        for fn in set(frames):
            incl[fn] += n
    return dict(incl)


def parse_guest_stacks(text):
    """guest-stacks.txt (`count eip ret ret ...`) as (count, [eip, ret - 1, ...]): a return address
    minus one lies inside the calling function, even for a call that ends it."""
    out = []
    for l in text.splitlines():
        p = l.split()
        if len(p) >= 2:
            out.append((int(p[0]), [int(p[1], 16)] + [int(x, 16) - 1 for x in p[2:]]))
    return out


def self_test():
    """Naming checks on synthetic exports (no game files, no session)."""
    ex = Exports([
        ("Engine.dll", 0x1000, "?Tick@AActor@@UAEHMW4ELevelTick@@@Z", 1),
        ("Engine.dll", 0x2000, "??0FColor@@QAE@XZ", 1),
        ("Engine.dll", 0x2800, "??_7AActor@@6B@", 0),
        ("Engine.dll", 0x3000, "??1UObject@@UAE@XZ", 1),
        ("Core.dll", 0x500, "appMemcpy", 1),
        ("Core.dll", 0x900, "?Foo@Inner@Outer@@QAEXXZ", 1),
    ])
    checks = [
        (ex.name("Engine.dll", 0x1000), "Engine!AActor::Tick+0x0"),
        (ex.name("engine.dll", 0x1234), "Engine!AActor::Tick+0x234"),
        (ex.name("Engine.dll", 0x2010), "Engine!FColor::FColor+0x10"),
        # data exports (a vftable) never name code
        (ex.name("Engine.dll", 0x2900), "Engine!FColor::FColor+0x900"),
        (ex.name("Engine.dll", 0x3004), "Engine!UObject::~UObject+0x4"),
        (ex.name("Engine.dll", 0x0fff), "Engine!?+0xfff"),
        (ex.name("Core.dll", 0x501), "Core!appMemcpy+0x1"),
        (ex.name("Core.dll", 0x90a), "Core!Outer::Inner::Foo+0xa"),
        (ex.name("R6Game.dll", 0x10), "R6Game!?+0x10"),
        (short("??4UD3DRenderDevice@@QAEAAV0@ABV0@@Z"), "UD3DRenderDevice::operator="),
        (short("??0?$TArray@E@@QAE@XZ"), "TArray<>::TArray"),
        (short("_cdecl_thing"), "_cdecl_thing"),
        (short("??XFMatrix@@QAEXV0@@Z"), "FMatrix::operator*="),
        (short("??_0FCoords@@QAEAAV0@ABVFRotator@@@Z"), "FCoords::operator/="),
        (Exports([export_row(["Engine.dll", "1000", "?Tick@AActor@@UAEHMW4ELevelTick@@@Z", "1"]),
                  function_row(["Engine.dll", "1800", "1900", "", "sub"]),
                  function_row(["Engine.dll", "1900", "1a00", "ULevel::Hidden", "guard"])]).name("Engine.dll", 0x1810),
         "Engine!sub_1800+0x10"),
        (Exports([function_row(["Engine.dll", "1900", "1a00", "ULevel::Hidden", "guard"])]).name("Engine.dll", 0x1904),
         "Engine!ULevel::Hidden+0x4"),
        # function rows carry their end (the next start or the section end): an address past
        # it, in a gap or after the last function, names no function
        (Exports([function_row(["Engine.dll", "1000", "1080", "?Tick@AActor@@UAEHMW4ELevelTick@@@Z", "export"]),
                  function_row(["Engine.dll", "1100", "1200", "", "sub"])]).name("Engine.dll", 0x107f),
         "Engine!AActor::Tick+0x7f"),
        (Exports([function_row(["Engine.dll", "1000", "1080", "?Tick@AActor@@UAEHMW4ELevelTick@@@Z", "export"]),
                  function_row(["Engine.dll", "1100", "1200", "", "sub"])]).name("Engine.dll", 0x1090),
         "Engine!?+0x1090"),
        (Exports([function_row(["Engine.dll", "1000", "1080", "?Tick@AActor@@UAEHMW4ELevelTick@@@Z", "export"]),
                  function_row(["Engine.dll", "1100", "1200", "", "sub"])]).name("Engine.dll", 0x5000),
         "Engine!?+0x5000"),
        (split_name("Engine!AActor::Tick+0x234"), ("Engine!AActor::Tick", 0x234)),
        (host_group("rs3", "rs3 x86_jit::mmx::int_helper"), "x86-jit helpers"),
        (host_group("rs3", "rs3 x86_jit::Machine::run"), "x86-jit runtime (dispatcher, Machine)"),
        (host_group("rs3", "rs3 <d3d8::Device as core::ops::Drop>::drop"), "d3d8"),
        (host_group("rs3", "rs3 dsound::mixer::mix"), "dsound"),
        (host_group("libc.so.6", "libc.so.6 memcpy"), "libc"),
        (host_group("anonymous (JIT arena: dispatch loop / unnamed code)", "x"), "x86-jit runtime (dispatcher, Machine)"),
        (host_group("[vdso]", "[vdso] 7f"), "kernel (vdso)"),
        # a bench binary under another name is still our binary (the run's executable)
        (host_group("int-6e8b724", "int-6e8b724 x86_jit::mmx::int_helper", exe="int-6e8b724"), "x86-jit helpers"),
        (host_group("int-6e8b724", "int-6e8b724 dsound::mixer::mix", exe="int-6e8b724"), "dsound"),
    ]
    # --inclusive: a function counts once per sample it is anywhere in (stacks are innermost first):
    # A->B->C 10 samples, A->C 5, and a recursive A->A->C 2
    stacks = [(10, ["C", "B", "A"]), (5, ["C", "A"]), (2, ["C", "A", "A"])]
    checks += [
        (inclusive_counts(stacks[:2]), {"A": 15, "B": 10, "C": 15}),
        (inclusive_counts(stacks), {"A": 17, "B": 10, "C": 17}),
        (parse_guest_stacks("10 c 20 30\n5 c 30\n\n"), [(10, [0xc, 0x20 - 1, 0x30 - 1]), (5, [0xc, 0x30 - 1])]),
    ]
    bad = [(got, want) for got, want in checks if got != want]
    for got, want in bad:
        print(f"FAIL: got {got!r}, want {want!r}")
    print(f"self-test: {len(checks) - len(bad)}/{len(checks)} ok")
    return 1 if bad else 0


if __name__ == "__main__":
    if "--self-test" in sys.argv:
        sys.exit(self_test())
    main()
