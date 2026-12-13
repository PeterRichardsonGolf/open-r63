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
- Not done: auto FOV from the aspect ratio (`FieldOfView = 1`). Our window is a 4:3 viewport, so
  auto is 90 here; it makes sense once there is a real 16:9 display mode.
