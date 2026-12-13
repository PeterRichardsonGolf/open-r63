# Door, bullet and AI-movement natives for the breach feature (1.60 build 412)

Static read of the Steam 1.60 `R6Weapons.dll` and `R6Engine.dll` (both image base `0x10000000`,
so an address `0x1000e680` is RVA `0xe680`).
Field names come from the 1.60 class headers; each offset was matched against code that uses it
(see "Field offsets" at the end). Script behaviour is summarised in our own words from the 1.60
script. Nothing here is decompiler output or script text.

Confidence tags: **verified** = read in the code at the address given; **inferred** = follows from
the code plus a layout or engine assumption that is stated.

---

## 1. `R6Bullet.BulletGoesThroughSurface` (native 2001)

`AR6Bullet::execBulletGoesThroughSurface`, `R6Weapons.dll` RVA `0x3340`.

### How a bullet reaches it

- `AR6Bullet::IsBlockedBy` (RVA `0x1000`) decides whether the moving bullet stops on an actor
  (`HitWall`) or passes into it (`Touch`). A bullet is only blocked by the LevelInfo or by actors
  with `bBlockActors`. A normal bullet (not `m_bIsGrenade`) is **never** blocked by an actor with
  `m_bBulletGoThrough`; it gets `Touch` instead, and script then calls `R6TakeDamage` on it.
  (**verified**; the two actor flag bits are `bBlockActors` = bit 13 and `m_bBulletGoThrough` =
  bit 18 of the actor bitfield word at `+0xa8`, a layout that the door's `ShouldTrace` confirms.)
- `R6IORotatingDoor` clears `m_bBulletGoThrough` in `PostBeginPlay` and in `ResetOriginalData`, and
  no 1.60 script or native sets it back. A door blocks actors, so every bullet that reaches a door
  ends in `R6Bullet.HitWall(door)`, which calls native 2001.
- `AR6IORotatingDoor::ShouldTrace` (`R6Engine.dll` RVA `0x1d0c0`): a trace with flag `0x80000`
  always sees the door. Otherwise flag `0x20000` skips it when `m_bSeeThrough` is set, and flag
  `0x40000` skips it when `m_bBulletGoThrough` is set. Any trace with `TRACE_Movers` (`0x2`) sees
  the door; other traces fall back to the `R6InteractiveObject` rule. (**verified**; reading
  `0x20000` as the "sight" bit and `0x40000` as the "bullet" bit is **inferred** from that use.)

### What the native does, step by step (**verified**)

1. It sets the result to 1 (`HR_Explode`) and zeroes its hit record.
2. **Entry trace:** a single line check from the bullet's current `Location` to
   `Location + Velocity`, flags `0x151086`. Those flags include Movers, Level, LevelGeometry,
   Material and the `0x40000` bullet bit; `0x10000` and `0x100000` are R6-only bits that were not
   decoded.
3. If the first thing hit is **not** `TouchedSurface`, or the hit has **no material**, the result is
   0 (`HR_NoMaterial`) and nothing else is written. `vRealHitLocation`, the exit outputs and the
   effect classes stay at their zero values.
4. Otherwise:
   - `vRealHitLocation` = the entry trace's hit point on the surface.
   - `TouchedEffects` = the hit material's `m_pHitEffect`.
   - Range in metres = |hit location − `m_vSpawnedPosition`| × 0.01.
   - **Ricochet test:** it takes the dot product of the hit normal with the normalised velocity,
     then runs that through `appCos` (not `appAcos`; this is a bug in the original), converts the
     result as if it were radians to degrees, and compares it with 38. In practice the result is 2
     (`HR_Ricochet`) when |cos(incidence)| < 0.8457, i.e. the bullet strikes more than about 32°
     off the normal. A near head-on hit stays at 1. Constants: 38.0 at `0x10007160`, 57.29578 at
     `0x10007164`.
5. **Penetration gate:** this runs only if the entry material's `m_iPenetration` (material `+0x3c`)
   is non-zero.
   - Energy left = `m_iEnergy` − (range × `m_fRangeConversionConst` + 1) × range, capped at 5000.
   - The bullet may go through only if `m_iPenetration` < energy left / `m_iPenetrationFactor`.
6. **Exit probe length:** 20 units. If the material's `m_iResistanceFactor` (`+0x40`) is more than
   99, the length is instead (energy left / `m_iPenetrationFactor` − `m_iPenetration`) /
   `m_iResistanceFactor`.
7. **Exit trace:** a reverse line check from (real hit + direction × probe length) back to (real
   hit + direction × 1), flags `0x101086`. These are the entry flags without the `0x40000` bullet
   bit and without `0x10000`.
   The bullet goes through (result 3, `HR_GoThrough`) only if all of these hold:
   - the exit trace hits something;
   - that hit has a material;
   - its `m_iPenetration` is non-zero;
   - its `m_iPenetration` is below the bullet's current `m_iEnergy`.

   Then:
   - `vexitLocation` and `vexitNormal` = the exit hit's point and normal.
   - `ExitEffects` = the exit material's `m_pHitEffect`.
   - `m_iEnergy` drops by the larger of the entry and exit `m_iPenetration`, capped at 5000.
8. `vBulletVelocity` is read but **never written**: a bullet that goes through keeps its speed and
   direction.

### Result values

| Value | Name | Meaning in practice | What `HitWall` does |
|---|---|---|---|
| 0 | `HR_NoMaterial` | Entry trace missed the actor, or the surface has no material | Deactivates the bullet; no effect |
| 1 | `HR_Explode` | Stopped, near head-on | Impact effect, deactivate |
| 2 | `HR_Ricochet` | Stopped, glancing (more than about 32° off the normal) | Ricochet-style effect, deactivate |
| 3 | `HR_GoThrough` | Penetrated; exit found | Entry and exit effects. The bullet moves to exit + normal × 2 and keeps flying; if that move fails, it is deactivated |

Before the result switch, `HitWall` calls the door's `R6TakeDamage`. It does this for every
`R6InteractiveObject`, `R6MorphMeshActor` or `Mover`, whatever the result. Kill energy = initial
`m_iEnergy` − range conversion over the distance from spawn to `vRealHitLocation`. The hit location
passed is `vRealHitLocation`, the "penetration factor" argument is `m_iPenetrationFactor`, and the
bullet group is −1. The return value is ignored, so hitting a door costs the bullet nothing beyond
step 7.

### Answers

- **Do shotgun pellets that hit a closed door reach people behind it?** Yes, when the door's
  materials allow it. Each pellet is its own `R6Bullet` and is tested on its own.
  - Buckshot: `m_iEnergy` 298, `m_iPenetrationFactor` 1 (the base default),
    `m_fRangeConversionConst` 0.0586. At 2 m it has about 296 energy left.
  - A pellet goes through if the door's entry and exit materials both have a non-zero
    `m_iPenetration` under about 296, and the door is thinner than the probe: 20 units, or less
    when `m_iResistanceFactor` > 99.
  - After the door the pellet keeps its velocity and has `m_iEnergy` minus the larger penetration
    value. It then `Touch`es pawns and damages them with the reduced energy.
  - Doors whose material has `m_iPenetration` 0 stop every pellet.

  The values are per material, inside the map and texture packages. We have **not** read them for
  any door yet. (Native: **verified**; per-door outcome: **unknown until the packages are read**.)
- **Does `HitLock` get the real impact point?** Yes, when the result is 1, 2 or 3:
  `vRealHitLocation` is the entry trace's surface point (**verified**). When the result is 0, it
  stays at the zero vector, so script passes (0,0,0). `HitLock` then returns false, and the
  door-push code sees a hit far from the hinge, so the door can still be pushed (**inferred** from
  the script path).

### Contingencies

- **Door materials stop buckshot (penetration 0 or too high):** make breach pellets a separate rule
  in our code. Example: if the hit actor is a rotating door and the round is `BUCK`, treat the
  result as 3, or as "stop, but apply lock damage". Keep the stock rule for every other surface so
  that walls do not change.
- **Pellets go through when we do not want them to** (a door-breach round should break the lock and
  not kill hostages): use a breach ammo class with a low `m_iEnergy` or a high
  `m_iPenetrationFactor`. The gate in step 5 divides by `m_iPenetrationFactor`, and the energy feeds
  both the lock damage and the gate.
- **Thick doors fail the exit probe:** the probe is only 20 units long. A door model thicker than
  that never penetrates. If we want penetration, lengthen the probe for doors only.
- **Result 0 sends a zero hit location:** guard against it in our port. On result 0, use the
  bullet's `Location`, so a missing material does not push the door from a bogus far point.
- **Fidelity:** keep the `appCos` ricochet quirk where we mean to match the original. Our breach code
  must not depend on result 2 meaning "glancing" in the physical sense.

---

## 2. `NeedToOpenDoor` (1509), `GotoOpenDoorState` (1510), `WillOpenOnTouch` (1511)

| Native | Exec RVA | Worker RVA |
|---|---|---|
| `R6AIController.NeedToOpenDoor` | `0x10ba0` | `AR6AIController::NeedToOpenDoor` `0xe680` |
| `R6AIController.GotoOpenDoorState` | `0xe8a0` | `AR6AIController::GotoOpenDoorState` `0xcbc0` |
| `R6IORotatingDoor.WillOpenOnTouch` | `0x20730` | `AR6IORotatingDoor::WillOpenOnTouch` `0x1d230` |

The exec stubs only unpack arguments and call the worker.

### `WillOpenOnTouch(pawn)` (**verified**)

It returns true only when all three hold:

1. The pawn is **not** a player (`m_bIsPlayer` clear). AI teammates, terrorists and hostages all
   pass.
2. The door's `m_bIsDoorClosed` is set. Script sets it whenever the opening angle is under
   16384 (90°), so it means "less than 90° open".
3. The door's current `Rotation.Yaw` is **not exactly** `m_iYawInit`. The door is ajar, even by one
   unit.

A fully shut door (yaw equal to `m_iYawInit`) never opens on touch. Script uses this in
`R6IORotatingDoor.Bump`: when a pawn bumps the door and this returns true, the door is opened.

### `NeedToOpenDoor(Target)` (**verified**)

Two branches, chosen by the controlled pawn's `m_ePawnType` (`APawn +0x39e`; 1 = Rainbow).

- **Rainbow pawn:**
  1. It ignores what `Target` is. It needs `pawn.m_Door` (the `R6Door` the pawn last touched, set
     by `R6Pawn.PotentialOpenDoor`), and that door's rotating door must have `m_bIsDoorClosed`.
  2. It runs a line check from the pawn to `Target.Location`, flags `0xbf` (pawns, movers, level,
     volumes, others, projectile targets, level geometry).
  3. It returns true if the first thing hit is any `R6IORotatingDoor`.
- **Any other pawn type:**
  1. `Target` must be an `R6Door`, and its `m_RotatingDoor` must have `m_bIsDoorClosed`.
  2. `WillOpenOnTouch` must be false for this pawn (if it were true, the bump would open the door
     anyway).
  3. The same line check, to `Target`. It returns true if the first thing hit is a rotating door.

### `GotoOpenDoorState(navPointToOpenFrom)` (**verified**)

1. It asserts that the argument is an `R6Door` (source file `AR6AIController.cpp`, line 1185).
2. It calls the pawn's script event `PotentialOpenDoor(door)`.
3. If `pawn.m_Door` is set, it asks the controller's script event
   `CanOpenDoor(m_Door.m_RotatingDoor)`.
   - The base version always says yes. `R6HostageAI` says no if the door is locked.
   - On "no", it calls `pawn.RemovePotentialOpenDoor` and the controller's `OpenDoorFailed`, and
     returns.
4. Otherwise it saves the current state name in the controller's `m_openDoorNextState`, unless the
   current state is already `OpenDoor`. It clears the field just before it (the header order makes
   that `m_closeDoor`) and switches the controller to state `OpenDoor`. The script state then walks
   to the door, plays the open action and opens it.

### When an AI opens a door by itself while moving

The only native call site of both natives is `AR6Pawn::moveToward` (RVA `0x2bd50`; hook at
`0x2bdb2` to `0x2bddb`). It runs when all of these hold:

- the pawn is **not** a Rainbow (`m_ePawnType` ≠ 1);
- the controller is an `R6AIController`;
- a goal actor is set;
- `NeedToOpenDoor(goal)` returns true.

It then calls `GotoOpenDoorState(goal.m_CorrespondingDoor)`, the `R6Door` on the near side, and
returns "done" so that the engine's own `moveToward` is skipped. `moveToward` is what native
`FollowPath`, `FollowPathTo` and `PollFollowPath` use for every leg, and the engine's own latent
`MoveToward` uses it too.

So:

- **Terrorists and hostages** open shut doors on their own whenever a path leg crosses one.
- **Rainbow AI is excluded from the native hook.** A Rainbow AI opens a door in only two ways:
  - Script asks `NeedToOpenDoor` and acts on it. `R6RainbowAI` does this in its team-move,
    follow-the-leader and escort-to-safety states: on true it parks at the `R6Door` with
    `MoveToPosition` and calls `GotoStateLeadRoomEntry`.
  - It bumps an **ajar** door (`WillOpenOnTouch`).
- **Nothing native** opens a door whose yaw is exactly `m_iYawInit` for a Rainbow pawn.

### Answer: can we hold a team member at a closed door without it opening?

Yes (**verified** for the native side). Conditions:

1. Do not drive the member with the team-move or follow states that call `NeedToOpenDoor` and enter
   room entry. Park it with `MoveToPosition`, which never runs the `moveToward` door hook (see 3).
2. The door must be **exactly** at `m_iYawInit`. Any yaw offset makes `WillOpenOnTouch` true, and a
   bump then opens it.
   - Script `OpenDoorWhenHit` turns the door by 2048 × `m_iPenetrationFactor` per bullet once the
     door is off its start yaw or its lock is gone, so one stray pellet can make the door "ajar".
   - A lock hit that takes `m_iCurrentLockHP` to 0 unlocks and pushes the door.
3. Keep members out of the door's swing and touch volume, so no `Bump` fires.

### Contingencies

- **The door ends up ajar before the breach:** add a breach-hold flag on the door, or on the
  member's controller, that makes `WillOpenOnTouch` and `NeedToOpenDoor` return false while it is
  set. Both are tiny natives (RVAs above) and simple to wrap in our port. Alternatively, snap the
  door back to `m_iYawInit` before the hold starts.
- **We use terrorist-style pathing (`FollowPathTo`) for a stack member:** the hook does not apply to
  Rainbow pawns, so the member walks into the shut door and stalls. Do not path through the breach
  door. Path to the near-side `R6Door` or to a parking spot, then use `MoveToPosition`.
- **Terrorists behind the door open it during the stack-up:** that is stock behaviour (their own
  path hook). Accept it as gameplay. If we want "they never open it", use the same hold flag in
  `NeedToOpenDoor`.

---

## 3. `MoveToPosition` (2201), `ActorReachableFromLocation` (2220), `FollowPathTo` (1814), `MakePathToRun` (1810)

### `MoveToPosition(vPosition, rOrientation)` (**verified**)

`execMoveToPosition` RVA `0xbb70`, latent poll `execPollMoveToPosition` RVA `0x10f0`, worker
`AR6Pawn::moveToPosition` RVA `0x25e20`.

**Start:**

- No pawn: `m_eMoveToResult` = 2 (failed) at once.
- Otherwise the move starts with `m_eMoveToResult` at 0 (none), reduced speed off and the full
  desired speed, a move timer set from the straight-line distance (`APawn::setMoveTimer`), the
  destination stored, and a look point 200 units from it along `rOrientation` (the facing). It
  runs as latent action 601.

**Each tick (`moveToPosition`):**

- Only while physics is walking (`Physics` 1). In any other physics it returns "not done" and
  does not check the timer.
- It works in **2D**: the Z difference is ignored.
- Arrival: under **10 units** horizontal. Acceleration is zeroed and the result is 1 (success).
- Otherwise:
  - Accelerate straight at the point. When moving faster than 100 it damps the sideways part of the
    velocity.
  - Near the goal it sets `bReducedSpeed`, halves the desired speed and caps it further, to avoid
    overshoot.
  - If the pawn is **not moving** (speed 0), the move timer drops by 0.25 each tick.
  - Once the timer is negative, the result is 2 (failed) and the move ends.
- The poll also ends the latent action with failed if it ends while the result is still 0.

**There is no pathfinding and no reachability check.** The pawn walks a straight line, uses normal
walking collision, and does not walk off ledges unless the pawn allows it.

**Answer:**

- We can park a member at any point, on or off the nav graph, if a straight walk from where it
  stands gets there. The stop is within 10 units in 2D.
- Facing: the controller's look point is set 200 units along the given rotation, and the pawn turns
  toward it with normal rotation. It does not snap.
- If the point is blocked or inside geometry, the pawn slides or stalls. The stall burns the timer,
  the result is 2, and the pawn stays wherever it stopped.
- Off a ledge: the pawn stops at the edge and fails the same way.

### `CanWalkTo(vDestination)` (1815; useful companion; **verified**)

`AR6AIController::CanWalkTo` RVA `0xc710`.

1. It traces down 200 units from the destination (flags `0x86`) to find a floor.
2. The floor spot must be within 33 units of the pawn's height (adjusted when the pawn is not
   prone).
3. It sweeps the pawn's collision box from that floor spot back to the pawn (flags `0x296`, movers
   included). It returns true when the sweep is clear.

This is the right pre-check for a parking spot: a closed door blocks it.

### `ActorReachableFromLocation(Target, vLocation)` (**verified**, with a quirk)

`execActorReachableFromLocation` RVA `0x1440`, worker `AR6Pawn::actorReachableFromLocation` RVA
`0x2b5c0`. In order:

1. Shortcut: if the target is a navigation point that is the pawn's valid anchor, it returns true
   when the target is within max(radius, 48) of `vLocation` in 2D.
2. False if the target is more than **1200 units** from `vLocation`, or if the pawn cannot use the
   target's zone (walk/fly versus swim).
3. False if an eye-height line check from `vLocation` (flags `0x86`) hits something other than the
   target.
4. True if the target is a navigation point within (target radius + pawn radius + a small margin)
   of `vLocation`. The margin is a pawn value at `+0x410`, capped at 1.5 × radius.
5. Otherwise it test-moves the pawn onto the target's spot (`FarMoveActor`, which can nudge it),
   moves it back, and runs `APawn::Reachable` to that spot.

**Quirk:** the walk test in step 5 starts from the pawn's **current** location, not from
`vLocation`. `vLocation` only gates steps 1 to 4. `Reachable` also brings the crouch-test side
effect documented in `reachable-crouch-test.md`.

**Answer:** do not use it to prove that a point beside the frame is reachable from somewhere else.
It answers "can I see the target from there, and can I walk to it from here".

### `FollowPathTo(vDestination, ePace, aTarget)` (**verified**, one step **inferred**)

`execFollowPathTo` RVA `0xe0e0`, then `AR6AIController::FollowPath` RVA `0xbd20`, poll
`execPollFollowPath` RVA `0xbeb0`.

1. It moves the **controller actor itself** to `vDestination` with a level `FarMoveActor` call
   (vtable `+0x9c`). Then it calls `AController::FindPath` toward `aTarget` if one is given, and
   otherwise toward the controller. **Inferred:** the controller stands in as the goal marker, so
   the destination may lie off the graph if the last node can reach it.
2. No path: it logs "Cannot find a path", sets the result to 2 and ends.
3. Otherwise it puts the goal (target or controller) in the first free route-cache slot of 16 and
   calls `FollowPath`. `FollowPath` sets latent 602, applies the pace (a wounded pawn cannot run),
   and drives every leg through the pawn's `moveToward`. That is where the door hook in section 2
   applies.
4. The poll fails the move when the move timer goes negative. It finishes when the cache runs out.

The last-leg stop uses the engine's generic "reached" test, which is coarser than
`MoveToPosition`'s 10 units. **Inferred:** it is in `Engine.dll` and was not read here.

### `MakePathToRun()` (**verified**, brief)

`execMakePathToRun` RVA `0xaec0`. This is a flee path away from `Enemy`.

1. It clears path costs.
2. Every nav point that is within 10000 units of the enemy and in its line of sight gets an extra
   cost of 10000 − distance.
3. It runs `findPathToward` with a custom "away" evaluator.
4. It rejects the path, logging and returning false, if the first or second route node lies within
   500 units of the enemy's line and closer than the pawn's own distance minus 10.

It is not useful for the breach.

### Contingencies

- **Parking spot unreachable in a straight line:** path first to the near-side `R6Door` (`m_Door`,
  on the graph) with the normal team move. Then use `MoveToPosition` for the last few metres, and
  check the spot first with `CanWalkTo` from the door node.
- **Pawn not walking** (ladder, falling): the `MoveToPosition` poll never times out. Add our own
  wall-clock timeout in the stack-up state.
- **Precision:** 10 units in 2D is enough for a stack. For an exact shoulder-to-frame pose, finish
  with a small script nudge, or accept 10 units. Do not rely on `FollowPathTo` for the final spot.
- **Failure handling:** always check `m_eMoveToResult` after the latent returns. 1 = there,
  2 = stalled or failed. On 2, fall back to the nearest valid spot from a short list of candidates.

---

## 4. `FindGrenadeDirectionToHitActor(aTarget, vTargetLoc, fGrenadeSpeed)` (1816)

`execFindGrenadeDirectionToHitActor` RVA `0xc910` (**verified**). Pure ballistics, **no traces**.

1. Aim point: `aTarget.Location` lowered by the target's collision height (its feet), or
   `vTargetLoc` when no actor is given.
2. The height difference is measured from the pawn's right-hand bone (`R6 R Hand`) when the mesh
   has it, otherwise from the pawn's centre.
3. It uses **75 %** of the horizontal distance (it aims short, for the bounce and roll), the volume
   gravity, and the grenade speed. It solves for the launch pitch with the standard
   fixed-speed formula: half of (asin(...) + the elevation angle).
4. Yaw = straight line from the pawn to the aim point.
5. It returns that rotator. Script `GetGrenadeDirection` passes the weapon's muzzle velocity.

**Answer:** it never checks line of sight or the door gap. From beside the frame, the yaw points
straight from the thrower to the target, which usually crosses the wall or the jamb. It only clears
a part-open door if the thrower stands on a line through the gap.

### Contingencies

- **Throw from beside the frame:** aim at a point *in or just past the gap* (pass `vTargetLoc` = gap
  centre plus a little depth into the room) instead of the room target. Or step the thrower onto
  the gap line with `MoveToPosition` before the throw.
- **Validate it ourselves:** sweep the predicted arc, at a few points along it, against geometry and
  the door before committing. If it is blocked, open the door further or use a different thrower.
- **Short-aim bias:** the 0.75 factor makes throws land short. For a room throw through a narrow
  gap, that is usually what we want (it lands just inside). Keep it.

---

## 5. `AddBreach` (2018) / `RemoveBreach` (2019) (**verified**, brief)

- `execAddBreach` RVA `0x20960`: appends the charge to `m_BreachAttached` (door `+0x4c8`). It does
  **not** check for duplicates.
- `execRemoveBreach` RVA `0x20a30`: removes **every** copy of that charge (helper at RVA
  `0x416b0`).

Script use:

- The breaching-charge gadget adds its charge when it is placed and removes it when it is picked up
  or used.
- A broken door calls `DoorExploded()` on each remaining entry.
- `ResetOriginalData` empties the list.

**Contingency:** if our breach code places charges, call the pair symmetrically. A double add is
harmless at removal time but fires `DoorExploded` twice on a broken door.

---

## 6. Is the door's swing clamped natively when bullets push it?

**No native clamp** (**verified** for `R6Engine.dll`). The only native readers of `m_iYawInit`,
`m_iYawMax` and `m_iMaxOpening` are the copy operator and `WillOpenOnTouch` (`m_iYawInit` only).

- The clamp is in script: `OpenDoorWhenHit` limits `DesiredRotation.Yaw` to the range between
  `m_iYawInit` and `m_iYawMax`, sets `RotationRate.Yaw` to 65000 and turns on rotate-to-desired.
- The rotation itself is the generic engine rotation physics in `Engine.dll` (not read here).
- `AR6IORotatingDoor::IsMovingBrush` (RVA `0x1d190`) returns true when an actor pointer at `+0x170`
  is set. That field was not resolved; it is probably the door's mesh or brush reference. With it
  set, the door counts as an encroacher. **Inferred:** each rotation step runs the encroachment
  check, so the script `EncroachingOn` (true for any living pawn, and it bumps AI pawns back) can
  stop the swing against a body.
- Script `Tick` stops the open or close process when yaw reaches the desired yaw, and recomputes
  `m_iCurrentOpening` and `m_bIsDoorClosed`.

**Contingency:** if pushed doors overshoot or jitter in our port, the clamp belongs in our
`OpenDoorWhenHit` handling (script-level). Do not add a native clamp. If a teammate standing in the
arc must not block the breach swing, move the stack out of the arc. Do not change `EncroachingOn`;
other rooms depend on it.

---

## Field offsets used (1.60)

| Offset | Field | How it was checked |
|---|---|---|
| actor `+0x234` / `+0x240` | `Location` / `Rotation` (Yaw `+0x244`) | Trace endpoints in `NeedToOpenDoor`; yaw compare in `WillOpenOnTouch` |
| actor `+0xa8` bit 13 / 16 / 18 | `bBlockActors` / `m_bSeeThrough` / `m_bBulletGoThrough` | Header bit order; door `ShouldTrace` pairs bit 16 with the sight flag and bit 18 with the bullet flag |
| pawn `+0x39e` | `m_ePawnType` | Header order after the `APawn` start at `0x394`; compared with 1 or 2 in reticule and sight code |
| pawn `+0x3e0` bits 13, 15, 16, 17 | `bReducedSpeed`, `bCanWalk`, `bCanSwim`, `bCanFly` | Header bit order; use in the reach and move code |
| pawn `+0x3e8` bit 4 | `m_bIsPlayer` | Header bit order (third `APawn` bit word) |
| R6Pawn `+0x78c` | `m_Door` | Matches script use of `m_pawn.m_Door` around `NeedToOpenDoor` |
| R6Door `+0x3f0` / `+0x3f4` | `m_CorrespondingDoor` / `m_RotatingDoor` | Header order |
| door `+0x474` | `m_iYawInit` | Field order, anchored by `m_BreachAttached` at `+0x4c8` in `AddBreach` |
| door `+0x488` bit 9 | `m_bIsDoorClosed` | Same anchor and header bit order |
| bullet `+0x394`, `+0x398`, `+0x3ac`, `+0x3c8` | `m_iEnergy`, `m_iPenetrationFactor`, `m_fRangeConversionConst`, `m_vSpawnedPosition` | Header order; matches the energy and range arithmetic |
| material `+0x3c`, `+0x40`, `+0x44` | `m_iPenetration`, `m_iResistanceFactor`, `m_pHitEffect` | Header order, shifted 4 bytes; the `+0x44` value is used as a hit-effect class |
| controller `+0x3a7` | `m_eMoveToResult` (0 none, 1 success, 2 failed) | Set in the move pollers; enum from header |

## Open items

- Read the `m_iPenetration` and `m_iResistanceFactor` of the materials on the real door meshes. That
  decides whether buckshot goes through stock doors.
- Decode trace bits `0x10000` and `0x100000`.
- Engine-side rotation physics and the "reached destination" tolerance (`Engine.dll`) were not read.
