# Field of view in 1.60: how the game sets it, and how the `fov` setting changes it

Read from the 1.60 script (`decompiled-1.60/`: `PlayerController.uc`, `R6PlayerController.uc`, `R6Weapons.uc`,
`Canvas.uc`), the OpenRVS `OpenFOV`/`OpenConfigManager`/`OpenHUD` classes, EnhancedRS3's ini
comments, and 1.60 `Engine.dll`. Offsets are 1.60 build 412; runtime values were read in a
headless Training run.

## The game
- `AController::FovAngle` (+0x3b0) is the horizontal FOV the camera renders with. `DesiredFOV`
  (+0x560) and `DefaultFOV` (+0x564) are `APlayerController` floats. In `R6PlayerController`'s
  default properties all of them are 90 (`PlayerController`'s own default is 85). `FovAngle`
  eases toward `DesiredFOV` each tick.
- Zoom is `HelmetCameraZoom(z)`: it sets both `DefaultFOV` and `DesiredFOV` to the class default
  `DesiredFOV` divided by z. The Zoom key (`Shift`) calls it with the weapon's `m_fMaxZoom` (1.5 for
  the MP5 in Training: view 60 at vanilla). Sniper scopes use the same call (3.5, then the weapon's
  max). `default.` is the default of the object's own class, so the class default sets the zoom
  base.
- `Canvas.DrawActor(actor, wire, clearZ, optional DisplayFOV)`: `UCanvas::execDrawActor`
  (Engine.dll +0x88c50) starts DisplayFOV as `Viewport.Actor.FovAngle` (the load of +0x3b0 is at
  +0x88cdb), then script's optional argument replaces it. `R6Weapons.RenderOverlays` passes none,
  so stock draws the first-person weapon at the view's FOV.
- `UClass::Defaults` is a `TArray<BYTE>`: data at +0x4dc, size at +0x4e0 (`GetDefaultObject`).
  `UObject::Class` is +0x24, `UStruct::SuperStruct` +0x2c.

## The mods
- OpenRVS (`FieldOfView` in `[OpenRVS.OpenFOV]`, clamp 65 to 140) writes
  `R6PlayerController.default.DefaultFOV/DesiredFOV` (and the mod's own PC class), and swaps in
  `OpenHUD`, whose `RenderFirstPersonGun` passes a display FOV of 90 scaled by the ratio of
  `DefaultFOV` to the class default `DesiredFOV` (the weapon stays at 90, scaled by zoom). The
  Community Edition pack sets 106.
- EnhancedRS3: `FieldOfView = 0` stock, `1` auto-detect from the aspect ratio, or a horizontal FOV
  to force (65 to 140). Only the `.asi` binary exists here; behaviour is from the ini comment.

## Our mechanism (`crates/rs3-launch/src/fov.rs`)
- The per-tick controller hook (`aim.rs`) writes the setting into the local controller class's
  defaults (`DesiredFOV`, `DefaultFOV`) when they differ, and in that tick into the controller's
  own three fields that still hold the old default. Zoom then follows by itself. A mod script that
  writes the defaults again (OpenRVS per level) is overridden on the next tick.
- The weapon: the default display FOV load is replaced by a host call returning
  `view * vanilla / setting` for the patched controller (menus' viewport actors keep their own
  FOV). OpenHUD passes its own value, which the script's argument still replaces, and that
  value is consistent because the class default is the setting.
- A projection-matrix hack in `d3d8` was rejected: it cannot tell the world from menus, the
  planning view and the weapon, and it breaks the game's own zoom arithmetic.
- `fov = auto` (EnhancedRS3's `FieldOfView = 1`): the target is the horizontal angle that keeps the vertical view 90
  degrees have at 4:3, from the size of the controller's viewport (`PlayerController.Player`, `UViewport::SizeX/SizeY`).
  EnhancedRS3 widens every camera instead, so it widens a zoomed view exactly. Ours sets the unzoomed view and the game
  divides degrees by the zoom, as it does with OpenRVS's 106: at 16:9 and 1.5x the view is 70.8 degrees wide, where
  exact widening gives 75.2. The planning camera is not widened.
- `fov = auto-unless-mod` (a new player's): off where an `openrvs.ini` has a field of view, else `auto`, except for a
  controller class whose default is neither the stock 90 nor a number we wrote: that is a mod's, and stays. The log says so
  once (`[fov] ... a mod's own default FOV`), and `live.json` has it as `fov.of_mod`.

## With Community Edition 2.6 (checked in the game, `game_ce26_fov.rs`)
The pack's controller, its gun and optics classes and OpenRVS all write field-of-view values. They
work from the class default, which holds our number, so the setting counts. The view in degrees:

| | `fov = 75` | `fov = 120` |
|---|---|---|
| At the hip, after a zoom, after a change of gun, after a run | 75 | 120 |
| The rifle's holographic sight (1.25) | 60 | 96 |
| The pistol's sights (1.5) | 50 | 80 |
| In the pack's sprint (the run key twice): up to 10 more | 85 | 130 |
| The next mission | 75 | 120 |

- OpenRVS writes 106 into the class default when a level starts and when one is left. We put ours back
  on the next tick, and nothing writes it while a mission runs.
- The gun has the same size on the screen at both.
- The pack's in-game menu of a network game writes 106 again at each paint, by its script. The log has
  the first three such writes for a class and `live.json` `fov.patches` counts them all. Not run.
- By the script, the pack's kill and death cameras have an angle of their own (90) and put the old one
  back. Not run.
