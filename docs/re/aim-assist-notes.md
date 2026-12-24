# Aim assist in 1.60: how it works, and what we can do from the pad side

Written from the 1.60 script (`decompiled-1.60/`: `R6PlayerController.uc`, `R6Weapons.uc`), the
1.60 class headers (`R6EngineClasses.h`) and a read of `AR6PlayerController::UpdateReticule` in the 1.60
`R6Engine.dll`. Offsets are from the 1.60 binary; the rest is the script's own
view. Where something is inferred, it says so.

## What the game does

Option: `AutoTargetSlider` 0 to 3 (off, low, medium, high). `R6HUD.UpdateHudFilter` copies it into
`R6PlayerController.m_wAutoAim` (a byte, offset 0x7ef) once at the start of a map, from a timer that
stops as soon as the game type is known, and again when the Options window is applied in a mission.
In any network mode it sets 0. The F2 key (`ToggleAutoAim`) adds 1 to `m_wAutoAim`, back to 0 after 3,
and writes the result to the option (single player).

Two natives read the byte: `UpdateReticule` (below), and `UpdateCircumstantialAction` (native 2211,
0x100308c0), which runs before it in the same tick. With a level and a target of the last tick, the
second one looks for the action target and the name under the reticle towards the target's head, else
along the view.

Every tick, `R6PlayerController.Tick` calls the native `UpdateReticule(dt)` (native 1843), when the
player has a pawn. The native, in `R6Engine.dll` at 0x10031010, does this:

1. Clears `m_targetedPawn` (offset 0x8b0). If `m_wAutoAim` is 0 it goes straight to the end.
2. The level of assist sets a screen-space radius: the code divides a viewport value by
   `(4 - m_wAutoAim)` and squares it, so a higher setting means a wider capture circle.
3. It walks the level's pawn list. For each pawn that is alive and has the bone named
   `R6 PonyTail1` (the head) it takes the bone's world position, projects it to the screen (a
   helper at 0x1002ff80), and keeps it if its distance from the screen centre is inside the
   radius. It then does a line check from the camera to the head through a virtual call on the
   level (offset 0xcc, a trace); a visible head wins, and the code compares it with the best
   candidate so far (a second projection and distance compare; the details are not traced).
4. A winner is stored in `m_targetedPawn`, and its head's screen position goes to the lock
   position `m_fRetLockPosX/Y` (0x86c, 0x870). With no winner the lock position is the screen
   centre.
5. The "current" reticle position `m_fCurrRetPosX/Y` (0x874, 0x878) is then interpolated towards
   the lock position over `m_fRetLockTime` (0x87c), reset to 0.15 s whenever the target pawn
   changes.

Two separate effects follow:

- **Bullet magnetism (the useful part).** `R6Weapons.GetFiringDirection` checks whether the
  our `m_targetedPawn` is set and, if so, fires at `m_vAutoAimTarget` (the head), before
  the weapon's random error is applied. So shots go to the head whenever the native has found a
  target, wherever the reticle is drawn. This is the part to keep.
- **The reticle snap (the part they dislike).** The reticle drawn on screen follows the
  interpolated "current" position, so it slides onto the enemy's head. The script never reads the
  `m_fCurrRetPos*` fields (no hit in the 1.60 script outside their declaration, `R6PlayerController.uc:159-160`), so the drawing
  that uses them is native. I did not find which routine reads them. Inferred, not verified: the
  HUD or reticule draw reads 0x874/0x878.

## Can we keep the reticle centred?

Yes in principle; it needs a hook, and a hook needs engine-side work, so I stopped at a design
note (per the brief: no change to `crates/x86-jit`).

What would work: wrap the native `UpdateReticule` (slot 1843 in the game's native table). Call the
original, then write the screen centre back into `m_fCurrRetPosX/Y`, and also into the lock
position if the first write alone shows a stutter. The interpolation then never leaves the centre,
`m_targetedPawn` and `m_vAutoAimTarget` stay as the native set them, and bullet magnetism is
untouched.

What that needs from us:

1. A way to replace one native-table entry with a host callback that runs after the original (the
   same mechanism would serve other native hooks later). The natives are called through
   `GNatives`, a table of function pointers the DLLs fill at load; the game's `execUpdateReticule`
   is exported by name, so the entry is easy to find. This is a JIT/engine change, not a pad
   change.
2. The `this` pointer: native calls get the player controller as `this`, so the wrapper sees it.
3. The same hook gives the pad free, exact state: reading `m_targetedPawn` (a non-zero pointer at
   `this + 0x8b0`) gives "target under the crosshair" for friction, without any guesswork.

An alternative without a native hook: poke guest memory between the engine's tick and render. Not
possible from the frame loop, because tick and draw are both inside the game's own main loop.

Also worth knowing: the interpolation starts from the current value. Writing the centre once per
tick after the native returns means the reticle cannot drift between ticks.

The level is read in the native at each tick and nothing of it is kept, so a new level counts from the
next tick, and level 0 drops the target in that tick.

## What is implemented now (safe parts)

- `AssistCfg { friction }` in the mapper, default 0 (off), and `PadState::target_locked`.
  When set, stick, trackpad and gyro look is scaled by `1 - friction` (clamped to at most 0.9).
  Nothing sets `target_locked` yet; it is the input the hook above would feed. It is inert today.
- The reticle is not touched anywhere.

## Tuning ideas

- Friction as a multiplier on the look rate while a target is held: `scale = 1 - level * friction`
  with the friction constant between 0 and 1. A starting value of 0.35 here is a guess to be
  tuned in play.
- A separate "adhesion" term would steer the view along with a moving target. We do not want it:
  we want no reticle motion, and RS3's bullet magnetism already corrects the shot.
- Look acceleration when the stick is pegged (a ramp from 1x to a higher multiplier over a short
  time, only at the stick's limit) is one way to keep slow aim precise while still
  allowing fast turns. Not implemented; a candidate if the stick feels slow at full deflection.

## PC 1.60 auto-aim, and our goal

| | PC 1.60 |
|---|---|
| When a target is chosen | Every tick (`Tick` calls `UpdateReticule(dt)`), so a target is known before the trigger is pulled; the reticle slides to it. |
| Radius | One radius from the player's level: the viewport size divided by `4 - level`, squared (levels 1, 2, 3 are 1/3, 1/2 and the full viewport). No per-weapon value and no zoom term found. |
| Level | `AutoTargetSlider` 0 to 3 in the profile; F2 cycles it. |
| Target type | A pawn (`m_targetedPawn`). |
| Weapons | The firing code applies `m_targetedPawn` to any weapon that asks (an exclusion, if any, is not in the script). |
| On-screen circle | None. |
| Reticle | Slides onto the head over 0.15 s (the snap we drop). |

The goal (the feel we want): bullets go to the head when something is inside a
small circle around the crosshair at the moment of the shot, and the reticle stays put.

### What our default does

- The pad and the mouse have a level each: `aim_assist` (`--aim-assist N`, default 1) while the
  player looks around with the pad, `mouse_aim_snap` (default: the game's own) while it is the mouse.
  Level 1 is the smallest radius the PC offers and is also the game's own default value, so it is the
  closest the PC gets to the small circle of the goal.
- The hook around `UpdateReticule` (`aim.rs`) puts our level into `m_wAutoAim`, runs the native and
  puts the game's own level back before any script runs, also when the native fails. The option and
  the profile are never written. So the Options page and F2 show and store the player's own level;
  while ours counts, a change there has no effect on the aim.
- Only in single player. A level of 0 while the player's option is not 0 is a mod that wants no
  auto-aim (some mod HUDs do that), or the first moment of a map: then it stays 0. When the player's
  option is 0 as well, the two cannot be told apart.
- `UpdateCircumstantialAction` still sees the game's own level. When that is 0 and ours is not, it
  looks along the view while the shot goes to the head, so at the edge of the circle the name under
  the reticle can be missing.
- What the player looks around with (`aimdevice.rs`): the look stick, held out for 50 ms, or 8
  counts within 100 ms from the right trackpad or the mouse, take over once the other device rested
  for 250 ms. The gyro alone never does (it drifts). A menu changes nothing. `live.json` `aim`:
  `device`, `level` (what the native saw), `own_level`.
- Before, a start with a pad raised `AutoTargetSlider` in the profile for good. A profile that this
  changed looks like one the player set, so it is not changed back.
- Zoomed: the PC native has no zoom term, so assist stays on while zoomed, as the goal wants.
- Friction stays off by default.

### What cannot be matched without the engine hook

- Reticle stays centred (the hook in the section above).
- Fire-time targeting: PC evaluates per tick, so a head can be picked between shots; a hook could
  clear `m_targetedPawn` except while the trigger is down.
- A weapon-sized radius that shrinks with zoom: PC's radius is level-based and ignores FOV. A
  hook could replace the radius.
- Excluding grenades and gadgets, and the optional on-screen circle.

## Hook facts from the 1.60 binaries (for the reticle-centring hook)

Addresses are in the preferred image (base 0x10000000 for `R6Engine.dll` and `R6Weapons.dll`);
add the loaded base minus 0x10000000 in the guest. Confidence is stated per item.

### 1. How `UpdateReticule` is reached

- **Script call site (high).** `R6Engine.u` holds, at file offset 0x3e69e, a call of native 2211
  (`UpdateCircumstantialAction`) immediately followed by a call of native 1843 (`UpdateReticule`)
  with one local-variable argument. That is `R6PlayerController.Tick` (`R6PlayerController.uc:1374`,
  1.60 script), so it runs every tick of a player controller that has a pawn, from the controller's
  own tick (not from the HUD).
- **Registration (high).** The static initialiser at 0x10047be0 pushes 0x10074520 (the data cell
  `intAR6PlayerControllerexecUpdateReticule`, which holds the pointer 0x10033220) and 0x733 (1843)
  and calls `GRegisterNative` through the Core import cell at 0x1004911c (cdecl: the caller pops the
  two arguments). This DLL does not inline the register like some others do; the cell is registered
  by the call. So `GNatives[1843]` (Core's table, 4 bytes per slot, 0x1ccc into it) is 0x10033220
  once the DLL has loaded. A byte search for the displacement 0x1ccc in R6Engine finds nothing, as
  expected.
- **The thunk (high).** `AR6PlayerController::execUpdateReticule` at 0x10033220 (a normal SEH frame,
  the callee pops 8 bytes) reads one float from the script stack and then makes the only direct C++
  call, to 0x10031010, at **0x10033298** (a 5-byte relative call). Nothing else in `R6Engine.dll`,
  `R6Game.dll`, `R6Weapons.dll` or `Engine.dll` imports or calls `UpdateReticule` (checked the
  import tables and searched for the call; `UpdateReticuleIdentification` at 0x1002fe30 and
  `UpdateSpectatorReticule` at 0x100305f0 are separate functions).
- **Best detour point:** the `call` at 0x10033298 (patch its rel32 to a thunk that calls the
  original and then writes the fields below), or the GNatives slot. Both see exactly one call per
  tick per player controller.

### 2. Prologue and convention (high)

`AR6PlayerController::UpdateReticule(float)` at 0x10031010 is thiscall: ECX is the controller,
one float argument is on the stack, and the callee pops 4 bytes. It returns in two places: at
0x100314fa (normal end) and 0x1003151f (early exit when the virtual call at vtable +0x19c returns
0).

The prologue reserves 0xb8 bytes of locals, saves four registers, keeps the controller in ESI and
then makes that virtual call (at 0x1003101e). The first instruction, the 6-byte stack reservation,
has no relocation, so a 5-byte detour needs just that one.
The float argument is the frame time: it is the divisor in the lerp at 0x1003149a.

### 3. The fields (floats; reader found)

All four are 32-bit floats (loaded and stored as such), and the offsets match the header order.

| Offset | Name | Written by `UpdateReticule` |
|---|---|---|
| +0x86c, +0x870 | `m_fRetLockPosX/Y` | The target head's projected screen position, or the "no target" value when `m_targetedPawn` is 0 (stores at 0x1003143d and 0x10031443; the tail copies two stack floats, 0x10031435 and 0x10031439). |
| +0x874, +0x878 | `m_fCurrRetPosX/Y` | Moved toward the lock position by the fraction dt / lock time of the remaining distance (0x1003149a to 0x100314d5); set to the lock position outright when the lock time has run out (0x100314fd to 0x10031509). |
| +0x87c | `m_fRetLockTime` | Reset to 0.15 at 0x1003144f whenever the targeted pawn changed; reduced by dt each tick. |

- **Units (medium).** Screen pixels of the canvas. The capture test compares the projected head
  position (output of the helper at 0x1002ff80, called with the viewport and a camera and a world
  point) against a radius computed from two floats read from the canvas object (canvas +0x48 and
  +0x4c, which look like its width and height), divided by `4 - m_wAutoAim` and squared.
- **"Centre" when there is no target (unresolved).** The no-target lock value is two stack floats
  that I could not trace to their writes from the disassembly (the stack-slot names
  collide with the loop's scratch slots). Do not hard-code it. Recipe that needs no knowledge of
  it: after the original returns, if `*(this+0x8b0) == 0` (no target) remember `*(this+0x86c)` and
  `*(this+0x870)` as the centre; if there is a target, write that remembered centre into +0x86c,
  +0x870, +0x874 and +0x878. Before the first no-target tick there is no remembered value; use
  half the canvas size from canvas +0x48 and +0x4c if those are the width and height
  (verify at run time: with no target they should equal twice the remembered lock value).
- **Who draws the reticle (high).** `AR6Reticule::UpdateReticule(AR6PlayerController*, float)` in
  `R6Weapons.dll` at 0x10003d70 copies `this+0x874` and `this+0x878` of the controller into the
  reticle actor at +0x3a8 and +0x3ac (`m_fReticuleOffsetX/Y`, 0x10003e13 to 0x10003e25), together
  with `m_fZoomScale` (+0x3a4) and `m_fAccuracy` (+0x3a0). It is called from
  `AR6Weapons::TickAuthoritative` (call at 0x10004269), once per weapon tick. The reticle classes
  in script (`R6CircleDotReticule`, `R6CrossReticule`, `R6WithWeaponReticule`, `R6RifleReticule`
  and the rest) position every tile from `m_fReticuleOffsetX/Y`; `R6Reticule.PostRender`'s own
  fallback uses the canvas centre. So the slide on screen is exactly +0x874/+0x878, and writing
  the centre there (after the controller's native, before the weapon's tick) keeps the drawn
  reticle centred. Because the native runs in the controller's tick and the copy runs in the
  weapon's tick, writing right after the native is early enough only if the weapon ticks after the
  controller in the frame; writing the centre every tick makes the order irrelevant, because the
  copy then always reads the centre.
- No other code reads these four fields: searching `R6Engine.dll`, `R6Game.dll` and
  `R6Weapons.dll` for the displacements 0x86c, 0x870, 0x874 and 0x878 finds only
  `UpdateReticule` itself, the reticle copy above, and an unrelated `AR6RagDoll` initialiser
  (0x10035588, a different class).

### 4. Does bullet magnetism need those fields? (high for the script, medium overall)

No. The native stores the target in `m_targetedPawn` (+0x8b0, at 0x100313f8) and its head position
in `m_vAutoAimTarget` (+0x918, copied at 0x100313e0 and after). `R6Weapons.GetFiringDirection` (1.60
script, `R6Weapons.uc:993`) aims at `m_vAutoAimTarget` when `m_targetedPawn` is set and otherwise
uses the pawn's firing rotation; neither the script nor the native code reads the lock or current
reticle position for firing. Overwriting +0x86c to +0x878 therefore cannot turn the assist off.
Caveat: I did not read the 1.60 `FireBullets` native in `R6Weapons.dll` or `R6Engine.dll` for a use
of the controller's reticle fields; the displacement search above found none.

### 5. Anything else that moves the view or reticle (high)

`UpdateReticule` writes only: `m_targetedPawn` (+0x8b0), `m_vAutoAimTarget` (+0x918 to +0x920),
the lock and current positions and the lock time (+0x86c to +0x87c). It calls no rotation or view
function: the calls inside are the virtual at +0x19c (an early-out test), a virtual at +0x88 on the
candidate pawn's controller, the level's line trace (virtual +0xcc, flags 0x20286), `APawn::IsAlive`,
`USkeletalMeshInstance::MatchRefBone` and `GetBoneCoords` for the bone "R6 PonyTail1", the
projection helper at 0x1002ff80 and a small vector helper at 0x10001750. So the view itself is
not pulled towards the target; only the drawn reticle and the firing direction are affected. The
`m_wAutoAim` byte (+0x7ef) of 0 clears the target and takes the early path at 0x1003142b.

### Sources checked

- `game/system/R6Engine.dll`: `UpdateReticule` 0x10031010 and its bytes, the thunk
  0x10033220, the registration at 0x10047be0, the cell 0x10074520, the displacement searches.
- `game/system/R6Weapons.dll`: `AR6Reticule::UpdateReticule` 0x10003d70 and its caller.
- `game/system/R6Engine.u` (byte search): the Tick call sequence at 0x3e69e.
- `R6EngineClasses.h` in the 1.60 C++ class headers, `R6WeaponsClasses.h`: field order
  and names (`m_fReticuleOffsetX/Y`, `m_fCurrRetPos*`).
- The 1.60 script (`decompiled-1.60/`): `R6PlayerController.Tick`, `R6Weapons.GetFiringDirection`,
  the reticle classes' `PostRender`.
