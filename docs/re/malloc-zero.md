# A request for 0 bytes

Why the map RLC_Office ended the game while it loaded (2026-12-31): "Assertion failed: Size>0", from
`FMallocAnsi::Malloc`, called by the sound system. Each claim says whether it was **read** (1.60 build 412, disassembled)
or **run** (headless).

## Two allocators (read)

The engine does not bring an allocator. The program that starts it hands one to `appInit`.

- The original's `RavenShield.exe` has a class `FMallocWindows`. Its code is encrypted in the file. Its class name, its
  function names and its source file name are in the data, and the same class is in `UnrealEd.exe`, where it can be read.
- `FMallocWindows::Malloc` has no check of the size. It looks up the pool by the size, and entry 0 of that table is a pool
  like any other, so a request for 0 bytes gets a block of the smallest size.
- We start the engine with the objects of `UCC.exe`. Its class is `FMallocAnsi`: `Malloc` checks `Size>0`, line 21 of its
  file, and then calls the C library's `malloc`.
- `Realloc` with a size of 0 is the same in both: a block is freed and the answer is null, with no block it is null too. No
  message in either.

So the editor's copy is what was read, not the original program's own. That the two are the same code rests on their names.

## Who asks for 0 bytes (run)

The map loads the sound bank `totu-sound.SB0`, which lists one block of data with a size of 0. The history of the message
names `UDareAudioSubsystem::LoadBankMap`. The original gets a block and goes on.

## The fix

`crates/rs3-launch/src/malloczero.rs` makes the check's jump (`UCC.exe` 0x004019fd, over the message when the size is above
0) unconditional, in memory, when the program was just loaded. That is one byte. A size of 0 then reaches the C library,
whose `malloc(0)` gives a block that can be freed. Before it changes anything it compares the code from the read of the size
to the call of `malloc` and the text of the check; when they differ it leaves them alone and says so in the log
(`[malloc-zero]`).

## The map with the fix (run)

RLC_Office runs. With a mod pack, as a Terrorist Hunt, headless for 900 frames, all four men and all 35 terrorists are alive
at the end:

| Plan's first waypoint | Native | Translated |
|---|---|---|
| In the start zone `R6InsertionZone52` | runs | runs |
| None: the game picks the start zone | runs | runs |
| In the start zone `R6InsertionZone36` | runs | not tried |
| Outside the map's start zones | ends at frame 122 | not tried in this round |

The last line is a mistake in the plan of the first tests, not in the map. Its first waypoint was far from all 52 start zones
(read from the map: x 5630 to 12981, y 174 to 5864, z 1092 to 1620). The game then finds no place for any man: "attempt to create
a rainbow member failed!!", four times. The mission goes on without a player, and the renderer asks the viewport's player
controller for a view (Engine.dll 0x104068af) when that is already in freed memory. The plan had been made as a file, not on
the game's planning screen. Whether that screen takes a first waypoint outside the start zones was not checked, nor what the
original does with such a plan.

Without the pack the map does not load: it needs the package `SFX_MP_Lumber`.
