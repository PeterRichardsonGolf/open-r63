#!/usr/bin/env python3
"""Compares the frame times of two arms from RS3_FRAME_TRACE files.

    frame-ab.py TRACE_DIR [--base jit] [--from 900] [--to N]

TRACE_DIR holds one file per run, named <round>-<arm>.jsonl. Per arm: p50, p95 and p99 of all frames
and how many took more than 33 ms. Then, for the other arm minus the base arm, the mean difference of
the rounds' p99 with its 90% interval (rounds drawn anew, always as pairs). Frames before --from
(the menu, the load, the first moments in play) are left out. A round that lacks an arm is an error:
a stopped series is repeated whole.
"""

import argparse
import json
import math
import random
import sys
from pathlib import Path

SLOW_MS = 33.0
DRAWS = 10_000


def percentile(values, p):
    """The smallest value that at least p percent of the values do not exceed."""
    v = sorted(values)
    return v[max(0, -(-len(v) * p // 100) - 1)]


def read(path, first, last):
    """The frame times (ms) of one run, from frame `first` to `last`."""
    out = []
    for n, line in enumerate(path.read_text().splitlines(), 1):
        try:
            f = json.loads(line)
            frame, ms = f["frame"], f["ms"]
            if type(frame) is not int or type(ms) not in (int, float) or not math.isfinite(ms):
                raise ValueError(f"frame {frame!r}, ms {ms!r}")
        except (ValueError, KeyError, TypeError) as e:
            raise SystemExit(f"{path.name}:{n}: not a frame line ({e})")
        if first <= frame and (last is None or frame <= last):
            out.append(float(ms))
    if not out:
        raise SystemExit(f"{path.name}: no frames in the part asked for")
    return out


def load(folder, first, last):
    """{round: {arm: [ms, ...]}}, every round with the same two arms."""
    rounds = {}
    for path in sorted(folder.glob("*.jsonl")):
        rnd, dash, arm = path.stem.partition("-")
        if not dash:
            raise SystemExit(f"{path.name}: the name is not <round>-<arm>.jsonl")
        rounds.setdefault(rnd, {})[arm] = read(path, first, last)
    arms = {a for r in rounds.values() for a in r}
    if len(arms) != 2:
        raise SystemExit(f"two arms are needed, found: {', '.join(sorted(arms)) or 'none'}")
    for rnd, r in rounds.items():
        if set(r) != arms:
            raise SystemExit(f"round {rnd} has only {', '.join(r)}: repeat the series")
    return rounds


def interval(diffs, seed=1):
    """The 90% interval of the mean, from pairs drawn anew."""
    rng = random.Random(seed)
    means = sorted(sum(rng.choices(diffs, k=len(diffs))) / len(diffs) for _ in range(DRAWS))
    return means[int(DRAWS * 0.05)], means[int(DRAWS * 0.95) - 1]


def report(rounds, base):
    arms = sorted(next(iter(rounds.values())), key=lambda a: a != base)
    if arms[0] != base:
        raise SystemExit(f"no arm named {base}: {', '.join(arms)}")
    lines = [f"{len(rounds)} rounds"]
    for arm in arms:
        ms = [v for r in rounds.values() for v in r[arm]]
        p = [percentile(ms, q) for q in (50, 95, 99)]
        slow = sum(v > SLOW_MS for v in ms)
        lines.append(
            f"{arm:<8} p50 {p[0]:6.2f}  p95 {p[1]:6.2f}  p99 {p[2]:6.2f} ms  "
            f"over 33 ms: {slow} of {len(ms)} frames"
        )
    other = arms[1]
    diffs = [percentile(r[other], 99) - percentile(r[base], 99) for r in rounds.values()]
    lo, hi = interval(diffs)
    lines.append(f"p99 {other} minus {base}: {sum(diffs) / len(diffs):+.2f} ms, 90% [{lo:+.2f}, {hi:+.2f}]")
    if len(rounds) < 5:
        lines.append("fewer than 5 rounds: the interval says little")
    return "\n".join(lines)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("folder", type=Path)
    ap.add_argument("--base", default="jit")
    ap.add_argument("--from", dest="first", type=int, default=900)
    ap.add_argument("--to", dest="last", type=int)
    a = ap.parse_args()
    print(report(load(a.folder, a.first, a.last), a.base))


if __name__ == "__main__":
    sys.exit(main())
