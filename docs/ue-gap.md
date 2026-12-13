# Unreal dev facilities: what 1.60 has, what runs in our engine, what we added

The 1.60 engine carries Unreal's own dev console commands. This page lists each one, whether
it works under our engine, and what we built where the engine has nothing. It also lists the
engine's own speed-ups that we lose when its code runs translated.

## How this was checked

- **In 1.60?** The command words are string constants in `Core.dll` and `Engine.dll` (build
  412). Facts only; the decompiled script was read for `SLOMO`.
- **Works in ours?** One headless run of the Training Basics mission on a test machine, the
  console fed by script steps (`<frame> console <cmd>`, then a `shot` 50 frames later). The
  result is what the on-screen console printed, plus `RavenShield.log`. Two more runs covered the
  commands the first run could not reach. Each row says what was seen. "Silent" means the
  console accepted the line without printing anything, so the effect is unproven.
- Output that goes to the game log (`DUMPNATIVES`) was read from the log.

A note on string matching: keywords are UTF-16 strings, and short ones (`FPS`) did not show in
my first scan. An absent keyword string is therefore not proof of absence; the run decides.

## Correction to the plan

The plan listed `get`/`set` among the UE2 features that 1.60 lacks. That is wrong. `Core.dll`
has `GET`, `SET` and `OBJ` handlers in `UObject::StaticExec`, and `SET` refuses to run in
multiplayer ("SET function not available in Multi-Player"). What 1.60 lacks is a script
profiler (see the last rows).

## The table

| Facility | In 1.60? | Works in ours (tested) | Our equivalent | Gap / notes |
|---|---|---|---|---|
| `STAT FPS` | yes | **yes**: an FPS counter appears at the right | `live.json` fps, F10 overlay | |
| `STAT GAME` | yes | **yes**: Collision, Karma, Fluid and Game sections drawn with per-frame ms | `RS3_STATS=1`, `stats.jsonl`, `live.json` `stats` | The host reads the same counters; see `docs/devenv.md` "Engine stats" |
| `STAT RENDER` | yes | **yes** (checked in the earlier stats task): Frame, BSP, Mesh, Particle columns | same | |
| `STAT HARDWARE` | yes | **yes**: D3D call counts and times drawn (NumPrimitives, SetStreamSource...) | `--d3d-trace`, host call counters | The times are ours (the d3d8 layer), not a real driver's |
| `STAT AUDIO` | yes | **partial**: the Audio header draws; no values (the run had no audio device) | audio gap and latency in `live.json` | Untested with audio on |
| `STAT ANIM` | yes | **silent**: accepted, nothing drawn in the scene seen | none | Untested on a scene with animating meshes |
| `STAT DEFAULT` | yes | **partial**: accepted; only the FPS counter was seen | | |
| `STAT NONE` | yes | **yes**: clears the displays | | |
| `STAT COLLISION`, `STAT GRAPH` | strings exist | **no**: "Unrecognized command" | | The collision numbers are in `STAT GAME` |
| `STAT SCRIPT`, `STAT ENGINE` | no | no: "Unrecognized command" | `RS3_SCRIPT_PROF=1` | |
| `SHOW ACTORS`/`BSP`/`STATICMESHES`/`ALL` | yes | **yes**: `show bsp` removed the world geometry from the scene; the others toggle without a message | | The effect of each was not isolated |
| `SHOW` (bare) | yes | silent | | |
| `HIDEACTORS`, `SHOWACTORS` | yes | silent | | Effect not seen |
| `TOGGLEACTORDRAW` | yes | **no**: "Target not found" (it needs a target actor) | | |
| `TOGGLERADIUS` | yes | silent | | |
| `SHOWEXTENTLINECHECK` | yes | **yes**: a cyan box drawn where a check ran; toggling it again removed it | | |
| `SHOWLINECHECK`, `SHOWPOINTCHECK` | yes | **partial**: toggles accepted; no line or point drawn in the idle scene | | Needs a scene doing checks; untested |
| `KDRAW` | yes | **partial**: bare `kdraw` is "Unrecognized command"; `kdraw collision` prints "Karma debugging option recognized" | | Karma drawing itself not seen |
| `KSTEP`, `KSTOP` | yes | silent | | |
| `DEMOREC` / `STOPDEMO` | yes | **yes**: "Demo recording started", then "Demo t1.dem stopped (68 frames)" | the F12 marks and `input.txt` replay cover bug capture | |
| `DEMOPLAY` | yes | **no**: the log says "Received invalid actor class" 23 times, the map load fails, and the game returns to the entry screen | | A recorded demo does not play back |
| `SLOMO` | no (not a native command; it is the cheat manager's script exec `SloMo`) | silent: `slomo 0.5` and `slomo 1` accepted | | The game speed change was not measured |
| `MEMSTAT` | yes | **yes**: prints "Memory available: Phys=.../... Pagef=... Virt=..." and the load | `live.json` has no memory numbers yet | The totals look like fixed values (512 MB physical, 2 GB virtual), probably our Windows-API layer's, not the machine's (unverified); memory telemetry is planned |
| `MEM`, `MEMTAG` | yes | `mem` silent; `memtag` alone is "Unrecognized command" | | |
| `DUMPNATIVES` | yes | **yes**: writes "Native index N is available" for each unused slot (3 to 4095) to the game log, about 3,500 lines | `docs/re/script-call-path-1.60.md` has the native table | Output goes to the log only |
| `FLUSH` | yes | **yes**: "Flushed engine caches" | | |
| `DUMPCACHE` | yes | **yes**: prints cache entries (Stale, Fresh, Empty) | | |
| `GTIME` | yes | **yes**: "GTime = 0.000000" in the log | | |
| `OBJ LIST` | yes | **yes**: prints the class table and writes `OBJLIST.TXT` | | |
| `OBJ CLASSES`, `OBJ LINKERS`, `OBJ GARBAGE` | yes | **yes**: the class tree, the linker (package) list with its name and import status, and a garbage collection | | |
| `OBJ REFS` | yes | silent (no arguments given) | | |
| `GET <class> <prop>` | yes | **yes**: `get Engine.Actor DrawScale` prints `1.000000`; `get Core.Object Name` prints `None`; a bad property prints "Unrecognized property" | `RS3_WATCH` and the control-file `watch` read script state from the host side | `GET` reads class defaults only |
| `SET <class> <prop> <value>` | yes (not in multiplayer) | **no**: `set Engine.Actor DrawScale 1.0` made the guest print a `Critical:` stack (`GlobalSetProperty` to `AActor::UpdateRenderData`), and the screen stopped updating for the rest of the run | | Unverified whether the original does the same on this input; the next thing to find out |
| `DEBUG` | yes | silent | | |
| Script profiler | **no** | n/a | `RS3_SCRIPT_PROF=1` (calls and time by function, class, package, mod) | UE2's own `STAT SCRIPT`/profiler exist only in later engines |
| Guest script state read | no | n/a | `RS3_WATCH`, control-file `watch` | |
| Game-log telemetry | no | n/a | `live.json` `log`, `slow_frame` events | |

Not checked: `STAT` sections `MATINEE`, `HISTOGRAPH`, `XBOXMEM`, `KMEM`, `SHOWPOINTCHECK`
with a scene that traces, `SHOW` flags beyond the four above, and every command in multiplayer.

## What we built that Unreal never had

- Script state reader and watcher (`RS3_WATCH`).
- Script profiler by function, class, package and mod (`RS3_SCRIPT_PROF`). The engine has only
  the total script time (`GScriptCycles`), which we read in `STAT GAME`'s `Game Script`.
- Game-log counters (warnings, "Accessed None" by function) tied to slow frames.
- Host-side stats: the engine's counters sampled every second into `stats.jsonl`.

## Perf gaps: engine optimisations we lose when the engine is translated

The original code runs on the metal; ours runs through a translator, so every call, check and
memory trick the engine used to be cheap now costs more. From the overnight perf port map
(firefight on the Embassy map, game thread, sampled, build "pn-final"):

- **Collision is the biggest loss.** In a firefight, about 30% of the frame (11 ms on a test machine,
  about 14 ms on a slower machine) goes to the octree walk, its leaf checks, the 14 `ShouldTrace`
  overrides and `MultiLineCheck`; another 7-8% to per-primitive checks. Standing still it is
  about 10%. Our reference material is thin here: no UE2 source for the octree layout, only
  method lists in the C++ headers, so the layouts come from disassembly. A single host function
  that runs the whole walk (calling back into the guest only for unknown overrides) is the
  top-ranked rewrite.
- **The script VM and string handling.** In a calm frame it is the largest slice, about 23%
  (3.3 ms on a slower machine); in a fight, about 9%. The engine's VM runs native; ours runs every
  token translated. A large part is not the VM but the mods: they call `GetPropertyText` and
  `SetPropertyText` many times per frame, and each call searches the property table by name
  (case-insensitive) and formats or parses text through the C runtime's float code.
- **Particles.** 4% of a fight (explosions, muzzle effects), almost nothing when idle. The
  update loops are float-heavy and call the C runtime's random number generator, whose state
  lives in the guest.
- **Sound.** The guest's ADPCM decoder plus our host mixer take about 4.5% in a fight. The
  host mixer is our own code and can be tuned.
- **Math the engine did inline.** Skinning and the hot Core math are already on the host.
  A few leaves (quaternion, axis rotation, safe-normalise) remain translated; each is worth it
  only if a call costs over about 20 ns, because a host entry costs about 9 ns.
- **Scene render and the Direct3D layer.** About 4-10% depending on the scene. The engine's own
  state-diffing in its D3D driver, vertex and index fills, and our d3d8 layer all add up; a full
  Rust renderer would save the most but is the largest and riskiest piece.
- **Dispatcher overhead.** Each translated call and return passes through our dispatcher;
  chaining blocks cut this from about 14% to about 4% of the frame, at the price of putting that
  time on the callers.

Rule of thumb: the host-entry cost (about 9 ns) means only whole walks, loops and subsystems pay
off; per-call swaps of tiny leaves do not. The profiler and stats above exist to confirm call
counts before each such rewrite.
