# When a destroyed actor's memory is freed, and who still points at it (fix pass 6)

Why our game died at bank-hole right after the test aid `CmdTestNoTerro_EX` destroyed the 29 terrorists
(session of 2026-12-09, `crash.txt`: `R6CameraFireTrack.Sample` under `R6FluidCameraActor.Tick`).

## Native: Engine.dll `ULevel::CleanupDestroyed(int bForce)` (1.60, export at 0x103b70b0)

Notes on the Steam Engine.dll:

- The level keeps destroyed actors on a list (`FirstDeleted` at level +0xf4, next link at actor +0x160).
- The function counts that list; when it holds fewer than 128 (0x80) and `bForce` is 0 it returns: the
  destroyed actors stay in memory.
- Otherwise it walks the level's `Actors` array and calls each live actor's class `CleanupDestroyed` (a virtual), which
  clears that actor's references to actors on the list. Only actors are walked: an Object that is not an actor keeps its
  pointer.
- Then it writes a log line (its wide string is at 0x10550c20, used at 0x103b717c) and deletes every actor on the
  list, asserting that each one has `bDeleteMe` set (`UnLevAct.cpp` line 631). The memory is freed there and then.

So a script that destroys 128 or more actors in one tick (29 terrorists with their controllers, weapons, gadgets and
collision boxes) has them freed at the end of that same tick, and any non-actor Object that still holds one of them now
holds a dangling pointer. A stock mission never destroys its terrorists (bodies stay), so the stock game never meets this.

## Script: the CE pack's R6FluidCamera (`R6FluidCamera.u`, decompiled)

- `R6FluidCameraActor` (an actor) owns `Suppression`, an `R6CameraSuppression` made with `new` (an Object, not an actor):
  R6FluidCameraActor.uc:124 and :165.
- `R6CameraSuppression.FireTracks` holds one `R6CameraFireTrack` (also an Object) per terrorist, each with the terrorist in
  `shooter` (R6CameraFireTrack.uc:5).
- `Discover` drops a track only when its shooter is None or `bDeleteMe` (R6CameraSuppression.uc:119), and `Update` calls `Discover` only every 0.5 s or when the observed pawn changes (R6CameraSuppression.uc:161-186).
- Every frame `Update` calls `Sample` on every track, and `Sample` reads `shooter.bDeleteMe`, `shooter.EngineWeapon`,
  `shooter.IsAlive()` (R6CameraFireTrack.uc:16-27).
- `Clear` empties both track lists and the observer (R6CameraSuppression.uc:43); the actor calls it from its own
  `ResetOriginalData` (the stock mission-restart reset, R6FluidCameraActor.uc:1096) and when the camera is not
  playing.

The crash: the 29 terrorists were destroyed and, with their parts, freed at the end of that tick; the next tick's `Sample`
read a freed `shooter` (fault: a read at 0x246 through a garbage object pointer; the register dump marks a freed heap
block). On Island_Dawn the same aid freed 35 without a crash: a use-after-free crashes only when the freed block has been
reused, so the outcome varies.

The hypothesis given with the task ("the security camera holds a removed terrorist") was half right: it is not a map's
security camera but the CE pack's first-person camera mod, and it holds the terrorists in non-actor Objects.

## A second leftover of the removal: ECT controllers

`Pawn.Destroyed` only tells the controller `PawnDied` (Engine/Pawn.uc:1274-1286); the controller stays. ECT's terrorist
controller (`UpgradeTangoAI`, the decompiled `UpgradeTangoAI.uc:376-390`) reads `Pawn.IsAlive()` in
its `Tick` with no None check: one `Accessed None` per controller per tick, about 140,000 lines in our session,
which filled the bounded game log (`GAME_LOG_KEEP`, 16 MiB) and dropped the lines of his latch shot.

## The fix (our test aid only)

`CmdTestNoTerro_EX` destroys each terrorist's controller with it, and then calls `ResetOriginalData` on the
R6FluidCameraActor (found by class name, so our package does not depend on the pack): the camera mod's own reset empties
its tracks before the engine can free anything, and its next update rescans the (now empty) terrorist list. The probe aid
`CmdTestTrackProbe_EX`, in the frame of the removal, reads the tracker's observed pawn through the property's text
(`Clear()` empties it with the tracks; the track array itself cannot be read: `GetPropertyText` on a dynamic array ends
the script call) and counts terrorist controllers left without a live pawn; the game test
`game_test_list_aids::the_terrorists_removal_leaves_no_tracker_on_a_freed_terrorist` asserts on it.

Other CE mods that hold terrorists in Objects (fix round 1, from the review):
- R6ModernHandling's kill blood (`R6HandlingKillBlood`, an Object made by `R6ModernHandlingActor`): `Victims[]` holds
  every terrorist, `Advance` reads them every 0.08 s and drops destroyed ones only every 0.75 s. Inactive today: the pack
  ini and our overlay set `bKillBlood=False`, but the class default is on. Its actor calls `KillBlood.Reset()`
  (the victims emptied) on any tick that finds `bKillBlood` off; its `ResetOriginalData` resets the player's whole
  handling as well. So `CmdTestNoTerro_EX` switches `bKillBlood` off on that actor (when on) and
  `SmartTargetCA.WeaponGuard` switches it back on half a second later; the test switches it on first
  (`CmdTestKillBloodOn_EX`) and checks both lines.
- R6DynamicOps' `DynamicArcade.Enemies[].Target` and `.Victims` hold terrorists in the arcade mode only; not handled (no
  arcade run uses the test aids).
- The R6ModernHandling and R6GunSounds watchers hold the player's own pawn, never a terrorist.
