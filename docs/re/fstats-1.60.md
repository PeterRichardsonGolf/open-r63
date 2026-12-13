# The engine's stats (`FStats`, `GStats`) in 1.60 (RE notes)

What the host reads to export Unreal's own per-frame counters
(`crates/rs3-launch/src/devenv/engine_stats.rs`), and what the main loop must do for them
(`crates/rs3-launch/src/winmain.rs`). Everything is from the Steam 1.60 build 412 DLLs. Engine.dll's
image base is `0x10300000`, Core.dll's is `0x10100000`; both columns are given. The 1.60 headers
declare `FStats`'s methods but not its fields, so the layout below comes from the code.

## Exports

| Export | Module | VA | RVA | What |
|---|---|---|---|---|
| `?GStats@@3VFStats@@A` | Engine | `0x10799538` | `0x499538` | The one `FStats`. |
| `?GEngineStats@@3VFEngineStats@@A` | Engine | `0x10799648` | `0x499648` | Dwords holding the index of each engine stat, as `RegisterStats` returned it. |
| `FStats::FStats()` | Engine | `0x104563b0` | `0x1563b0` | Constructor: gives the size and the arrays. |
| `FStats::RegisterStats(...)` | Engine | `0x10454670` | `0x154670` | Adds one stat, returns its index. |
| `FStats::Clear()` | Engine | `0x1044f430` | `0x14f430` | The start of a frame. |
| `FStats::CalcMovingAverage(int, DWORD)` | Engine | `0x1044f5d0` | `0x14f5d0` | Per-stat moving average state. |
| `FStats::UpdateString(FString&, int)` | Engine | `0x1044f1a0` | `0x14f1a0` | One line of all values (benchmark logging). |
| `FStats::Render(UViewport*, UEngine*)` | Engine | `0x1044f6e0` | `0x14f6e0` | The in-game display. |
| `FEngineStats::Init()` | Engine | `0x10454940` | `0x154940` | Registers every engine stat. |
| `?GScriptCycles@@3HA` | Core | `0x10194780` | `0x94780` | Cycles spent in script this frame. |
| `?GSecondsPerCycle@@3NA` | Core | `0x101928e8` | `0x928e8` | A double: seconds per `appCycles` tick. |

`GStatGraph` (`0x107980d4`) is the `STAT GRAPH` display; not read.

## `FStats` layout (0x10c bytes)

The constructor zeroes seven dwords at 0x00, constructs twelve `TArray`s from 0x1c to 0xa0 one
after the other, a run of seven `TArray`s at 0xac (one 12-byte constructor called 7 times), and a
last `TArray` at 0x100. `GEngineStats` follows at 0x110, after padding.

| Offset | Type | What |
|---|---|---|
| 0x00 | 7 dwords | Zeroed by the constructor. `Render` takes its show flags from the `UEngine`, not from here; their use is not established. |
| 0x1c | `TArray<INT>` | DWORD stats (data type 0): this frame's values. |
| 0x28 | `TArray<INT>` | The previous frame's DWORD values (`Clear` copies 0x1c here first). |
| 0x34 | `TArray<FString>` | DWORD stat descriptions (the registration's first string). |
| 0x40 | `TArray<FString>` | DWORD stat labels: the section, a space, the description (`"Game Script"`). |
| 0x4c, 0x58, 0x64, 0x70 | as above | The same four for FLOAT stats (data type 1; values are floats). |
| 0x7c, 0x88, 0x94, 0xa0 | as above | The same four for string stats (data type 2; values are `FString`s). |
| 0xac + 12·type | `TArray` of 12-byte entries | One list per stats type (7 types). An entry is (index into its data type's arrays, data type, unit). |
| 0x100 | `TArray` of 0x1c-byte records | `CalcMovingAverage`'s per-stat state: a window length at +4, a fill count at +8 and a history `TArray<INT>` at +0x10, by DWORD stat index. |

`TArray` is (data pointer, count, capacity). An `FString` is a `TArray<TCHAR>` whose count includes
the NUL.

### `RegisterStats(Type, DataType, Description, Section, Unit)`

The arguments are two enums, two `FString`s by value and an enum (the callee pops 0x24 bytes). It
branches on the data type (0, 1 or 2) and appends one element to each of that data type's four
arrays: the value, the previous value, a copy of the description (0x34/0x64/0x94), and the label
(the section, a space, the description; 0x40/0x70/0xa0). It then appends (value index, data type,
unit) to the list at `0xac + 12 * Type`, and returns the value index.

### Units

`UpdateString` reads only DWORD stats. Units 0 to 5 print as unsigned integers. Unit 6 is a cycle
count: it is printed as `value * GSecondsPerCycle * 1000`, that is milliseconds (the constant is the
double 1000.0 at `0x10552d28`; a value with the top bit set gets 2^32 added, so the count is
unsigned). `Render` prints the same cycle stats as milliseconds with two decimals and counts as
unsigned integers, each with its label. The reader converts unit 6 to milliseconds and leaves every
other unit as it is.

### Types and the stats 1.60 registers

`FEngineStats::Init` makes 95 `RegisterStats` calls, all DWORD. Each result is stored in a dword of
`GEngineStats`; on a second `Init` (stats already registered) the indices are copied back from the
type lists of type 0 (into `GEngineStats+0x04`...), type 1 (`+0xfc`...) and type 6 (`+0x148`...).

- Type 0, render: `Frame` (section `Frame`, at `GEngineStats+0x04`), `Frame Render`, the BSP,
  LightMap, Projector, Stencil, Visibility, Terrain, DecoLayer, Matinee, Mesh, Particle and
  StaticMesh sections, and `Stats Render`.
- Type 1, game: `Collision` and `Karma` sections, and the `Game` section: `Script`
  (`GEngineStats+0xfc`), `Actor`, `Path`, `See`, `Audio`, `Net`, `Particle`, `Canvas`, `Move`,
  `Physics`, `MLChecks`, `MPChecks`; and `Fluid`.
- Type 6, net: the `Net` section (ping, channels, packets, bunches, bytes, in and out) and the
  replication counts `Game Reps`, `Game RPC`, `Game PV`.

`D3DDrv.dll` (which imports `GStats`) registers a `Hardware` section on top: draw calls, state
and texture changes, locks, buffer bytes, each as a count and, under the same label, a time.

In a Training run on a test machine (`stats.jsonl`) the reader saw 148 numeric stats in these
sections: `Frame`, `BSP`, `LightMap`, `Projector`, `Stencil`, `Visibility`, `Terrain`,
`DecoLayer`, `Matinee`, `Mesh`, `Particle`, `StaticMesh`, `Stats`, `Collision`, `Karma`, `Game`,
`Fluid`, `Net` and `Hardware`. `GSecondsPerCycle` read 1.000002e-9 to 1.000004e-9 across runs. A mission second there:
`Frame Frame` 14.1 ms, `Frame Render` 13.2 ms, `Game Script` 1.43 ms, `Game Actor` 0.77 ms,
`Game Physics` 0.12 ms, `BSP Triangles` 157, `StaticMesh Triangles` 1320 (null renderer, debug
build).

## The frame

- `FStats::Clear` (`0x1044f430`) copies this frame's DWORD and FLOAT values to the previous-frame
  arrays (0x28, 0x58) and the strings to 0x88. Then it zeroes the DWORD and FLOAT values and
  empties the strings.
- Engine.dll never calls `Clear`: its only reference is the export table. The executables do.
  In `UnrealEd.exe` (not SteamStub-protected, same engine build) the main loop calls
  `GStats.Clear()` first in each iteration, right after its `GIsRunning`/`GIsRequestingExit` test
  (`0x10e3ad38`), then reads `appCycles` as the frame's start. After the engine tick, the window
  manager tick and the message pump, it stores `appCycles - start` in DWORD stat
  `GEngineStats[+0x04]` (`Frame`), then `GScriptCycles` in DWORD stat `GEngineStats[+0xfc]`
  (`Game Script`), and sets `GScriptCycles` to 0 (`0x10e3b292`-`0x10e3b2e0`).
- `RavenShield.exe`'s code is encrypted (SteamStub), but it imports the same set: `FStats::Clear`,
  `GStats`, `GEngineStats`, `FStats::UpdateString` and `GScriptCycles`. Our `winmain.rs` replica
  of its loop therefore does what `UnrealEd.exe`'s does. Without it the stats were never cleared
  (they summed over the whole run) and `GScriptCycles` was never reset.
- So the values are final after the main-loop iteration ends and stay so until the next
  iteration's `Clear`. The host samples them right after `Game::frame`.

## `GScriptCycles`

Core has three references to it, all in `UObject::ProcessEvent` (`0x10122ab0`). On the outermost
entry (`GScriptEntryTag` goes from 0 to 1) it subtracts `rdtsc`; on the matching exit (the tag
back to 0) it adds `rdtsc` minus 34. So it is the time inside script entered through
`ProcessEvent` from native code, nested calls counted once. Nothing in Core or Engine resets it;
the main loop does.

## `GSecondsPerCycle`

`appInit` measures it. Our translator's `rdtsc` counts nanoseconds, so it should be about 1e-9;
the reader refuses a value outside 1e-11 to 1e-6 (a layout or init problem) with one warning.

## Runtime check

Every sample checks, before any value is read:
- every array's count is at most its capacity, at most 1024, and has data when non-empty;
- the label arrays are as long as their value arrays;
- every type-list entry has data type 0, 1 or 2, a unit of at most 6, and an index inside its
  value array;
- labels are at most 256 characters, and `GSecondsPerCycle` is in range.

A failure turns the reader off for the run, with one `warn` event (`what: "stats"`). The labels
are read again only when a count changes.
