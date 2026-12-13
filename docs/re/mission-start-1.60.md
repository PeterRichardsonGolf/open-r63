# Starting a single-player mission without the menus (1.60 RE notes)

How 1.60 goes from the main menu into a mission, and the shortest path that skips the menus.
Sources: the decompiled 1.60 script (`R6Console`, `R6MenuRootWindow`, `R6MenuCustomMissionWidget`,
`R6MenuTrainingWidget`, `R6MenuInGameRootWindow`, `R6GameInfo`, `R6TrainingMgr`), `Engine.dll`
and `R6Game.dll` (build 412, image bases `0x10300000` and `0x10000000`), the 1.60 headers, and
the game logs of our own menu-driven runs. Addresses are VAs. Written in my own words.

## The command-line map URL does not pick the game type

`RavenShield.exe <Map>?Game=<class>` is the UT way. In 1.60 it does not set the game type of a
single-player map:

- `UGameEngine::LoadMap` (`0x103a7190`) chooses the game class (the `Game class is '%s'` log
  line, at `0x103a8925`) in this order, when the level has no game yet:
  1. with a `Listen` URL option: the `GameType[i]` entry of the server ini's `Engine.R6MapList`;
  2. else the level's own `LevelInfo.DefaultGameType` (the string at `LevelInfo + 0x8e0`, when
     not empty; the header's field order puts `DefaultGameType` there; inferred, not traced);
  3. else, for the `Entry` level, `GameInfo`;
  4. else, with a client: the string at `[[Client + 0x94] + 0x2c] + 0x3c4`. By the headers that
     is `Client.InteractionMaster.m_StartGameInfo.m_GameMode` (`UInteractionMaster` starts with
     `m_StartGameInfo`; `AR6StartGameInfo.m_GameMode` follows `m_MapName`). The pointer chain
     is read from the code; the field names are from the header layout (inferred);
  5. without a client: `ini:Engine.Engine.DefaultGame`.
- No `Game=` option is read on that path. (The only `game=` string in `Engine.dll`,
  `0x10567cf8`, is used by an unrelated function at `0x1048c8e0`.)
- Our own menu-driven runs agree: the same URL `Embassy?SpawnNum=0` loaded the map once as
  `R6PracticeModeGame` and once as `R6TerroristHuntGame`, after the player picked another
  game type in the menus. Only `m_GameMode` had changed.

So the game type is `R6StartGameInfo.m_GameMode`, set before the map loads.

## The `START` console keyword

`UGameEngine::Exec` (`0x103a3f00`, `this` is the engine's `FExec` part at engine + 0x2c; the
code reaches the engine through `this - 0x2c`) handles `START <url>` at `0x103a42de`. When the
client has a viewport, it makes a virtual call (vtable slot 41) with viewport 0, the URL text
and two zeros: by the UE2 pattern, `SetClientTravel`, run by the next engine tick (inferred, not
traced). Without a viewport it builds an `FURL` and browses at once. `OPEN` is the relative
version (UE2 pattern; its handler was not read). Both are plain engine keywords, so the host can run them by
calling `UGameEngine::Exec` between frames. The travel then happens inside the next `Tick`, as
it does when the menus type the command.

## What the menus do

Every single-player path writes `Master.m_StartGameInfo` (an `R6StartGameInfo`, one per
console), then calls `R6Console.PreloadMapForPlanning`. That runs the console command
`Start <m_MapName>?SpawnNum=0` (the spawn number is an unset local, so 0) and switches the
player's input set to planning.

- Custom mission (`R6MenuCustomMissionWidget.GotoPlanning`): `m_CurrentMission` (the
  `R6MissionDescription` of the chosen map), `m_MapName`, `m_DifficultyLevel` (1 to 3),
  `m_iNbTerro`, `m_GameMode` (the class name of the chosen game type, from
  `LevelInfo.GetGameTypeClassName`), then the preload.
- Campaign (`R6MenuRootWindow`): the same, with `m_GameMode = R6Game.R6StoryModeGame`.
- Training (`R6MenuTrainingWidget.StartTraining`): `m_MapName`, `m_CurrentMission`,
  `m_GameMode = R6Game.R6TrainingMgr`; for the three lessons without a plan it also fills team 0
  by hand (one rookie); then `R6Console.LaunchTraining` (`m_bIsPlaying = true`, preload).

The game-type class names come from `R6ModConfig`'s `GameTypeInfoAdd` calls:
`RGM_PracticeMode` is `R6Game.R6PracticeModeGame`, `RGM_MissionMode` `R6Game.R6MissionGame`,
`RGM_TerroristHuntMode` `R6Game.R6TerroristHuntGame`, `RGM_HostageRescueMode`
`R6Game.R6HostageRescueGame`, `RGM_LoneWolfMode` `R6Game.R6LoneWolfGame`. A mod can register
more.

The map loads with an `R6PlanningCtrl` as the player (`R6GameInfo`'s player controller class).
The player plans and picks gear; Go (`R6MenuRootWindow.LeaveForGame`) sets `m_bIsPlaying` (off
for observer mode) and `m_iTeamStart`, saves the plan as `Backup.pln`, copies the gear room's
teams into `m_StartGameInfo` and calls `R6Console.LaunchR6Game(true)`. The console's next
`PostRender` calls `StartR6Game`: it closes the main menus, builds the in-game menus (log line
`R6Console CreateInGameMenus bLaunchMultiPlayer False`), sets the HUD and, standalone, calls
the game's `SpawnAIandInitGoInGame` (teams, objectives).

## The shortcut the game already has: skip the planning phase

`R6GameInfo.PostLogin`, standalone, after the player's controller exists:

1. Training (`m_GameMode` is `R6Game.R6TrainingMgr`): `LoadPlanningInTraining` (the training
   manager loads the lesson's own plan), then `StartR6Game` at once. No planning screen.
2. With `m_ReloadPlanning`: loads `Backup.pln` into `m_StartGameInfo` (native
   `R6FileManagerPlanning.LoadPlanning`, arguments `Backup`, `Backup`, `Backup`, empty,
   `Backup.pln`) and clears the flag. A plan carries the teams: operatives, their gear,
   insertion points and waypoints (`docs/plan-tool.md`).
3. With `m_SkipPlanningPhase`: `StartR6Game` at once and clears the flag. Without it, the
   planning screen.

The in-game "retry" choices set exactly these flags (`R6MenuInGameRootWindow.PopUpBoxDone`,
`R6MenuDebriefNavBar`). `LoadPlanning` builds its path as `..\Save\Plan\` + the localized map
name + `\` + the game-type folder and `\` when that is not empty + the file name (with `.pln`
added when missing; code at `0x100073b1` in `R6Game.dll`). For `Backup` that is
`Save\Plan\Backup\Backup.pln`, which is where the game's own file is. The game writes that file
with `Backup` as both the map and the game type in its header.

## Why the skip-planning shortcut is not enough

A plan holds the gear as *description* classes (`R6Description.R6DescMediumWinterCamo`, weapon
descriptions); the start info needs the *pawn and weapon* classes. The gear room converts them:
`R6MenuGearWidget.LoadRosterFromStartInfo` fills its roster from the plan's operatives, and
`SetStartTeamInfo` (run by Go) writes the classes, names, health and faces into the start info
from the descriptions' defaults. `PostLogin`'s reload with skip-planning copies the plan's
descriptions straight into the start info, and the game spawns broken operatives: a first try
(skip-planning set, `START` through `UGameEngine::Exec`) logged seven `Accessed null class
context` warnings in `R6RainbowTeam.CreateTeamMember` per operative and `playanim with no mesh`.
The in-game retry only works because its start info already holds converted classes from an
earlier Go (and it sets `m_ReloadActionPointOnly`).

## The menu-free start (what `rs3 play --map` does)

So the start runs the menus' own functions, called from the host between frames through
`UObject::ProcessEvent` (Core export; the function is found by name in the object's class chain,
its parameters written into a zeroed frame of the function's `PropertiesSize`):

1. Before boot, the chosen plan is written to the overlay as `Save/Plan/Backup/Backup.pln`,
   with its header set to `Backup`/`Backup` as the game writes it.
2. From the main menu (the console's `Root` and `Master.m_StartGameInfo` exist and, with a
   profile's mod, the launcher's mod switch has returned there), in `m_StartGameInfo`:
   `m_MapName`, `m_GameMode` (assigned through Core's `FString::operator=(const TCHAR*)`, so the
   guest allocator owns them), `m_CurrentMission` (the `R6MissionDescription` whose `m_MapName`
   matches, a non-campaign one first), `m_DifficultyLevel` (1 to 3; kept when already set),
   `m_iNbTerro` (kept when above 0, else 35), and the skip/reload flags cleared. Offsets come
   from the running game's reflection data, not constants.
3. On the root window: `m_bLoadingPlanning` and `m_bReloadPlan` set (the latter when there is a
   plan), then `ResetCustomMissionOperatives` (the Custom Mission page's roster, which the gear
   room picks the plan's operatives from) and `ResetMenus`; then
   `R6Console.PreloadMapForPlanning` (the `Start` command and the planning input set). Training
   instead gets `R6Console.LaunchTraining`.
4. After the level change the root's `GotoPlanning` takes its reload branch: a fresh planning
   controller, `Backup.pln` loaded, `InitNewPlanning`, `LoadRosterFromStartInfo`, the planning
   page. It clears `m_bLoadingPlanning`.
5. When that flag is down and the player is an `R6PlanningCtrl`, 30 frames later:
   `R6MenuRootWindow.LeaveForGame(false, team)` (the Go button; team = the first plan team
   with operatives). The mission starts on the next `PostRender`.

The log shows `Game class is '<class>'`, `Level is Level <Map>.MyLevel`, then `R6Console
CreateInGameMenus bLaunchMultiPlayer False`. On the vanilla Training map (Terrorist Hunt, the
shipped `TRN_TERRORIST_ACTION.pln`) the whole run logged seven script warnings, all in
`R6GameInfo.RestartGameMgr` and `ResetBroadcastGameMsg`, from the reload branch (step 4); none
from the operatives. Whether the original game logs the same on its retry-to-planning path is
unverified.

Not done: observer mode (`LeaveForGame` with observer on), and a start from anywhere but the main
menu.

## Another map's plan crashes the start (eip 0x00550065)

`Backup.pln` names no map (the game writes `Backup` in its header), and `R6RainbowTeam.CreateTeamMember`
spawns a team that has waypoints at its first waypoint's location, then at 24 points around it.
With another map's plan (seen: the Embassy observe plan on Garage and on Airport_night; it
happened to work on Transport), every spawn of the player's team fails: the log has four
`attempt to create a rainbow member failed!!`, then `Accessed None` in
`R6GameInfo.CreateRainbowTeam` and `DeployCharacters`. `DeployCharacters` has already destroyed
the planning controller and finds no team leader to hand the viewport to, so `Viewport.Actor`
stays the destroyed `R6PlanningCtrl`. The `GarbageCollect` right after frees it, and the next
frame's `FLevelSceneNode::Render` (Engine.dll, the call at `0x104068af`) calls slot `0x18c` of
the freed object's vtable. The destructor left `UObject`'s vtable (Core.dll `0x10165fc0`), whose
slot `0x18c` is past its end: the bytes there are the UTF-16 text `eU`, so the call goes to
`0x00550065`.

All of that is the game's own code: the same with `RS3_HLE=0 RS3_X87_SPEC=0 RS3_FAST_REGS=0`,
and the slot's bytes are in the pristine Core.dll. The original menus never pair a plan with
another map (the Load popup lists the map's own folder; the retry reload follows a mission on the
same map), so the start refuses a plan whose header names another map and, without one, takes
the map's own plan (`mapstart::prepare`); `Backup.pln` is used only when it is named. The crash
bundle's script stack for this fault lists stale frames (objects that are not objects): the fault
is not inside script.
