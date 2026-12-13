#!/usr/bin/env python3
"""Prints the in-mission part of the gun rose pick script run on plan B.

    picks.py [start frame]    (default 4400)

Red's HK416A5 with the HAMR, from the hip, picks each main entry once: Fire Mode (right), Laser
(left), Inspect (bottom), then Optics > Flip Magnifier (top, click into the submenu, left). Then
F11 (SmartPointAim) from the hip. Green's LegacyHybrid, aimed (right mouse held through the pick),
picks Optics > Flip Magnifier, an aimed-only pick that waits for the sight; after each aimed
pick, aim is released and pressed again as the pad's aim restore does. Gold's MPX with the
Romeo picks Optics > Backup Red Dot from the hip, then, aimed, Optics > Cycle Reticle.
A pick: F8 down, a raw mouse delta toward the entry, F8 up (fires the highlighted entry). A
submenu: F8 down, delta toward it, left click (opens it), delta toward the sub-entry, F8 up.
"""
import sys

F8, KEY1, F11 = 0x77, 0x31, 0x7A
D = 400
DIR = {"top": (0, -D), "right": (D, 0), "bottom": (0, D), "left": (-D, 0)}


def key(f, k):
    return [f"{f} key {k:#04x} down", f"{f + 4} key {k:#04x} up"]


def pick(f, name, main, sub=None):
    dx, dy = DIR[main]
    out = [f"{f} key {F8:#04x} down", f"{f + 10} delta {dx} {dy}"]
    if sub is None:
        out += [f"{f + 25} shot pick-{name}", f"{f + 30} key {F8:#04x} up"]
    else:
        sx, sy = DIR[sub]
        out += [f"{f + 25} button 0 down", f"{f + 28} button 0 up",
                f"{f + 40} delta {-dx} {-dy}", f"{f + 50} delta {sx} {sy}",
                f"{f + 65} shot pick-{name}", f"{f + 70} key {F8:#04x} up"]
    return out


def aimed(f, name, main, sub):
    # As the pad does it (mapper aim restore): the rose drops aim, so after the rose closes with
    # aim still held, Zoom is released and pressed again two frames later.
    return ([f"{f} button 1 down"] + pick(f + 100, name, main, sub)
            + [f"{f + 180} button 1 up", f"{f + 182} button 1 down", f"{f + 400} button 1 up"])


def lines(f):
    out = key(f, KEY1)
    f += 150
    for name, main in (("firemode", "right"), ("laser", "left"), ("inspect", "bottom")):
        out += pick(f, name, main)
        f += 200
    f += 100  # Inspect runs for about 2 s
    out += pick(f, "flip", "top", "left")
    f += 200
    out += key(f, F11) + [f"{f + 30} shot pick-pointaim"]
    f += 150
    out.append(f"{f} console NextTeam_EX")
    f += 150
    out += key(f, KEY1)
    f += 150
    out += aimed(f, "hybrid-flip", "top", "left")
    f += 500
    out.append(f"{f} console NextTeam_EX")
    f += 150
    out += key(f, KEY1)
    f += 150
    out += pick(f, "reddot", "top", "top")
    f += 200
    out += aimed(f, "cycle", "top", "bottom")
    f += 500
    out.append(f"{f} quit")
    return out


if __name__ == "__main__":
    print("\n".join(lines(int(sys.argv[1]) if len(sys.argv) > 1 else 4400)))
