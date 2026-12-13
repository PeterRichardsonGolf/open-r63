# Off-centre holographic sight on the HK416A5 (Community Edition profile)

Play report (2026-11-27): while aiming down sights, the "HK416A5+S+Eotech" sight sits about
50 px left of screen centre at 1920x1080. The red ring reticle is centred.

## What the optic is
- The HUD name is "Eotech 2018". It is the Community Edition's `optics20_d.LegacyHolo`, the
  older SupplyDrop holographic sight model (EOTech 552 look: NV and arrow buttons). Its
  equipment token is `LEGACY18 EOTECH` (`... SIL` with the suppressor).
- It is not the EXPS3 (`opticsaddon_d.OpticsEotecheb`, token `EOTECHEXPS`) or the XPS3
  (`optics20_d.OpticsEotech`, token `EOTECH`).
- The reticle is a 2D tile that the optic's post-render draws at the canvas centre (640x480
  virtual canvas, plus the handling mod's small sway offsets). It does not follow the model.

## Where the ADS pose comes from (read from the decompiled pack scripts)
- At gadget init, the optic stores an eye position (the first-person hands offset used while
  zoomed) and an attach offset and rotation for the sight mesh on the weapon's scope tag.
- **LegacyHolo, on a weapon that defines the per-weapon `HOLOX/Y/Z` and `ACOGX` fields**
  (the SupplyDrop weapons do): the eye position is taken from `HOLOX/Y/Z`. The attach offset
  is taken from `AOffX/Y/Z` and `ARotP/Y/R`. This branch is checked before the weapon's
  `HasPositioning` path.
- **The other OpticsBase sights** (EXPS3, XPS3, RMR, HAMR) use the weapon's `EyePosX/Y/Z`
  plus a small per-optic delta for the eye. They use `OffsetX/Y/Z` and `OffRotP/Y/R` plus a
  per-optic delta for the mount.
- The HK416A5 (`hkNormalHK416a5m`/`mp`), lateral (Y, + is right) values in UU:

  | Path | Eye Y | Mount Y | Sum |
  |---|---|---|---|
  | EXPS3 | -4.80 - 0.02 = -4.82 | -0.12 + 0.02 = -0.10 | -4.92 |
  | LegacyHolo | HOLOY -5.22 | AOffY -0.28 | -5.50 |

  The holo assembly therefore sits about 0.58 UU further left than the EXPS3. At the sight's
  distance that is the 50 px.
- The same `HOLOY = -5.22` appears on the M4A1 Block II/III, SBR, SR25, LVAW and HK416A5
  classes. Their `EyePosY` values range from -4.84 to -8.11. The value looks copied from one
  template and was never tuned per weapon.
- No step on this path depends on the FOV or the aspect ratio. The pack's only aspect term
  moves the ADS eye forward or back (X), and it is zero at 16:9. A wider FOV scales an existing
  lateral offset in pixels but cannot create one.

## Measured (headless, Embassy TH, team 2, 1920x1080)
The scene is `rs3-bugs-run`'s Embassy script. The plan's `HAMR SIL` was swapped for each optic
token. Sight-window inner edges were read from present shots at frame 5220, while ADS was held.

| Run | Window x | Centre | Offset |
|---|---|---|---|
| Play mark (slower machine, fov 106) | 778-1040 | 909 | -51 |
| LegacyHolo, fov 106 | 778-1042 | 910 | -50 |
| LegacyHolo, fov 106, console `set LegacyHolo vZoomedPos` with Y -4.64 (X, Z unchanged) | 828-1093 | 960 | 0 |
| EXPS3, fov 106 | 852-1070 | 961 | +1 |
| EXPS3, fov 90 (our FOV setting active, weapon FOV hook on) | ~850-1075 | ~962 | ~+2 |
| HAMR backup RMR (earlier `a-on` run) | ~905-1035 | ~968 | ~+8 |

In every run the reticle sits at x 958-962.

## Ruled out
- **FOV.** EXPS3 is centred at fov 106 (OpenRVS's value; our setting leaves it alone, so
  `fov.patches = 0`) and at fov 90 (our patch and weapon-FOV hook active).
- **EnhancedRS3 `CenterOptics`.** It only nudges 2D optic overlay tiles and the vision-cone mask
  by a texel or half pixel. It never touches a 3D sight. We don't load the `.asi`.
- **SMAA, projection and viewport.** Changing only the script's ADS eye Y centres the sight,
  with the same binary and renderer.

## Original game
This was not run here: no Wine was available and the Proton oracle was not used. Every quantity above is pack script and default-property data,
executed by the original 1.60 script VM. The same render path draws the EXPS3 centred.
Expectation: the original 1.60 + CE shows the same offset, about 2.6% of the screen width
at any resolution. **This is not oracle-verified.**

## Possible fix (not built)
A compatibility correction in the Community Edition profile: give LegacyHolo the weapon's own
positioning on these SupplyDrop weapons. Either write `HOLOY` (and optionally `AOffY`) class
defaults at load, the way `fov.rs` writes controller defaults, or ship it in our companion
script mod. For the HK416A5, `HOLOY = -4.64` centres it (measured). The other weapons that
share `HOLOY = -5.22` need their own values, from a shot per weapon.
