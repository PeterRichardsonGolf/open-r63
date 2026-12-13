# Reachable's crouch test moves pawns (Engine.dll 1.60 build 412)

The squad stalls in which one member ends up floating 40 units above the floor (ECT logs
"insufficient pathnodes"), or stands on top of a crate in a kill house, come from a latent
1.60 engine flaw. The ECT pawns set it off. It is not a translation or HLE divergence: the
translated original code does it (see the tests in
`crates/rs3-launch/tests/reachable_crouch.rs`).

## What the original does

`APawn::Reachable` (RVA `0xebe70`) handles a pawn that can crouch (`bCanCrouch`, not
crouched, not prone) as follows:

1. It asks the crouch question: `Crouch(1)` (call at `0xebeb3`).
2. It runs walk, fly, swim or ladder reachability.
3. It stands back up with `UnCrouch(1)` (call at `0xebf8c`).

Both are *test* moves through `ULevel::FarMoveActor` (level vtable `+0x9c`). Neither passes
`bNoCheck`, so both run `ULevel::FindSpot` on the new spot.

- `Crouch` first sets the crouch collision size (`CrouchRadius`, `CrouchHeight`). It then
  asks to move the pawn down by the height difference. It does not check where the move
  ended.
- `UnCrouch` sets the default (standing) size. It then asks to move up by the default height
  minus the current height, measured from wherever the pawn now is. When that move fails it
  puts the crouch size back and returns.

`FindSpot` first asks `EncroachingWorldGeometry` (a multi-point check against BSP, static
meshes and terrain) whether the box fits. If the box overlaps, `CheckSlice` tries a thin
slab at the centre. If the slab is free, it sweeps the box down and puts it on what it hits,
one unit above. Otherwise `FindSpot` nudges the spot sideways by about half a radius per
blocked corner.

## Why it goes wrong with ECT

ECT 2.074 (CE pack and standalone, and the VoiceMod copy that is built on it) gives its pawns
a crouch radius one unit **wider** than the standing radius:

| Pawn | Standing radius | Crouch radius |
|---|---|---|
| Medium | 36 | 37 |
| Light | 35 | 36 |

Stock `R6Pawn` uses 35, so its crouched box sits inside its standing box. With ECT, a pawn
standing within one unit of a wall or crate side is clear when standing, but its crouched
box overlaps the wall. The crouch "down 20" then comes back from `FindSpot` *higher*. An
observer run showed 16.6 above the asked spot, set on a sloped skirting by `CheckSlice`.
`UnCrouch` then raises the pawn the full 20 from there. Net effect: one `Reachable` call
leaves the pawn up to about 17 units above the floor.

AI asks many of these per tick:

- `pointReachable` from script.
- `FindPathToward`, which runs `findStartAnchor`, `actorReachable` and `Reachable` for each
  anchor candidate.

An ECT squad member was seen asking 14 a tick. The lifts add up:

- In one Embassy run, a gold member went from z 53.65 to 93.65 within a single tick. Two
  tests did it, each worth +20.
- With bCanWalkOffLedges off, walking then finds no floor within its step distance. The
  ledge rule puts the pawn back each tick, so it floats there for good, and the path search
  from that spot fails.
- Next to a crate, the climb keeps going until the crouched box clears the crate top. The
  sideways nudge can carry the pawn over the top. A kill-house session logged one member
  going from z 661 to 758 in about a second.

The second asymmetry is a ceiling. When there is no room to stand back up, `UnCrouch` fails
and leaves the pawn at crouch size, 20 lower, without `bIsCrouched`. Later `Crouch(1)` calls
see the crouch size already in place and do nothing, while `UnCrouch(1)` keeps failing. A
VoiceMod run had a gold member stay crouch-sized (37 × 60) and motionless for over 11,000
frames.

## Fix (`crates/rs3-launch/src/crouchtest.rs`)

The two calls inside `Reachable` are redirected to host functions:

- **Before `Crouch`:** the host function notes the pawn's location and collision size, then
  runs the original `Crouch`.
- **After `UnCrouch`:** the host function runs the original `UnCrouch`. Then it restores what
  changed. The size goes back through `AActor::SetCollisionSize` (RVA `0x78660`). The spot
  goes back through a `bTest`, `bNoCheck` `FarMoveActor`, the same way `walkReachable`
  restores its own start.

A test that undid itself is left alone, so the fix adds no work in the normal case. The
reachability answer is unchanged: it is still computed from wherever 1.60's crouch put the
pawn. Only the pawn's spot and size afterwards change.

- `RS3_CROUCH_TEST_FIX=0` keeps 1.60's behaviour.
- The exit stats carry `crouch_test.restored`.
- The install checks that both call sites still call `Crouch` and `UnCrouch`, and checks the
  first bytes of `SetCollisionSize`.

## How it was found

`RS3_PAWN_TRACE=<file>[@N]` (`crates/rs3-launch/src/devenv/pawntrace.rs`) logs the following:

- Every N frames, a line per pawn.
- Every `MoveActor`/`FarMoveActor` that lifts a pawn more than 20, with the return-address
  chain.
- Every crouch test move that ends away from its target, with the nested `FindSpot`,
  `CheckSlice` and `EncroachingWorldGeometry` calls, their results and the actor they hit.
