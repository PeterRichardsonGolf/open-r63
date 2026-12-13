#!/usr/bin/env python3
"""Merge translation lists (cache/jit-*.txt) into one gzipped seed, without hashes.

  jit-seed-merge.py OUT.gz MODULES.txt LIST [LIST ...]

LIST is a list a run saved (a .txt, or a .gz of one). It carries a hash of the guest bytes per
record; that hash is read here only to drop duplicates and is never written: the seed is the
repo's, and the repo carries no hash derived from anyone's game bytes. MODULES.txt is what that
run loaded (RS3_JIT_MODULES=<file>: `mod name base size stamp` lines, hex; the PE header's name,
place, size and link time stamp). Each range of a record must lie wholly inside some module (a
block can run from one module into another); a record with a range outside every module (code
the host made at run time) is dropped and counted. The output is the seed format of devenv/jitlist.rs: header, the modules
that have records, one `entry ranges` line per record in order of first appearance, closing count;
gzipped with a zero timestamp so the same inputs give the same bytes.
"""
import gzip, sys

LIST_HEADER = "rs3-jit-list 1"
SEED_HEADER = "rs3-jit-seed 1"


def read_text(path):
    if path.endswith(".gz"):
        return gzip.open(path, "rt").read()
    return open(path).read()


def read_list(path):
    lines = read_text(path).splitlines()
    assert lines[0] == LIST_HEADER, f"{path}: header"
    assert lines[-1] == f"end {len(lines) - 2}", f"{path}: closing count"
    return lines[1:-1]


def read_modules(path):
    mods = []
    for l in open(path).read().splitlines():
        t = l.split(" ")
        assert t[0] == "mod" and len(t) == 5, f"{path}: {l!r}"
        mods.append((t[1], int(t[2], 16), int(t[3], 16), int(t[4], 16)))
    assert mods, f"{path}: no modules"
    return mods


def parse_spans(s):
    out = []
    for part in s.split(","):
        lo, hi = part.split("-")
        out.append((int(lo, 16), int(hi, 16)))
    return out


def modules_of(mods, spans):
    """The set of module indices holding the ranges, or None when a range is in none."""
    used = set()
    for lo, hi in spans:
        i = next((i for i, (_, base, size, _) in enumerate(mods) if lo >= base and hi <= base + size), None)
        if i is None:
            return None
        used.add(i)
    return used


def main():
    out, modfile, ins = sys.argv[1], sys.argv[2], sys.argv[3:]
    mods = read_modules(modfile)
    seen, seen_out, recs, used, dropped = set(), set(), [], set(), 0
    for p in ins:
        for l in read_list(p):
            e, h, sp = l.split(" ")
            if (e, h) in seen:
                continue
            seen.add((e, h))
            spans = parse_spans(sp)
            mi = modules_of(mods, spans)
            if mi is None:
                dropped += 1
                continue
            if (e, sp) in seen_out:
                continue
            seen_out.add((e, sp))
            used |= mi
            recs.append(f"{e} {sp}")
    assert len(used) <= 64, "the seed format holds at most 64 modules"
    mod_lines = [f"mod {n} {b:x} {s:x} {t:x}" for i, (n, b, s, t) in enumerate(mods) if i in used]
    text = SEED_HEADER + "\n" + "\n".join(mod_lines + recs) + f"\nend {len(recs)}\n"
    assert all(len(l.split(" ")) == 2 for l in recs), "a record with more than entry and ranges"
    with open(out, "wb") as f:
        with gzip.GzipFile(fileobj=f, mode="wb", compresslevel=9, mtime=0, filename="") as z:
            z.write(text.encode())
    print(f"{len(recs)} records, {len(mod_lines)} modules, {dropped} with a range outside every module dropped, "
          f"from {len(ins)} lists -> {out}")


main()
