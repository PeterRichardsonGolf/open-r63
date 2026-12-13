# The latch hole decal drawn off the latch once the leaf moves (fix pass 6)

The isl-hole-near scene (rev 2 on 2026-12-07 and rev 3 on 2026-12-09): a shot at the door put two scorch marks
where they should not be, and a shot at the latch made two holes appear. The 12-07 pass blamed the first
on the AA-12 explosive shells of a team member he had switched to; rev 3 was shot with the breaching shotgun, so that
was not it.

## What draws the two holes (diagnosis runs on a test machine, play profile)

`game_test_list_aids::diag_island_latch_shell_frames` repeats our scene: Island_Dawn door 13, the away face, one
breaching shell on the latch. The new aid `CmdZoneDecalProbe_EX` logs every projector and other non-pawn actor within
300 uu of the door, in the door's frame.

- After the shell: our two `SmartTargetDoorHole` projectors, 15 uu out from the latch on each face, following the leaf
  (`hole_err` 0); nine stock `R6Decal` pellet holes (texture `SFXMOD_T.BulletHoles.Resonmetal_Hole00x`, scale 0.2,
  alpha blend), where the pellets met the metal handle, 18 uu in front of the leaf; nine SupplyDrop `DBBullet` and
  `R6ResonMetalEffect` actors at the same spot; one `R6WoodImpact` burst (ours). Nothing else.
- Frames: two frames after the shell (leaf at 30 degrees) the leaf shows two dark holes on the latch's edge, one above
  the handle and one well below it, and none at the handle. On the leaf at 100 degrees: the same two. Removing every
  projector that is not ours (`CmdZoneDecalClear_EX`, the nine pellet decals) leaves both; removing ours
  (`CmdZoneRemoveParts_EX`) removes both. So both holes are our latch decals.
- The same door shot from the face it swings toward (`diag_island_latch_shell_toward_frames`: the lock goes, the leaf
  does not move): one hole, exactly at the latch. Detaching and attaching the decals again where they stand
  (`CmdZoneHoleReattach_EX`) leaves it there.

So the decal is right while the leaf stands where the level placed it, and wrong once the leaf has turned.

## Why: the texture matrix the engine draws it with

`diag_island_hole_marks` takes an F12 mark (the frame's draw list, with each stage's texture matrix as D3DDrv set it) of
the decal on door 13 at rest, then swings the leaf to 60 degrees and takes another. The decal's draws (stage 0
`TEXTURETRANSFORMFLAGS` 259, camera-space position in, `ADDRESSU` clamp, `ADDRESSV` left at the default wrap) carry, for
the point on the projector's axis (the latch, aimed at the screen centre; u = 0.5 solved for its depth):

- at rest: u 0.5, v about 0.05: the axis meets the texture's top edge (as fix pass 4 measured on Bank);
- turned 60 degrees: u 0.5, v about 0.54: the axis meets the texture's centre.

Half a span apart, in the matrix our D3D8 layer is given, so it is the game's own drawing (Engine.dll / D3DDrv), not our
renderer: the same would show in the original game. It holds whether the decal rode the leaf (`m_bRelative`) or was
detached and attached afresh on the turned leaf (the first green run of the fix did that alone and the frame did not
change by a byte). Detaching and attaching again on a leaf at rest keeps the rest mapping. Engine.dll
`AProjector::CalcMatrix` (export at 0x103f8f90) builds its texture matrix with a 0.5 bias on both axes (the centre
mapping); why the leaf at its placed pose is drawn without the v half is not traced further.

With the art's hole at v 0.08 (made for the rest mapping) the turned leaf showed it 0.46 of a span (about 59 uu, 54 on
the frames) above the latch, and, V wrapping, a copy one span lower (74 uu below).

## The fix

The decal no longer rides the leaf (`m_bRelative=false`). It remembers the door's rotation it was placed for; every tick
the rotation differs it puts itself back 16 uu out from the latch on its face for the leaf's pose, half a span (64 uu)
lower when the leaf stands turned from the yaw the level placed it at (`R6IORotatingDoor.m_iYawInit`), and attaches
afresh (`DetachProjector(true)`, `SetLocation`, `SetRotation`, `AttachProjector`), the way the stock
`R6Decal.ScaleProjector` state re-attaches while it grows. A still leaf costs one rotator compare per tick. A door shot
while standing open gets the turned placement at once.

The texture is also clamped in v (`VClampMode=TC_Clamp`, set on the texture when a decal spawns; the engine already
clamps u for a projector). With the placement alone the second green run drew the hole at the latch and a copy one span
(128 uu) up the leaf, near its top: v wrapped.

Test: `game_test_list_aids::the_hole_decal_stays_on_the_latch_when_the_leaf_swings` (our scene, the leaf then
brought to 60 degrees and the latch aimed at): no decal of the door relative, both placed for the leaf's pose now, at the
placement's faces, and the frame darkened at the latch and nowhere in the column over it up to the frame's top (the
first RED frame: 21 darker pixels at the latch, 204 in that column; the placement without the v clamp: 203 and 222). The rest cases stay covered by
`game_door_zones` (Bank and Island, the leaf not turned).

## Fix round 1 (review): 90 degrees and the Bank leaf

The stock `m_iMaxOpeningDeg` is 90, so a swung leaf often rests exactly axis-aligned again, where the rule could have
been "axis alignment" rather than "turned from the placed yaw". Two pixel tests settle it, each frame with our decals
against the same view two frames later without them (`CmdZoneHoleToggle_EX`), on each face the player can see the latch
from (`los=True` and the aim within 30 uu):

- `the_hole_decal_stays_on_the_latch_at_ninety_degrees`: Island_Dawn door 13 shot from its away face, then brought to
  exactly 90 degrees (`CmdZoneSwing90_EX`; yaw 0 against its placed 16384);
- `the_hole_decal_stays_on_the_latch_on_the_bank_swung_leaf`: our bank-hole / swung-leaf / hinges-away scene
  (Bank door 93, placed at yaw 0, pushed by the shell to 113 degrees).

With the decal placed WITHOUT the turned-leaf shift (a RED build): Island 90 front face 21 darker pixels at the latch and
1459 in the column over it; Bank 9 / 1038 (front) and 11 / 623 (back). With the shift: Island 90 front 726 / 28; Bank
600 / 0 (front) and 490 / 33 (back). So the leaf at exactly 90 degrees and the Bank leaf follow the same rule as 30, 60
and 100 degrees: turned from the placed yaw. Axis alignment is not it.

## Open

- Why the game drops the v half of the bias at the placed pose is not traced; the rule above is measured, not derived.
