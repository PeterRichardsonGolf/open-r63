# Gun rose family tests

Headless checks that the gun rose (X held on the pad, `SmartGunRose` on F8) shows the labels the
pad design gives for each kind of gun.

## How a run works

- **Loadout.** `plans.py` writes three Embassy Terrorist Hunt plans (A, B, C) from a base plan.
  It sets the weapons and weapon gadgets of operative 0 of each team with `rs3 plan show --json` /
  `rs3 plan write`. The base plan is the player's own plan; it is read, never written. The plans
  hold names only (description classes and gadget tokens), no game data.
- **Script.** `family.txt` is appended to the recorded menu path that loads the plan
  `00_OBSERVE_MS` (the same path the observe bench uses, kept outside the repo). For each team
  (`console NextTeam_EX` between teams) and each of its two weapons (keys 1 and 2), it opens the
  gun rose from the hip, then again while aimed (right mouse held). Run A also opens it once right
  after a reload (R), the "busy" row, after the MP5K-PDW's two. Keys follow the Community Edition
  profile's bindings: Zoom on the right mouse button, Reload on R, weapons on 1 and 2.
- **Log.** Each open logs two lines in the game log:
  - `[SmartTarget] gun rose open: <gun class> <sight class or None>`
  - `[SmartTarget] gun rose labels: <aimed> | <t> | <r> | <b> | <l> || <optics sub t r b l> || <laser/light sub l r>`
- **Check.** `check.py <game log> <run>` takes those lines in order and compares them with the
  table below (rows of that run, in order). It exits 1 on any difference and names it.

## Expected labels

Main slots: top, right, bottom, left. Optics submenu: top, right, bottom, left. Laser/Light
submenu: left, right. `-` is an empty slot. "aimed" is the aim state when the rose opened.

Why each cell is what it is:
- **Optics** (top): the gun has an optics-mod sight (`OpticsBase`) and its submenu has at least one entry in this aim state (the wheel rule: an empty sub-wheel is never offered).
- **Fire Mode** (right): 2 or more of single, 3-round, auto (audit caps).
- **Inspect** (bottom): Modern Handling's inspect is on, the rose was not opened aimed, and the
  player is not busy (reloading, changing weapon).
- **Laser** / **Flashlight** / **Laser / Light** (left): own laser (`bUsingLaser`), a light as
  the selected gadget, or both (a submenu).
- **Backup Red Dot** (optics top): the gun and sight pass the red dot tables (audit RedDot
  columns: base sights, or the `OpticsACOGa` family) and the pawn is `OpticsRainbow` (the ECT
  pawns are).
- **Sight action** (optics bottom), aimed only: Zoom Level (`bHasZoomLevels`, main sight),
  Cycle Reticle (Romeo, legacy Holo/OKP/Reflex), Thermal (legacy THOR); nothing on the others.
- **Switch Sight / Flip Magnifier** (optics left): 2 or more sights; Flip Magnifier on the
  hybrid, HAMR and ECOS sights with exactly 2. Legacy sights switch on an Alt tap while aimed only.

| run | family | weapon (desc, gadget) | gun class | sight class | state | main | optics sub | laser/light sub |
|---|---|---|---|---|---|---|---|---|
| A | MP5K-PDW, vanilla, no optic | R6Description.R6DescSubMP5KPDW, NONE | R63rdWeapons.NormalSubMP5KPDW | None | hip | -, Fire Mode, Inspect, - | -, -, -, - | -, - |
| A | MP5K-PDW, vanilla, no optic | R6Description.R6DescSubMP5KPDW, NONE | R63rdWeapons.NormalSubMP5KPDW | None | aimed | -, Fire Mode, -, - | -, -, -, - | -, - |
| A | busy: MP5K-PDW reloading | R6Description.R6DescSubMP5KPDW, NONE | R63rdWeapons.NormalSubMP5KPDW | None | hip | -, Fire Mode, -, - | -, -, -, - | -, - |
| A | single-mode pistol | R6Description.R6DescPistolUSP, NONE | R63rdWeapons.NormalPistolUSP | None | hip | -, -, Inspect, - | -, -, -, - | -, - |
| A | single-mode pistol | R6Description.R6DescPistolUSP, NONE | R63rdWeapons.NormalPistolUSP | None | aimed | -, -, -, - | -, -, -, - | -, - |
| A | Aimpoint | SupplyDropSP.hDescHK416, AIMPOINT SIL | hk416_d.hSilencedHK416 | optics20_d.OpticsAimpoint | hip | -, Fire Mode, Inspect, - | -, -, -, - | -, - |
| A | Aimpoint | SupplyDropSP.hDescHK416, AIMPOINT SIL | hk416_d.hSilencedHK416 | optics20_d.OpticsAimpoint | aimed | -, Fire Mode, -, - | -, -, -, - | -, - |
| A | OpticsHybrid on MK18 | SupplyDropSP.mDesc300MKM, HHS-1 | mk18m1_d.mNormal300MKM | opticsaddon_d.OpticsHybrid | hip | Optics, Fire Mode, Inspect, - | -, -, -, Flip Magnifier | -, - |
| A | OpticsHybrid on MK18 | SupplyDropSP.mDesc300MKM, HHS-1 | mk18m1_d.mNormal300MKM | opticsaddon_d.OpticsHybrid | aimed | Optics, Fire Mode, -, - | -, -, -, Flip Magnifier | -, - |
| B | HAMR on HK416A5 (own laser) | Weaponspackdesc_d.hkDescHK416a5mp, HAMR SIL | hk416a5_d.hkSilencedHK416a5mp | OPTICSADDON_D.OpticsHAMRa | hip | Optics, Fire Mode, Inspect, Laser | -, -, -, Flip Magnifier | -, - |
| B | HAMR on HK416A5 (own laser) | Weaponspackdesc_d.hkDescHK416a5mp, HAMR SIL | hk416a5_d.hkSilencedHK416a5mp | OPTICSADDON_D.OpticsHAMRa | aimed | Optics, Fire Mode, -, Laser | -, -, -, Flip Magnifier | -, - |
| B | LegacyHybrid | Weaponspackdesc_d.hkDescHK416a5mp, LEGACY18 HYBRID SIL | hk416a5_d.hkSilencedHK416a5mp | optics20_d.LegacyHybrid | hip | -, Fire Mode, Inspect, Laser | -, -, -, - | -, - |
| B | LegacyHybrid | Weaponspackdesc_d.hkDescHK416a5mp, LEGACY18 HYBRID SIL | hk416a5_d.hkSilencedHK416a5mp | optics20_d.LegacyHybrid | aimed | Optics, Fire Mode, -, Laser | -, -, -, Flip Magnifier | -, - |
| B | OpticsRomeo | SupplyDropSP.mDescMPX, ROMEO SIL | mpx_d.mSilencedMPX | optics20_d.OpticsRomeo | hip | -, Fire Mode, Inspect, - | -, -, -, - | -, - |
| B | OpticsRomeo | SupplyDropSP.mDescMPX, ROMEO SIL | mpx_d.mSilencedMPX | optics20_d.OpticsRomeo | aimed | Optics, Fire Mode, -, - | -, -, Cycle Reticle, - | -, - |
| C | OpticsHFF | SupplyDropSP.fDescFD, HFF SIL | fd338_d.fSilencedFD | optics20_d.OpticsHFF | hip | -, Fire Mode, Inspect, - | -, -, -, - | -, - |
| C | OpticsHFF | SupplyDropSP.fDescFD, HFF SIL | fd338_d.fSilencedFD | optics20_d.OpticsHFF | aimed | Optics, Fire Mode, -, - | -, -, Zoom Level, - | -, - |
| C | own laser (MP5SD laser) | Weaponspackdesc_d.sdlDescMP5SDlaser, VORTEX | mp5sdlaser_d.sdlSilencedMP5SDlaser | optics20_d.OpticsVortex | hip | -, Fire Mode, Inspect, Laser | -, -, -, - | -, - |
| C | own laser (MP5SD laser) | Weaponspackdesc_d.sdlDescMP5SDlaser, VORTEX | mp5sdlaser_d.sdlSilencedMP5SDlaser | optics20_d.OpticsVortex | aimed | -, Fire Mode, -, Laser | -, -, -, - | -, - |

Rows are in the order a run opens the rose. A row whose gun or sight class differs from the log
is a loadout fault, not a label fault: `check.py` says which.

Notes on the table:
- The HAMR row's sight class logs as `OPTICSADDON_D.OpticsHAMRa` (the add-on's HAMR shares the
  token); its labels are the same (2 sights, no aimed Alt-tap action, no red dot table for the HK416A5).
- No row covers LegacyTHOR (Thermal). `SupplyDropSP.vDescBadger` with the THOR token loaded
  `hbvmax_d.vSilencedBadger` with no sight (run famC-g2), and `hDescBadger` does not exist.
- Point Aim and Backup Irons are not on the rose: no row may show them.
- No row covers Flashlight. A plan cannot load a light as the selected weapon gadget: there is
  no weapon-gadget token for it, and the pack's "Flashlight For Secondary" item left the USP's
  selected gadget empty at mission start (logged `gun rose open: R63rdWeapons.NormalPistolUSP None`).
