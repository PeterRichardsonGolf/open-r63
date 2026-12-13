#!/usr/bin/env python3
"""Checks a gun rose family run against the expected-label table in README.md.

    check.py <game log> <run: A|B|C>     exit 0 on a match, 1 on any difference
    check.py --self-test

The game log holds, per rose open, a `gun rose open:` line (gun and sight class) and a
`gun rose labels:` line (see README.md). Rows of the run are compared in order.
"""
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
OPEN = re.compile(r"\[SmartTarget\] gun rose open: (\S+) (\S+)")
LABELS = re.compile(r"\[SmartTarget\] gun rose labels: (.*)$")


def cells(text):
    """`a, -, b` -> ['a', '', 'b']."""
    return ["" if c.strip() == "-" else c.strip() for c in text.split(",")]


def table(readme):
    """The expected rows: dicts with run, family, gun, sight, aimed, main, optics, light."""
    rows = []
    for line in readme.splitlines():
        if not line.startswith("| ") or line.startswith("| run ") or line.startswith("|---"):
            continue
        f = [c.strip() for c in line.strip().strip("|").split("|")]
        if len(f) != 9:
            continue
        run, family, _weapon, gun, sight, state, main, optics, light = f
        rows.append({
            "run": run, "family": f"{family} ({state})", "gun": gun, "sight": sight,
            "aimed": "True" if state == "aimed" else "False",
            "main": cells(main), "optics": cells(optics), "light": cells(light),
        })
    return rows


def opens(log):
    """The opens in the log, in order: dicts with gun, sight, aimed, main, optics, light."""
    out, pending = [], None
    for line in log.splitlines():
        m = OPEN.search(line)
        if m:
            pending = (m.group(1), m.group(2))
            continue
        m = LABELS.search(line)
        if m:
            groups = [g.split("|") for g in m.group(1).split("||")]
            if len(groups) != 3 or len(groups[0]) != 5 or len(groups[1]) != 4 or len(groups[2]) != 2:
                out.append({"bad": line})
                continue
            head = [c.strip() for c in groups[0]]
            gun, sight = pending or ("?", "?")
            out.append({
                "gun": gun, "sight": sight, "aimed": head[0], "main": head[1:],
                "optics": [c.strip() for c in groups[1]], "light": [c.strip() for c in groups[2]],
            })
            pending = None
    return out


def same_class(want, got):
    # A class names its package; the log may name the class only.
    return want == got or want.split(".")[-1] == got.split(".")[-1]


def compare(rows, seen):
    """A list of differences (empty: a match)."""
    errs = []
    if len(seen) != len(rows):
        errs.append(f"{len(seen)} rose opens logged, {len(rows)} expected")
    for i, (want, got) in enumerate(zip(rows, seen)):
        name = f"row {i + 1} {want['family']}"
        if "bad" in got:
            errs.append(f"{name}: unreadable labels line: {got['bad']}")
            continue
        if not same_class(want["gun"], got["gun"]) or not same_class(want["sight"], got["sight"]):
            errs.append(f"{name}: loadout fault: gun {got['gun']} sight {got['sight']}, "
                        f"want {want['gun']} {want['sight']}")
            continue
        for k in ("aimed", "main", "optics", "light"):
            if want[k] != got[k]:
                errs.append(f"{name}: {k} {got[k]} want {want[k]}")
        for k in ("main", "optics", "light"):
            bad = [c for c in got[k] if c in ("Point Aim", "Irons", "Backup Irons")]
            if bad:
                errs.append(f"{name}: {k} shows {bad}, which left the rose")
    return errs


def self_test():
    readme = (
        "| run | family | weapon | gun | sight | state | main | optics | light |\n|---|\n"
        "| A | x | w | P.G | None | hip | -, Fire Mode, Inspect, - | -, -, -, - | -, - |\n"
        "| A | x | w | P.G | None | aimed | -, Fire Mode, -, - | -, -, -, - | -, - |\n"
        "| B | y | w | P.H | Q.S | hip | Optics, -, -, - | -, -, -, - | -, - |\n")
    rows = [r for r in table(readme) if r["run"] == "A"]
    assert len(rows) == 2 and rows[0]["main"] == ["", "Fire Mode", "Inspect", ""]
    good = ("[SmartTarget] gun rose open: G None\n"
            "[SmartTarget] gun rose labels: False |  | Fire Mode | Inspect |  ||  |  |  |  ||  | \n"
            "[SmartTarget] gun rose open: P.G None\n"
            "[SmartTarget] gun rose labels: True |  | Fire Mode |  |  ||  |  |  |  ||  | \n")
    assert compare(rows, opens(good)) == [], compare(rows, opens(good))
    moved = good.replace("Fire Mode | Inspect", "Fire Mode | Point Aim")
    e = compare(rows, opens(moved))
    assert any("main" in x for x in e) and any("left the rose" in x for x in e), e
    wrong_gun = good.replace("open: G None", "open: Other None")
    assert "loadout fault" in compare(rows, opens(wrong_gun))[0]
    assert "1 rose opens" in compare(rows, opens(good.split("[SmartTarget] gun rose open: P.G")[0]))[0]
    print("self-test ok")


def main(argv):
    if argv[1:] == ["--self-test"]:
        self_test()
        return 0
    if len(argv) != 3:
        print(__doc__)
        return 2
    rows = [r for r in table(open(os.path.join(HERE, "README.md")).read()) if r["run"] == argv[2]]
    seen = opens(open(argv[1], errors="replace").read())
    errs = compare(rows, seen)
    for e in errs:
        print(e)
    print(f"run {argv[2]}: {len(rows)} rows, {len(seen)} opens, " + ("PASS" if not errs else f"FAIL ({len(errs)})"))
    return 1 if errs else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
