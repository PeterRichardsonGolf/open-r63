# Planning clicks: how 1.60 finds what the cursor is on

Notes from reading `R6Game.dll`, `D3DDrv.dll` and the 1.60 planning script (2026-11-27), written
while fixing "left clicks on the planning map place no waypoint". Addresses are 1.60 build 412.

## The script side

- The planning widget (`R6MenuPlanningWidget`) passes left, right and up clicks, scaled by
  `Root.GUIScale`, to `R6PlanningCtrl.LMouseDown` / `RMouseDown` / `LMouseUp`.
- `LMouseDown` asks native 2013, `GetClickResult(X, Y, out HitLocation, out HitActor, out
  iChangeLevelTo)`. When it returns false the script plays `m_PlanningBadClickSnd` and stops.
  That is the only thing the player notices: a click sound and no point.
- When it returns true the script looks at the hit actor: an action point selects it, an
  insertion zone (first point of a team) or walkable static mesh, terrain or BSP floor casts a
  new point (`CastActionPointAt`), and so on.
- `CastActionPointAt` refuses (bad-click sound, plus a script log line) when the team has not
  placed its first point on an insertion zone, when the team already has 500 points, when there
  is no room for a point, or when no path joins it to its neighbours. With a current point
  before the last one it inserts after the current point; otherwise it appends.
- Loading a plan (`UR6PlanningInfo::TransferFile`, 0x10009fa0) rebuilds each team's points, sets
  the "first point placed" bit (bit 2 of the bitfield after the counters) when the team has any
  point, and makes point 0 current. So adding points to a loaded plan is allowed in 1.60: a
  click inserts a point after the selected one. No plan state blocks it.
- Only clicks call `GetClickResult` (left down, left up, right down). Mouse moves use the
  deprojection natives (2016 `GetXYPoint`, 2017 `PlanningTrace`).

## `AR6PlanningCtrl::execGetClickResult` (0x100084f0)

It does not trace a ray first. It uses the engine's **hit-proxy rendering**:

1. It builds the planning camera's scene node and a canvas for the viewport.
2. It sets the viewport's hit rectangle: `HitX`/`HitY` = click - 2, `HitXL`/`HitYL` = 5
   (viewport +0x174..+0x180), clamped to the viewport.
3. It calls the engine's `Draw(Viewport, 0, HitData, &HitSize)` (engine vtable +0x8c) with a
   1 KB hit buffer. That renders the planning view once in hit-test mode.
4. It walks the hit records. `HActor` gives the actor (a static mesh gets an extra flag check
   and its own handling), `HBspSurf` is resolved with `UModel::R6LineCheck` through the clicked surface,
   `HTerrain` with `ATerrainInfo::LineCheck`. Each record found sets the result to true and
   fills the hit location, actor and floor.
5. No records means the result stays false, and the script plays the bad-click sound.

A deprojection (`FSceneNode::Deproject`) is used only to build the line-check ray for BSP and
terrain records, after a record says what was hit.

## Hit detection in `D3DDrv.dll`

The render interface's `PushHit` (0x10011bd0) and `PopHit` (0x10011e90) do the detection with
pixels:

- `PushHit` gets the render target (`IDirect3DDevice8::GetRenderTarget`), locks it with a NULL
  rect and no flags, saves the pixels of the hit rectangle (at most 8x8, asserted), writes the
  marker `0xFE0D` over them (32-, 24- or 16-bit path by the viewport's colour depth), and unlocks.
- The engine then draws the proxy's primitives.
- `PopHit` locks again and compares each pixel of the hit rectangle with the marker. Any pixel
  that changed means the proxy was drawn under the cursor, and the proxy goes in the hit buffer.
  Then it restores the saved pixels.

So hit testing needs a back buffer lock that returns **what was rendered**, as a lockable back
buffer does on real hardware.

## Our engine before the fix

`d3d8` handed out the back buffer's guest copy on `LockRect` and never read the GPU back. The
guest copy held only what the game itself had written (Bink frames, and here the marker). The
draws between `PushHit` and `PopHit` went to the GPU only, so `PopHit` always read the marker
back unchanged: no proxy was ever hit, `GetClickResult` returned false, and every planning click
played the bad-click sound. This hit every click on the map whatever the plan held (runs used a
loaded plan; an empty plan's first click, on an insertion zone, goes through the same native).
The same stale copy is the likely reason the game's own F12 screenshot (a read-only lock in
`ReadPixels`) comes out black (not checked).

## The fix

A back buffer lock that may write (not `D3DLOCK_READONLY`) now reads back from the renderer
(`Renderer::read_back_rect`) the pixels the game itself wrote into the back buffer earlier in
the same frame, when draws or clears went to the back buffer since its last lock. For hit testing that is the 5x5 marker block, so `PopHit`
sees which proxies drew under the cursor. Only colour bits come from the renderer: a pixel the
draws did not change keeps its exact bytes (the X8 byte included), so an untouched marker still
compares equal.

Why not the whole surface: D3DDrv locks the back buffer twice in every frame, in menus and in
missions, with a NULL rect:
- `UD3DRenderDevice::DisplayVideo` (flags 0), called from `UGameEngine::Draw` even with no
  movie playing;
- `UD3DRenderDevice::ReadPixels(NULL, NULL)` (read-only), called from `UD3DRenderDevice::Present`
  (0x1000b51c) when the device field at +0x4118 is set and `-benchmark` is not on the command
  line. That field is most likely `ReduceMouseLag` (D3DDrv has the config name; stock 1.60 ini
  says False, the CE pack's `RavenShield.ini` says True). It reads nothing into anything: it is
  the UE2 "reduce mouse lag" trick that stalls the CPU until the GPU has finished the frame. (Stack-walked on a test machine: 23,600 of these in one
  mission run.)

 Reading the whole surface back on those
cost 1.8 ms per lock at 640x480 on a test machine (9,001 read-backs in one menu run) and ran at
1920x1080 every frame in a mission. With this rule neither reads anything back:
`DisplayVideo`'s lock comes first in the frame (nothing written yet), and `ReadPixels` is
read-only. Measured on a test machine with the menu path into Embassy planning and three map clicks:
each click made about 337 read-backs of the 5x5 hit block at 0.14 ms (about 47 ms per click),
and no other lock read anything. Before the read-only rule, `ReadPixels` re-read the briefing
movie's 438x230 rectangle every frame at 1.3 ms.

Not fixed by this: `ReadPixels` (the game's own F12 BMP, and whatever reads pixels every frame)
still sees the stale guest copy outside what the game wrote.

## With the unwritten-pixel marker (load-video)

A writable back buffer lock also fills the locked pixels with a marker, so that unlock can tell
which pixels the game wrote even when it wrote an unchanged value (the loading-screen emblem).
That fill must leave the pixels this lock just read back alone. `PopHit` reads them and
compares them with `0xFE0D`, so a fill there would make every proxy look drawn and every click
hit the first proxy. Those pixels match the renderer, so a write of an equal value there needs
no upload, and unlock sees any other write as a change from the lock-time copy.

## Cost of a click, and the hit-box hint

Each proxy costs two whole-surface locks, so a click on the Embassy map makes about 674. With
the marker, each lock copies, fills and compares the whole surface. On a test machine that
cost about 180 ms per hit-test pass at 640x480 and about 1.7 s at 1920x1080 (d3d8 lock path
only, `tests/hit_test_bench.rs`).

Both functions take the hit box from the viewport (`UViewport` +0x174 x, +0x178 y, +0x17c
width, +0x180 height, asserted at most 8x8) and touch nothing else in the locked surface. Both
also keep the viewport pointer in the same frame slot (`[ebp-0x18]`) across the `LockRect`
call, which returns to +0x11c9d (`PushHit`) or +0x11f52 (`PopHit`). The launcher checks build
412's bytes at those sites, then gives d3d8 a lock hint: a writable NULL-rect back buffer lock
from either return address is tracked over the hit box only. The game still gets the whole
surface's address and pitch. That brought the lock path to about 15 ms per pass at either
size. Every other caller (`DisplayVideo`, `ReadPixels`) still gets the whole-surface lock.

## Hit-test batching (2026-12-05)

Build 412 `D3DDrv.dll`. `FD3DRenderInterface` fields used by hit testing:

| Offset | What |
|---|---|
| +0x28 | the render device (`LockedViewport` at device +0x4670, the D3D device at +0x468c) |
| +0x2c038 | the hit stack, a `TArray<BYTE>` (data, count, max) |
| +0x2c044 | `HitData`, the caller's buffer |
| +0x2c048 | `HitSize`, a pointer to the buffer's size |
| +0x2c04c | `HitCount`, what `Unlock` hands back |
| +0x2c050 | one saved 8x8 block of pixels (index `y + 8x`), not a stack |

- `PushHit(Data, Count)` (0x10011bd0, callee pops 8 bytes): adds `Count` bytes to the stack and
  copies the proxy in (0x10011cef..0x10011d10), then saves the box and writes the marker.
- `PopHit(Count, Force)` (0x10011e90, callee pops 8 bytes): finds the first pixel (rows top to
  bottom, each left to right) that is not the marker and builds an `FColor` from it (A 255; 32-bit:
  R, G, B from the pixel; 16-bit: R is the top five bits of the high byte, G is bits 6 to 11 of the
  pixel moved to the top of a byte, B is the low five bits shifted left by 3). On a hit or `Force`
  (0x10012192) it writes that colour at +8 of the popped proxy's record (0x100121ab..0x100121c0).
  Then, if the stack's length is at most `*HitSize`, `HitCount` = the length and the **whole stack
  overwrites** `HitData` (0x100121c5..0x100121ff); otherwise `HitCount` = 0 (0x10012209). It then
  removes `Count` bytes from the stack (0x1001222d). So a pass's result is the stack at its last hit
  (or forced) `PopHit`, not a list of hits.
- `UD3DRenderDevice::Lock(Viewport, HitData, HitSize)` (export, 0x1000aed0) stores `HitData` and
  `HitSize` and sets `HitCount` = 0 (0x1000f771..0x1000f780).
- `UD3DRenderDevice::Unlock(RI)` (export, 0x1000b2c0) asserts the stack is empty
  (0x1000b3db..0x1000b3fc), then stores `HitCount` through `HitSize` (0x1000b405..0x1000b415): the
  pass's end.
- Nothing reads the hit data between `PopHit`s. The fields above are touched only by `Lock`,
  `PopHit`, `Unlock`, the interface's set-up (0x10010e47) and the device's copy constructor,
  assignment and destructor (0x10001790, 0x100012d0, 0x10001720). `Engine.dll`'s `UViewport::Lock`
  (0x10383480) keeps only `HitTesting` (viewport +0x170, set when `HitData` is non-null) and hands
  `HitData`/`HitSize` to the device.

So the stock answers can be computed at `Unlock`: each `PopHit` needs only its box's pixels and
the stack as it stood. The launcher (`crates/rs3-launch/src/hitbatch.rs`) detours `PushHit`,
`PopHit`, `Lock` and `Unlock`; d3d8 (`crates/d3d8/src/hitbatch.rs`) turns each named lock into
GPU copies:
- a `PushHit` lock copies the box into one save slot and reads nothing; its unlock sends the
  marker;
- a `PopHit` lock copies the box into the next tile of an atlas (8x8 tiles, 512x512) and shows
  the game its marker, so `PopHit` sees no hit and only pops; its unlock copies the save slot back.
  One slot keeps D3DDrv's own nesting: an inner `PushHit` overwrites it, as it overwrites +0x2c050;
- at `Unlock`, one read-back of the atlas answers every `PopHit`, and the launcher replays the
  writes above into `HitData`/`HitCount` before the original runs.

`RS3_HIT_BATCH=0` keeps the stock path (one read-back per `PopHit`); both are timed per pass
(`live.json` `hit_test`, a `[hit]` log line). The batched path also restores a box the game never
wrote before the pass to its real pixels; the stock path's save there reads d3d8's unwritten-pixel
fill, so it leaves the marker.

Measured on a test machine (`game_hit_batch`, vanilla Banking House planning map page, 640x480,
three clicks per mode in one run; a noisy box, so ratios only): stock passes took 193, 74 and
65 ms with 281, 283 and 285 read-backs (280 to 284 `PopHit`s); batched passes took 57, 21 and
22 ms with one read-back each, and every click got the same hit data. The first click of each
mode runs cold code. A click on the briefing page renders no hit proxies: the planning widget's
`ShowWindow` turns the level's 3D rendering on (`LevelInfo.m_bAllow3DRendering`).
