# Mouse sensitivity, zoom ramp, crosshair in optics, own shadow (EnhancedRS3 parity, group 1)

Notes for the mouse-zoom and shadow work. Build 412 DLLs, 1.60 script
(the decompiled 1.60 script, cited by file:line). Checked 2026-12-05 on
`game/system/*.dll` and a byte search of `Engine.u`.

## 1. How mouse motion reaches look and the menu cursor

- Our side: the winit backend turns raw motion into whole-pixel `HostEvent::MouseDelta`s, keeping the
  sub-pixel rest (`crates/win-api/src/window/winit_backend.rs:141-148`). `WindowSys::deliver` turns a
  delta into a move and queues the DirectInput axis events (`crates/win-api/src/window/mod.rs:419-436`);
  `dinput8.rs` hands them to WinDrv (`GetDeviceData`, buffered). The pad's look and menu stick come in
  through the same `HostEvent::MouseDelta` (`crates/rs3-launch/src/pad.rs:23`), so a gain applied in
  `deliver` would scale the pad too. Physical motion only exists as such in the winit backend.
- Look: `PlayerInput.PlayerInput` (Engine/PlayerInput.uc:28-45) scales `aMouseX/Y` by the mouse
  sensitivity and by `DesiredFOV` over 90 (a constant of 0.01111) before smoothing.
  `R6PlayerInput.UpdateMouseOptions` (R6Engine/R6PlayerInput.uc:10-17) sets the sensitivity from the
  options slider: the slider divided by 7, truncated, plus 1, so the 0-100 slider has 15 steps of
  1.0 each. That coarse step is why a fine multiplier is wanted.
- Menu cursor: `R6Console` moves `MouseX/Y` by the axis delta times `MouseScale` on each
  `IK_MouseX/IK_MouseY` axis event (R6Game/R6Console.uc:1686-1696, again at 2218-2228).
  `WindowConsole.RenderUWindow` sets `MouseScale` to the slider clamped to 10-100, divided by 32
  (UWindow/WindowConsole.uc:249), so the **same slider** drives look and cursor. Only when
  `Viewport.bWindowsMouseAvailable` is set does the cursor follow the Windows position instead
  (UWindow/WindowConsole.uc:251-255).
- Which path runs in our engine: the axis path. Evidence: the scripted-input harness measured the menu
  cursor at half a pixel per host pixel under the default profile (`MENU_CURSOR_GAIN = 0.5`,
  `crates/rs3-launch/src/lib.rs:174-176`), which is `MouseScale` with smoothing, not a 1:1 Windows cursor.
  Not yet read directly: `bWindowsMouseAvailable` is bit 0 of the viewport flags at +0x3c
  (`crates/rs3-launch/src/modstate.rs:244-247`); `RS3_MENU_SIGNAL=1` prints that dword. Contingency in
  the spec.
- Menu or game: the launcher already reads `bShowWindowsMouse` (bit 1 of the same dword) every frame and
  debounces it (`modstate::menu_up_from`, `MenuDebounce`). EnhancedRS3 keys its two multipliers off the
  same flag (`raw_input.cpp`, `bShowWindowsMouse`).

## 2. Zoom snapping at high frame rates

- `R6PlayerController.HelmetCameraZoom` (R6Engine/R6PlayerController.uc:4344-4350) sets `DefaultFOV`
  and `DesiredFOV` to the class default `DesiredFOV` divided by the zoom, and turns
  `m_bHelmetCameraOn` on for any zoom other than 1. The player's tick calls `AdjustView(DeltaTime)`
  (R6Engine/R6PlayerController.uc:1618).
- `PlayerController.AdjustView` (Engine/PlayerController.uc:2026-2045) moves `FovAngle` toward
  `DesiredFOV` each frame by at least 7 degrees, or by 0.9 times `DeltaTime` times the remaining
  difference when that is larger (the same with the signs flipped when zooming out), and snaps to
  `DesiredFOV` once within 10 degrees. The step is at least 7 degrees **per frame**: 210 degrees/s
  at 30 fps, 2100 at 300 fps. A 90 to 45 zoom takes about 5 frames whatever the frame rate: 167 ms
  at 30 fps, 17 ms at 300 fps. That is the "snap".
- The bytecode: each ramp is one 13-byte run in `Engine.PlayerController.AdjustView`'s script: the
  `FMax`/`FMin` native token, a float constant (7 or -7), two multiply native tokens, a float constant 0.9.
  Each run occurs exactly once in `game/system/Engine.u` (file offsets 0x45a5d and 0x45a84); the Community
  Edition ships a byte-identical `Engine.u`. No other 1.60 class overrides `AdjustView` for the player
  (`AIController` and `R6PlanningCtrl` do, for themselves); ECT does not.
- EnhancedRS3's change (`zoom_ramp.cpp`, MIT): same length, two token swaps and one constant. The outer
  multiply becomes a second `FMin`/`FMax` and 0.9 becomes 210 (or -210), giving
  `step = min(7, 210 * DeltaTime, remaining)`: 210 degrees/s at any rate above 30 fps, stock below. The
  10-degree snap stays. Patched on the loaded `UFunction` (`Script` TArray at +0x4c/+0x50), found with
  `UObject::StaticFindObject` after the engine is up; our `hudfit.rs` already calls that export.
- Note: at 60 fps the stock ramp runs at 420 degrees/s, so EnhancedRS3's 210 is slower than what a 60 fps
  player knew. The rate is a design choice.
- Mods that drive the FOV themselves bypass this: CE `R6ModernHandling*Controller` and `R6UniformADS`
  write `FovAngle` from their own easing; `R6OTS` has its own ramp (see the decompiled mods).

## 3. Crosshair while zoomed

- Stock: zoomed, the weapon reticle still draws over the optic. `R6WithWeaponReticule.PostRender`
  (R6Weapons/R6WithWeaponReticule.uc:9-40) draws one square dot (`c_iLineWidth` square, line 30) and four
  ticks; `R6WithWeaponDotReticule.PostRender` (R6Weapons/R6WithWeaponDotReticule.uc:5-33) adds a plus-shaped
  dot of three rects (3x1, 5x3, 3x1) while `m_bHelmetCameraOn`. Our engine runs this script unchanged, and
  none of our hooks drop a reticle draw, so ours matches stock (mode 0). Reasoned from code; a headless
  count of reticle `DrawTile`s while zoomed is the test that proves it (spec).
- EnhancedRS3 `HideCrosshairWhenZoomed` (`hud_widescreen.cpp:675-686`, 1232-1263): while a reticle object
  (`R6CrossReticule` or `R6WithWeaponReticule` and subclasses) is drawing with `UseVirtualSize(false)` and
  the controller's `m_bHelmetCameraOn` is set, mode 2 collapses every tile; mode 1 collapses only square
  tiles of an `R6WithWeaponReticule` (the stock dot), so the ticks and the dot subclass's plus stay.
  `m_bHelmetCameraOn` is read right after `AR6Reticule::UpdateReticule`.
- Ours already has both hook points: `reticle.rs` hooks `UCanvas::execUseVirtualSize` (Engine +0x8a7c2,
  frame in ESI) and the `UpdateReticule` call in `AR6Weapons::TickAuthoritative` (R6Weapons +0x4269).
  `reticle_watch.rs` already resolves `m_bHelmetCameraOn` on the controller.

## 4. The player's own shadow after pause or restart

- Engine.dll (base 0x10300000), in the level render: at RVA 0x11a7ed the level's vtable slot 0xec
  (`IsPaused`) is called; non-zero jumps past the shadow loop. The loop walks the `TArray` at level
  +0x101c0 (EnhancedRS3: `ShadowPawns`) and, for each pawn with a `Shadow` (+0x194) and not hidden
  (+0xa0 bit 1), updates its projector. At RVA 0x11a878 the array is emptied, paused or not.
- Who fills it: `USkeletalMeshInstance::Render` adds the pawn it draws (call at RVA 0x13db00). Other
  references are the `ULevel` constructors, destructor, copy, and `APawn::Destroy` (removal).
- So a pawn's shadow is updated only in frames where its skeletal mesh was rendered somewhere. The
  player's pawn is never drawn in the first-person main view (`bOwnerNoSee`).
- **Hypothesis (unverified):** the shadow texture's own render (`UShadowBitmapMaterial::Get`, RVA
  0x12e6e0, draws the pawn into the shadow target) renders the player's mesh and so re-queues the pawn
  every frame: a self-sustaining loop. A pause (the queue is emptied without the update) or a restart breaks
  it, and nothing seeds it again. This fits EnhancedRS3's fix, which re-adds the player's pawn at RVA
  0x11a7fb (after the pause check, EBX the scene node, ESI the level) every frame and gives it the zone or
  sun light `FDynamicActor::Render` would (`own_shadow.cpp`). To be confirmed by the spec's reproduce step.
- Not yet reproduced in our engine (roadmap: "not reproduced"). Our engine runs the same Engine.dll
  code, so the bug is expected to be there unless it hinges on timing.

## 5. Reproduce step result (2026-12-05, `game_own_shadow`)

Vanilla Training > Room Clearing 1 in our engine, the own-shadow call-out observing at RVA 0x11a7fb:
- settled in the map: 400 level renders with a local pawn that has a shadow; the pawn was in the
  shadow list in **none** of them;
- paused (in-game Escape menu): no level render reaches the loop (the pause check skips it);
- after the pause: 520 renders, again never queued.

So the hypothesis in section 4 (a self-sustaining queue broken by the pause) is wrong for our engine:
the renderer never queues the player's own pawn at all. What keeps or loses the own shadow in stock
is not yet known (a visual A/B of the floor under the player is the next check). With
`own_shadow = true` the pawn is queued in every render (520 of 520 after the pause). The setting is
on by default, as EnhancedRS3 has it; `own_shadow = false` is the game's own picture.
