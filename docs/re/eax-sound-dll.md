# EAX in the 1.60 sound layer (EnhancedRS3 parity, group 3)

Notes for the EAX audio layer. Checked 2026-12-05 on
`game/system/SNDDSound3DDLL_ret.dll` (base 0x10000000; the `_VSR` build carries the same GUID set).

- The DLL carries the property-set GUIDs of EAX 1, 2 and 3 in `.rdata` (0x10042e30-0x10042e8f), but code
  references only the **EAX 3.0** pair: the listener set (0x10042e70, 5 references) and the buffer set
  (0x10042e80, 2 references). EAX 1 and 2 GUIDs are linked in and unused. No EAX 4/5 context GUID.
- Listener: property 1 (`ALLPARAMETERS`), data size 0x70 = 112 bytes = the EAX 3 listener block (28
  dwords), from a hidden "dummy listener" secondary buffer (`IKsPropertySet` queried from it). Three code
  paths set it: the current reverb, a transition (the DLL's own strings name `m_lCurrentEAXReverb`,
  `m_lTransitingEAXReverb` and an `m_EAXDisabledPreset`), and the "EAX off" preset. So the game cross-fades
  environments itself and sends whole blocks; we only render what it sends.
- Buffer: property 7 (EAX 3 `ROOM`, one `long` in millibels) per voice; the second reference is a
  `QuerySupport`-shaped call (the constant 1, a pointer and the GUID as its arguments). No
  obstruction, occlusion or exclusion property is referenced: the engine does occlusion itself
  through volume (`Actor.SoundOcclusion`, Engine/Actor.uc:133-138, 487).
- Gate: the DLL exports `SND_fn_bIsEAXCompatible` and `SND_fn_bEnableEAX`; its strings include a log
  message for a sound card without EAX support. The menu's EAX box
  (R6Menu/R6MenuOptionsSound.uc:82-138, 390-410) is greyed unless `R6GameOptions.EAXCompatible`; the
  choice is `R6GameOptions.EAX` (Engine/R6GameOptions.uc:58, 69), `EAX=False` in the stock
  `DefUser.ini` (line 672).
- Ours today: `IKsPropertySet` objects exist; `Set` records (GUID first dword, id, count, last data) for
  telemetry (`crates/dsound/src/objects.rs:742-761`, `dsound::eax_summary`); `Get` returns zeros;
  `QuerySupport` answers get and set for anything (objects.rs:777). Nothing is rendered.
- Not known yet (to read from a run's `eax_summary` with the box ticked): which environments and Room
  values the stock maps send, how often transitions arrive, and whether the DLL reads anything back with
  `Get` (it would see zeros today).

## Where a sound is: DirectSound positions, and the zone at a point (2026-12-22)

For the room-aware echo (`eax_rooms`). 1.60 build 412; positions read from headless runs of Oil
Refinery (the listener and the voices against the actors' `Location`), layouts from `Engine.dll`.

- **Mapping:** a DirectSound position is the world position in metres of 100 units with Y and Z turned
  round: `ds = (X / 100, -Y / 100, -Z / 100)`, so `world = (100 x, -100 y, -100 z)`. Listener and voices
  use the same one. It held to 0.002 units over a walk (28 samples of the listener against the pawn) and
  for the voices of other pawns at other heights.
- The listener is at the player pawn's `Location` (its middle, not the eyes). `PlayerController.Location`
  does not follow it.
- The DLL sets a voice's position **before** `Play` (every 3D start seen), in `DS3DMODE_NORMAL` (a sound with
  no place in the world is in `DS3DMODE_DISABLE`, see the last section). So
  the room can be looked up in `Play` and the sound starts with the right echo.
- **The zone at a point** is `UModel::PointRegion` (RVA 0x16dc70): from node 0, in front of the plane or on
  it (`dot - W >= 0`) take child 1, else child 0; where there is no child (-1) the node's zone byte for that
  side is the answer. `AActor::SetZone` fills `Region` with it, from `Location`.

| Object | Fields used |
|---|---|
| `ULevel` | actors `TArray` +0x30 (actor 0 is the `LevelInfo`), BSP model +0x90 |
| `UModel` | nodes `TArray` +0x5c, zone count +0x11c, zones +0x120, 72 bytes each, `ZoneInfo` first |
| BSP node | 0x90 bytes: plane +0, children +0x38 (behind, in front), zone bytes +0x6c (same order) |
| `AActor` | `Region` (`Zone`, `iLeaf`, `ZoneNumber` at +8) and `Location`, found by name |

- A zone without a `ZoneInfo` of its own has the `LevelInfo`. Zone number 0 is solid or outside the world:
  we call it unknown.
- **Choice: the host walks the tree itself**, read-only, instead of calling the game's function. No game
  code runs, so game state, random numbers and the game's timing cannot change. The level is read from
  the engine's `GLevel` at every lookup and it, its model and the zone actor must be live objects, so menus,
  loads and a freed level give "unknown".
- Checked against the game: every actor that stands in the world has the `Region` we find (3,880 actors).
  The few that differ are carried weapons and muzzle flashes, whose own `Region` is not kept up to date.
- Kept answers belong to one level: they are found again when the level's identity changes. An address is not
  enough for that (a new level can be allocated where the old one was), so the identity also takes in the
  BSP's place, node and zone counts, first plane, the map's name and the count of level changes.
- Cost, Oil Refinery, headless, all of `eax_rooms` (lookups, the watch on moving sounds, gains recomputed for a
  change of room), 20 runs of 2,900 frames: median 2 to 3 microseconds a frame, 99% under 5 to 14, the worst
  frame of a run 11 to 32, but 131 and 142 in two runs (wall time; one frame each, cause not established).
- The game moves a playing sound in steps, up to tens of units at once, not smoothly every frame.
- The map's three big halls are one sound zone each: 3 (with the raised part at its east end, model zone 42),
  9, and 14 (its two storeys are two model zones). Rooms joined to them by doors and windows are other ones.

## Which voices get an EAX `Room` (2026-12-26)

The "mission complete" announcer had an echo in our build. Read from the DLL's code (0x10019db0,
0x100166a0, 0x10016b80) and checked in headless runs of Embassy with EAX on and `RS3_TRACE_DSOUND=1`.

- Before each `Play` the DLL acquires the voice's resources. For a sound with a place in the world it lets
  DirectSound choose, and it sets `DS3DMODE_NORMAL`. For a sound without one it asks for a **software**
  voice and sets `DS3DMODE_DISABLE`. Both kinds use the same buffers (0x480b0: 3D and deferred).
- It then reads the buffer's status. Only with EAX on, a 3D sound and a voice **in hardware** does it set
  `Room`: 0 for a sound marked for reverb, else -10000 (dry).
- Our `GetStatus` never reported a hardware voice, so the DLL never set `Room`, and every voice kept EAX's
  default of 0: all of them echoed. Now a deferred buffer reports its place, and the DLL sets `Room` itself.
- A voice's place lasts as long as the voice, as in DirectSound: `Stop` or the end of the buffer frees it, a
  playing voice keeps it, and one that is only acquired keeps it until `Play`. The DLL acquires before every
  `Play`, so the game as we know it would not notice.
- The announcer is such a software voice (`place=0x10 mode3d=2` in the trace; it is missing from the same run
  without the mission's end). The DLL sets no `Room` on it. An EAX card processed only its own hardware
  voices, so it was dry there. Our mixer now sends nothing from a software voice.
- By its source, DSOAL routes a software voice into the reverb as well, so a player of the original game with
  DSOAL would probably hear the announcer echo. Neither case was listened to on the original.
