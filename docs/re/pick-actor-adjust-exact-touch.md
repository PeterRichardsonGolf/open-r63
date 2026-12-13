# PickActorAdjust asserts on an exact touch (R6Engine.dll 1.60 build 412)

An observer run on Embassy died on `Assertion failed: fAdjustDistRight>0.f`
(`AR6Pawn.cpp`, line 980). The call chain:

1. `APawn::physWalking`
2. `ULevel::MoveActor` (ECTHeavyPawn12 bumped an actor)
3. `R6AIController.NotifyBump` (ECTOptimizedAI4)
4. `execPickActorAdjust`
5. `AR6Pawn::PickActorAdjust` (RVA `0x26140`; its guard name reads `PickWallAdjust`)

## What the function does

The function works in the plane, along the pawn's heading (the normalised XY direction from the
pawn to the controller's `Destination`). It measures how far the bumped actor sits to one side
of that heading (a signed offset) and compares that with the sum of the two collision radii.

- When the offset's magnitude is **above** the radii, the actor is not in the way and the
  function returns 1. The test is an x87 compare whose status flags are masked with 0x41 (C0
  and C3, "below or equal") before the branch, so equal counts as inside.
- Otherwise it works out the room on each side as floats: radii minus offset on the left,
  radii plus offset on the right. It asserts that both are positive (left at line 979, right
  at line 980), then probes each side with a line check.

The offset, the radii and both rooms are floats. When |offset| ≤ radii, both rooms are
exact sums of floats, so a room can only be 0 when the offset is exactly ±radii. The left
assert comes first, so line 980 alone means the offset was exactly −radii: the bumped actor
just touches the pawn's right side. A NaN offset would fail the left assert first. Nothing
else gets to 980.

The translated function behaves exactly like the original:
`crates/rs3-launch/tests/pick_actor_adjust.rs` runs it on synthetic pawns and gets both
asserts on exact touches and none elsewhere. The crash is therefore 1.60's own boundary
case, not a translation fault. Why an exact touch happened in that run is **not
established**: the crash bundle of that run was lost (`lap.py` now keeps crash bundles), and
1 run in 5 of that plan hit it.

## Fix (`crates/rs3-launch/src/pickadjust.rs`)

One byte: the flag mask becomes 0x01 (C0 only), so the outer test reads "at or above the radii".
An actor that only grazes the path then counts as not in the way, as one a hair further out
already does. Both rooms are strictly positive whenever the function goes on, so the asserts
can no longer fire.

- The install checks the 10 bytes around the test and the jump target.
- `RS3_PICK_ADJUST_FIX=0` keeps 1.60's code.
- With `RS3_PAWN_TRACE` set, an assert in this function prints the pawn, the bumped actor
  and the destination (with raw float bits) before it runs. Run with
  `RS3_PICK_ADJUST_FIX=0` to catch the inputs of the next one.
