#!/usr/bin/env python3
"""Where a run with shadows spends more than a run without: the difference in samples per frame.

Usage: shadow-diff.py SESSION_A SESSION_B FRAMES [ROWS]

Both sessions are `RS3_SAMPLE` runs (with `RS3_PERF_MAP=1`; see docs/devenv.md); run it from the
repo root on the machine that made them. It runs `tools/samples-report.py` on each, converts the
shares to samples per frame (the sampler takes one sample per millisecond of game-thread CPU, so
that is about milliseconds per frame) and prints A minus B, largest first: cost groups, host
functions, then guest functions by nearest export. FRAMES is the number of frames in the sampled
window (the run's last frame minus the sampler's first).
"""
import re
import subprocess
import sys

REPORT = "tools/samples-report.py"


def load(session):
    out = subprocess.run(
        ["python3", REPORT, session, session + "/perf.map", "--top", "600"],
        capture_output=True, text=True, check=True).stdout
    total = int(re.search(r"samples (\d+)", out).group(1))
    rows, section = {}, ""
    for line in out.splitlines():
        if line.startswith("---"):
            section = line
            continue
        m = re.match(r"\s+([\d.]+)%\s+(.*)", line)
        if not m:
            continue
        share, name = float(m.group(1)), m.group(2)
        if "guest function, self" in section:
            name = re.sub(r"\+0x[0-9a-f]+\s+\(max.*", "", name)
            rows[name] = rows.get(name, 0) + share * total / 100
        elif "host time by function" in section:
            rows["HOST " + name[:90]] = share * total / 100
        elif "by cost group" in section:
            rows["GROUP " + name] = share * total / 100
    return total, rows


def main():
    if len(sys.argv) < 4:
        sys.exit(__doc__)
    frames = float(sys.argv[3])
    top = int(sys.argv[4]) if len(sys.argv) > 4 else 60
    ta, a = load(sys.argv[1])
    tb, b = load(sys.argv[2])
    print(f"total per frame: A {ta / frames:.2f}  B {tb / frames:.2f}")
    rows = sorted(((a.get(k, 0) - b.get(k, 0), k, a.get(k, 0), b.get(k, 0)) for k in set(a) | set(b)),
                  reverse=True)
    for d, k, x, y in rows[:top]:
        print(f"{d / frames:7.3f} /f   A {x / frames:6.3f}  B {y / frames:6.3f}  {k}")


if __name__ == "__main__":
    main()
