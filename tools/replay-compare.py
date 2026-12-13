#!/usr/bin/env -S python3 -I
"""Compare a replayed session with the recording it replayed.

    tools/replay-compare.py <recorded-session> <replay-session> [<pawns-a.txt> <pawns-b.txt>]

With two pawn traces (`RS3_PAWN_TRACE=<file>@<every>` of each run) it also compares every pawn's
location frame by frame: the first frame two runs differ, and how far apart they are later.

Reads each session's game-log.txt (and events.jsonl). Reports whether the replay reached the
same maps (the log's `Browse:` lines), how far the two logs agree line for line, and how the
scripted gameplay events (`R6FinalKillCam: downed ...`, `[SmartTarget]` positions) line up over
the frames both ran. The replay runs the same input and the same frame deltas; AI, threads and
real clocks are not reproduced, so "close" is measured here, not assumed.
"""
import json
import re
import sys
from pathlib import Path


def lines(session):
    text = (Path(session) / "game-log.txt").read_text(errors="replace")
    return [l.rstrip("\r") for l in text.split("\n") if l.strip()]


def normal(l):
    # Clock-dependent text: the log's open/close stamps and hex addresses.
    l = re.sub(r"\d\d/\d\d/\d\d \d\d:\d\d:\d\d", "<time>", l)
    return re.sub(r"0x[0-9a-fA-F]{6,}", "<addr>", l)


def maps(ls):
    out = []
    for l in ls:
        m = re.match(r"Log: Browse: ([^?\s]+)", l)
        if m:
            out.append(m.group(1))
    return out


def frame_count(session):
    n = 0
    p = Path(session) / "dt.txt"
    if p.exists():
        n = sum(1 for _ in p.open())
    return n


def pawn_trace(path):
    """{(frame, pawn name): (x, y, z)} from a pawn trace file."""
    out = {}
    for l in Path(path).read_text(errors="replace").splitlines():
        m = re.match(r"(\d+) (\S+) loc (-?[\d.]+) (-?[\d.]+) (-?[\d.]+)", l)
        if m:
            out[(int(m.group(1)), m.group(2))] = tuple(float(m.group(i)) for i in (3, 4, 5))
    return out


def compare_pawns(pa, pb):
    a, b = pawn_trace(pa), pawn_trace(pb)
    keys = sorted(set(a) & set(b))
    frames = sorted({f for f, _ in keys})
    print(f"pawn trace: {len(a)} samples vs {len(b)}; {len(keys)} shared, {len(frames)} frames")
    if not keys:
        return
    dist = {k: sum((x - y) ** 2 for x, y in zip(a[k], b[k])) ** 0.5 for k in keys}
    for limit in (0.01, 1.0, 50.0):
        first = next((k for k in keys if dist[k] > limit), None)
        print(f"  first sample more than {limit} units apart: "
              f"{'none' if first is None else f'frame {first[0]} ({first[1]}), {dist[first]:.1f}'}")
    for n in (100, 500, 2000, 10**9):
        sel = [dist[k] for k in keys if k[0] <= frames[0] + n]
        if sel:
            sel.sort()
            print(f"  first {min(n, frames[-1] - frames[0])} frames: median {sel[len(sel) // 2]:.2f}, "
                  f"max {sel[-1]:.1f} units over {len(sel)} samples")
    # How the divergence grows: samples more than one unit apart, per 200-frame window.
    first_frame = frames[0]
    print("  per 200 frames: samples, and how many are more than 1 unit apart")
    for lo in range(first_frame, frames[-1] + 1, 200):
        sel = [k for k in keys if lo <= k[0] < lo + 200]
        if sel:
            print(f"    {lo:>6}: {len(sel):>5} samples, {sum(1 for k in sel if dist[k] > 1.0):>4} apart")
    only_a = {n for _, n in a} - {n for _, n in b}
    only_b = {n for _, n in b} - {n for _, n in a}
    if only_a or only_b:
        print(f"  pawns only in a: {len(only_a)}, only in b: {len(only_b)}")


def main():
    a_dir, b_dir = sys.argv[1], sys.argv[2]
    if len(sys.argv) == 5:
        compare_pawns(sys.argv[3], sys.argv[4])
    a, b = lines(a_dir), lines(b_dir)
    na, nb = [normal(l) for l in a], [normal(l) for l in b]
    ma, mb = maps(a), maps(b)
    print(f"recorded: {len(a)} log lines, {frame_count(a_dir)} frames; replay: {len(b)} log lines, {frame_count(b_dir)} frames")
    print(f"maps recorded: {ma}")
    print(f"maps replay:   {mb}")
    same_prefix = ma[: len(mb)] == mb and len(mb) > 0
    print(f"replay reached the same maps in order: {'yes' if same_prefix else 'NO'}"
          f"{'' if len(mb) == len(ma) else f' ({len(mb)} of {len(ma)})'}")
    # Line-for-line agreement from the start (the boot and menu path), then as sets.
    k = 0
    while k < min(len(na), len(nb)) and na[k] == nb[k]:
        k += 1
    print(f"identical leading log lines: {k} of {min(len(na), len(nb))}")
    if k < min(len(na), len(nb)):
        print(f"  first difference at line {k + 1}:\n    recorded: {a[k][:140]}\n    replay:   {b[k][:140]}")
    # Gameplay events both runs reached: the same event, in the same order, over the shared span.
    ev = re.compile(r"R6FinalKillCam: (downed|active)|Killed|Died|\[SmartTarget\] advanced command")
    ea = [normal(l) for l in a if ev.search(l)]
    eb = [normal(l) for l in b if ev.search(l)]
    j = 0
    while j < min(len(ea), len(eb)) and ea[j] == eb[j]:
        j += 1
    print(f"gameplay events: recorded {len(ea)}, replay {len(eb)}; same leading events {j}")
    if j < min(len(ea), len(eb)):
        print(f"  first differing event:\n    recorded: {ea[j][:140]}\n    replay:   {eb[j][:140]}")
    # Positions: the SmartTarget lines carry team positions; compare the first few numerically.
    team = re.compile(r"(\d):(-?[\d.]+),(-?[\d.]+),(-?[\d.]+)")

    def positions(ls):
        return [
            [(float(x), float(y), float(z)) for _, x, y, z in team.findall(l)]
            for l in ls
            if "team after order" in l
        ]

    pa, pb = positions(a), positions(b)
    n = min(len(pa), len(pb), 10)
    if n:
        worst = 0.0
        for i in range(n):
            for u, v in zip(pa[i], pb[i]):
                worst = max(worst, sum((x - y) ** 2 for x, y in zip(u, v)) ** 0.5)
        print(f"team positions (first {n} orders): worst distance {worst:.1f} units")
    ra = [json.loads(l) for l in (Path(a_dir) / "events.jsonl").open() if l.strip()]
    rb = [json.loads(l) for l in (Path(b_dir) / "events.jsonl").open() if l.strip()]
    print("events.jsonl kinds recorded:", sorted({e["kind"] for e in ra}))
    print("events.jsonl kinds replay:  ", sorted({e["kind"] for e in rb}))


main()
