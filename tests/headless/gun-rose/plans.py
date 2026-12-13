#!/usr/bin/env python3
"""Writes the gun rose family plans A, B and C from a base Embassy Terrorist Hunt plan.

    plans.py --bin <rs3> <base.pln> <out dir>      writes <out dir>/A.pln, B.pln, C.pln

Each plan sets operative 0 of red, green and gold (the team leaders, whom the player controls
in turn) to the loadouts below, and starts the player on red. Everything else in the base plan
(waypoints, other operatives) is kept. The base plan is only read.
"""
import argparse
import json
import os
import subprocess
import sys

# run -> [(red), (green), (gold)]: (primary desc, primary gadget, secondary desc, secondary
# gadget, extra operative gadget or None). Rows follow README.md.
LOADOUTS = {
    "A": [
        ("R6Description.R6DescSubMP5KPDW", "NONE", "R6Description.R6DescPistolUSP", "NONE", None),
        ("SupplyDropSP.hDescHK416", "AIMPOINT SIL", "R6Description.R6DescPistolUSP", "NONE", None),
        ("SupplyDropSP.mDesc300MKM", "HHS-1", "R6Description.R6DescPistolUSP", "NONE", None),
    ],
    "B": [
        ("Weaponspackdesc_d.hkDescHK416a5mp", "HAMR SIL", "R6Description.R6DescPistolUSP", "NONE", None),
        ("Weaponspackdesc_d.hkDescHK416a5mp", "LEGACY18 HYBRID SIL", "R6Description.R6DescPistolUSP", "NONE", None),
        ("SupplyDropSP.mDescMPX", "ROMEO SIL", "R6Description.R6DescPistolUSP", "NONE", None),
    ],
    "C": [
        ("SupplyDropSP.fDescFD", "HFF SIL", "R6Description.R6DescPistolUSP", "NONE", None),
        ("Weaponspackdesc_d.sdlDescMP5SDlaser", "VORTEX", "R6Description.R6DescPistolUSP", "NONE", None),
    ],
}


def apply(plan, loadout):
    """Sets the team leaders' loadouts in a `rs3 plan show --json` plan object."""
    plan["current_team"] = 0
    for team, (p, pg, s, sg, extra) in zip(plan["teams"], loadout):
        op = team["operatives"][0]
        op["weapons"] = [p, s]
        op["weapon_gadgets"] = [pg, sg]
        if extra:
            op["gadgets"] = [op["gadgets"][0], extra]
    return plan


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--bin", required=True)
    ap.add_argument("base")
    ap.add_argument("out")
    a = ap.parse_args(argv)
    shown = json.loads(subprocess.run([a.bin, "plan", "show", "--json", a.base],
                                      check=True, capture_output=True, text=True).stdout)
    os.makedirs(a.out, exist_ok=True)
    for run, loadout in LOADOUTS.items():
        spec = apply(json.loads(json.dumps(shown["plan"])), loadout)
        out = os.path.join(a.out, f"{run}.pln")
        r = subprocess.run([a.bin, "plan", "write", "--json", "-", out, "--force", "--overwrite"],
                           input=json.dumps(spec), capture_output=True, text=True)
        print(run, r.stdout.strip()[:200])
        if r.returncode:
            return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
