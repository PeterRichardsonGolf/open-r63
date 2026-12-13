# `rs3 plan`: planning files (`.pln`)

Read, list, check and write Raven Shield planning files. Built for scripts and AI tools: every command can
print one JSON object, nothing prompts, and errors carry a stable `code`. An MCP server can wrap
the commands later without new logic (the crate is `crates/rs3-plan`; the CLI is
`crates/rs3-tools/src/plan_cmd.rs`).

## Commands

All take `--json` (`write` always prints JSON). On failure the exit status is 1 and, with
`--json`, stdout is `{"ok":false,"error":{"code":"...","message":"..."}}`. Error codes:
`truncated`, `malformed`, `trailing_bytes`, `unsupported_version`, `bad_spec`, `unwritable`,
`io`, and (write only) `check_failed`. A file argument of `-` reads stdin.

```
rs3 plan show  <file> [--json]
rs3 plan list  [--map M] [--mode MODE] [--no-go-codes] [--min-teams N]
               [--sort path|length|waypoints|teams] [--limit N]
               [--game DIR] [--pack DIR]... [--json]
rs3 plan check <file> [--json]
rs3 plan write --json <spec|-> <out.pln> [--force] [--overwrite]
rs3 plan convert <in.pln> --mode "<Game Mode>" [--map NAME] <out.pln> [--overwrite]
```

- `convert` copies a plan with a different game mode (and optionally map) in the header; every
  byte after the header is unchanged (tested). It is how a Mission plan becomes a Terrorist
  Hunt plan. Output: `{"ok","file","bytes","from":{map,game_type},"to":{map,game_type}}`.

- `list` scans `<game>/Save/Plan` (`--game`, else `RS3_GAME_DIR`, else `game`) and the pack
  folders (`--pack`, repeatable; default `RS3_PLAN_PACK_DIR`, then
  `mods/community-edition/Rainbow Six 3 Community Edition/Save/Plan`, then the imported
  `~/.local/share/rs3/mods/ce-base/Save/Plan`). A file present in two roots with identical bytes
  is listed once. `--map` is a case-insensitive substring of the folder or header map name;
  `--mode` is the case-insensitive folder name (`Terrorist Hunt`, `Mission`, `Hostage Rescue`,
  `Lone Wolf`, `Countdown`...).
- `check` exits 1 when there are errors. `write` refuses a plan with check errors unless
  `--force`, and refuses to replace a file unless `--overwrite`.
- `show --json` output is accepted as a `write` spec, so a plan can be read, edited and written
  back (`show` then `write` reproduces the bytes, tested on all 550 real plans).

## JSON

`show --json`:

```json
{ "ok": true, "file": "...", "bytes": 1020,
  "plan": {
    "version": 7, "map": "Embassy", "game_type": "Terrorist Hunt", "current_team": 0,
    "teams": [ {                      // always 3: red, green, gold
      "name": "red", "start_point": 0, "current_node": 0,
      "operatives": [ { "id": 25, "armor": "R6Description.R6DescMediumWinterCamo",
         "weapons": ["primary", "secondary"], "bullets": ["FMJ", "FMJ"],
         "weapon_gadgets": ["SILENCER", "SILENCER"], "gadgets": ["gadget1", "gadget2"],
         "speciality": "ID_ASSAULT" } ],
      "waypoints": [ { "index": 0,
         "position": {"x": 1.0, "y": 2.0, "z": 3.0},
         "mode": "assault", "speed": "normal", "action": "none",
         "action_type": "normal", "go_code": null, "milestone": 0,
         "action_direction": {"x": 0, "y": 0, "z": 0},
         "action_rotation": {"pitch": 0, "yaw": 0, "roll": 0},
         "floors": [100, 100], "color": [215, 64, 51, 255] } ] } ] },
  "summary": { "path": "...", "source": "other", "map": "...", "mode": "...",
     "header_map": "...", "header_game_type": "...", "teams": 1, "operatives": 2,
     "waypoints": 15, "waypoints_per_team": [15,0,0], "go_codes": 0,
     "path_length": 25020.0, "path_length_per_team": [25020.0,0,0] } }
```

`list --json`: `{"ok":true,"roots":[...],"matched":N,"count":N,"plans":[summary...],"skipped":[{"path","error"}]}`.
`path_length` is the sum of straight 3D distances between consecutive waypoints, all teams, in
Unreal units. `teams` counts teams that have waypoints.

`check --json`: `{"ok":bool,"file","errors":[D],"warnings":[D],"go_codes":{"alpha":n,"bravo":n,"charlie":n},"go_codes_used":bool,"waypoints":n,"not_checked":[...]}`
where a diagnostic `D` is `{"code","message","team"?,"waypoint"?}` (`team` 0..2, `waypoint` index).

Error codes: `empty_map`, `empty_game_type`, `current_team_out_of_range`,
`too_many_operatives` (over 4), `negative_start_point`, `current_node_out_of_range`,
`position_not_finite`, `direction_not_finite`, `unknown_enum_value`.
Warning codes: `team_without_operatives`, `operative_incomplete`, `duplicate_operative_id`,
`position_far` (beyond 200000 units), `delete_marker`, `stray_milestone_number`,
`snipe_without_rotation`, `grenade_without_direction`, `duplicate_position`.
Every one of the 550 real plans passes with no errors.

`write` spec: the `plan` object above, with every field optional except `map`, `game_type` and
each waypoint's `position`. Unknown keys are an error (typos must not become silent defaults);
the derived keys `name`, `index` and `go_code` are accepted on input.

| Field | Default |
|---|---|
| `version` | 7 (the only version) |
| `current_team` | 0 |
| `teams` | up to 3, in order red, green, gold; missing teams are empty |
| team `start_point` | 0 (insertion point index) |
| team `current_node` | 0, or -1 with no waypoints |
| operative `id` / strings / `speciality` | 0 / empty / `ID_ASSAULT` |
| waypoint `mode` / `speed` / `action` / `action_type` | `assault` / `normal` / `none` / `normal` |
| waypoint `milestone` | 1, 2, 3.. on milestone waypoints in path order, else 0 |
| waypoint `action_direction`, `action_rotation` | zero |
| waypoint `floors` | `[100, 100]` |
| waypoint `color` | the team's colour (red `d74033`, green `5ed733`, gold `d7b833`) |

`position` is `[x,y,z]` or `{"x","y","z"}` in Unreal units. `go_code` (`alpha`, `bravo`,
`charlie`) sets `action_type` to the matching go code kind; giving both with a conflict is an
error. Enum values are names (below) or raw numbers 0..255. The strings in an operative are
class names as the game stores them (`Package.Class`); they are not checked.

Error messages name the field, e.g. `teams[0].waypoints[2].mode: unknown movement mode
"sprint" (one of: assault, infiltrate, recon)`.

### Enums (`Object.uc`, confirmed against the data)

| Field | Values |
|---|---|
| `mode` (`EMovementMode`) | 0 `assault`, 1 `infiltrate`, 2 `recon` |
| `speed` (`EMovementSpeed`) | 0 `blitz`, 1 `normal`, 2 `cautious` |
| `action` (`EPlanAction`) | 0 `none`, 1 `frag`, 2 `flash`, 3 `gas`, 4 `smoke`, 5 `snipe` (snipe until go code), 6 `breach`, 7 `open_door` |
| `action_type` (`EPlanActionType`) | 0 `normal`, 1 `milestone`, 2 `go_code_a`, 3 `go_code_b`, 4 `go_code_c`, 5 `delete` |

**Go codes.** The game has three: Alpha, Bravo, Charlie (`EGoCode` also has Zulu, the "now"
code, which is never stored). A waypoint of kind `go_code_a/b/c` holds the team until the
player calls that code; with `action` `snipe` or `breach` the team snipes or breaches on the
code. There is no Delta. Grenade actions use `action_direction` (non-zero in every real plan
that throws one); `snipe` uses `action_rotation`.

## File format (version 7, all little-endian)

Evidence: the natives in the 1.60 `R6Game.dll` and `Engine.dll`
(`UR6FileManagerPlanning::execSavePlanning` RVA 0x7700 / `execLoadPlanning` 0x71a0,
`AR6TeamStartInfo::TransferFile` Engine 0x7ec20, `AR6RainbowStartInfo::TransferFile` Engine
0x70940, `UR6PlanningInfo::TransferFile` 0x9fa0, `AR6ActionPoint::TransferFile` 0x9360), then
checked against all 550 plans (parse then write is byte-identical; an independent Python
parser agrees on every field).

```
i32      version = 7
FString  map               ("Peaks"; the base name, not the folder "(MP) Peaks")
FString  game_type         (English name: "Terrorist Hunt")
i32      current_team      (m_iCurrentTeam of the file manager)
3 x team:                  (red, green, gold)
  i32      operative count (0..4)
  operative x count:
    i32      id            (roster id, e.g. 25)
    FString  armor
    FString  weapon[2], bullet[2], weapon_gadget[2], gadget[2]
    FString  speciality    (version > 4; "ID_ASSAULT")
  i32      start_point     (m_iStartingPointNumber)
  i32      waypoint count
  i32      current_node    (m_iCurrentNode, -1 with no waypoints)
  waypoint x count (56 bytes):
    f32 x, y, z
    u8  mode, speed, action, action_type
    i32 milestone          (m_iMileStoneNum: 1..n on milestone waypoints)
    f32 direction x, y, z  (m_vActionDirection)
    i32 pitch, yaw, roll   (m_rActionRotation)
    i32 floor0, floor1     (m_iPlanningFloor_0, _1; 100 is the ground floor, 98..103 seen)
    u8  r, g, b, a         (marker colour: red d74033, green 5ed733, gold d7b833, or white)
```

`FString`: compact index (first byte: sign 0x80, continue 0x40, 6 data bits; next bytes 7 data
bits with 0x80 to continue), then characters. Positive length counts 8-bit characters with the
NUL; negative counts UTF-16 units with the NUL; 0 is the empty string. The writer uses 8-bit
when every character is below 256, as the engine does.

Other versions are not read or written. The load native has extra branches for old files
(three more ints per team below version 1, the current node only above version 2, the
speciality only above version 4); every real file is version 7.

## Findings that matter for the sweep benchmark

- Every `*_TERRORIST_ACTION.pln` (vanilla and pack) has one team with one waypoint and path
  length 0: the game's placeholder "skip planning" plan. No Terrorist Hunt plan clears a map.
- The header holds the English game type, and the load native compares the header strings with
  the requested map and game type (`execLoadPlanning`, calls at 0x751b and 0x752c; the failure
  path is the `LoadErrorMsgMapName`/`LoadErrorMsgGameType` out parameters). Not tested in a
  running game: so write the plan with `game_type` set to `Terrorist Hunt` and `map` set to the
  header's map name.
- The folder name carries the full map name (`(Classic) Embassy`) and the header the base name
  (`Embassy`).

## Navigation data: reachability is checkable, not built

Waypoints are free positions; the game snaps a route between them with `FindPathToNextPoint`
(native, `R6PlanningInfo`) over the map's navigation network at planning time. A map package
(`.rsm`) holds that network as `PathNode` and `ReachSpec` exports (Bank: 371 `PathNode`, 2211
`ReachSpec`), plus `R6InsertionZone` (the start points), `R6Door`, `R6Stairs`, `R6Ladder` and
`R6ActionSpot`. `rs3 inspect <map> --exports` lists them. So a later `check --map <file.rsm>`
could load each `PathNode` location and `ReachSpec` link, snap every waypoint to its nearest
node and report waypoints with no connected route to the team's start. `ue-package` parses the
tables and export properties, but nothing reads actor locations or reach specs yet, so `check`
does not test reachability (`not_checked` says so in every report).

## Custom mission setup (research, nothing built)

What defines a custom mission, from the script (spot-checked in the 1.60 decompile:
`R6MenuCustomMissionWidget.GotoPlanning`, `R6StartGameInfo`, the config fields; the rest unverified):

- **In memory, not in a config file.** `R6MenuCustomMissionWidget.GotoPlanning` fills
  `R6Console.master.m_StartGameInfo` (`R6StartGameInfo`): `m_MapName`, `m_GameMode` (a class name
  such as `R6Game.R6StoryModeGame`, from `GetGameTypeClassName(<game type name>)`),
  `m_DifficultyLevel` (1..3), `m_iNbTerro` (default 35; Terrorist Hunt only), and
  `m_CurrentMission`. Then `PreloadMapForPlanning()`; after planning the game runs
  `Start <Map>?SpawnNum=<n>`. The team kits and waypoints come from `m_TeamInfo[3]`, which is
  what a `.pln` stores (see above).
- **Menu preselection only is saved**, in the profile `user.ini`:
  `[R6Menu.R6MenuCustomMissionWidget] CustomMissionGameType=<int> CustomMissionMap=<map>`,
  `[R6Menu.R6MenuCustomMissionNbTerroSelect] CustomMissionNbTerro=<n>`,
  `[R6Menu.R6MenuDiffCustomMissionSelect] CustomMissionDifficultyLevel=<1..3>` (defaults in
  `DefUser.ini`; the game-type int maps through the native `ConvertGameTypeIntToString`, not
  looked up yet). They set what the menu shows; they do not start anything.
- **Skip planning and plan reload**: `m_SkipPlanningPhase` and `m_ReloadPlanning` (loads
  `Backup/Backup.pln` from the plan folder) are fields of the same object, set by the menus
  (debrief "retry", and the debug-only `GoToGame`).
- **Dedicated servers** take `NbTerro` etc. from `Server*.ini` (`R6ServerInfo`); that path is
  multiplayer and does not apply to a custom mission.
- `StartWithLauncher.ini` has a `[R6StartGameInfo]` section (`GameMode=`, `MapName=`), a
  launcher hand-off; whether 1.60 still reads it is **not verified**.
- `GodTeam` is an in-game cheat command (`R6CheatManager`), and observer mode is not a
  `StartGameInfo` field; both need the console or a profile/script hook.

Unknown, so not built: whether `Start <Map>?Game=<class>` skips the menu path (UE2 URLs accept
`?Game=`, but R6 reads `m_StartGameInfo`); where 1.60 reads the terrorist count for Terrorist
Hunt (it is native, not in the scripts). Suggested next step is one test-machine run that boots with the
script runner into the custom mission menu path and logs `m_StartGameInfo`, then:

```
rs3 mission show                       # the user.ini preselection, as JSON
rs3 mission set --map Embassy --mode "Terrorist Hunt" --terrorists 20 --difficulty 2
rs3 mission launch --plan x.pln --observer --god-team   # sets the above, copies the plan to
                                       # Backup.pln, boots with skip-planning + reload
```

`show` and `set` are plain ini edits and `launch` is a launch-profile plus script, so all three
return the same `{"ok":...}` JSON envelope as `plan`.

## MCP server design (`rs3 mcp`, not built)

A stdio MCP server (JSON-RPC 2.0, `initialize`, `tools/list`, `tools/call`) that shells out to
the same code paths as the CLI, so there is one implementation. One tool per command; each
tool's `inputSchema` is the flag list, and its result is the command's JSON object as text
content, with `isError: true` when `ok` is false.

| Tool | Maps to |
|---|---|
| `plan_show` `{file}` | `plan show --json` |
| `plan_list` `{map?, mode?, no_go_codes?, min_teams?, sort?, limit?}` | `plan list --json` |
| `plan_check` `{file}` | `plan check --json` |
| `plan_write` `{spec, out, force?, overwrite?}` | `plan write` (`spec` is the JSON object inline) |
| `plan_convert` `{file, mode, map?, out, overwrite?}` | `plan convert` |
| `mission_show`, `mission_set`, `mission_launch` | later, as above |

Rules that keep it stable: tool results are exactly the documented JSON (no extra prose);
paths are resolved against one configured root (`RS3_PLAN_ROOT`, default the working
directory) and `..` is refused, so a caller cannot write outside it; `plan_write` never
overwrites unless `overwrite` is true; no tool starts a game process except `mission_launch`.
Implementation: a new `mcp_cmd.rs` calling `rs3_plan` directly (no subprocess), about 200 lines
with `serde_json`, no new dependency.
