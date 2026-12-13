# Actor iterators in 1.60 Engine.dll (RE notes)

What `foreach AllActors / DynamicActors / ChildActors / RadiusActors` do in the Steam 1.60 build 412
`Engine.dll` (image base `0x10300000`; RVAs below), and what that means for a host port (par+ spec
3.1). Read from the shipped DLLs, checked against the 1.60 C++ class headers and the UT432 Core
headers. Every fact is labelled **[V]** (read in the binary or measured) or **[U]**
(inferred, or not checked).

## 1. Where they are

| Native | Opcode | RVA | Script signature (1.60 `Actor.uc`) |
|---|---|---|---|
| `AActor::execAllActors` | 304 | `0x1299a0` | `(Class<Actor> BaseClass, out Actor Actor, optional name MatchTag)` |
| `AActor::execDynamicActors` | 313 | `0x129bc0` | same as AllActors |
| `AActor::execChildActors` | 305 | `0x129de0` | `(Class<Actor> BaseClass, out Actor Actor)` |
| `AActor::execRadiusActors` | 310 | `0x12a690` | `(Class<Actor> BaseClass, out Actor Actor, float Radius, optional Vector Loc)` |

[V] RVAs from `data/natives-1.60.csv` and the exports. All four are `thiscall` taking the
frame and the result pointer, and have no SEH frame. The four bodies are one template with a different
scan.

Related RVAs: `ULevel::SpawnActor` `0xb7bd0`, `ULevel::DestroyActor` `0xb8200`,
`ULevel::CleanupDestroyed` `0xb70b0`, `ULevel::CompactActors` `0xbc540`, `ULevel::Tick` `0xc6700`,
`UGameEngine::LoadMap` `0xa7190`. Core (base `0x10100000`): `UObject::IsA` `0x2ab0`,
`FArray::Num` `0x1e10`, `FVector::SizeSquared` `0x3440`, `UObject::execIterator` `0x1ba30`.

## 2. How the VM hands the loop to the native

[V] The loop never goes back to the VM between items. The native runs the whole `foreach` inside
one C++ call, and runs the loop body itself. In UT432 terms it is the `PRE_ITERATOR` /
`POST_ITERATOR` macros (`432Core/Inc/UnScript.h`), unchanged in 1.60.

Bytecode shape: `EX_Iterator` (0x2F), the native call, a 16-bit `wEndOffset`, the loop body, then
`EX_IteratorNext` (0x31) at the end of the body and `EX_IteratorPop` (0x30) after it.

1. The VM steps `EX_Iterator`. `UObject::execIterator` is an empty function (it returns at once). [V]
2. The VM steps the native's opcode. The native reads its parameters from the bytecode by stepping
   `GNatives[opcode]` for each (`Stack.Step`), reads `wEndOffset` with `FFrame::ReadWord`, and saves
   the code pointer at that moment (`StartCode`, the first byte of the body). [V]
3. Loop: write NULL to the out variable, then scan for the next match (sections 4 to 7). [V]
4. No match: set `Stack.Code` to the function's script data plus `wEndOffset` plus 1 (past the
   `EX_IteratorPop`) and return. The VM goes on after the loop. [V]
5. Match: the out variable now holds the actor. The native steps body opcodes (`Stack.Step`, with a
   scratch result buffer) until the next opcode is `EX_IteratorNext` or `EX_IteratorPop`. [V]
6. It consumes that opcode. On `Next` it resets `Stack.Code` to `StartCode` and goes to 3. On `Pop`
   it returns (`break` in script compiles to a Pop followed by a jump, so it leaves this way). [V]
7. After the parameters, `P_FINISH` skips the end-of-parameters opcode. If the next opcode is 0x42
   (`UObject::execDebugInfo`, native 66 in this build) it is stepped too. [V]

Iterator state is only the native's C locals: `iActor` (an int in a register), `BaseClass`, the
out-variable pointer, `MatchTag`, `StartCode` and `wEndOffset`. Nothing is stored on the actor,
the frame or the level. Nested `foreach` loops nest on the C stack. [V]

Out parameter: `GPropAddr` gives the script variable's address (a local buffer when it is 0).
Once, before the loop, if `GPropObject` is not null the native calls its vtable slot `+0x60`
(`UObject::NetDirty(UProperty*)`, index 24 in the UT432 header's vtable order) with `GProperty`.
It is not repeated per item. [V call; U that slot 0x60 is `NetDirty`: the index matches the header]

Common parameter handling: a null `BaseClass` becomes `AActor::StaticClass()`. [V]

## 3. Calls made per scan element

Each step of every scan does the following. The level is `this->XLevel` (offset `+0x328`). The
actor array is the level's `Actors` (a `TTransArray<AActor*>` at `+0x30`: data pointer, then
`ArrayNum` at `+0x34`). [V; offsets from the code, `Actors` placement from the `ULevelBase` header]

1. `FArray::Num()` on the actor array, through the Core import. It reads `ArrayNum` (one load).
   [V] It is called once before the loop and again after every element.
2. Read the level pointer and the array data pointer again, load `Actors[iActor]`, then
   `iActor++`. [V] Nothing is cached across elements.
3. A NULL slot is skipped. [V]
4. `UObject::IsA(BaseClass)` on the actor, through the Core import. [V] Body: take the object's
   class (`+0x24`), then follow `SuperField` (`+0x2c`) until it equals `BaseClass` (true) or the
   chain ends (false; it returns true only if `BaseClass` itself is NULL, which the native has
   already replaced with `AActor`). No other test.
5. A filter that depends on the native (sections 5 to 7).

Not done anywhere in the four natives: no `bDeleteMe` test, no `bHidden` or collision test, no
`this` exclusion, no distance sort, no per-frame cache. Results come in actor-array order. [V]

Counts of calls: two Core calls per element (`Num`, `IsA`). Matches in `AllActors` and
`DynamicActors` add the tag test (below).

## 4. `AllActors`

[V] Scan from index 0 to `Num`. An actor is yielded when it is non-NULL, passes `IsA`, and either
`MatchTag` is `NAME_None` or the actor's `Tag` (`+0x19c`) equals `MatchTag` (both through
the Core name comparison, after constructing a `NAME_None`; the tag test runs only for actors that
passed `IsA`).

## 5. `DynamicActors`

[V] Identical to `AllActors`, but `iActor` starts at `ULevel::iFirstDynamicActor` (level
`+0x104`), read once when the loop starts, not on later steps.

What is dynamic [V, by reading `UGameEngine::LoadMap`]: when a map loads, `LoadMap` rebuilds the
actor array in four runs: slots 0 and 1 (the level info and the brush), then every actor with
`bStatic` set and bit 31 of its first flag word clear, then every actor with `bStatic` set and bit
31 set, then every actor with `bStatic` clear. It sets `iFirstNetRelevantActor` (`+0x108`) after the
first run and `iFirstDynamicActor` after the second. So "dynamic" means `bStatic` is clear at map
load. [U: bit 31 is `bAlwaysRelevant` by the header's declaration order; it only affects the split
between the two static runs.] Actors spawned later are appended at the end, so they are always in
the dynamic region (`SpawnActor` refuses classes with `bStatic` or `bNoDelete`, [V] from its error
string). Measured on Embassy: the dynamic scan starts at index 2159 of about 4,720 to 4,800 slots
(2159 in every run, [V] measured).

## 6. `ChildActors`

[V] Scan from index 0 (the whole array). Yielded when non-NULL, passes `IsA(BaseClass)`, and the
owner chain of the actor reaches `this`: starting at the actor itself, follow `Owner` (`+0x140`)
until it equals `this` (yield) or becomes NULL (skip). So `this` is yielded if its own class
passes. There is no cycle guard. No tag parameter.

## 7. `RadiusActors`

[V] Scan from index 0. Parameters: `BaseClass`, the out variable, `Radius` (float), and `Loc`
(three floats, defaulting to `this->Location` at `+0x234` before the optional parameter is
stepped). An actor passing `IsA` is yielded when

    |Location - Loc|^2  <  (Radius + CollisionRadius)^2

with these precision rules, all read from the instruction sequence:

- Each component of `Location - Loc` (actor `Location` at `+0x234`) is computed in x87 and stored
  as a float32. So the differences are float32.
- `Radius + CollisionRadius` (actor `+0xf8`) is computed and stored as float32. This sum is the
  value that is squared below; the distance is not.
- `FVector::SizeSquared` (Core) loads the three float32 differences and returns `x*x + y*y + z*z`
  in ST0 without storing it: the sum is added in the order (x*x + y*y) then + z*z, and the result
  is not rounded to float32.
- The native then squares the float32 value `Radius + CollisionRadius` in x87 (not stored) and
  does an x87 compare of that square against the squared distance. It skips the actor when
  `(Radius + CollisionRadius)^2 <= distance^2`, or when the compare is unordered. It yields only
  when `distance^2 < (Radius + CollisionRadius)^2`. So the test is strict: an actor at exactly the
  radius is excluded, and a NaN excludes.
- No square root, and no float32 rounding after the multiplies: a host copy should use f64 for the three
  products and the two additions, and for the square of the radius; round only the three
  differences and the radius sum to f32. All four products are exact in f64 (24-bit by 24-bit),
  so the only f64 roundings are the two additions. [U: this assumes the x87 precision control is
  53-bit, as the par+ spec says (`CW 0x027F` everywhere, no `fldcw` in the game DLLs); not
  re-checked here. At 24-bit precision the intermediates would round to float32.]
- No distance order, no `this` exclusion.

## 8. Actors spawned or destroyed during a loop

[V] by reading `SpawnActor`, `DestroyActor`, `CleanupDestroyed` and `CompactActors`.

- **Spawn.** `SpawnActor` appends the new actor with `TTransArray::Add` (an `FArray::Add` plus an
  undo record). It does not reuse a NULL slot. `Num` grows and `Data` may be reallocated. The
  scan re-reads the data pointer and `Num` at every element, so a reallocation is safe and a new
  actor in the loop's class is reached later in the same loop if the loop has not finished. A
  host port must do the same (re-read, never hold a pointer or length across a step).
- **Destroy.** `DestroyActor` finds the actor's index, sets `Actors[index] = NULL` (the slot
  stays, `Num` is unchanged), sets `bDeleteMe` (bit 7 of the flag byte at `+0xa0`), calls the
  actor's `ConditionalDestroy`, and pushes it on the level's pending-delete list (level `+0xf4`,
  linked through actor `+0x160`). So a destroyed actor not yet visited is skipped as NULL (never
  seen as `bDeleteMe`), and one already yielded stays in the script variable until the next step
  clears it. The iterators never test `bDeleteMe`.
- **Cleanup.** `CleanupDestroyed(Force)` (virtual) first calls `CompactActors` when not in the
  editor and `Force` is 0. `CompactActors` moves the non-NULL slots from `iFirstDynamicActor` up
  to the front of the dynamic region and trims `Num` (so the array shrinks and slots move). Then,
  when the pending-delete list has 128 or more actors or `Force` is set, it deletes them (a loop
  over all actors calls a class virtual `+0x84` on each, then deletes the objects).
  `ULevel::Tick` calls `CleanupDestroyed` near its end with a zero argument. [V that the call
  exists; U that the argument is 0: it is the value of a register zeroed earlier in `Tick`.] So
  the array is compacted once a tick, after the tick's script has run, not during a loop. No
  script-reachable path to `CompactActors` was found, [U: only `Tick` and `LoadMap` were read].
- **Level change.** `XLevel` is re-read per element, so a loop that outlives its level scans
  the new level. Rare.

For a host scan: re-read `XLevel`, `Actors.Data` and `Actors.Num` on every element (or at least
once per step and after any call that can run script, which a scan step never does), keep `iActor`
as the only state, and keep NULL slots as skips. Whole-sequence checks (`RS3_HLE_CHECK`) must
mutate the array between steps.

## 9. Measured: scan length and calls per frame

Method [V]: temporary guest-side counters, never committed, on a copy of the launcher built on
a test machine. They are a trampoline at each native's entry (adds `Actors.Num` and the scan length
to 64-bit sums, counts the call), one at the "match" store (counts yields) and one at the
"scan ran out" path (counts completed scans). Run headless (null renderer, no audio) on the
Community Edition profile (CE pack with Iron Wrath, Athena Sword, Supply Drop, voice mod, smart-target,
ECT fix), scenes `map-stand` (9,000 frames) and `map-fight` (12,000 frames) from
the bench scripts, Embassy Terrorist Hunt. Counts are cumulative every 300 frames; the figures
below are differences over a steady stretch inside the mission. CPU time is the `RS3_SAMPLE`
1 kHz game-thread sampler, `tools/samples-report.py` (self time by function, nearest export).
The box's absolute times are not a slower machine's. A first attempt that landed on the planning
screen (a recorded menu path) was discarded.

Per frame, `map-stand` (frames 5700 to 8700) / `map-fight` (7200 to 11700):

| Native | calls | scan per call (elements) | yields | share of calls that scanned to the end | elements per frame |
|---|---|---|---|---|---|
| AllActors | 12.0 / 23.2 | 4,719 / 4,795 (the whole array) | 0.27 / 0.21 | 99% / 99% | 56,570 / 111,138 |
| DynamicActors | 3.06 / 3.58 | 2,560 / 2,636 (from index 2159) | 63.8 / 91.7 | 67% / 72% | 7,845 / 9,433 |
| ChildActors | 0 / 0 | - | - | - | 0 |
| RadiusActors | 1.00 / 1.00 | 4,720 / 4,795 | 0 / 0 | 100% | 4,720 / 4,795 |
| Total | 16.1 / 27.8 | | 64 / 92 | | 69,135 / 125,366 |

- `AllActors` almost never finds anything (0.02 to 0.06 yields per call): it is mostly "does any
  actor of this class exist" over the whole array. `DynamicActors` yields about 21 to 26 actors
  per call, so a scan step covers about 100 elements. `RadiusActors` runs once a frame over the
  whole array and yields nothing in these scenes.
- `ChildActors` was never called in four runs (the two scenes above, and two discarded
  planning-screen runs). The 2.4% in our 11-30 play profile is not reproduced here.
  [U: which script, mod or scene calls it. The scenes use the Community Edition profile only.]
- Self time of the three natives (translated code): `map-stand` 2.41% + 0.72% + 0.52% = 3.65% of
  18.8 ms of game-thread CPU = 0.69 ms a frame; `map-fight` 2.78% + 0.53% + 0.37% = 3.68% of
  29.5 ms = 1.09 ms a frame. Per element that is 9.9 ns (stand) and 8.7 ns (fight): the whole native's self time per
  element, including the `IsA` call.
  The samples of `IsA` and `Num` themselves are under 0.1% each (they sit mostly in the hot block
  after the `IsA` call return, so the dispatcher's call and return cost is already in the
  natives' own figure). The 11-30 play profile put the four natives at 5%.
- Not reproduced: "execDynamicActors 32x native". Native per-element time was not measured here.
  [U]
- `ULevel::CompactActors` costs 0.18% (stand) and 0.11% (fight) of the samples, once a tick.

## 10. Does a host port win? The arithmetic

A host entry costs about 9 ns (measured).

- **Design.** Port the scan step only, not the native: the native stays guest (it parses
  parameters and steps the loop body), and the loop `scan to next match` is replaced by one host
  call per step that takes the native's `iActor` and returns the next index and the actor.
  Replacing the whole native would need a host-to-guest re-entry per body statement.
- **Entries per frame** = calls + yields: about 80 (stand) and 120 (fight). At 9 ns that is
  0.72 and 1.08 microseconds a frame, or 0.004% of the frame.
- **Elements per entry:** 864 (stand) and 1,047 (fight). To pay for the entry, the host must save
  9 ns over about 900 elements: 0.01 ns per element. The entry cost is not an obstacle.
- **Ceiling.** The natives' whole self time is 0.69 ms (3.7% of the game thread) in `map-stand` and
  1.09 ms (3.7%) in `map-fight`. If the host scan cost nothing, that is what it would give back.
- **Realistic.** Model a host scan, working on the guest's memory directly with a per-class
  `IsA` answer cached, at 3 ns an element [U: a model, not measured; the elements are 4,800
  objects spread over memory, so the class-pointer loads miss L1]. Basis: the saving per element
  is the measured native self time minus 3 ns, so 5.7 ns (fight: 8.7 - 3) and 6.9 ns (stand:
  9.9 - 3). Times the elements per frame: stand 6.9 ns x 69,135 = 0.48 ms (2.5% of 18.8 ms);
  fight 5.7 ns x 125,366 = 0.71 ms (2.4% of 29.5 ms). The gain scales with how fast the host scan
  is, and a host scan at about 9 ns an element would give nothing.

**One line:** a per-step host scan can win (entry cost is 0.004% of the frame and about 900
elements amortise it), but the prize is at most 3.7% of the game thread (about 2 to 3% realistic),
so build it only behind `RS3_HLE_ITER` with whole-sequence checks, and measure the host loop's
ns per element first.
