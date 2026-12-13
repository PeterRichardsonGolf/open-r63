#!/usr/bin/env python3
"""Prints the in-mission part of a gun rose family script.

    family.py <run: A|B|C> [start frame]    (default start 4400)

Append it to a recorded menu path that loads the run's plan. For each team leader in turn
(red, green, gold), each weapon it carries in README.md's table is selected (key 1 or 2), and
the gun rose (F8, SmartGunRose) is opened from the hip and then while aimed (right mouse held).
Run A also opens it right after a reload (R), after the MP5K-PDW's two opens. F8 is released
with nothing picked, so no entry fires.
"""
import sys

F8, KEY1, KEY2, RELOAD = 0x77, 0x31, 0x32, 0x52
# run -> per team: the weapon keys to open the rose on, in table order.
WEAPONS = {"A": [[KEY1, KEY2], [KEY1], [KEY1]], "B": [[KEY1], [KEY1], [KEY1]], "C": [[KEY1], [KEY1]]}
SWITCH = 150   # frames for a weapon change to finish
STEP = 420     # frames per weapon: hip open, aimed open


def tap(f, k):
    return [f"{f} key {k:#04x} down", f"{f + 4} key {k:#04x} up"]


def lines(run, f):
    out = []
    for team, keys in enumerate(WEAPONS[run]):
        if team:
            out.append(f"{f} console NextTeam_EX")
            f += 150
        for n, k in enumerate(keys):
            out += tap(f, k)
            g = f + SWITCH
            out += [f"{g} key {F8:#04x} down", f"{g + 30} shot {run}-t{team}-w{n}-hip", f"{g + 40} key {F8:#04x} up"]
            out += [f"{g + 80} button 1 down", f"{g + 180} key {F8:#04x} down",
                    f"{g + 210} shot {run}-t{team}-w{n}-aimed", f"{g + 220} key {F8:#04x} up", f"{g + 250} button 1 up"]
            f += STEP
            if run == "A" and team == 0 and n == 0:
                out += tap(f, RELOAD)
                out += [f"{f + 12} key {F8:#04x} down", f"{f + 40} shot A-busy", f"{f + 50} key {F8:#04x} up"]
                f += 240
    out.append(f"{f} quit")
    return out


def main(argv):
    if len(argv) < 2 or argv[1] not in WEAPONS:
        print(__doc__)
        return 2
    print("\n".join(lines(argv[1], int(argv[2]) if len(argv) > 2 else 4400)))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
