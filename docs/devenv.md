# The dev environment

Every `rs3 play` run leaves a record that you and your tools can both read. This page
says where the record goes and how to use it.

## Folders

The player folder is `$RS3_DATA_DIR`, else `$XDG_DATA_HOME/rs3`, else `~/.local/share/rs3` (on Windows
`%APPDATA%\rs3`). One inside a game folder is refused before anything is written. The launcher's Setup can
choose another folder: `data-folder.txt` in the settings
folder (`$XDG_CONFIG_HOME/rs3`, else `$HOME/.config/rs3`, on Windows `%LOCALAPPDATA%\rs3`) names it
(`$RS3_DATA_DIR` still wins). When that folder is missing or empty (its drive is not connected),
the launcher and `rs3` say so and end: neither makes a new one in its place.

| Path | What |
|---|---|
| `overlay/` | The game's writable view: `Save/` (plans, profiles), `ScreenShots/`, `system/` (ini files, `RavenShield.log`). |
| `sessions/<yyyymmdd-hhmmss>-<pid>/` | One per run (UTC time). The newest 20 are kept. |
| `current` | A link to the newest session. On Windows the text file `current.txt` with that folder's path instead. |
| `game.lock` | Locked (by the operating system, so a killed process frees it) while a windowed `rs3 play` runs. A second one says "The game is already running" and exits with code 75. Headless runs do not take it. Changes to mod profiles (setup, `rs3 mods import`, `smart-target` and `ect-fix`, rename, remove, restore, repair) take it too, so they are refused while the game runs or another one is under way. |
| `mods/<layer>.source.json` | Where an import copied the layer from, with each file's path, size and package GUID. A repair needs it. |
| `removed-profiles/<id>/` | A removed mod profile: `entry.json`, `profile.json`, `overlay/` and the layers no other profile uses (`mods/`), but never our own two script mods, which every mod profile plays with. Deleted after 30 days, by the second purge (a day or more after the first) that finds it that old, so a wrong clock deletes nothing. |
| `kept/<layer>/` | Mod files that a repair or a setup refresh replaced. Nothing deletes them. |
| `last-run.json` | How the last windowed `rs3 play` ended, for a launcher: `profile`, `ok`, `restart` (the game asked to be started again), `reached_menu`, `report` (the session's `crash.txt`), `error` (why the game never started, for the player; null once it has), `graphics_lost` (only there when the graphics card was lost in play: what the player is told) and `run` (the launcher's `RS3_RUN_ID`, null from a terminal). Written at the end, and the one before is taken away at the start: a killed game leaves none. |
| `reports/` | The zips that the launcher's "Report a problem" makes (`crates/rs3-launch/src/launcher/report.rs`): files of a fixed list, cleaned of names and folders, with the overlay's `RavenShield.log` when the run wrote it and `game-log.txt` is not the same. The game's logs of a network game, or of a run where that is not certain, stay out: other players' names can be in them. `report.txt` in it says what was left out. |
| `launcher.log` | The launcher's messages and panics, with UTC times. At 256 KiB it becomes `launcher.log.old`. The home folder and the user's name in a path are replaced (`<home>`, `<user>`). |
| `settings.toml` | The client settings (see Client settings). Optional. |
| `cache/jit-<hash>.txt` | The translation list of the last run of a mod set (see Hitches). |
| `profiles/` | `rs3 play --cpu-profile` output. |
| `test-runs/results/<list id>.jsonl` | TEST RUN verdicts, one JSON line each (see TEST RUN). |

A windowed run, of any profile, and `rs3 setup` first copy `Save/` and `ScreenShots/` from the old in-repo
`.run/overlay` into `overlay/`, with what links in them lead to. No file there is replaced: files that differ stay
where they were, and the run names them. This happens once for each old folder (`overlay/.old-saves-moved` has their
paths). When it cannot be done, the game does not start, so that the next run tries again.
Headless runs (diagnostics) use `.run/overlay` and `.run/data`, so they never touch the
player's saves or prune the player's sessions. `--overlay` and `RS3_OVERLAY_DIR` still override.

## A session

| File | Written | What |
|---|---|---|
| `mem.csv` | once a second | Process and host memory, faults, stalls and throttling (columns in the header; see Memory, stalls and throttling). |
| `host_calls.txt` | at exit (with `--stats`) | Calls into each hosted OS function and COM method. The time column is estimated: one call in 16 of each function is timed and the sum scaled up (timing every call cost over 3% of the game thread). |
| `events.jsonl` | as things happen | One JSON object per line, each with `t` (seconds) and `kind`. Kinds: `start` (its `settings` object is the effective client settings; `layers`, `start_mod` and `original_hud` are the profile's), `display` (what the game was told about the screen, at start and again when a screen is found later: `desktop` `[w, h]`, `source` (`asked for`, `window screen`, `largest screen`, or `default (no screen reported)` / `default (backend has no screens)`), `modes` (how many display modes the game gets), `late` (the answer changed after the start read: a screen found, or the desktop moved to the window's own screen once the window exists), and `screens`: one `{name, w, h, modes, window}` each, `window` true for the screen the game's window is on; the same is the `[display]` line in the log), `gpu` (what draws the game, once its window is there: `card`, `driver`, `backend`, `software` true for a driver that draws with the processor), `mark`, `slow_frame` (over 50 ms, at most one a second; `slow_frames_1s` is how many slow frames the last second had, counted beyond that cap, and `log_lines` the game-log lines written during the frame; with what the frame spent: `translate_ms`/`blocks`, `pipeline_ms`/`pipelines`/`pipeline_max_ms` (this frame's slowest build), `tex_ms`/`tex_uploads`/`tex_bytes`, `file_read_ms`/`file_open_ms`, the phases `game_ms`, `timers_ms`, `threads_ms`, `audio_ms`, `present_ms`, and the game thread's `cpu_ms`; plus `class`/`class_line` and the host counters, see Memory, stalls and throttling), `audio_gap`, `mod` (the game's current mod and the registered mods, when the current one changes), `menu_return` (a profile's mod switch ended on Options and was sent to the main menu), `pad_gap` (no gyro report from the pad for over 50 ms: `frame`, `ms`; reports are read once a frame and stamped when read, so a frame over 50 ms shows as a gap of its length too: check `slow_frame` at the same frame), `pad_zoom` (the pad pressed or released the Zoom key: `frame`, `reason` = Trigger, HandBack, PawnRepress or RoseRestore, `down`), `pawn_change` (a controller's Pawn pointer changed: `frame`, `controller`, `old`, `new`; guest addresses), `possession_reticle` (the hip reticle's hide flag at a possession, and again 2 s later: `why` = `possession` or `settled`, `hide` (`Controller.m_bHideReticule`), `alive`, `zoomed`, `menu`, `weapon` (class), `weapon_state`, `posture`, `changing`/`reloading`/`firing`/`transition` (the pawn's weapon flags), `pawn`, `frame`), `reticle_missing` (the flag has been set for 0.5 s with the player alive, not zoomed, in no menu and the view on his own pawn, so not in a mission's camera shot: the same fields, plus `last_possession_frame` and `hooks` = what the other reticle hooks were doing: `widescreen_reticle`, `widescreen_updates`, `aim_centre`, `aim_held_ticks`, `aim_ticks`), `vision_state` (night, scope and heat vision flags changed, sampled every 0.1 s: `pawn`, `heat` (`m_bActivateHeatVision`), `scope_vision`, `night`, `ctrl_heat`, `sniper_mode`, `helmet_cam`, `reloading`, `changing`, `heartbeat` (`Level.m_bHeartBeatOn`, which blocks heat vision), and `gadget` = the optics gadget: `class`, `player_is_controller`, `our_pawn_is_pawn` (the CE Reap-IR runs heat vision only when both hold), `in_zoom`, `in_pos`, `point_aim`, `thermal_active`), `possession_body` (the possessed body and the camera, at a possession and every 0.5 s for 6 s after: `pawn`, `pawn_class`, `health`, `pawn_loc`, `pawn_velocity`, `physics_name`, `base`/`base_class`/`base_is_pawn` (what it stands on), `ladder`, `pawn_below` (the nearest pawn under it within 120 units), `ctrl_loc`, `ctrl_state`, `behind_view`, `attach_to_eyes`, `free_camera`, `camera_locked`, `view_target`/`view_target_is_pawn`, `observer_camera_mode` (the CE observer's `CameraMode`) and `final_kill_cam_active`), `reticle_back` (a reported `reticle_missing` ended: `secs`), `reticle_guard` (the launcher cleared a hide flag that had stayed set since a possession with the gun idle for 1 s, once per 3 s at most; `RS3_RETICLE_GUARD=0` turns the clearing off and leaves the events; see `crates/rs3-launch/src/reticle_watch.rs`), `rose_open` / `rose_close` (the pad mapper opened or closed a rose: `frame`, `rose` = go/team/gun/gear/door, `opener` = Pad or a button, `external` = the script owns it, `how`: open `press`, `kept` (the game kept it open past the opener's release) or `door` (the script's A door rose); close `released`, `script`, `cancelled`, `signal_lost`, `stale` (an A door rose left shown with A up), `taken_over`, `reset`; `mask` = the game's rose-open mask or null), `rose_refused` (an opener press the pad did not act on: `reason` = `rose_open` (with `blocker` {kind, external}), `pad_not_lifted`, `observing`, `no_key`), `door_ahead` (the door-ahead bit changed: `on`, `mask`), `door_notch` (a door notch the pad sent: `source` = dpad or rpad, `open`, `mask`), `door_refused` (a D-pad up/down press or right-pad click that was not a door move: `source`, `reason` = `rose_open`, `rose_signal`, `no_door`, `map_up`, `no_binding` (the profile binds no key to the door action: the pad sends nothing)), `observing` (the player became an observer or stopped being one: `frame`, `on`; read with the smart-target mod's signal, so only with that mod and a pad, or `RS3_ROSE_SIGNAL=1`), `menu_probe` (the raw menu signal changed: `frame`, `show_windows_mouse` = the viewport's `bShowWindowsMouse` (true/false/null when the console is not found), `uwindow_active` = the console's `bUWindowActive` (offset derived, for comparison only), `player_flags`, `console_flags`), `reached_menu` (once: the main menu came up, after a profile's mod switch when there is one: `frame`), `menu_mode` (the debounced signal the pad uses changed: `frame`, `on`, `known`; it comes up the same frame and goes down after 2 "not up" frames; read for any run with a pad or a session, so a headless run has it too), `frame_cap` (the limiter's cap changed: `frame`, `fps` (0: off), `menu`; see `menu_fps_limit`), `menu_latch` (the pad mapper switched mode: `frame`, `on`, `dead` = the control bits that were down and stay dead until released), `pawns` (once a second while the level has any: `frame`, `terrorists`, `rainbow`, `hostages`, each `{alive, wounded, incapacitated, dead, total}`, `scan_ms`, and `terrorist_shots` with `terrorist_shots_by_controller`: the running sum of the rounds the live terrorists' weapons lost (`m_iNbBulletsInWeapon`, read once a second; a rise is a reload and is not counted, a reload inside one second hides the rounds fired before it), by the class of the pawn's controller, so hits on operators over `terrorist_shots` is the terrorists' hit rate; see Pawns alive), `observer_cam` (the CE observer's helmet camera went up on an operator, `change` = `Hid(n)` head attachments hidden, or left it, `Restored(n)`: `frame`, `change`; see `crates/rs3-launch/src/obscam.rs`), `rainbow_hit` (a Rainbow pawn's health got worse: pawn, stance, position, AI state, instigator, team mode; see Rainbow hits), `rainbow_death` / `first_contact` (why an operator went down, and who saw and fired first in a Rainbow and terrorist pair; headless runs by default, `RS3_CASUALTY=0|1`; see Casualty baseline), `ect_fix` / `ect_path` (the ECT patch's own log lines, once a second: `frame` and `msg`; `ect_path` is one follower path search: `pawn`, `found`, `host_ms` = host time between its begin and end log lines, `line`; see Rainbow hits), `class_default` / `class_default_kept` (Tango's controller default copied into a terrorist subclass, or a subclass left alone because it is on the keep list; see `docs/re/tango-load.md`), `crash`, `exit`, `control_unknown`, `console` (a `control` console line: `frame`, `text`), `stats` (engine stats turned on or off: `frame`, `on`), `script_prof` (the script profiler turned on or off: `frame`, `on`). |
| `live.json` | about once a second | fps, frame-time p50/p95/max, game-thread CPU p50, mean time per phase, audio (underruns, gaps, latency, peak; `waveout`: the winmm `waveOut*` side the CE mods' hit cue, intel and arcade sounds use: `opens`, `refused` (opens that failed), `open_devices`, `writes`, `bytes` (PCM bytes written), `done`, `reset`, `underruns` (a device's queue ran dry; for one-shot cues that is just the cue ending), `queued`, `last_format`; a hit that is heard moves `writes` and `bytes`, and its cue is in `marks/*/audio.wav`), guest threads, pad, `pad_menu` (menu mode as the pad sees it: true a menu is up, false the game, null unknown, read as the game), `pad_aim_lock` (the pad's aim-assist lock at its last frame: true a live hostile is under the crosshair in the game with no rose open, so friction acts if `--aim-assist` is above 0; false; null no pad mapped; `aim.hostile_lock` and `aim.hostile_lock_ticks` are the hook's raw reading and its tick count: the game's own auto-aim target, `m_targetedPawn`, filtered to a live pawn of the other side), `pad_input` (pad report rate, longest gap, stick, look counts per second, gaps), `gpu` (forced anisotropy, texture samplers made and how many are anisotropic; `pipelines`: how many were built when a draw needed them and how long the draws waited, `at_a_draw` and `at_a_draw_ms`, and how many were built before, from the list in the data folder's `cache/pipelines.bin`, `ahead`, all ready `ahead_ready_ms` after the first frame; `RS3_PIPELINES=0`: none is remembered or built ahead; on a software driver none is either), `stats` (with `RS3_STATS=1`: the engine's own stats over the last second, see Engine stats), `script` (with `RS3_SCRIPT_PROF=1`: the script profiler's last second, see Profiling script), `log` (always: the game's own log over the last second, see Game log), `pawns` (the last `pawns` event's counts, see Pawns alive), `telemetry_ms` (what the session's own once-a-second work cost the game thread, by part: `log`, `memory` (only the asking: the counters are read, and `live.json` is written, on another thread), `pawns`, `shots`, `hits`, `stuck`, `team_trace`, `live`, `files`, and `scan`, `objects` and `casualty`, which run on other frames; `last` (the second before), `mean` and `max` ms in a second, over `seconds` seconds; all but those three lands on one frame, the one after the write), `jit.pre` (pretranslation progress; translator only), `jit.x87_fuse` / `jit.x87_fused` / `jit.x87_fuse_mismatch` (x87 compare-and-branch fusion: mode, sites fused in translations so far, check-mode mismatches; see `RS3_X87_FUSE`), `jit.x87_spec` (x87 specialised for CW 0x027F: mode, sites, guards, guard exits, generic addresses, check-mode mismatches, sampled TOP at guards; see `RS3_X87_SPEC`), `d3d` (frames presented and draws submitted so far: draws per frame is the difference of two samples over the frames between them; `video_calls`: writable whole-surface back buffer locks the host made no rect hint for (DisplayVideo's Bink video frames; the bench check rejects a round where it rises inside the window); `offscreen_draws`: draws to a render target the renderer does not draw to (not rendered; also listed in the draw list as `offscreen_draw`); `index_range_fixes`: indexed draws whose indices reached outside the game's declared `MinIndex`/`NumVertices` and were drawn from the vertices they name), `hud.reticle_watch` (`missing_episodes`, `guard_clears`). | |
| `input.txt` | about once a second | Every input event, as a script (see Replay). |
| `replay.json`, `start-overlay/`, `dt.txt`, `wall.txt`, `seed.txt` | at start / once a second / when first read | What replaying the run from launch needs (see Replay): the layers, mod, arguments and window; the overlay's `Save/`, `Mods/` and `system/*.ini` as they were at launch; the delta each frame gave the engine (one line per frame); the first wall-clock time the game read; the engine's random seed. |
| `game-log.txt` | at the end (any end) | The game's `RavenShield.log`, whole up to 16 MB (past that: the first 1 MB, a note, the end). Written after the host flushes what the guest still buffers (see Game log). |
| `marks/NNNN/` | on F12 | `shot.png`, `audio.wav` (the last 10 s of the mix; output gaps are not in it, they are `audio_gap` events), `frames.csv` (the last 10 s of frame times by phase), `live.json`, `log.txt` (the game log's tail), `draws.jsonl` (the last finished frame's draw list, see Draw list). |
| `features.json`, `features/<id>.png` | once a minute and at the end (any end); a picture at a first use | Which of the profile's listed features the run used (see Feature log). |
| `crash.txt`, `crash.png` | on an error | The error, recent guest blocks, threads, top hosted calls, audio, the game log's tail, the config (with the graphics card and its driver) and the build; for an access violation a `== fault ==` section: the address touched, the registers, and whether each points at mapped memory (a bad pointer reads `unmapped`; a stale object reads as data); then `== script stack (innermost first) ==`, every UnrealScript frame on the stack above the fault as `Class.Function (Function) +0xNNNN on Outer.Object (Class)` (the offset is the bytecode position the frame was at), and `== objects in registers ==`, the registers that hold a live object, by name. The terminal prints the path. |
| `stats.jsonl` | once a second, with `RS3_STATS=1` | The engine's own stats, one line a second (see Engine stats). |
| `control` | by you or a script | Write `mark` to it to capture a moment: the game takes it within a second and the result shows up as the next `marks/NNNN/`. |

Phases (ms per frame) are:
- `game`: the engine tick, presents included
- `present`: inside `Present`
- `jit`: translating new code
- `timers`: guest timers
- `threads`: the game's worker threads
- `audio`: mixing
- `limit`: waiting in the frame-rate limiter (`fps_limit`). The frame time includes it; `cpu_ms`
  and the other phases don't, so they stay what the game cost.

## Client settings

`settings.toml` in the player folder holds the client's options as flat `key = value` lines
(`#` starts a comment). Faithful by default: visual-only options may default on, everything
else is off or neutral (except `hud_fit_weapon_name` and, in mod profiles, `squad_orders`, which are on by choice). Missing keys take the default; an unknown key or a bad value is
reported (`settings: ...` on stderr) and skipped. An environment variable `RS3_<KEY>` (upper
case, for example `RS3_FPS_LIMIT=60`) overrides the file for one run. The effective settings
are logged at start (`settings: anisotropy=16 fps_limit=0 ...`) and are the `settings` object of
the session's `start` event.

| Key | Default | What |
|---|---|---|
| `anisotropy` | `16` | Forced anisotropic filtering, 0 to 16 (0 or 1 leaves the game's own request alone). It applies where min, mag and mip filters are all linear. `live.json` `gpu.anisotropic_samplers` shows it reached the GPU. |
| `fps_limit` | `0` | Frame-rate cap (0 is off; at least 10 otherwise; `auto` or `-1`: the monitor's refresh rate, rounded to whole hertz, less 3, as EnhancedRS3's -1; no rate known: off with a warning). Sleeps, then spins the last 1.5 ms, whatever vsync does. |
| `menu_fps_limit` | `auto` | Frame-rate cap while a menu is up (`menu_mode` on); the lower of it and `fps_limit` applies there. `auto`: the refresh rate of the monitor the window is on, rounded up to whole hertz, at most 165; no rate known: 60. 0 is off; at least 10 otherwise. Off for scripted-pad runs. Uncapped menus ran at hundreds of fps and only heated the machine. |
| `vsync` | `true` | Each frame waits for the screen's refresh (Fifo), so the picture does not tear. `false`: the first of Immediate and Mailbox that the system offers, else Fifo; with no `fps_limit` a mission then runs as fast as it can (menus keep `menu_fps_limit`). Read at the start. `RS3_VSYNC` wins over `rs3 play --vsync on|off`, which wins over the file. The log has the modes offered, `live.json` `display` has `vsync` and `present_mode`. |
| `skip_intros` | `false` | Skip the startup logos and intro movie (the same as `RS3_SKIP_MOVIES=startup`, which wins when set). |
| `brightness` | `100` | Image brightness as a percentage, 0 to 300 (100 is neutral). |
| `contrast` | `100` | Contrast around mid grey, 0 to 300. |
| `saturation` | `100` | Colour saturation, 0 to 300 (0 is grayscale). |
| `fov` | `0` | Horizontal field of view in degrees (65 to 140; 0 leaves the game's own value, 90 in vanilla, or the mod's, such as OpenRVS's 106). A set value replaces both. Zoom and scopes keep their magnification relative to it, and the first-person weapon keeps the size it has at the game's own FOV. `auto` (or `1`, as EnhancedRS3's `FieldOfView`) takes it from the screen's shape: as much from top to bottom as at 4:3, more to the sides (106.26 at 16:9, 121.66 at 3440x1440, 120.51 at an exact 21:9, 90 at 4:3), it follows a change of the size, and the weapon is widened with the view. A number is the angle across the whole screen. A new player's file has `auto-unless-mod`: `auto`, except that a mod's own value stays (an `openrvs.ini` with `FieldOfView`, as the Community Edition's 106, or a player controller whose class default is neither the stock 90 nor ours). `live.json` `fov` shows `setting`, `auto`, `vanilla` (the value replaced), `of_mod` (a mod's value that was left alone), `view` (the FOV now, zoomed values included), `patches` and `weapon_draws`. See `docs/re/fov-notes.md`. |
| `rose_mode` | `hold` | How the pad's order menus (roses) stay open: `hold` (open while the button is held; letting go picks) or `toggle` (open after a hold until A or RT picks, or B or the same button cancels). |
| `smaa` | `false` | SMAA antialiasing of each finished frame (luma edges at threshold 0.05, 16 orthogonal and 8 diagonal search steps, corner rounding 25: EnhancedRS3's settings). Off for vanilla; a profile whose pack's `system/plugins/EnhancedRS3.ini` has `SMAA = 1` under `[Graphics]` (the Community Edition) gets it on by default, and the file or `RS3_SMAA` still wins. The launch log says `settings: smaa on (from the profile's pack)` or `(from settings)`. `live.json` `gpu.smaa` shows `on` and `frames` (frames filtered); with `RS3_SMAA_TIMING=1` also `gpu_ms_mean` and `gpu_ms_max` from GPU timestamp queries. The F10 overlay has the same line. |
| `hud_fit_weapon_name` | `true` | A weapon name too wide for the HUD's weapon panel (over its 156-unit box at 14pt, such as CE's `HK416A5 + S + Eotech 2018`) is drawn in the 12pt HUD font (`R6Font.Rainbow6_12pt`) instead of wrapping its last word onto the ammo count, as the original and the CE pack do. A name that fits is untouched; one too wide even at 12pt gets 12pt and wraps as before. On by default by our choice (2026-11-27). `RS3_HUD_FIT_NAME` also overrides it. It hooks the one font load before the name's `WrappedPrintf` in R6Game.dll, and only on build 412 (R6Game's and Engine's PE headers, the draw site and Engine's glyph-size helper checked as decoded instructions); any other build logs `[hud] ... weapon-name fit skipped`. `live.json` `hud.fit_name` shows `on` (installed), `draws`, `swaps` (draws in 12pt) and `no_font` (too-wide names left in 14pt because the 12pt font was missing). The F10 overlay has `hud fit name: on, <swaps> of <draws> draws in 12pt`. See `docs/re/hud-weapon-panel.md`. |
| `widescreen_reticle` | `true` | Draw the hip reticle (the stock centre dot and four accuracy ticks, and the cross reticle) scaled with the HUD, as the Community Edition's EnhancedRS3 1.5 does: the canvas stretch for the reticle's draw is the viewport height / 480 (2.25 at 1080p, so 8 px ticks become 18 px), and the reticle's offsets are rewritten so it stays on the same pixel. Optic and sniper reticles are not touched. Off for vanilla; a profile whose pack ships `system/plugins/EnhancedRS3.ini` (the CE) takes it on as the default, and the file and `RS3_WIDESCREEN_RETICLE` win. It hooks Engine.dll's `UseVirtualSize` call in `execUseVirtualSize` and R6Weapons.dll's `UpdateReticule` call, only on build 412 (both PE headers, both sites checked as decoded instructions); any other build logs `[hud] ... widescreen reticle skipped`. `live.json` `hud.widescreen_reticle` shows `on` (installed), `scale` (of the last scaled draw), `draws` and `updates` (offset rewrites). The F10 overlay has `reticle: x<scale>, <draws> draws, <updates> offset updates`. | Since 2026-12-05 on by default and only with `widescreen_hud` (as EnhancedRS3: no reticle scaling without its widescreen HUD).
| `center_optics` | `false` | Draw the optic overlays (the scope and thermal overlays; the device vignettes are left alone) and the night-vision cone on the screen centre, as the Community Edition's EnhancedRS3 does with `CenterOptics = 1`. Ubisoft's 512x512 overlays are drawn with a 511-texel source rect, which puts the picture's centre half a texel off: the four optic `FCanvasUtil::DrawTile` calls in Engine.dll draw tiles whose material is a `FinalBlend` over an `Inventory_t` texture with the rect one texel larger, and the cone's quads in D3DDrv.dll get a half-pixel world translation. A mod's own overlays (not in `Inventory_t`) are untouched. It does not confine the overlay to 4:3: `widescreen_hud` does that (below), and with `widescreen_hud` on the cone's hooks go in even when `center_optics` is off. Off for vanilla; a profile whose pack ships `system/plugins/EnhancedRS3.ini` gets the ini's `[HUD] CenterOptics` (on when the key is missing), and the file or `RS3_CENTER_OPTICS` still wins. `live.json` `hud.center_optics` is `{on, tiles, cones}` (overlay tiles and night-vision frames drawn corrected) and the F10 panel has one line. Hooks go in only on 1.60 build 412 (Engine's and D3DDrv's PE headers, every site checked as decoded instructions). |
| `widescreen_hud` | `true` | The widescreen HUD, a port of EnhancedRS3's (MIT, see `CREDITS.md`): at any aspect ratio the in-mission HUD keeps its 640x480 proportions, scaled by the viewport height / 480 and anchored to the edges of the HUD area (operative block, team blocks, weapon panel, messages, kill feed); the console's typed line is drawn at the same scale (the console window is a menu: build 2). Enlarged text is drawn from a larger font size, so it stays sharp; enlarged tiles are drawn in pieces with clamped edges, so panel edges stay clean; a wrapped label drops a font size rather than split a word. The stock script HUD pieces (the stock action rose, the R6Weapons/R6Game/R6Engine/R6Menu script canvases) are widened to the screen's aspect, so the stock rose is round and its labels are drawn at its scale. The shipped scope and thermal overlays (`Inventory_t`) and the device masks are confined to the 4:3 middle with black strips, and so is the night-vision cone; a mod's own overlays are left alone. 640x480 draws exactly as the original. Hooks only on 1.60 build 412 (Engine.dll and R6Game.dll PE headers and every site checked as decoded instructions); any other build logs `[hudwide] ... widescreen HUD skipped`. `live.json` `hud.wide` is `{on, huds, tiles, texts, wraps, refits, forced, engine_texts, sharp_draws, splits, widened, rose_tiles, rose_texts, overlays}`: native HUD draws, tiles and texts moved, wrapped labels measured and refitted (`forced`: split by line with the word whole), engine texts scaled, sharp strings, tiles drawn in pieces, script spaces widened, stock-rose tiles and labels, optic and device overlays confined. `hud.center_optics.strips` counts the cone's black strips. The F10 panel has one `widescreen hud:` line. |
| `menu_size` | `screen` | The menus are as large as fits the screen, 4:3 in the middle, with sharp text (EnhancedRS3's method, MIT). `original`: 640x480 pixels, as the game draws them. The training instruction box follows `hud_scale`. Needs `widescreen_hud`. `live.json` `hud.wide` has `menu_scale` (1 when no such menu is open), `menu_frames` and `menu_draws`. The main menus, planning, the loading screen and the videos have the screen's size only with `render_size` at `native` or a size; else they are 640x480 pictures stretched over the window. |
| `menu_fill` | `false` | `true` stretches the main menus, planning, the debriefing and the loading screen to the edges of the screen, and the pointer with them (EnhancedRS3's `StretchMenus`). The menus over a running mission, the logos and the films keep their shape. Needs `menu_size = "screen"`. The default is `true` with a pack whose `EnhancedRS3.ini` has `StretchMenus = 1` (Community Edition). `live.json` `hud.wide.menu_fill`: how much wider and higher the open menu is than `menu_scale` says. |
| `hud_scale` | `1.0` | The widescreen HUD's size against its 640x480 proportion, 0.5 to 1.5 (a value outside is clamped, with a warning). The stock rose is not part of the HUD and keeps its own size. |
| `hud_max_aspect` | `1.778` | The widest aspect the HUD's left and right blocks spread to (16:9 by default, so on an ultrawide screen the HUD stays in the 16:9 middle), 1.333 to 4.0; `0` is the whole screen. |
| `fps_counter` | `false` | A small line, `118 FPS   8.5 ms`, at the top right under the player's team dots and the team's state, in every mod profile and the plain game. Shift+F10 shows or hides it while playing, for the session only (the file is not written). Both numbers are the mean over the last half second and change twice a second; there is nothing until the first half second is over, and a frame longer than a second (a load) is left out, so the last numbers stay. The host draws it over the finished image, like the F10 overlay: it is not in screenshots, marks or the back buffer. It is held to the HUD's right edge and scales with `hud_scale`, `hud_max_aspect` and the window (the middle 136 pixels from the edge and the line's top 74 down at 1080 lines; capitals never below 7 pixels). A digit more or less, as from 99 to 100, moves no other letter of the number of frames. |
| `tango_suicide_recruit`, `tango_suicide_veteran`, `tango_suicide_elite` | `3`, `5`, `10` | Twi's Tango AI (Community Edition pack, `system/TangoAI.ini` in the `ce-base` layer) lets a terrorist run at the team and blow a grenade within 3 m. The pack ships the chance per engagement at 8 / 26 / 44 percent (recruit / veteran / elite); we chose 3 / 5 / 10. Each key is 0 to 100, or `shipped` for the pack's own value. At launch the values are written into the **overlay's** `system/TangoAI.ini` (`SUICIDE_recruit`, `SUICIDE_veteran`, `SUICIDE_elite` in `[TangoAI.UpgradeTangoAI]`; every other key stays as shipped); the pack's file under `mods/` is never touched. A profile with no `TangoAI.ini` in its layers ignores them. To raise them, edit `settings.toml` (for example `tango_suicide_elite = 25`) or set `RS3_TANGO_SUICIDE_ELITE=25`; the launch log says `Tango AI suicide chances ... written`. Does nothing unless Tango's controller is in use (see `docs/re/tango-load.md`). |
| `look_sensitivity`, `cursor_sensitivity` | `1.0`, `1.0` | Multipliers on physical mouse motion (0.1 to 10), on top of the game's own slider: `look_sensitivity` while playing, `cursor_sensitivity` while a menu is up (the debounced `bShowWindowsMouse`; unknown counts as a menu). EnhancedRS3's `[Input] LookSensitivity`/`CursorSensitivity`, which a pack's ini gives as defaults. Applied to raw motion before its sub-pixel accumulation in the window backend, so the pad (see `pad_look_sensitivity`) and scripted input are never scaled and recordings hold the scaled motion. `live.json` `input`: `look_sensitivity`, `cursor_sensitivity`, `gain_now`, `menu_up`. |
| `pad_look_sensitivity` | `1.0` | Multiplier on the look of the pad's right stick and right trackpad (0.1 to 10). Not on the gyro, the roses, the wheels or the menu cursor. The game's own mouse slider has no part in how fast the pad looks: its speed (1 to 15) is read from the player's input object and divided out, for the gyro too; 1.0 is what speed 2 gave before (the game starts with speed 3, the 2.6 mod pack with 1). `live.json` `input`: `game_mouse_speed` (null: not known, and the slider then still counts), `pad_factor`. |
| `zoom_ramp`, `zoom_rate` | `true`, `210` | The weapon zoom ramps at `zoom_rate` degrees a second (60 to 2000) at any frame rate above 30 fps, as EnhancedRS3's ZoomRamp: `PlayerController.AdjustView`'s two ramp expressions are rewritten in memory (same length) once a player controller exists. Off is the stock ramp (7 degrees a frame at least: it snaps at high frame rates). `live.json` `zoom`: `ramp` (`patched`, `skipped`: not 1.60's script, `off`, `pending`), `rate`, `fov_angle`, `desired_fov`. Mods that animate the FOV themselves (CE `R6ModernHandling`, `R6UniformADS`, `R6OTS`) keep their own. |
| `hide_crosshair_zoomed` | `0` | The hip crosshair while zoomed (`m_bHelmetCameraOn`): 0 stock (drawn over the optic), 1 without the weapon reticle's square centre dot, 2 hidden. EnhancedRS3's `[HUD] HideCrosshairWhenZoomed` (a pack's ini gives the default). `live.json` `hud.widescreen_reticle` `zoomed_tiles` and `collapsed`. |
| `own_shadow` | `true` | The player's own shadow is queued in the level's shadow list every frame (EnhancedRS3's OwnShadow). The game itself never queues the own pawn (`game_own_shadow`). `false` still watches: `live.json` `shadow.own` (`frames`, `own_frames`, `own_queued_frames`, `own_added`, `light_updates`). |
| `msaa` | `0` | Multisample antialiasing of the back buffer: 0 (off), 2, 4 or 8 samples; the most the GPU has for both target formats up to that (EnhancedRS3's `[Graphics] MSAA`, which a pack's ini gives as the default). Render-target textures (night vision, scopes) stay single-sample with their own depth; every back-buffer pass resolves, so hit tests, shots and SMAA see resolved pixels. Read at start. `live.json` `gpu.msaa`: `asked`, `taken`. Alpha-tested edges are SMAA's job. |
| `shadow_resolution`, `shadow_detail` | `128`, `true` | Pawn shadow texture size (128 stock, 256, 512, 1024 or 2048; each man with a shadow has a texture of his own, 16 MB at 2048, computed and not measured) and whether a larger one is also sharper (`true`) or keeps the stock softness. Only the game's own shadow level High makes shadow textures (stock: Rainbows Low, the rest None). Above 128 the six size fields are set after `UShadowBitmapMaterial`'s constructor and, after the stock blur, EnhancedRS3's extra Gaussian runs and the texture's border is filled white. The Gaussian is two passes over the whole texture for each shadow and frame: at 2048 that costs graphics time (not measured). `live.json` `shadow.resolution`: `size`, `pairs`, `materials`, `blurs`. |
| `eax` | `true` | We offer EAX to the game: its Options > Sound EAX box (stock `EAX=False`) turns the reverb on. 1.60's sound DLL uses only EAX 3: the listener's reverb block and each buffer's `Room` send, rendered by our own reverb in `crates/dsound` (early reflections, a damped four-line FDN whose line lengths follow `EnvironmentSize` through the EAX-to-EFX density, with in-loop all-pass diffusers and line scattering set by `EnvironmentDiffusion`, and its input scaled so the late level below the HF reference is `Room + Reverb`; a new block crossfades every delay (the pre-delay taps, the line and diffuser lengths) over 20 ms; LF ratio, echo, modulation and air absorption are not rendered). `false` makes `QuerySupport` fail for EAX, so the game greys its box. Only 3D buffers (created with `DSBCAPS_CTRL3D`) send to the reverb, as with DSOAL; 2D buffers (the sound DLL's music, ambience and dialog streams) stay dry. A 3D buffer's send is its volume times its `Room`, without pan and without the dry distance attenuation, as DSOAL on OpenAL Soft renders it: the block's `RoomRolloffFactor` (0 in the game's blocks) and the EFX automatic send decay (the wet gets back what the dry lost to distance, less 60 dB per DecayTime x 343.3 m of path past the minimum distance, unclamped, times the DS3D rolloff factor; metres are units times the DS3D distance factor). A distant source keeps most of its reverb. The automatic send decay is broadband: its HF/LF ratio shaping and the wet path's air absorption are not rendered. `live.json` `audio.eax`: `offered`, `enabled`, `environment`, `decay_time`, `room`, `voices_sending` (buffers with a send, playing or not), `playing_sending_3d` and `playing_sending_2d` (playing voices mixed into the reverb now; 2D should stay 0), `listener_sets`, `reverb_us` (wall time in the reverb) and `reverb_cpu_us` (the rendering thread's CPU time in it, Unix only; wall far above CPU means the thread was preempted). The engine renders with flush-to-zero and denormals-are-zero set (the caller's MXCSR is put back after each block), so a decaying tail never runs on subnormal numbers. |
| `eax_rooms` | `true` | Room-aware echo, while `eax` and the game's EAX box are on: a sound in another of the map's sound zones (`ZoneInfo.m_SoundZone`) than the listener sends to the reverb 10 dB below its own dry level, so its echo falls with distance; in the same zone nothing changes, and the dry sound never does. Where a zone is not known (a menu, a load, a point inside a wall) the sound counts as in the same room. A sound's zone is looked up when it starts and each time it has moved 50 units, the listener's once a frame, and a change fades over 50 ms. `live.json` `audio.eax`: `rooms` (on), `listener_sound_zone`, `playing_same_room`, `playing_other_room`, `playing_unknown_room` (playing voices mixed into the reverb now), `room_lookups` and `room_us` (lookups so far and all the time this takes, with the gains recomputed for a change of room), `room_frame_us_max` (the most of it in one frame; wall time, so a preempted frame counts too). 99 of 100 frames should stay under 50; single ones up to 150 were seen. A level change has every room found again. |
| `display_mode` | `borderless` | `borderless`: the host window is borderless fullscreen (F11 / Alt+Enter toggles). `windowed`: a decorated window as large as `render_size` (`native`: as the screen), or smaller in the same shape when that does not fit with the title bar; with `game`, 4:3 at 85% of the screen's height. F11 out of fullscreen gives the same window. Windowed, the pointer is grabbed only while it is inside the window or on a click inside, never on focus alone over the title bar. No exclusive fullscreen. |
| `render_size` | `game` | `game`: the game renders at its own resolution. `native`: for a mission, D3DDrv's `SetRes` gets the host window's size (at least 640x480), windowed; when the window changes while a mission runs (F11), the mission follows after 15 frames. A size such as `1280x720` (640x480 to 8192x8192): it gets that one. With both, the menus and the debriefing get the mission's size too and are scaled up in it (`menu_size`); with `menu_size = "original"` they keep their own 640x480 (`docs/re/menu-and-mission-size.md`). The picture is scaled into the window with its shape kept (black bars where the shapes differ). A bad value is named in the log and counts as `game`. Setup writes `native` for a new player, and so does a new player's first start without Setup (`settings::first_start`): only when there is no settings file, no `user.ini` of the game in any of our overlays, and the size in the game folder's own profile is the shipped one. Everybody else keeps what they have, and without the key that is `game`. A run without a window or a replay writes nothing. A run with `--headless --window WxH` has no window to ask, so `native` draws its missions at WxH. `live.json` `display`: `host`, `native` (true for `native`, false for a size), `set_res_calls`, `asked`, `given`, `mission`, `followed` (how often a running mission got the window's new size). |
| `pad` | `auto` | Game pad: `auto` (use one if found), `on` (also say when none is) or `off`. `rs3 play --pad` wins over the file and `RS3_PAD`. Headless runs take no pad. |
| `pad_device` | `auto` | Which pads may drive the game: `auto` (the one that was used last), `steam` (Steam Controllers only) or `gamepad` (all others). `rs3 play --pad-device` wins. |
| `gyro` | `off` | Aim with the pad's gyro: `off`, `zoomed` (only while aiming down sights) or `always`. `rs3 play --gyro` wins. |
| `aim_assist` | `1` | The game's own auto-aim level while the player looks around with the pad, 0 to 3 (0 also turns the pad's aim friction off). Single player only. The player's own level in the game's Options and the profile are not touched. `rs3 play --aim-assist` wins. `live.json` `aim`: `device`, `level`, `own_level`. |
| `mouse_aim_snap` | `game` | The same while it is the mouse: `game` (the player's own level, which the game's Options and F2 change) or 0 to 3, which then counts instead. |
| `squad_orders` | `on` | Our script mods in every mod profile, headless or not: SmartTarget always, ECTFix when the `.mod` the profile starts sets `m_DefaultRainbowAI=ECTPerformance.ECTOptimizedAI` in a layer. The packages are built into the program (`data/prebuilt/`) and written to `mods/smart-target` and `mods/ect-fix`, with a stamp (`rs3-built-in.txt`: version and fingerprints). A layer is replaced only while it still matches an older stamp or a release from before stamps; any other copy is the player's and stays, and a start with it says so. A file that is gone from a stamped layer is written again, unless the package in it is the player's own build. A folder without a stamp that holds any file but our own cut-short `*.new` ones is the player's too. `off` wins over a profile that lists the layers, names one it leaves out that also holds other files (listed or not), and the next start takes our entries out of the overlay again (the `.mod`, the menu defines file, Twi's console in `RavenShield.ini`, and F4 in `user.ini`, which is `DrawingTool` again). The other keys our mods bound were free before; they stay in `user.ini` and do nothing. Dynamic Ops' Compliance stays on V, and pre-recorded messages stay on I. Profile files are never written, and vanilla never has the layers. A mod of a pack with the name of one of the two layers is imported as the layer `smart-target-2` or `ect-fix-2` (the next free number in that pack), and the import says so. When a file in `data/prebuilt/` changes, raise `VERSION` in `crates/rs3-launch/src/builtin_layers.rs`. |
| `exec` | `auto` | How the game's code runs: `auto` (directly on the processor on Linux and Windows x86-64, where the machine allows it) or `safe` (always the translator). `RS3_EXEC` wins, with values of its own; see [below](#native-execution-or-the-translator-rs3_exec). |

Brightness, contrast and saturation are one extra step in the present pass, and the pass is
skipped while all three are neutral and the game has set no gamma ramp. Screenshots and marks
show the game's own image, without the grade or the ramp. The game's own brightness option
(`SetGammaRamp`) goes through the same pass, before the grade.

SMAA runs at Present on the whole back buffer, as EnhancedRS3's does (its `d3d8.dll` filters the
back buffer in `Present`, before its colour grade): the HUD and the menus are filtered too, and
then the grade and the gamma ramp of the window copy apply. A Present with nothing drawn into the
back buffer since the last one (a loading screen showing the same frame, a movie frame) is not
filtered again. Script shots and F12 marks are read between the game's frame and its Present,
so they show the frame before SMAA (the game's own image, as with the grade); a shot taken
right after Present (`RS3_PRESENT_SHOTS=<dir>@<n>`) shows it with SMAA. Measured with
`RS3_SMAA_TIMING=1` (indicative: a desktop discrete GPU, Training at 1920x1080), the three passes
take about 0.16 ms a frame. They are recorded and submitted on the render thread, so the game
thread only queues the Present, as before; with `RS3_RENDER_THREAD=0` (the renderer on the game
thread) the recording happens on the game thread.

## The graphics card at the start (`RS3_GPU_TEST`)

The renderer tries every adapter of Vulkan, on Windows also Direct3D 12 (macOS: Metal), discrete
cards first and software drivers last, and takes the first that opens. OpenGL is left out: wgpu's
OpenGL draws surfaces with several textures wrong. `WGPU_BACKEND=vulkan`, `dx12` or `gl` picks
others for a try. The device needs wgpu's default limits (textures of 8192, 64 KB of constants,
16 textures a stage) and no optional feature; the game's compressed textures are unpacked first.

When nothing opens, or the device is lost in play, the error is a text for the player with the
reason in brackets (`crates/d3d8/src/gpu/start.rs`). It is the last line of `rs3 play`, the
`== error ==` of `crash.txt`, the `exit` event, and in `last-run.json` for the launcher's dialog. A
software driver plays; the picture says for 20 seconds that it will be slow.

`RS3_GPU_TEST` makes the cases happen on any machine: `none` (no adapter), `hidden` (only a driver
that says it is incomplete), `refuse` (each adapter lacks something), `software` (only a
software driver; where there is none, the card counts as one), `lost` or `lost:<n>` (the device is
lost at the n-th present). On Linux `VK_DRIVER_FILES=/nowhere` is a computer without a Vulkan
driver.

## Keys

These three are the standard keys. The player can change them, and those of our menus and orders, in the
launcher's Settings under Keyboard & Mouse. Where they are kept:

- `keys.json` in the player folder: the keys for all profiles (`all`), vanilla's own (`vanilla`) and the window's
  (`window`). A mod profile's own keys are in `keys` of its `mod-profiles/<name>.json`. Each choice has a number
  `n`; the higher one is the newer.
- `user.ini.rs3-keys` beside a profile's `user.ini`: the note of what stood under each of our lines, so that it
  comes back when our function goes. Only the start writes it. `user.ini.rs3-wait` marks a profile that could not
  read vanilla's file at its first start, and `user.ini.rs3-keys.broken` is a note that made no sense.
- `RS3_KEYS=standard` starts with the standard window keys and leaves `user.ini` as it is, for a player who
  cannot play with the keys that were chosen.
- `live.json` `keys` and the event `keys` tell what became of each function: its key, where that came from, and
  who has the one it wanted.

- **F12**: a screenshot to `overlay/ScreenShots/rs3-NNNN.png` and a mark. Press it the moment
  something sounds or looks wrong, then say "mark 3" or similar. The game also sees F12 and
  writes its own BMP; that one is still black.
- **F10**: the dev overlay (fps, phases, audio gaps, pad, SMAA, last mark), centred at the top so it leaves the game's top-left and top-right HUD clear. The game never sees F10.
  Screenshots and marks don't include the overlay.
- **Shift+F10**: the small FPS counter at the top right (`fps_counter` sets how a run starts). It does not
  touch the F10 overlay; both can be on. The game never sees F10; it sees Shift go down and up as usual.

## TEST RUN (`rs3 testrun`)

Testing inside the running game: the launcher plays a list of tests
(`test-runs/*.toml`, see `test-runs/README.md`), sets each scene up, shows a card with what to
check, takes the verdict and writes it where tools read it.

**Starting.** From the repository root: `rs3 testrun test-runs/<list>.toml` plays one list;
`rs3 testrun --pending` (or `tools/test-run.sh`, which logs to `.run/test-run.log`) plays every
list with a test that is not done. A list names its launch profile; `--profile <name>` overrides it.
One run plays one profile's lists; the others stay pending and are named at the end. The game goes
from the main menu straight to the first test's mission. `rs3 testrun lint` checks every list
(ids, check lines, revs, maps and plans when `game/` is there, profiles, aid names); its tests run
with the others.

**One test.** The card (top right unless the test names another corner) says `SETTING UP` while
the mission loads and the scene steps run, then the test's title and what to check. Verdict keys
pressed before that are ignored. The keys:

| Key | Pad (hold View, then Menu, then) | Does |
|---|---|---|
| NumPad7 | A | PASS: next test |
| NumPad8 | B | FAIL: a mark, the note box, next test |
| NumPad9 | X | NOTE: a mark, the note box, stay on this test |
| NumPad5 | Y | SKIP: next test |
| NumPad6 | D-pad up | set this test's scene up again |
| Delete | D-pad left | back one test |
| NumPad . (held) | | hides the card |

The note box: type, Enter saves, Escape cancels (a FAIL stays, with no note; a NOTE is dropped;
the box's key line says which), Backspace deletes. On the pad: D-pad left and right pick a tag (`LOOKS WRONG`, `WRONG NUMBER`,
`CRASH / FREEZE`, `SOUND`, `NO NOTE`), A saves it. While the box is open the game gets no key and no
pad input. The card shows the pad's chords once the pad gave a verdict, and the keys again after a key.
After a list: a summary card (counts, the results file); any key goes on to the next list, and after
the last one the game leaves the mission for the menus and the keys are the game's again.

**What the game sees.** Only while a run is on, the window layer takes the six verdict keys and
NumPad . (the card's hide key) before the game sees them (and every key while the note box is open).
They work the same with Num Lock off: the window then sends a numpad key as the navigation key it
types (NumPad8 as Up), and the run takes it by its numpad scan code as the numpad key; the separate
arrow, Home, Page Up and Delete keys keep their meaning (Delete is BACK). A key bound in the
profile's `user.ini` to one of them does not fire during a run: our play profile binds
NumPad7/8/9 to test aids, and those bindings are idle until the run ends. No file of the profile
is edited; an `aid` step calls the mod's command by name (`SmartTargetCA.RunAid`) with no key
binding. With no TEST RUN none of this runs (`no_test_run_changes_nothing`). The card and the note
box are host panels: never in a screenshot or a mark (`the_card_is_not_in_the_evidence`).
The hide key is NumPad . rather than the spec's Minus: the Community Edition binds Minus to `irons`
and its R6MenuSong reads Minus raw. NumPad5 (SKIP) is read raw by the pack's Intel and wire-defusal
desktop tasks: during a run, cut wire 5 with the `5` key.

**Evidence and results.** FAIL and NOTE write a mark at the key press (`marks/NNNN/`, as F12,
taken before the note box opens). Each verdict appends one line to
`<player folder>/test-runs/results/<list id>.jsonl`, synced to disk before the next scene loads.
A FAIL is written at the key press, before its note box opens; the text typed in the box follows
as a second record of the same test, `verdict` `note`, naming the same mark (Escape or an empty
Enter writes nothing more), and it is not counted as a NOTE on the summary. A NOTE is written when
its box closes with Enter. The fields:
`list`, `test`, `rev`, `verdict` (`pass`, `fail`, `skip`, `note`), `note`, `mark` (the mark's
folder, fail and note), `session` (the session folder), `build`, `profile`, `time` (UTC,
`yyyymmdd-hhmmss`). A test that cannot run (a missing map or plan, a mission not in play within
120 s, an aid that fails) is recorded at once as `skip` with the reason as its note, and the card
shows `LIST ERROR` and the reason until a key, a pad chord or about 5 s of game time; then the next
test starts.

**Pending and reruns.** A test is done when its last pass, fail or skip at its current `rev` is a
pass (a note alone changes nothing). A rerun plays only what is not done; a crash or a closed
window loses no verdict (only a note still being typed), and the next run starts at the first test
not done. To have a tester
check a changed feature again, raise the test's `rev`.

**For tools.** Read the results file, then each fail's or note's `mark` folder (`shot.png`,
`log.txt`, `audio.wav`). During a run, `live.json` has `test_run` (`list`, `test`, `state`,
`records`, `finished`) and `events.jsonl` has `test_run_start` (a mission start, then `ok`),
`test_run_step`, `test_run_record` (each record as written), `test_run_summary` and
`test_run_list_done`.

## Game log

The engine writes `RavenShield.log` through a 4096-byte buffer (its `FArchiveFileWriter`: handle,
error device, position, count, then the buffer), flushed only when full or at close. A crash, a
host panic or a window closed on a busy game left up to 4 KB of the newest lines in guest memory,
so `game-log.txt` and the crash bundle's tail stopped at the last full buffer, mid-line. Now:

- win-api remembers the buffer address of each file's last `WriteFile`; `win_api::unflushed_writes`
  reads the bytes the writer holds there (checked: the handle 16 bytes before the buffer is the
  file's own, the count before it is at most 4096), and `win_api::flush_unflushed` writes them to
  the file and zeroes the count.
- `crash.txt` and the marks' `log.txt` read the file plus those bytes; at the end of every run
  (quit, error, panic) they are flushed into `overlay/system/RavenShield.log` before
  `game-log.txt` is copied, so every reader sees the true last line.
- A hard kill of the host process (SIGKILL, a host crash) still loses up to 4 KB.
- The cap is ours only past 16 MB (`GAME_LOG_KEEP`): the first 1 MB, a line saying how much was
  cut, then the end. The 100 KB cut seen in a crash was the buffer, not a cap.

## Equal-work check

Every speed-up has to show the game did the same work and gave the same output. Run each binary
on one scene (headless, `RS3_FIXED_FPS` so frame time does not depend on the binary's speed) with
four per-run records on:

- `RS3_PAWN_TRACE=<file>@<every>` (see `pawntrace.rs`): one line per pawn,
  `<frame> <name> loc x y z rot=(pitch,yaw,roll) phys n base <name> vel=(x,y,z) acc x y z col r h obj <addr>`
  (rotation is the raw `FRotator`, 65536 to a turn). The comparer leaves out `obj`, a guest address.
- `RS3_DRAW_HASH=<file>`: one line per `Present`, `<present count> <draws> <fnv64>`. The hash covers
  the frame's ordered draws and clears: primitive type, counts, FVF, stride, bound texture ids, render
  and stage state, pixel shader tokens, transforms, viewport, lighting, and the contents of the
  vertices and indices each draw reads (for cached draws, read back from guest memory). It hashes our
  own output, never game files. `RS3_DRAW_HASH_FRAME=<n>` also writes `<file>.detail`: one line per draw of
  Present `n` with a hash of each part (state, textures, transforms, lighting, viewport, vertices, indices,
  cached geometry), to find which part of which draw differs between two runs.
- `RS3_AUDIO_HASH=<file>`: one line per mixed block (a `render` of the audio engine, after the
  limiter), `<block> <frames> <fnv64>`.
- the exit `live.json` and the game log.

Keep each run as a session folder and compare two folders: list
what differs (first differing frame or block for the hashes), and print without comparing
`jit.blocks_run`, the exits and the `hle` counters other than `calls`/`checked`, which a lowering
legitimately moves. Compared: the pawn trace, both hashes, the game log (normalised as in
`tools/replay-compare.py`), every `hle.*.calls` and `.checked`, and `jit.faults`. Two runs of one binary
must compare equal; a difference between them is a nondeterminism bug to find, not a tolerance.

## Fixed frame delta (`RS3_FIXED_FPS`)

`RS3_SEED=<n>` (a non-zero u32) fixes the engine's random seed for a run that is not a replay (a replay's recorded seed wins); without it `appRandInit(rdtsc)` gives every run its own spawns and AI choices. Set it for any comparison.

`RS3_FIXED_FPS=<n>` (4 to 1000) hands the engine's `Tick` a delta of exactly 1/n s every frame,
whatever the frame cost (a replay's recorded `dt.txt` still wins, frame by frame). Game time per
frame then does not depend on the machine's speed, which is what an AI A/B needs: ECT and Tango
read `Level.TimeSeconds` and `DeltaTime`, so a faster or slower translator changes their behaviour
through frame times alone. The engine's own clamp is 0.25 s, so below 4 fps is refused. It is
separate from `fps_limit` (which only sleeps). Without the virtual clock below, not every guest clock follows it: `GetTickCount`,
`rdtsc` and `timeGetTime` read real time (the virtual clock is on whenever `RS3_FIXED_FPS` is set). On one test machine an Embassy hunt costs 100 to 300 ms of
CPU a frame, so a headless A/B at `RS3_FIXED_FPS=20` runs about 4000 frames for 200 s of game time.

With `RS3_FIXED_FPS` the guest's clock is virtual too: `GetTickCount`, `timeGetTime`, `rdtsc`, the
performance counter and the wall clock (a fixed date, 2026-01-01, plus virtual time). The rule:
- Frame k's base is the clock when the frame loop started (so the init phase, sleep jumps included,
  is not measured against the deltas) plus the deltas through frame k. The launcher sets it at the start
  of every frame, from the first.
- Within a frame every guest read (`rdtsc`, and the `QueryPerformanceCounter`, `GetTickCount`,
  `GetTickCount64` and `timeGetTime` thunks the guest calls) returns the clock and then advances it by
  1 ns, so a guest loop that spins on a clock sees time pass; 1 ns is one tick of the counter `rdtsc`
  reports (nanoseconds, so 1 GHz), so consecutive reads strictly increase, and a load frame's million
  reads cost a millisecond. Reads made by the host itself (the launcher, telemetry, timers, message
  times) do not advance it.
- Reads past base + dt - 1 ns are counted, not clamped: they still advance the clock (a spinning guest
  never hangs) and each adds to `live.json` `jit.virtual_clock_overrun`.
- A new frame's base the clock has already passed (reads or a sleep jump took it beyond) is not set
  back: the clock stays where it is and `jit.virtual_clock_behind` counts the miss. Both counters are
  compared between runs; in steady state they should stay 0.
- Guest `Sleep`/`WaitFor*` deadlines, thread wake-ups and multimedia timers run on this clock (a sleep
  with nothing else to run jumps it to the deadline).
`RS3_DEBUG_EXTRA_CLOCK_READS=<n>` is a test knob: n extra guest-style clock reads at the start of every
frame, to show a run's work does not depend on how many clock reads it makes.
Which guest thread runs in which frame then no longer depends on how fast the host is. In
a headless run the audio mixer steps with the frame delta too (`audio` is mixed frame by frame, not
against the host clock). Two runs of one binary with the same `RS3_SEED` and `RS3_FIXED_FPS` then do the
same work: the equal-work comparison found them equal over 3000 frames of `map-stand` and 1500 of Training,
down to `jit.blocks_run`. Without it (host clocks) two runs diverged by present 155 (a texture created a
frame apart), and with the seed alone the first pawn difference was at frame 187.

`live.json` `jit.mxcsr_repairs` counts the times the game thread's host MXCSR was found in another
mode (round toward zero, FTZ, DAZ) and put back at 0x1F80 on a guest entry; the inline SSE forms
need that state (`docs/re/sse-fast-mxcsr-users.md`). 0 is expected.

## Tracing file opens

`RS3_TRACE_OPEN=<text>` logs (`[open] path access disposition`) every guest file open whose
path contains the text, e.g. `RS3_TRACE_OPEN=.bik` shows which movies the game plays.

## Draw list

Every F12 mark has `draws.jsonl`: the last finished frame as JSON lines. The first line is a header
(`present` = the Present count it ended at, `draws`, `entries`); then, in call order, every
`viewport` change, `clear` (flags, colour, z, stencil, the clipped rectangles, the viewport) and
`draw`. A draw has `method`, `prim`, `count` (primitives), `fvf`, `stride`, `vertex_bytes`,
`index_count`, `rs` (the render states that differ from D3D's defaults, by name; the state key's
25 states), `stages` (each stage with a texture or a colour op: `texture` id, `COLOROP`...,
`TEXCOORDINDEX` (high word: the `D3DTSS_TCI_*` generation), `TEXTURETRANSFORMFLAGS` (`0x100` is
PROJECTED, the low byte the coordinate count), `ADDRESSU/V`, filters), `viewport` (incl. `min_z`,
`max_z`), `tfactor`, `alpha_ref`, `projection`, `texture_matrices` (stages that use one), `lights`
(kinds), `ps` (a pixel shader is bound), and either `sample_vertices_hex` (the first three vertices
of an uncached draw with a projected or generated coordinate) or `cached` (GPU-resident draw: vertex
and index buffer keys, `first_index`, `index_count`, `base_vertex`, the byte ranges read). One mark
within a frame or two of an artefact is enough to find its draw by state. Offscreen render-target
draws are not drawn and not listed. Recording copies each draw's numbers and state key (about 1 KB)
into buffers reused from frame to frame and allocates nothing once they have grown; the JSON is built
only at the mark. `RS3_DRAWLIST=0` turns the recording off.

The cached `DrawIndexedPrimitive` path widens a draw's declared vertex range to the indices it uses
(`index_range_fixes` in `live.json`). Each draw's smallest and largest index is scanned once and kept
per index buffer until the next `Lock` of that buffer (any lock, whatever its flags); with
`RS3_GEOCHECK=1` every kept span is also checked against a fresh scan, and a difference counts as a
geocheck mismatch (`[geocheck] index buffer ...` in the log). A draw from a dynamic index buffer (one
the game keeps locking) is not scanned on the cached path; the copying path widens it from the
indices it copies. Builds before 2026-12-01 scanned such a draw on both paths and counted it twice in
`index_range_fixes`.

## Replay

Two ways to replay `input.txt`.

**`rs3 play --script <session>/input.txt`** replays input only, on the current profile and
overlay. Events replay by frame number. The game reads real clocks, so it drifts from the
original: good for "click through these menus again", not for a repro.

**`rs3 play --replay <session>`** replays a whole recorded run from launch (build the session
with a build that records the files below; older sessions have no `replay.json` and are refused):

```
rs3 play --replay ~/.local/share/rs3/sessions/<yyyymmdd-hhmmss>-<pid> \
    --layers-dir ~/.local/share/rs3/mods --headless --renderer null --no-audio
```

What a session records for it, and what `--replay` does with it:

| Recorded | Replay |
|---|---|
| `replay.json`: the layers (folder names), mod keyword, game arguments, window size | The layers are found by name under `--layers-dir` (default `<data>/mods`); a missing one is named and the run refused. The window size is the recorded one. |
| `start-overlay/`: `Save/`, `Mods/` and `system/*.ini` of the overlay as it was at launch (files over 4 MB left out) | A fresh `.run/replay-overlay` is filled from it (never the player's overlay): the profile, the last map and mode the menus start from. |
| `input.txt`: every input event by frame, pad output included (the pad's outputs are ordinary key, button and mouse-delta events) | The script. The pad is off in a replay. |
| `dt.txt`: the delta each frame gave the engine's `Tick` | The engine is given the same deltas, not the replay's own frame times. This is the main thing that makes menus (cursor smoothing, double clicks) and movement behave as recorded at any replay speed. |
| `wall.txt`: the first wall-clock time the game read | The first read returns it, later reads advance in real time (dates and times the game logs and shows). |
| `seed.txt`: the seed of the engine's random numbers | `UEngine::Init` calls `appRandInit(rdtsc)`, so every run has its own terrorist spawns and AI choices. `crates/rs3-launch/src/seed.rs` puts a few guest instructions in front of Core.dll's `appRandInit` that note the first seed and, in a replay, substitute the recorded one (only on build 412's 6-byte `jmp [srand]`). This is what makes two replays of one session spawn the same terrorists. |

A session recorded before these files existed has no `replay.json`: the layers, mod and window are
rebuilt from its `start` event and `input.txt` header, there are no recorded deltas or wall clock
(the engine gets the replay's own frame times), and `--start-overlay <dir>` supplies the overlay
to start from (a copy of the profile's `overlays/<name>`: its state now, not at that launch).

The replay runs one frame past the last recorded input (or the recorded frame count, if longer;
`--frames N` overrides) and is itself a session, so it can be replayed too.

`tools/replay-compare.py <recorded-session> <replay-session>` says whether the replay reached
the same maps, how many leading log lines agree, and how the gameplay events (kills, the
smart-target orders and team positions) line up.

Determinism limits (a replay or a run without `RS3_FIXED_FPS`, which keep host clocks): input, frame deltas, the wall clock and the random seed are the same; the AI's
and the threads' timing, the guest's own millisecond and cycle clocks (`GetTickCount`, `rdtsc`),
file load times and the renderer are not. Measured on one test machine (Terrorist Hunt on a custom map,
two replays of one session, pawn traces every 20 frames, `tools/replay-compare.py`):
- both reach the same maps and the same mode, with the same menu path, command sequence and
  spawns;
- every pawn is in the same place (to 0.01 units) for the first ~400 frames after the terrorists
  spawn; after that a few pawns drift (10 of 320 samples more than one unit apart 400 to 600
  frames in, 20 at 600 to 1200, 48 at 1200 to 1400), and kills go to different killers. The
  first replay of a session recorded before `dt.txt`, whose deltas are estimated, reaches the
  same map but its kills differ from the start (same count by the end, different victims).

Recorded mouse positions are game-client coordinates, so a replay works at any window size.
The `# window WxH` header restores the recorded window size for windowed replays. The script
language (`crates/rs3-launch/src/script.rs`) keeps its hand-written lines; raw lines (`hmove`,
`delta`, `button`, `wheel`, `char`, `focus`, `close`, and `key` with a scan code) are what
recordings use.

## Native execution or the translator (`RS3_EXEC`)

`RS3_EXEC=native` runs the game's code directly on the processor, `jit` through the translator, and `auto` natively where
the machine allows it. Unset, `exec` in `settings.toml` decides: `safe` is `jit`, `auto` is `auto` on Linux and Windows x86-64 and `jit` elsewhere. A machine that refuses gets the translator, and the reason is in
the log (`[backend] native execution refused, the JIT runs the game: ...`) and in `live.json` as `exec.fallback_reason`;
`exec.backend` says what runs, and `last-run.json` keeps both for a run with a window (`exec`, `exec_reason`). `RS3_EXEC_REQUIRE=1` makes a refusal an error, for tests.

On Windows a run with `auto` (also when nothing is set) keeps a file `native-run-<process>-<time>.mark` in the data folder while it runs natively and
takes it away at its end, also after an error with a crash bundle. A file that is left behind means that the run ended
without a word (or was ended from outside): the next run uses the translator and says why. After the second time with
the same program and the same build of Windows it stays with the translator (`native-deaths.json`; a run that `exec = safe` puts in the translator clears it, and so does choosing Automatic again for Game speed mode in the launcher).
`RS3_NATIVE_MARKER=1` does the same on Linux, for tests. `RS3_EXEC=native` does not look at it.
`RS3_TEST_NATIVE_DEATH=<how>@<frame>` ends a native run on purpose at that frame: `esp` (a lost stack pointer: on Windows no
report is possible, only the marker tells) or `recursion` (a stack overflow, which leaves a crash bundle). On Windows the
bundle of a native run has a part `== native run ==`: the build of Windows, the FS repairs and the libraries with their addresses, without folders.

On Windows a run with a virtual clock (`RS3_FIXED_FPS`, or `RS3_NATIVE_TSC=virtual`; `RS3_NATIVE_TSC=real` turns it off) replaces the `rdtsc` instructions it finds in a loaded library by illegal ones and answers them from that clock (the log counts the places; `native/tsc.rs` names the limits). In play no `rdtsc` is replaced; `cpuid` is, unless `RS3_NATIVE_CPUID=real` (diagnostics only). Before the first library loads, native mode on Windows checks, in this order:

1. the processor (of the Intel and AMD kind, not an ARM one), whether programs may set the FS base, and the rules Windows set for the process;
2. that nothing else holds an address the stock game needs (`NEEDED` in `rs3-launch/src/backend.rs`); the reason names what
   the address is for and who holds it;
3. a small 32-bit function that computes, loses its FS base and divides by zero.

`tools/windows/run-native-tests.ps1` runs the native test programs on a Windows PC, and only while no game runs there.

## Starting a mission without the menus

Recorded clicks only follow the menus they were recorded in: another profile, mod or campaign
state moves the buttons and the run never leaves the menus. For scripted and A/B runs, start the
mission directly:

```
rs3 play --map Embassy --plan "(Classic) Embassy/Terrorist Hunt/00_OBSERVE_MS.pln" [--game-type hunt]
<frame> map <Map> [observer] [game <type>] [plan <file>]   # the same as a script step; observer = the Observer button's start
```

- `<Map>` is the map's package name (`Embassy`, `Training`, `penthouse`). The level must exist
  in the run's game, layers and mod (vanilla has no Embassy).
- The plan is a path, or a path under a tree's `Save/Plan` (overlay, then layers, then the game).
  It is copied to the overlay's `Save/Plan/Backup/Backup.pln` before boot. A plan whose header
  names another map is refused. Without one, the map's own plan is used: the first under the
  trees' `Save/Plan` whose header names the map, of the game type if one has it. The last
  `Backup.pln` is used only when named (`plan Backup/Backup.pln`): the game writes `Backup` as its
  map, so it may be another map's plan. Training lessons need none.
- `--game-type` (`game` in a script): a game class, or `hunt`, `mission`, `hostage`, `lonewolf`,
  `practice`, `training`, `story`; by default the plan's own game type. (`--game` is the game
  folder, so the option is `--game-type`.)
- It waits for the main menu (after a profile's mod switch), then runs the menus' own script
  functions from the host: the Custom Mission page's roster and planning load, the plan reload a
  retry does, and once the planning screen is up, the Go button (`LeaveForGame`, playing as the
  first team with operatives). The planning screen is on for about 30 frames.
- The console prints `[map] ...` per step, and the session gets `map_start` events (`frame`,
  `ok`, `what` or `error`). In the game log: `Game class is '<class>'`, `Level is Level
  <Map>.MyLevel`, then `R6Console CreateInGameMenus` when the mission starts.
- How 1.60 does it, and why a command-line `?Game=` does not work: `docs/re/mission-start-1.60.md`.

## Profiling

`rs3 play --cpu-profile [other flags]` runs the same command under `samply` with
`RS3_PERF_MAP=1`, so translated guest code is named by guest address. The profile lands in
`profiles/`; open it with `samply load <file>`.

It needs:
- `samply` on `PATH` or in the cargo bin folder (`$CARGO_HOME/bin`)
- `kernel.perf_event_paranoid` at 1 or lower (`echo 1 | sudo tee /proc/sys/kernel/perf_event_paranoid`, until reboot)

## glibc floor for Linux builds

Binaries built on a machine with a newer glibc must still run on older distributions (the floor
is glibc 2.43). glibc 2.44 added `GLIBC_2.44` versions of `cosh` and `sinh`; naga (via wgpu)
calls them, so a plain build on a newer system stopped loading on glibc 2.43 (`version 'GLIBC_2.44' not
found`).

- `crates/rs3-tools/build.rs` links with `--wrap=cosh,--wrap=sinh`, and
  `crates/rs3-tools/src/glibc_compat.rs` forwards the wrapped calls to the `GLIBC_2.2.5`
  versions (still shipped as compat symbols, same maths). This only applies to x86_64 Linux gnu.
- `tools/check-glibc.sh BINARY [MAX]` fails when BINARY needs a glibc newer than MAX (default
  2.43) and lists the offending symbols. Run it on every build you copy to another machine. If a new symbol appears, find the crate that calls it
  (`grep -rn` in `$CARGO_HOME/registry/src`; `CARGO_HOME` defaults to `$HOME/.cargo`) and pin it the same way, or avoid the call.

## Release archives

`.github/workflows/release.yml` builds the Linux and Windows downloads. A pushed tag `v*` makes a
draft pre-release; a manual run only keeps the files as artifacts. The tag must be `v` + the version
of `crates/rs3-tools`. The same steps by hand:

    cargo build --release --locked -p rs3-tools -p rs3-launcher --features steam-controller-bundled
    tools/release/package.sh linux-x64 v0.1.0-pre.1 target/release dist

`package.sh` allows glibc 2.35 at most, so a build from a newer system is refused; the workflow
builds in an `ubuntu:22.04` container. `RS3_MAX_GLIBC=2.39` lets a trial archive through.

For Windows (needs the mingw-w64 C and C++ compilers):

    export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
    cargo build --release --locked -p rs3-tools -p rs3-launcher --features steam-controller-bundled \
      --target x86_64-pc-windows-gnu
    tools/release/package.sh windows-x64 v0.1.0-pre.1 target/x86_64-pc-windows-gnu/release dist

Both programs go into the archive: the engine (`rs3`) and the launcher (`open-r63`), which starts the
`rs3` beside it. `package.sh` checks that `open-r63.exe` is a window program and `rs3.exe` a terminal one.

The compilers link parts of their runtime libraries into the program, so `package.sh` adds the notices
of those libraries. It reads them where Debian and Ubuntu keep them and fails when one is missing. On
another system, name the files yourself: `GCC_NOTICES` (GCC's copyright file, with the runtime library
exception; for Windows the default is `/usr/share/doc/gcc-mingw-w64-base/copyright`), `MINGW_NOTICES`
(Windows; the default is `/usr/share/doc/mingw-w64-x86-64-dev/copyright`), `LIBC_NOTICES` (Linux; the
default is `/usr/share/doc/libc6-dev/copyright`) and `COMMON_LICENSES` (the folder with the licence
texts they point to; the default is `/usr/share/common-licenses`).

`package.sh` also writes `SOURCES.txt`: the commit, the Rust version and the source packages of GCC,
glibc and mingw-w64, read from git, `rustc` and `dpkg-query`. Where it cannot read one, it stops and
names the variable to set; the top of the script lists them.

### Updates

`docs/releasing.md` has the steps of a release: the two keys, the signature, a bad release and the rehearsal of an
update. Only a program that the workflow builds for a tag updates itself: the workflow sets `OPEN_R63_RELEASE` to
the tag when it compiles. `open-r63 --version` says whether that is so, and how many keys it has.
`crates/rs3-launch/tests/self_update.rs` runs whole updates and ways back with made-up releases from a server on the same
machine. A server and a key of a test can be given only to a build with debug assertions (`OPEN_R63_TEST_SERVER`,
a port on this computer, and `OPEN_R63_TEST_KEY`, a public key). `package.sh` refuses such a build. No variable or setting
changes either one in a release.

Before the first tag is pushed, add a tag ruleset for `v*` in the repository settings that blocks
updates and deletions. The workflow compares the tag with the built commit only when it makes the
draft, so without the ruleset the tag could still move before the draft is published.

`package.sh` checks the tag against the source's version, but it does not run the programs, so it cannot
tell whether they have that version. The workflow's start checks do that. Do not publish an
archive built by hand: the program holds the folder paths of the machine that built it. Publish the
workflow's files.

`tools/third-party-licenses.py` collects the licence texts. When it fails for a new crate that ships
no licence file, add the project's own text as `tools/release/licenses/<crate>.txt`. A new SDL version needs a new
`sdl3-src-<version>-notices.txt` there: the notices that stand only in SDL's source files.

## Tracing sound and capturing movies

- `RS3_TRACE_DSOUND=1` logs every `CreateSoundBuffer` (id, flags, size, format) and `Play` (id,
  flags, voice place: 0x8 hardware, 0x10 software, 3D mode, EAX `Room`, `sends`: it feeds the reverb now, volume, position).
- `RS3_PRESENT_SHOTS=<dir>@<n>,<n>,...` saves `<dir>/present-<n>.png` after the n-th `Present`.
  Use it for the startup movies, which play inside one engine tick, so frame-based scripts and
  the `control` file cannot reach them.
- Movies: the startup logos and intro take about three minutes in the first engine tick. Real
  play shows them. Game tests (`PlayConfig` default) and `--headless` runs skip them (the game
  sees no `.bik` files); `RS3_MOVIES=1` turns them back on for a headless run, and
  `RS3_SKIP_MOVIES=1` skips them in a windowed run. `RS3_SKIP_MOVIES=startup` hides only the logos and the intro (`Videos\Logos.bik`, `Videos\int\*`), so the loading and briefing movies still play.

## Where the game thread's time goes (`RS3_SAMPLE`)

`RS3_SAMPLE=<frame>` samples the game thread's CPU time at 1 kHz from that frame to the end of
the run (no perf permissions needed). At exit the session gets `samples.txt`, `stacks.txt` and
`maps.txt`. Add `RS3_PERF_MAP=1` so translated blocks can be named (`/tmp/perf-<pid>.map`), then,
on the machine that ran the game:

    tools/samples-report.py <session> /tmp/perf-<pid>.map --top 30

It prints the cost groups (translated code; x86-jit runtime and helpers; d3d8; dsound; win-api;
libc; ...), the translated share per guest DLL, and the guest functions by self samples, named
`Dll!Class::Method+0xoff` from `data/exports-1.60.csv` (`tools/gen-exports.py` makes it from the
game's DLLs). Nearest-export naming credits a non-exported function to the export below it:
the report prints the largest offset seen per function, and a large one means "look closer".
`live.json` `jit.code` is `{host_bytes, guest_insns, blocks, forgotten}`: the host code Cranelift reported for each translated block, the guest instructions they came from, and the blocks. It is cumulative over every translation, not live code: it includes blocks translated again after the translations were forgotten (patches, `forget_translations*`) and pretranslated blocks, and a region block counts its spliced leaf copies again. `forgotten` is the translations dropped so far (`blocks - forgotten` is the cache's size), so a gate can tell re-translation from new code. Chain stubs, the enter loop and the shared exits are excluded. `hle.entries` is `{port: n}`, each port's host entries from guest code (its `calls`); the key is absent until a port reports, so read a missing key as 0.

`RS3_JIT_DUMP_COUNTS=<hex eip>[,<hex eip>...]` prints, on stderr, the host instruction count of those translated blocks per guest instruction and how many have no guest source location (counts only, no code; off by default).

`RS3_EXIT_STATS=1` adds block exits by kind to `live.json` (`jit.exits`). It also adds `jit.strings`: guest string-op helper calls and elements by op, size, REP form, direction and ECX bucket (`movs32_rep_ecx16-63:calls`), plus `path:*` totals (block copies, per-element iterations, compare skips). `RS3_STRING_INLINE=0` sends every `rep movs`/`rep stos` to the helper (short forward runs are an inline element loop otherwise).

## Shadow cost

What the pawn shadows cost, and the switches for finding out.

- `lap.py run ... --user-ini RainbowsShadowLevel=eEL_None --user-ini HostagesShadowLevel=eEL_None
  --user-ini TerrosShadowLevel=eEL_None` runs the scene with the shadow levels changed in the
  scratch overlay's `user.ini` (the player's file is not touched).
- `tools/shadow-diff.py SESSION_A SESSION_B FRAMES` subtracts two `RS3_SAMPLE` runs (shadows on,
  shadows off) per guest function, in samples (about milliseconds) per frame.
- `RS3_SHADOW_ABLATE=attach,bsp,actor,get` stubs out one projector native so a run shows what
  that piece costs inclusive of everything under it: `attach` = `AProjector::Attach`, `bsp` =
  `UModel::AttachProjector` (BSP receivers), `actor` = `AActor::AttachProjector` (static-mesh
  receivers), `get` = `UShadowBitmapMaterial::Get` (crashes the renderer: do not use). The
  shadows it removes stop drawing: diagnostic only.
- `RS3_HLE_SORT=0` keeps the original triangle sort (`hle/trisort.rs`); `RS3_HLE_SORT_FLIP=<frame>,...`
  switches it off after the first listed frame and on again after the next, for one run's
  same-scene comparisons (freeze the world with
  `slomo` and take the shots). `live.json` `hle.tri_sort` has
  `calls`, `original` (directed rounding), `records` sorted, and with `RS3_HLE_CHECK=1` `checked`
  and `mismatches`.
- `RS3_HLE_OCTREE=1` puts the zero-extent octree line-check walk on the host (`hle/octree.rs`);
  off by default, since it measured slower than the translated original on map-fight.
  `live.json` `hle.octree` has `calls` (line checks), `original` (directed rounding, a walk inside
  a walk), `should_trace` and `should_trace_host` (actors tested, and those whose class's
  `ShouldTrace` ran on the host), `prim_checks`, `hits`, with `RS3_HLE_CHECK=1` `checked` and
  `mismatches`, and `guest_should_trace`: the classes still called in the guest, as
  `{fn: "Module.dll+rva", calls}`, most first. Being opt-in, it takes no first-use
  verification: its gate is Engine's (and R6Engine's) header and the structural facts of the
  walk, the `ShouldTrace` it does on the host and each callee it does on the host (`IsOwnedBy`,
  the ray-box test, the child order and bounds). `RS3_HLE_CHECK=1` compares every line check.
- Host ports turn on only after their first-use verification (`hle/identity.rs`): with the
  module's header build 412's and the code's facts right, a port's first 1000 calls also run
  the translated original and compare everything the port affects (as `RS3_HLE_CHECK=1` does).
  All matched: the port turns on and its code's local fingerprint goes in
  `<data dir>/cache/hle-verified.json` (`{port: {module, rva, len, host, fingerprint, state}}`), so later
  launches with the same code skip the check. The fingerprint covers the function and every
  callee the host does itself (`_ftol` for the triangle sort, Core's `FPlane::PlaneDot` for the
  box and sphere checks, whose Core must be build 412's too); `host` is the port's host code
  version (`HOST_VERSION`), bumped whenever its host code changes, so either change checks
  again. A mismatch gives that call the original's result (the entry state put back, then the
  original runs), turns the port off, logs `[hle] <port>: differs from the original ...` and
  is stored with `state: "off"`, so later launches with the same code run the original from the
  start (`[hle] <port>: differed from the original on this machine before`). `RS3_HLE_VERIFIED=<file>`
  names another store (benches: `lap.py` makes a fresh data folder per run). `live.json`
  `hle_verify` is `{port: {state, matched, needed, why}}` (`state` is `verifying`, `on` or `off`);
  ports are `box_check`, `sphere_check`, `vector_ctor`, `tri_sort`, `skin`, `math.<fn>`
  (not the opt-in octree walk). While a port verifies, its `hle.*.checked` counts those calls.
- The JIT replaces calls to the CRT's `_ftol` by an inline truncation (`RS3_FTOL=0`: off). A
  copy is named when its module is mapped (`x86_jit::ftol`): the module's PE header is build
  412's (`data/pe-identity-1.60.csv`), the copy is at that module's RVA, and its decoded code
  has `_ftol`'s shape (aligned frame, `fistp m64` then `fild m64`, frame-only memory, no calls,
  `leave; ret` at 0x75 bytes). No byte of it is kept in the source. The game-code hooks
  (center optics, FOV weapon model, pick adjust, widescreen reticle, HUD name fit) are gated the
  same way, as are the crouch-test fix, the shadow ablation probe and the script reflector's
  `FName::GetEntry` (an unknown Core turns reflection off): header, then each site's decoded
  instructions. `tests/hle_identity.rs` (`no_game_byte_runs_in_any_source`) is a tripwire, not
  a proof: in `crates/*/{src,tests,examples}` and `build.rs` it flags runs of 8 or more `0xNN`
  literals (with or without `u8`/`_u8`) separated only by commas and blanks, string literals of
  16 or more hex digits, and byte-array `const`/`static` items of under 8 bytes each that add up
  to 8 or more in one file; comments are skipped, and files on its allow-list (our own stubs and
  public data, each with a reason) may hold exactly the listed number of hits. Bytes written
  any other way (decimal, built at run time) are not caught.
- `tools/pixel-diff.py A.png B.png` compares two screenshots (pixels that differ, by more than a
  threshold, largest difference, box).

## Files at the start

`[start]` lines in the log, `start_disk` events and `start_disk` in `live.json` say after frame 1 (the engine
is up) and frame 30 (the menu is up) how long the start took (`start_s`) and what it asked for: count (`n`) and
time (`ms`) by kind. `exists`, `facts` and `list` are questions to the disk (is it there; size, time and kind; what
is in a folder). `lookup` (a guest path to a file), `search` (`FindFirstFile`), `open`, `close`, `attributes`, `ini`
and `module_name` are the game's calls, with those questions in their time. On Windows a question opens a file and costs
30 to 100 times what it does on Linux.

While the game runs, what is in the game's folder and the mods' is read once a folder and kept
(`win-api/src/vfs/kept.rs`): a file added to or taken out of a mod shows at the next start. The player's own folder is
asked at every lookup, so a new file there shows at once. An open is the exception, kept or not: a file that was missing
when the game opened it for reading stays missing until the game changes a file. `RS3_VFS_KEEP=0` turns the keeping off, for comparing.

## Hitches

A frame over 50 ms is a `slow_frame` event (at most one a second). Its fields say which cause it
had: translating new guest code (`translate_ms`, `blocks`), building render pipelines
(`pipeline_ms`, and `pipeline_max_ms` for this frame's slowest one), making and uploading
textures (`tex_ms`), reading files (`file_read_ms`, `file_open_ms`). The phases say where the
rest went: `game_ms` (the engine tick), `timers_ms` (guest timer callbacks: the sound engine's
mixer), `threads_ms` (the game's worker threads), `audio_ms`, `present_ms`. `cpu_ms` is the game
thread's CPU time: far below `ms` means the thread was preempted or waited. `RS3_FRAME_TRACE=<file>` writes the same fields for every frame, one JSON line
each (benchmarks; `ms` is the frame's time without the limiter's wait, `cpu_ms` the game thread's CPU time).

Measured on one test machine (Training, walking and firing; headless wgpu): of 4.9 s spent in frames over
20 ms, 2.8 s is translation, 0.16 s textures, 0.02 s pipelines; the rest is the loading frame's
own work. A cold block costs 0.2 to 0.5 ms to translate, so a frame that reaches 300 new blocks
(a new weapon, a room, an AI state) takes 60 to 150 ms.

The fix is the translation list: at exit a run saves the entry address of every block it
translated, with a hash of the guest bytes the block came from, in `cache/jit-<hash>.txt`
(the hash is of the mod layer names). The next run translates those blocks a few milliseconds
a frame (`RS3_JIT_PRE_MS`, default 3; no slice on a frame over 12 ms) from the second frame on,
while the menus show. An entry whose bytes no longer hash the same is skipped and dropped, so a
patched or different build never runs stale code. `RS3_JIT_PRE=0` turns it off (translator only).
`live.json` `jit.pre` shows the list size, blocks translated early and stale entries (translator
only). Native execution translates nothing, so it neither reads nor writes the list: the log says
`[jit] translation list: not used, the game's code runs natively`, and `live.json` has no `jit.pre`.

The list starts with the shipped seed behind it (`data/jit-seed-1.60.gz`, embedded in the binary):
the blocks that scripted Embassy runs (the stand scene, a fight, a fight with deaths and
ragdolls) translated on build 412, so a first run, or a run whose list never saw a fight, also
translates fight code early. The seed carries no hash of anyone's game bytes (the repo holds none):
a header, one `mod name base size stamp` line per module the blocks sit in (the PE header's name,
load address, size and link time stamp, facts like the RVAs we commit), and one `entry ranges`
line per block. The player's own records come first; the seed's follow. A seed block is used only
when every module it touches is loaded with the same name, base, size and stamp (read from the
loaded PE header, compared each slice until it matches); another build, a moved module or a
different mod DLL skips the block, and a module that loads later makes it wait (the retries of the
list). Then the block's ranges are fingerprinted from the player's own loaded bytes (a range that is
not mapped skips it) and the block is translated from those bytes, which is right for whatever is
there. The fingerprint is the same FNV the player's list holds; the seed is checked and hashed on
the player's machine on every launch (about 2.5 MB of guest bytes, the log line `[jit]
pretranslated ...` gives the time), and nothing of it is saved to disk but the player's own list.
`RS3_JIT_SEED=0` turns the seed off, `RS3_JIT_SEED=<file.gz>` reads another one (the log line
`[jit] translation list: N blocks, M from the seed` says what was loaded; translator only). Rebuild the seed
with `tools/perf/jit-seed.sh BIN OUT.gz` (the runs save their lists, hashes included, and
`RS3_JIT_MODULES=<file>` writes the loaded modules, translator only; `jit-seed-merge.py` reads the lists only to drop
duplicates and never writes a hash); `tools/perf/warmjit-ab.py` also compares cold and seeded runs. `RS3_FRAME_TRACE` lines
now carry `pre_blocks` and `pre_ms` (cumulative list work; translator only): a frame's own
translation is its `blocks` / `translate_ms` minus the change in those.

## Controller menu mode

While a menu is up the pad stops being a game pad and becomes a mouse and keyboard for the menus
(`crates/rs3-pad/src/mapper/menu.rs`). The launcher reads the viewport's
`bShowWindowsMouse` flag every frame (`modstate::MenuProbe`); the pad sees it as `PadState::menu_up`.
Where to look:

- `live.json` `pad_menu`, and the events `menu_probe`, `menu_mode`, `menu_latch` (see the table of
  event kinds above).
- `RS3_MENU_SIGNAL=1` prints a `[menu]` line to stderr at each change of the raw flags and of the
  mode, and reads the signal even with no pad and no session (the logging run).
- Measured on one test machine (headless, 2026-11-28): the flag is up on the main menu, Options,
  Multiplayer, Custom Mission, the intel and gear screens, the plan dialogs, the planning map, the
  in-game ESC menu and the operative selector (key 7 held); it is down while a mission loads and in
  play. An ESC from play raises it the same frame; closing drops it at once. Not seen: the
  Training instruction widget (no lesson text appeared in the run).
- The game moves its pointer in pixels, and a mission's menus lie in the mission's picture. The pad's
  pointer (right stick, right pad) therefore goes by the lines the open menu is drawn on (`PadState::menu_lines`,
  420 pixels a second at 480 lines): it crosses the height of any picture in the same time. The mouse is as
  before.
- The operative selector is the one menu the pad opens itself (View held). The mapper ignores the
  flag while it holds that key, so the mode switch cannot let go of the key and close the selector;
  the pad stays in the game's layout there (stick moves the cursor, RT clicks).
- `RS3_PAD_SCRIPT=<file>` (or `PlayConfig::pad_script`) replaces the SDL reader with a scripted
  pad, for headless runs: `<frame> btn <name> down|up`, `<frame> stick l|r <x> <y>`,
  `<frame> trig l|r <v>`, `<frame> touch l|r <x> <y>|lift` (`rs3_pad::script`). The mapper, the
  menu signal and the host events are the real ones. `crates/rs3-launch/tests/game_menu_pad.rs`
  uses it.
- `RS3_PAD_TEST_MENU=false cargo test -p rs3-pad --lib` runs every mapper test with the menu flag
  known to be false (the check that menu mode changes nothing in the game).

## Memory, stalls and throttling (always on)

A hitch whose `ms` is far above `cpu_ms` waited instead of working. `devenv/hostmem.rs` records
what it can have waited on. Every source is optional: a missing one reads as zero (non-Linux
hosts; kernels without PSI show `host.psi.available: false`).

Per frame, read at its start and end (about 20 us): the game thread's `getrusage`, and the
system pressure-stall totals (`/proc/pressure/{memory,cpu,io}`, `some` lines; these are
system-wide, so another process's stall shows too). A `slow_frame` event carries the difference:

| Field | Meaning |
|---|---|
| `class` | `cpu`: the thread ran (CPU is at least 0.6 of the wall time). Else it waited, and: `fault` (major faults at least 4, or at least 1 with memory stall over a quarter of the wait: swap-in or paging a mapped file), `io` (our file reads plus the system IO stall over a quarter of the wait), else `blocked` (preemption, a lock, a sleep, a wait with no memory or disk cause). |
| `class_line` | One line with the numbers: `fault: 1690 ms wall, 222 cpu, waited 1468; 40 major faults, files 2 ms, stalls mem 1100 io 0 cpu 0 ms, 2 preempted`. |
| `minor_faults`, `major_faults` | The game thread's page faults during the frame. |
| `vol_switches`, `invol_switches` | Its context switches: it blocked (voluntary) or was preempted. |
| `psi_mem_ms`, `psi_io_ms`, `psi_cpu_ms` | System stall time during the frame. |
| `rss_mb`, `swap_mb` | The process's resident set and the part of it in swap (`VmRSS`, `VmSwap`), from the last once-a-second reading: the frame does not read files of its own, nor wait for a reading under way. |
| `throttle_events`, `throttle_policy`, `khz_min`, `khz_max` | From the same reading: the CPU thermal-throttle events in the second before it (`thermal_throttle/*_throttle_count`, summed over the CPUs), the ASUS `throttle_thermal_policy` (0 balanced, 1 turbo, 2 silent; absent elsewhere) and the lowest and highest CPU frequency then. |
| `guest_heap_zeroed_mb` | Bytes zeroed for the guest since the run began: new heap blocks and grown tails read as zero, as fresh Windows pages do (1.60's static-mesh batcher reads past `m_Batches`' count and needs it). `RS3_HEAP_ZERO=0` keeps old bytes. |

Once a second, `live.json` gets `mem` (`rss_mb`, `swap_mb`, `guest_heap_mb` and
`guest_heap_high_mb` from the guest's heap accounting, `guest_heap_zeroed_mb` (see the table),
`guest_virt_mb` from `VirtualAlloc`
reservations, `host_available_mb`, `host_swap_used_mb`, `major_faults_s`, `minor_faults_s`, and
`major_faults` since the run began) and `host` (`psi`: percent of the second some task stalled on
`mem`, `io`, `cpu`, plus `mem_avg10`; `throttle`: `events`, `events_s`, `ms_s` (time throttled
in the second, the longest of the CPUs), `policy`, `khz_min`, `khz_max`). The same numbers go to
`mem.csv`, one row a second, for plotting a leak or a swap-in against time. The F10 panel shows
a `mem:` line (RSS, swap, major faults/s, stalls, throttle events/s, top frequency) and the
class line of the last slow frame.

Reading it: a slow frame with `class` `fault` and a rising `swap_mb`/`host_swap_used_mb` is
swap-in (the machine is short of RAM: close other programs). `io` with high `file_read_ms` is
our own reads (a cold cache or a slow disk). `blocked` with `invol_switches` or `psi_cpu_ms`
high is competition for the CPU; with `throttle_events` rising and `khz_max` low, thermal
throttling. A leak shows as `guest_heap_mb` or `rss_mb` rising in `mem.csv` over a long run.

## Watching script state

The watcher reads named script properties of live objects and logs their changes. Use it when
a mod behaves differently in our engine and you need the script's conditions, not a guess from
reading its source. It is off unless asked for, and it never writes guest memory.

- Turn it on for a run with `RS3_WATCH="Class.prop,prop;Class2.prop"`, for example
  `RS3_WATCH="OpticsBase.bInZoom,bInPos,bRenderDotNow,bHandlingHideReticle;R6ModernHandlingActor.Compression,Lowering"`.
- During a run, write `watch <spec>` to the session's `control` file, for example
  `echo "watch PlayerController.bBehindView" > ~/.local/share/rs3/current/control`. The new
  spec replaces the old one. `watch off` stops the watcher.
- A class name also matches its subclasses, so a mod's subclass is watched too. Each object is
  labelled by its own class.
- `Default__Class.prop` watches a class's defaults (what `Class.default.prop` reads and
  writes in script), and those of its subclasses, each labelled `Default__<its class>`. Class
  defaults are not objects in the table: they are the class's `Defaults` array, found in the
  class object as the array whose size is the class's `PropertiesSize`. A subclass has its own
  copy, taken when it loaded, so a later write to a parent's default does not reach it.
  Example: `RS3_WATCH="Default__R6Terrorist.ControllerClass"`.

What it reports:

| Where | What |
|---|---|
| `events.jsonl` | `watch`: `frame`, `obj`, `class`, `prop`, `value`. One is written when a value is first read, one on each change, and one with `value: null` when the object goes away (destroyed, collected, or a level change). |
| `events.jsonl` | `watch_missing`: a class has no property of that name, or the property's type can't be read. It's written once per class and property. |
| `events.jsonl` | `watch_spec` when a spec is set. `warn` with `what: "watch"` when a spec doesn't parse, or when the game's layout isn't what the reader expects. A layout mismatch turns the watcher off for the run. |
| `live.json` | `watch.values`: `{"<obj>.<prop>": value}` for every live watched object. `watch.objects` is the number of objects watched, and `watch.scan_ms` is the cost of the last scan of the object table. |
| F10 overlay | One line per object: `<obj>: prop=value ...`, up to 12 lines. |

Values are text:
- bools read through their bit mask: `True` or `False`
- bytes, ints and floats: numbers
- names: the name
- object and class references: the object's name, or `None`
- strings: the string

Structs and arrays can't be read; a fixed array shows element 0.

The object table is rescanned once a second, and at once when a watched object goes away (a
level change frees the old objects). Before each read, the watcher checks that the object is
still the one it found: same table slot, class and name, and not destroyed or unreachable. For
an actor it also checks `bDeleteMe`, which `Destroy` sets before the memory is freed.
Layouts and the runtime check are in `docs/re/guest-reflection.md`.

## Feature log

After a session on a mod pack, which of its features did the player really use? A profile that names
a feature list gets a record of that: `"features": "ce-2.6"` in `<data>/mod-profiles/<name>.json`.
`RS3_FEATURES=0` turns it off for one run; without a list, or with it off, nothing is installed and
nothing is read. It never writes guest memory. "Seen" means used, not that it looked or worked right:
that is still for a person to say.

| Where | What |
|---|---|
| `features.json` | `version` (1; the first files had none). `features`: one entry per listed feature, in the list's order: `id`, `label`, `state` (`not_seen`, `seen`, `problem`), `count`, `first` (`frame`, `time` in seconds, `detail`). `missing`: each Windows function that a loaded DLL imports and nothing implements (`name`, `called`; a call ends the run). Written once a minute and at the end, also after an error. |
| `features/<id>.png` | The frame at the feature's first use, at most 640 pixels wide. At most one frame a second is read back, and features first seen within that second share the next one, so a picture can be up to a second late (more if the disk is slow). There is none before the first drawn frame, and a use in the run's last second may have none. |
| `events.jsonl` | `feature`: the first use or problem of each feature (`id`, `state`, `frame`, `time`, `detail`), or a call of a missing function (`missing` in place of `id`). `warn` with `what: "features"`: a list entry that was skipped and why, a listed property that a found class does not have (once per property), a controller hook that could not be installed (then no weapon or sight is seen), or the run's first failed picture. |
| `live.json` | `features`: `seen` and `listed`. |
| F10 overlay | `features <seen>/<listed>`. |

**`rs3 features [session...] [--json]`** prints the record as a table, problems first. A session is
its name in the player folder's `sessions/`, or a folder (a headless run's, say); with none, the
newest one.

- The states are seen, not seen and problem. A problem is a stand-in DLL, a package asked for and
  never opened, or a call of a missing function (which ended that run). Missing functions that were
  only linked are one count line; `--json` names them. The totals count called ones apart from the
  listed features.
- `tools/missing-imports.py <mod DLL>...` finds missing functions without a run: it prints
  `dll function` for each import of those DLLs that nothing hosts, checked against `rs3 host-exports`.
- `uses` is `-` for a package, whose `count` is file opens; the detail names the layer it came from.
- `first` is the time into the session. With several sessions it starts with the session's number
  in the lines above the table.
- Several sessions are joined by feature id: a problem beats seen, seen beats not seen, and counts
  add up. `first` and the detail are from the oldest session with the winning state. The output says
  when the sessions' lists differ.
- A session that ended in a crash is marked. One that is unknown, or whose `features.json` is not
  there, not readable or of an unknown format, gets a line on stderr and the others are still shown.
  The exit status is 1 only when nothing could be shown.
- `--json`: `sessions` (`name`, `crashed`, `error`), `lists_differ`, `features` (as in
  `features.json`, with `session` in `first`) and `missing` (`name`, `called`, and the `sessions`
  that called it).

A list is `<data>/features/<name>.toml`, where `<data>` is the data folder the profile came from (also
for a headless run, whose session goes to `.run/data`), else the copy built in (`data/features/`). It
holds `[[feature]]` tables, facts only:

```
[[feature]]
id = "rmr-aim"            # also the picture's name
label = "RMR sight"
signal = "sight"
classes = ["Opticsrmr"]
```

| `signal` | Its keys | Seen when |
|---|---|---|
| `fired` | `classes` | The player's weapon, of one of these classes, loses rounds. |
| `sight` | `classes`, `colour` (optional) | The player aims through a sight of one of these classes; with `colour = true`, the colour key changes its reticle colour (a change in the gear menu is none). |
| `package` | `file` (a file name with no folder) | The game opens the file; the detail names the layer. Asked for and never opened by the end is a problem. |
| `standin` | `dll` | The DLL is loaded; one of our own stand-ins is a problem. |
| `prop` | `class`, `prop`, `value`, `when = ["Prop", "value"]` or a list of such pairs (optional), `at_first_sight` (optional) | A property of a live object of the class (or a subclass) comes to the value, on an object where every `when` holds. With `at_first_sight = true` a value already there when the object is found counts too: for a property that only a use sets. |
| `log` | `starts` | A line of the game log starts with the text. |

Class names have no package. A bad entry is skipped and the rest kept.

What a picture costs: one copy of the frame (about 8 MB at 1920x1080), which the game never waits for.
It is collected at a later present and dropped if it takes over 2 s. Measured on the pack at 1920x1080,
five runs with the log and five without: the frame with the picture and the three after it took 0.1 to
0.8 ms more (median), within the spread of the runs without the log.

Limits:
- `count` for a package is how often the file was opened, not how often its content was used.
- An object is known only from the scan after it appears: up to 10 s, or 2 s while the level has no
  pawns. A value it reached before that is a use only with `at_first_sight`, and an object that lives
  shorter can be missed: online, the pack makes one object per takedown (about 4 s).
- A canted dot beside an ACOG has the red dots' colour setting: changing it is not counted, neither for
  the ACOG nor for the dot. Other sight classes than the pack's own have no colour setting we know.
- A shot in the same frame as the end of a reload is not seen.
- A stand-in that the pack loads only in some set-ups (its HD menu needs a screen 900 pixels high) is
  "not seen" in the others.
- The game writes its log 4 KB at a time, so a `log` feature's frame, time and picture can be well
  after the line. The lines still held at a crash are counted.
- Weapons and sights count for the operative the player controls, not for the rest of the team.

## The original HUD

`"original_hud": true` in `<data>/mod-profiles/<name>.json` (the switch on the launcher's Mods page; a missing key
means no) makes the file lookup take the game folder's `textures/R6HUD.utx` ahead of the layers' (`Vfs::with_game_first`).
The overlay's copy still wins, and a layer's is used when the game folder has none. Every other file is looked
up as before. The `start` event and `replay.json` have the choice as `original_hud`, so a replay plays with it too, and the
run's output says `launch: original HUD: ...` when it is on. See `crates/rs3-launch/src/original_hud.rs`.

## Hidden gadget descriptions

A profile can list weapon attachment descriptions the gear and planning menus must not offer
(`hidden_gadgets` in `<data>/mod-profiles/<name>.json`, class names with or without the package;
the pack's main mod profile hides `optics20_d.LegacyDescHolo` and `LegacyDescHoloS`, the pack's Eotech
2018, whose glass sits off the view axis on the MP5SD5 in the original game too). `RS3_HIDE_GADGETS`
(comma separated; empty turns it off) replaces the profile's list for one run. See
`crates/rs3-launch/src/gadget_hide.rs`.

- The gear menu lists each entry of the weapon description's `m_MyGadgets`. About 20 times a second the
  launcher takes the named classes out of every `R6PrimaryWeaponDescription` and
  `R6SecondaryWeaponDescription` list and out of the optics catalog's `PrimaryOptics` source list (so
  its next patch does not put them back). Nothing else in a list changes.
- A saved plan or loadout that names a hidden gadget loads: the menu's lookup
  (`R6DescriptionManager.GetPrimaryWeaponGadgetDesc`) returns the `None` gadget when the weapon's list
  has no such name, so the operative shows no attachment until one is picked.
- Limit: the catalog patches a secondary weapon in the same script call that builds its list, so a
  secondary's list can show a hidden description for one look (not seen in the test).
- `events.jsonl`: `gadget_hide` (once, when a hidden class is loaded: `hidden`, `loaded`,
  `not_loaded_yet`, `weapon_lists`) and `gadget_hidden` (each time entries were taken out: `removed`,
  `weapons`, `first_weapons`, `from_catalog_source`). The start line is `launch: hiding gadget
  descriptions [...]`.
- Test: `game_gadget_hide` (the MP5SD5's list from the main menu, shown against hidden).

## Engine stats (`GStats`)

The engine keeps its own per-frame counters, the ones its `STAT` display shows: frame, render,
script and actor-tick times, physics, collision, Karma, meshes, particles, BSP and terrain
triangles, net traffic. The host reads them after each frame. Use them to see which subsystem a
frame's time goes to in the engine's own terms; the sampler names only native functions.

- Turn them on for a run with `RS3_STATS=1`, or during a run with
  `echo "stats on" > ~/.local/share/rs3/current/control` (`stats off` stops them).
- The engine's own display works too: `stat game` and `stat render` in the game console (checked). Engine.dll also has the keywords `ANIM`, `AUDIO`, `COLLISION`, `HARDWARE`,
  `MATINEE`, `SHOWALL`, `NONE`, `DEFAULT` and `GRAPH`; they aren't checked yet.
  From a script: `<frame> console stat game`. During a run:
  `echo "console stat game" > ~/.local/share/rs3/current/control` types it into the console from
  the next frame.

What it reports:

| Where | What |
|---|---|
| `stats.jsonl` | One line a second: `t`, `frame`, `frames` (frames sampled), `mean` and `max` (`{"<label>": value}`), and `ms` (the labels that are times). A label is the engine's section and description, for example `Frame Frame`, `Game Script`, `Game Actor`, `Karma Dynamics`, `BSP Triangles`. Times are milliseconds per frame; the rest are counts per frame. Two stats with one label are told apart: a call count and its time (`Hardware DrawPrimitive`) as `<label>` and `<label> ms`, in and out counts (`Net Packets`) by ` #2`. `seconds_per_cycle` is the guest's `GSecondsPerCycle`. |
| `live.json` | `stats`: the last second's line. |
| `events.jsonl` | `warn` with `what: "stats"` when `GStats` isn't laid out as expected. The reader is then off for the run. |
| F10 overlay | `stats ms: frame .. script .. actor ..`, then the other times, largest first (12 lines). |

`Frame Frame` is the whole main-loop iteration, `Game Script` the time inside script entered
from native code (`GScriptCycles`), and `Game Actor` the actor ticks. The main loop clears the
stats at the start of each frame and stores the frame and script times at its end, as the
original executable does; our engine did neither before (the stats summed over the run). The
layout, the clear point and the units are in `docs/re/fstats-1.60.md`.

## Profiling script (`RS3_SCRIPT_PROF`)

The script profiler counts UnrealScript function calls and estimates their time, by function,
class, package and mod layer. Use it to find which mod, class or function spends a frame's
script time. It is off unless asked for. When it's off, its only cost is one branch per frame.

- Turn it on for a run with `RS3_SCRIPT_PROF=1`. During a run, write
  `echo "prof on" > ~/.local/share/rs3/current/control`, and `prof off` to stop it
  (`scriptprof on|off` works too).
- **Counts.** While it's on, two call-outs sit on `Core.dll`'s script call path:
  - `UObject::CallFunction`: every call from bytecode, script or native;
  - `ProcessEvent`'s call of the function: every event native code sends that actually runs.
  - Natives that bytecode calls by opcode (most math, `Trace`, `Spawn`...) aren't counted.
  - Each call costs two host entries, the call and its return: about 26 ns, measured in
    `tests/script_prof_cost.rs`. That's about 0.04 ms a frame at Embassy's 1,500 calls a frame.
- **Time.** It comes from the 1 kHz game-thread CPU sampler (started for the run if `RS3_SAMPLE`
  didn't start it). Each sample counts for the innermost script function running, and is 1 ms
  of CPU.
  - A function's samples include the natives it calls by opcode.
  - Latent state code (`ProcessState`) outside any function counts as outside script.
- **Names.** The `UFunction` pointers are named once a second as `Package.Class.Function`, or
  `Package.Class.State.Function` for a state's function.
- **Mod layers.** A package's mod layer comes from the file the game opened for it:
  - `Mods\<x>\...` gives `<x>`;
  - the stock game folder gives `game`;
  - a profile layer that replaces a stock file gives the layer's name;
  - the overlay gives `overlay`;
  - `?` means no file open was seen.
- **Levels.** A level change starts a new section, and the counts of the second it happened in
  are dropped. Those counts can hold functions the old level freed.
- The call path, the hook bytes and the gaps are in `docs/re/script-call-path-1.60.md`.

What it reports:

| Where | What |
|---|---|
| `script-prof.txt` | At exit, one section per level: calls and calls per frame, samples in and outside script, and `Game Script` (`GScriptCycles`) ms per frame to check the sampled script time against. Then the top 200 functions, classes, packages and mods by calls, and the top 200 functions and classes by samples (time). Each row has calls, calls per frame, samples and ms per frame. The header has the call-outs' totals: calls, the deepest shadow stack, frames unwound without their own return (a guest exception), calls too deep to follow, and returns found only on another guest thread's shadow stack (thread mismatches; should be 0). |
| `live.json` | `script`: `on`, `level`, `calls_per_s`, `samples_per_s`, `top` (the last second's 10 functions with the most calls: `fn`, `calls`, `samples`), and the call-out totals `calls`, `deepest`, `unwound`, `untracked`, `mismatches`. |
| `events.jsonl` | `script_prof` (`on`: true or false) when it's turned on or off. `warn` with `what: "script_prof"` when `Core.dll` isn't build 412 (no call-outs), when the reflection layout doesn't check out, or when a script return matched only another guest thread's shadow stack (the profiler then turns off; the run goes on). |
| F10 overlay | `script: <calls>/s, <samples>/s (<level>)`, then the last second's top functions: calls, samples, name. |

## What the engine's own commands do here

The 1.60 dev commands (`stat`, `show*`, `kdraw`, `demorec`, `obj`, `get`/`set`, ...), which work
under our engine, and the perf the translation loses, are in `docs/ue-gap.md`.

## Game log (always on)

The guest writes its own log (`*.log`) through `WriteFile`. `win-api` passes those bytes to a
hook the launcher installs (`win_api::log_tap`), and `devenv/logtap.rs` scans them: a line split
across two writes is joined, NULs are dropped. The cost is one scan of bytes the game already
wrote. A script that logs a warning every tick costs a string build and a file write each time,
so a rising count is a hint to look at the source it names.

| Where | What |
|---|---|
| `live.json` | `log`: `lines`, `warnings` (`ScriptWarning:` lines) and `accessed_none` over the last second, `top` (up to 5 `{fn, n}`: the script functions the warnings name, from `(Function Pkg.Class.Func:offset)`), and `total` (lines since the run began; each run starts from 0). |
| `events.jsonl` | Each `slow_frame` has `log_lines` (lines written during that frame) and `slow_frames_1s`. |
| F10 overlay | `log/s: <lines> lines  <warn> warn  <none> none`, then the source with the most warnings. |

## Pawns alive (always on, with a session)

Once a second the host counts the `R6Terrorist`, `R6Rainbow` and `R6Hostage` pawns of the level
the player at this machine is in (its viewport's controller's level, not that of a network connection; not
those of an old map that is still in memory; all of them while that level is not known)
(a mod's subclass counts as its base) by `Pawn.m_eHealth`: healthy, wounded, incapacitated, dead.
`alive` is healthy plus wounded: the pawns whose AI still runs. A destroyed pawn leaves the count.
It is read-only on the guest and cheap: the object table is scanned for the classes every 10 s
(every 2 s while none are known, as in the menus), 2,048 slots a frame so no frame carries all of it
(`scan_ms` is the whole scan's cost, `scan_part_ms` its longest frame's; a change of level is
scanned at once), and between scans one health byte per known pawn is read.

| Where | What |
|---|---|
| `events.jsonl` | `pawns`: `frame`, `terrorists`/`rainbow`/`hostages` each `{alive, wounded, incapacitated, dead, total}`, `scan_ms`, `scan_part_ms`. Written once a second while any pawn exists. |
| `live.json` | `pawns`: the same counts without `frame`, `scan_ms` and `scan_part_ms`. |
| F10 overlay | `pawns: terrorists <alive>/<total>  rainbow <alive>/<total>`. |

## Object census (always on, with a session)

A map that is still in the guest's object table after the next one loaded is a leak: its
actors, meshes and textures stay, the heap and the process grow, and the game slows as the table
grows. The host counts the whole table by class and lists the `Level` objects:

| Where | What |
|---|---|
| `events.jsonl` | `objects`: `frame`, `reason` (`periodic`, or `level_change` once the table has settled after the engine announced a level change), `slots`, `objects`, `actors` (objects whose class derives from `Actor`), `unreachable` (marked by the last collection, not purged yet), `levels` (every `Level` object as `Outer.Name`) and `level_count`, `guest_heap_mb`, `by_class` (the 25 biggest `{class, count}`), `scan_ms`, `scan_part_ms`. The count takes 2,048 slots a frame (`scan_part_ms` is its longest frame's cost, `scan_ms` all of it); a collection meanwhile starts it again, and `frame` is the one it ended in. |
| `live.json` | `objects`: the last of those. |
| `RavenShield.log` | The game's own `Garbage: objects: <before>-><after>; refs: <n>` after each collection: the `after` of successive map changes is the same leak seen from the engine. |

Read it as: in a mission `level_count` is 2 (the running map and the menus' `Entry`) and in the
menus 1 or 2: `UGameEngine::LoadMap` skips its collection on the way to `Entry`, so the map just
left is still in the table there, held or not. `exec obj garbage` in the menus tells which: only
`Entry` may be left. More than that is a retained map; `actors` and the pawn counts climb with it.
A load is counted after two collections (`LoadMap`'s and the mission start's; a start that reloads a plan
has one more between them) since the engine announced the change, or after 30 s. They are counted as they
run (`live.json` `static_batch.collections`), not from the game log, which reaches the host in blocks.
The count is a single pass over the table (a few ms per 100k objects) once a minute and after
each level change. `live.json` `interactions` has `level_changes` (announced by the engine) and
`notified` (see Mod interactions below).

### A body whose physics fails (`RS3_BODY_KEEP`, `bodykeep.rs`)

1.60 destroys a dead man whose body physics breaks. When it is the player's own, his team is empty from then on
and he can take over nobody. The launcher keeps such a body where it is. `live.json` `bodies_kept` counts them;
`RS3_BODY_KEEP=0` keeps 1.60's behaviour; the launch prints `[body-keep]`. See `docs/re/body-sim-error.md`.

### Asking the guest what still holds a map (control file `exec`)

`exec <command>` in the session's `control` file runs `UObject::StaticExec` in the guest with the
game log as output, like the console's `OBJ` commands but without a console (which cannot be typed
in planning or the menus). It writes an `exec` event (`text`, `result` 1 = handled, `error`).
`exec obj refs class=Level name=MyLevel` prints `Referencers of ...` and a
`Shortest reachability from root to ...` chain (root, then each object that keeps the next alive)
for the first object of that class and name; `exec obj list class=<class>` lists the objects with
their full names (`Embassy.R6MP1TMilitant11`), so a pawn of the old map can be named. Name an
object by its short name; a dotted name resolves to the first object with that last part.

### Mod interactions and level changes (`RS3_NOTIFY_INTERACTIONS`)

1.60 tells only the console about a level change; every mod `Interaction`'s `NotifyLevelChange`
handler is dead code, so each interaction keeps the actors of the map it was built for and the
map stays in memory after every mission (details in `crates/rs3-launch/src/interactions.rs`;
found with `exec obj refs`, which printed `GameEngine > Level (current) > R6PlanningCtrl >
WindowsViewport > WireDefusalPanel > WireDefusalActor (old map) > Level (old map)`). The launcher
patches the `UGameEngine::NotifyLevelChange` vtable slot: one pass over the object table finds the
interactions and the menu pages (below), the engine's function runs, then `NotifyLevelChange` is
called on every non-console `Interaction` that is still alive.
`RS3_NOTIFY_INTERACTIONS=0` keeps 1.60's behaviour (the hook still counts the level changes).
`live.json` `interactions`: `level_changes`, `notified`, `scan_ms` (that pass, at the last change).

### A menu page that keeps the old map

The menus' root window is built while the mission's map still runs. OpenRVS's server list page
(`OpenMultiPlayerWidget`, or a pack's subclass) spawns its `OpenServerList` actor in that level and keeps
it in `OS`, so the map lived as long as the page: through the collections of the next load
(`GameEngine > R6GameManager > AdvancedConsole > MMCoopRoot > MMReadyBrowser > OpenServerList (old map) >
Level (old map)`). With the Community Edition 2.6 the page went only after the last of them, and the old
map stayed for the whole next mission. The level-change hook now empties `OS` (the page checks it before
use). The engine announces a change while the old level still runs, so an actor of the running level goes
too; only one in `Entry`, which is never unloaded, stays (the page of the game's start). `RS3_NOTIFY_INTERACTIONS=0` turns this off too. `obj refs` in the mission says `(Object is not
currently rooted)` for such a map: ask on the planning screen, and for an object only the old map has.

### A scripted mission chain

A script can run missions back to back: `<frame> map ...` more than once, with
`<frame> leave [step]` between them (`R6Console.LeaveR6Game`, default step 5, the custom
mission menu: the cleanup the game does between missions, which a console `open <map>` skips and
which leaves `R6ServerInfo.m_GameInfo` and the planning nodes pointing at the old map). Step 0 goes
to the main menu, step 4 to the planning screen of the same map. Step 3, the multiplayer menu, is the
game's way out of a multiplayer game: it keeps the plan, and after a retried mission the next `map`
crashed on the old map's waypoints (`UR6PlanningInfo::execDeletePoint`). Leave
about 1200 frames for the menus. A chained `map` without `plan` takes the map's own plan, not
the last one: a plan with waypoints made for another map ended in a guest crash at the start
(`eip 0x00550065` in `FLevelSceneNode::Render`: `Viewport.Actor` is the destroyed planning
controller; seen with the Embassy observe plan followed by Penthouse or Garage, 8 of 8 runs, hook
on and off; Embassy then Embassy, and stock plans, ran clean). See `docs/re/mission-start-1.60.md`.
`crash.txt` has a `== cpu at the end ==` section (registers and stack at the fault, the objects
among them with class, flags and vtable) and the interactions told of the last level change. `tests/game_mission_leak.rs` runs four missions this way and
asserts that after each level change only `Entry` and the running map are in the object table, and only
`Entry` after a collection in the menus; a second chain has a retry and the server list page.

### Stuck operators (`rainbow_stuck`)

The once-a-second pawn scan also watches each Rainbow AI operator: when its controller is in a
moving, following or room-clearing state (`FollowLeader`, `TeamMoveTo`, `RoomEntry`,
`LeadRoomEntry`, `PerformAction`, `FindPathToTarget`, `Patrol`... or a state name that hints at
movement; holding states do not count) and the pawn has not left a 50 uu circle for 4 s, one
`rainbow_stuck` event is written (at most one per operator every 30 s, 8 a second). Fields:
`pawn`, `class`, `pos`, `controller`, `controller_class`, `state`, `movement_mode`, `move_target`
(+ `move_target_pos`), `destination`, `stuck_s`; `door` = the nearest `R6IORotatingDoor`
(`name`, `distance`, `state` open/closed/opening/closing, `locked`); `nearest_operator` (`name`,
`distance`: body-blocking shows as a small distance); `last_bump` (`by`, `by_operator`,
`seconds_ago`, from the AI controller's `m_BumpedBy` and `m_fLastBump`); `potential_action` (the
pawn's `m_potentialActionActor`: 1.60's `ApproachLadder` steps onto a ladder only when it is the
ladder's volume, so a member stuck at a ladder end with another value, or `null`, is waiting for it);
`ectfix` (for the ECT patch's controller only: `enabled`, `door_trace`, `path_retry`, `ladder_top`,
`stuck_s` and `path_failures` = its follower-watch counters, `wait_idle_s` = its WaitForTeam idle
clock). The patch's ladder-top fix logs `[ECTFix] ladder top: potential climb restored on <pawn> at
<location> was <old potential action> ladder <top node>` each time it gives a member the climb back. Compare against a
stock-ECT run (`bEnabled=False` in `ECTFix.ini`, or the layer removed) to see whether the patch is involved.

### Team trace (`team_trace`)

For a team that jams in a doorway (the "fatal funnel") `rainbow_stuck` comes too late and says
nothing about the others. With `RS3_TEAM_TRACE=1` in the environment, or `echo "team trace on" >
~/.local/share/rs3/current/control` while a mission runs (`team trace off` stops it), the pawn scan
writes one `team_trace` event per Rainbow operator each second. Off, it costs one flag test per
scan; on, it is about 30 small guest reads per operator (the level's doors are read every 10 s).
Fields: everything `rainbow_stuck` has (`pawn`, `pos`, `state`, `destination`, `move_target`,
`door` = nearest door, `nearest_operator`, `last_bump`, `ectfix`...), plus `pace` (the operator it
follows, `m_PaceMember`: `name`, `pos`, `distance`; a follower's slot is that member's place minus
the formation distance), `door_frame` (the door whose plane segment is nearest: `door`, flat `distance`
from the segment through the door's position along its width (the doorway nodes
`m_DoorActorA`/`B` give width and direction), `inside` = within 48 uu of it and within 100 uu in height) and `level_time` (the game's clock, for the game log). `team_trace_set` marks
a switch from the control file.

### Rainbow hits (`rainbow_hit`)

The same scan compares each Rainbow pawn's `m_eHealth` with the previous second's. A worse value
(healthy to wounded, wounded to incapacitated or dead) is one `rainbow_hit` event in `events.jsonl`,
so a night's `events.jsonl` says who went down, where, in which AI state and to whom. The first
look at a pawn is only its baseline, and a pawn healing is not an event. Fields (a field the game
or mod's pawn does not have is `null`):

| Field | Meaning |
|---|---|
| `frame` | the frame of the scan that saw it |
| `pawn`, `class` | the pawn's object name (`ECTMediumPawn7`) and class |
| `team` | `Pawn.m_iTeam` |
| `health_before`, `health_after` | `Healthy`, `Wounded`, `Incapacitated`, `Dead` |
| `stance` | `standing`, `crouched`, `prone` |
| `pos` | `Location` as `[x, y, z]` |
| `controller`, `state` | the pawn's controller and its `GetStateName` (the AI state: `FollowLeader`, `TeamMoveTo`...) |
| `last_hit_part` | `R6Pawn.m_eLastHitPart` (the body-part enum) |
| `instigator` | `name`, `class`, `distance` (units), `visible`, `source`; see below |
| `prior` | the pawn's `controller`, `state`, `instigator` and `pos` at the last scan it was still up (healthy or wounded); present when the pawn was seen up before |
| `team_state` | the controller's `m_TeamManager`: `leader_is_player`, `movement_mode` (`EMovementMode`: 0 Assault, 1 Infiltrate...), `movement_speed`, `team_state` (`eTeamState`), `plan_action` |

The engine records who hurt a pawn only for the kill (`R6Pawn.m_KilledBy`). So `instigator` is the
killer when the pawn died of it (`source` `killed_by`), otherwise the controller's `Enemy`
(`source` `enemy`; `R6RainbowAI.IsBeingAttacked` sets it from the attacker when it had none), which
is the shooter unless a second opponent hit the pawn. `visible` is for `enemy` only: the
controller's `LastSeenTime` is within a second of the level clock. For a killer (`killed_by`) it is the team's: `true` when a surviving operator whose `Enemy` is the killer saw it within the last second, `false` when every surviving operator with the fields is engaged with someone else or saw it longer ago, `null` when no survivor could be read (a wipe). Limits:
health has four values, so a hit that changes none (armour) shows nothing, and the scan is once a
second, so two hits inside a second are one event with the state of the end of it.

A pawn that goes down usually has no controller enemy left when the scan sees it (the controller
is `Dead`: our Embassy session recorded `instigator: null` on all three casualties). So
each scan also keeps, for every Rainbow pawn still up, the same description, and a hit carries it
as `prior`. When the guest no longer knows an instigator, the one from `prior` stands in for it
with `source` `prior_enemy` (`visible` null): the opponent the pawn was engaging up to a second
earlier. With the ECT patch (`ECTFixAI`, `bHitLog`, on by default) every hit on an operator also
logs `[ECTFix] hit <victim> by <instigator> class <class> kill <n> stun <n> part <n> dist <uu> state <state> t <level
seconds>` (`part` is `m_eLastHitPart`, 0 the head; `dist` the shooter's distance; at most one a second per operator, or per `fHitLogGap` seconds, 0 logs every hit); the session turns it into an `ect_fix` event, so
the shooter and the kill and stun results (the damage table's outcome: `Actor.eKillResult`,
`eStunResult`) can be read off the line nearest the `rainbow_hit` in time. When a team's leader goes down (the player's pawn included) and for `fSquadWindow` (10) seconds after, each living AI member logs once a second `[ECTFix] squad <pawn> state <AI state> enemy <Enemy> killer <killer> los <yes/no> cansee <yes/no> fire <bFire> clip <rounds in the magazine> mode <movement mode> since <s>`, after one `[ECTFix] squad leader down <pawn> killer <pawn>` line (`bSquadLog`); they arrive as `ect_fix` events. `los`/`cansee` are `LineOfSightTo` and `CanSee` of the killer from that member, `fire` is 1 while it is shooting, and a falling `clip` is shots fired. Logging only.
The same patch logs
`[ECTFix] path-begin <pawn>` and `[ECTFix] path-end <pawn> found <bool> t <level seconds>` around
each follower `FindPathToward` (`bPathLog`); the session pairs them into an `ect_path` event whose
`host_ms` is the host time the native search took (it includes one log write), to settle whether
the isolated 130 to 160 ms CPU frames of the Embassy session were pathfinding. Searches are
staggered: one per frame in the level, by pawn.

Sample (the test run: Training's operative made wounded, no opponent set, so `instigator` is null):

```
{"t":163.64,"kind":"rainbow_hit","frame":1749,"pawn":"R6RainbowLight2","class":"R6RainbowLight","team":2,"health_before":"Healthy","health_after":"Wounded","stance":"crouched","pos":[2504.1,-1831.7,-126.3],"controller":"R6RainbowAI0","state":"FollowLeader","last_hit_part":0,"instigator":null,"team_state":{"leader_is_player":true,"movement_mode":0,"movement_speed":1,"plan_action":0,"team_state":4}}
```

`crates/rs3-launch/tests/game_rainbow_hit.rs` runs it in Training with the console's `set`.

### Casualty baseline (`rainbow_death`, `first_contact`)

`rainbow_hit` looks once a second and finds a dead pawn's controller already gone, so it cannot say
how long an operator had its killer as `Enemy`, or who saw whom first. `devenv/casualty.rs` looks at
every Rainbow and terrorist pawn at most every 100 ms (every frame in a headless run) and keeps what
each was doing while it was up. Read-only on the guest; the cost is about a hundred small reads a look
(`pawns.scan_ms` is the once-a-second scan, not this).

**Switch.** `RS3_CASUALTY=0` turns both events off, `RS3_CASUALTY=1` on; unset, they are on for a
headless run (tests, scripted runs) and off for a player's window.

**What counts.** *Sight*: the controller's `Enemy` is the other pawn and its `LastSeenTime` is within 0.6 s
of the level clock (the sight time is the `LastSeenTime`). A Rainbow that sees a terrorist but may not engage
it (Recon, Infiltrate with an unsilenced gun) has no `Enemy`, so it shows no sight: it never "saw first".
*Engaged*: `Enemy` is the other pawn, seen or not (a terrorist that heard shots). *A shot*: a drop of the pawn's
`m_iNbBulletsInWeapon`, counted for the pair its `Enemy` names; a reload is a rise and is not a shot, a weapon
swap can fake or hide one. Times are level seconds (`Level.TimeSeconds`); the resolution is one look.

**`rainbow_death`**, once per operator (or player) that is Incapacitated or Dead: `victim`, `class`,
`is_player`, `outcome`, `wounded_before` (it was wounded at some look before), `level_time`, `pos`,
`killer` {`name`, `class`, `side` (terrorist, rainbow, other), `source` (`killed_by` = `m_KilledBy`, `enemy` = the
victim's last Enemy), `controller_class`, `state`, `distance`, `had_victim_as_enemy`, `enemy_for_s`,
`saw_victim_for_s`, `shots_at_victim`}, `distance`, `hit_part` (`m_eLastHitPart`), `controller_class`, `state` (the
controller's state at its last once-a-second read), `roe` {`mode_name` Assault/Infiltrate/Recon, `speed_name`
Blitz/Normal/Cautious}, `pace` (`m_eMovementPace`), `speed_uu_s`, `still_s` (seconds within 50 uu of one spot),
`idle_s` and `ect_stuck_s` (the ECT patch's `m_fIdle` and `m_fStuck`, null without it), `enemy` (who it was
engaging before it went down), `enemy_is_killer`, `enemy_for_s`, `saw_enemy_for_s`, `shots_at_enemy`,
`shots_total`, `last_shot_ago_s`, `view_off_deg` (the killer's bearing against the victim's yaw, 0 to 180),
`last_bump` (as in `rainbow_stuck`), `contact` (the pair's `first_contact` fields below, when the killer is a
terrorist) and `rainbow_alive_after`.

**`first_contact`**, once per Rainbow and terrorist pair that engage each other, when both have fired, or 3 s
after the first shot, or when either goes down, or after 30 s with no shot (`outcome` = `both_fired`,
`rainbow_only`, `terrorist_only`, `ended_down`, `no_shot`): `rainbow`, `terrorist`, `distance` (when they first
engaged), `rainbow_roe`, `first_los` and `first_shot` (`rainbow`, `terrorist`, `simultaneous` within 0.15 s, or
`none`), each side's `*_first_sight`, `*_first_enemy`, `*_first_shot` (level seconds) and the gaps
`*_sight_to_shot_s` and `*_enemy_to_shot_s`, and `*_shots`.

`crates/rs3-launch/tests/game_casualty.rs` runs a death in Training. A baseline is
a set of headless rounds on Embassy's observer plan without `GodAll` (variants
`ect`, our layer stack, and `vanilla`, the plain 1.60 game; `RS3_FIXED_FPS` and `RS3_SEED` fixed), tabulated as
deaths per round, by cause, and median reaction times.

To lay frame time against it, run with `RS3_FRAME_TRACE=<file>` (one line per frame with `frame` and
`ms`) and join on `frame` to bin a round into seconds (p50,
p95, terrorists alive, and the engine stats means when `RS3_STATS=1`).
## Smart-target squad commands (game log and `lb_tap`)

The smart-target mod carries its own squad commands under Twi's names (`Action_EX`, `MoveOut_EX`,
`Cover_EX`, `Hold_EX`, `SelectTeam_EX` and `SelectTeam1_EX`..`SelectTeam3_EX`, `NextMember_EX`,
`PreviousMember_EX`, `NextTeam_EX`, `PreviousTeam_EX`, `SnipersTag_EX`, `SnipersFree_EX`, `NoHUD_EX`,
`Debug_EX`, plus `SelectNext_EX`/`SelectPrev_EX`). A key bound to one of those names in `user.ini`
(`set input P Hold_EX`, or the launcher's spare keys with a pad) runs it; the console class is the
game's own. A typed command in the console is not routed to the mod, only a bound key is. All lines
below are in the game log (`game-log.txt` in a session) with the `[SmartTarget]` prefix:

- `command <Name> group: <n>:<pawn> team<team> ...`: a command ran, with the group at that moment.
- `group toggle: ray from <eye> dir <dir> hit <actor> at <point> picked <pawn>`: every LB pick, with the
  ray the pick used. `pick: the ray hit <pawn> only by its collision cylinder, not near the body:
  ignored` is a rejected pick. `aim snapshot: ...` is the pad's tap sample (SmartAim key, pressed at the
  LB tap; the command a double-tap window later acts on it).
- `group: selected|deselected|cleared|dropped member|selected team <n>`: the group's changes.
- `group: holding team <team> before the order (<n> members)`: every team in the group is held once
  per order before any member is sent. `group: send <pawn> team<team> from <a> to <b> group: <list>`: one
  member sent (the whole group text rides with each order); `group: no free spot at ...` is the
  base-point fallback.
- `group: hold toggled, now holding|following <n> selected`, `team hold toggled, holding=<bool>`,
  `group: cover <n> toward <point>`, `team cover toward <point>`, `command: team move to <point>`,
  `snipers tag|set up|stood down`, `selection tags on|off`, `player now <pawn> team<team>`.
- `group: order on <actor> refused, a group is selected: ...`: an object order with a group is never sent
  to the whole team.
- `debug selected <n> noTags <bool>`, `debug tag <n> box x y w h` (the tag boxes drawn last frame, screen
  pixels) and `debug member <team> <pawn> selected=<bool> leader=<bool> teamHold=<bool> state=<s> next=<s>`
  (every member of every team the group touches): what `Debug_EX` writes; the mission tests read them.
- With Twi's console still active in a profile, `Twi's console is active: its selection icon is turned off
  (NoHUDOverlays)`; the mod never writes his selection.

`events.jsonl` `lb_tap` (an LB tap decision of the pad): `frame`, `tap_kind` (`single`: the smart command
went out; `double`: fall in) and `gap_ms` (release to the second press, or the window's length). The
tap's kind is `tap_kind` so the record's own `kind` stays `lb_tap`.

Tests: `crates/rs3-launch/tests/game_smart_cmds.rs` (the commands in one Banking House run) and
`game_smart_tags.rs` (a GPU frame with pixels asserted inside every tag box) need
`RS3_SMART_TARGET_LAYER` (a folder with `rs3-smart-target.txt` and `system/SmartTarget.u`); without it they
print `SKIPPED:` and `RS3_REQUIRE_SMARTTARGET=1` makes that a failure.

## Controls redesign (`pad_control`, wheel rule)

`events.jsonl` `pad_control` (a D-pad item of the pad): `frame`, `kind` and `action`,
`how`. `kind` is `dpad_item` (D-pad up or down used as the item: `action` `ToggleNightVision` or
`ToggleTeamHold` or `ToggleMap`; `how` `press`: up away from a door with no wait, or a down tap away from a door
(team hold, sent on release); `hold` at the 0.4 s hold: night vision for up, the map for down). There is no
View shift layer: a D-pad press with View held is the D-pad's own job, and View alone is a
tap for the status report and a hold for the operative selector. Door notches stay `door_notch`. A D-pad press that was not a notch
is `door_refused` with the reason.

More `pad_control` kinds: `order_ack` (the script raised an order-ack bit in the mask: `action` is
`sent`, `refused` or `breach`; the pad plays its own pulse for each), and `touch_swipe` (a touchpad
swipe changed member, when the profile has `touch_swipe` on; `action` is the member binding). The
game log has `[SmartTarget] ack <sent|refused|breach|none>: <text> (bit <n>)` for every on-screen
acknowledgement line (the same classification as the pad's pulse; `none` for selection changes).
The mask bits are 128 sent, 256 refused, 512 breach, held 0.15 s by the script.

The game log has `[SmartTarget] signal COM_<Go|Cover|Hold|FollowMe|Regroup>: <text> by <pawn>` when a team
mate plays the hand signal for an order.

The wheel rule: a wheel offers only entries valid for the gun and the moment. The game log says
`[SmartTarget] rose closed: no valid entry <class>` when a rose opened with nothing to show, and
`rose closed: empty sub-wheel <class>` when a submenu had no entry on the reopen. The gun rose labels
line (`gun rose labels:`) shows `-` for Optics when its submenu is empty.

The gear rose (`SmartGearRose`) logs `[SmartTarget] gear rose labels: <top> | <right> | <bottom> | <left> ||
<Equipment left> | <Equipment right>` when it opens. Top is `Primary: <short name>`, bottom `Secondary: <short
name>`, left `Night Vision: On/Off` (a direct toggle; empty while the heartbeat sensor is on), right `Equipment >`
(a submenu: gadget one left, gadget two right) or, with one usable gadget, that gadget's name, empty with none.
`crates/rs3-launch/tests/game_smart_gear_rose.rs` reads this line.

## Order voices and the "can't do that" reply (`voice ...`, `move retry`)

Every order the mod sends that the game does not already voice plays the player's line once and the receiving team's
reply, and logs one line per voice: `[SmartTarget] voice player RPV_<x>`, `voice reply <team> RMV_<x>`; a second voiced order
within 0.8 s is `voice skipped: rate limit <kind>`. A refused order plays none. Only the team the player has focus on has
a member-voice manager in the game (`R6RainbowTeam.SetVoicesMgr`), so other teams answer through that one, played on
their own pawn. `SmartTargetVoice.uc` holds this; the orders are move, hold, follow, cover, group stack and breach, tags and
the sniper orders. Own-team Hold/Follow, Fall in and the stock team orders keep the game's own voices.

`RMV_TeamOrderFromLeadNil` ("can't do that") is played by `R6RainbowTeam.ActionCompleted(false)`: when the mover's `MoveTo`
fails at once (no path to the point, `R6RainbowAI.TeamMoveTo`). The same spot fails through the stock rose too. The voice
guard (`SmartTargetVoiceGuard`, `SmartTargetPlayerVoiceGuard`; log `voice guard on the player's team`) wraps the player's
team's voice managers: when the Nil follows a move the mod sent it logs `move retry <n> to <point> (wanted <point>)` and
sends the team to the next fallback (nearest navigation floor, then points back toward the player, up to 4 within 2 s),
logging `voice swallowed: ...` for the replies it held back; the Nil plays only when every fallback failed.

Test aids: `bVoiceSpy` (`[SmartTarget.SmartTargetCA]`, off by default) logs every member voice
(`voice member RMV_x gt=<time> by <pawn>`); `StockMove_EX` bound to a key issues the stock rose's Team Move To for the
crosshair (`stock move to <point>`), for comparing with LB.

## The command wheel (`[Cmd] ...`, `wheel-test`, `live.json` `commands`)

The LB order wheel (`SmartTargetOrderWheel`, `bOrderWheel`) was retired on 2026-12-02. The 8-way command
wheels of the modern commands replace it. Phase 1
covers the door.
- **Hold** the key bound to `SmartCmdWheel` (until 2026-12-03 the team key, `SmartTeamRose`, which now opens
  the command list below) on a door, not one treated as a window, to open `SmartTargetCmdWheel`. Every other
  target keeps the game's team rose.
- **Point** with mouse travel (the pad's flicks arrive as mouse travel). Up to 120 px at 1080 lines, focus
  from 40 px, sticky 4 deg past a border.
- **Release** fires the focused entry, or opens its submenu. Release with nothing focused cancels.
- **Clicks:** a left click works as a release; a right click (the pad's RB in the team rose) queues the
  order on Zulu.
- **The tap** (`SmartCommand`, an LB tap) on a door is Stack & Check for Traps: the team stacks, its front man
  scans the shut door, and the team holds. The next tap there is Ease Open & Clear ("The door tap" below).
- **Captions** of team orders and checks go on the HUD line: `bCaptions` under `[SmartTarget.SmartTargetCA]`,
  default **True**.

Game log lines:
- `[Cmd] wheel open door=<D> closed=<b> gear=<bits> labels=<row>`;
- `[Cmd] wheel focus <i> <label>`, `[Cmd] wheel sub <i> <label>`, `[Cmd] wheel back`, `[Cmd] wheel cancel`;
- `[Cmd] wheel drawn size=<W>x<H> scale=<thousandths> art=<b>` (once per wheel);
- `[Cmd] order team=<n> door=<D> order=<label> action=<id> sub=<id> zulu=<b>` (the stock
  `eDoorCircumstantialAction` ids; Stack Up and ROE log action -1);
- `[Cmd] refused: <why>`;
- `[Cmd] stack_check team=<n> door=<D> method=<snake|hbs|crack|none> contacts=<n> crack_deg=<deg> traps=<n>`;
- `[Cmd] group_check door=<D> by=<pawn> method=<hbs|traps|none> contacts=<n> door_deg=<deg> traps=<n>`: a check from
  the order list, or the first tap at the door, with operators picked, which never touches the door (`traps`: the trap scan alone or a trap found;
  `none`: nobody picked has a sensor); `[Cmd] group_check dropped door=<D> why=<order|hold|selection|door_open|not_at_door>`;
- `[SmartTarget] hud: <caption>`.

### The LB command cascade and the RB TEAM page (`[Cmd] list ...`, `[Cmd] team ...`)

Since 2026-12-04 the team key (`SmartTeamRose`: `'`, F7 in older profiles, the pad's LB hold) opens the **LB cascade** for what the
crosshair is on, and in single player the go-rose key (`SmartGoRose`: `=`, the pad's RB hold and the left-pad
touch) opens the **RB TEAM page**. Both are toggles in `SmartTargetCmdList`, one page at a time; the
other page's key switches pages (`list close switch`). The 8-way wheel and the game's team rose stay on the
alias `SmartCmdWheel`; in multiplayer `SmartGoRose` is still the go rose (`SmartTargetGoRose`).
- **LB cascade:** columns from `SmartTargetCascadeRows` per context (closed door, open door, window, ladder,
  hostage, terrorist, surrendered, bomb, device, floor, member, Dynamic Ops object, civilian, nothing). Root
  rule: 0 Exit Menu (Back with a submenu open), direct orders, then submenus, 7 Search, 8 Deploy (reserved,
  greyed), 9 Team (the TEAM page's lines for the commanded team). A missing digit keeps its gap. Greyed lines
  stay, with their reason in the default box; they never fire.
- **RB TEAM page:** `SmartTargetTeamRows`: chips RED / GREEN / GOLD (slot 0 is red) / ALL / SEL n, then 1 Search ·
  2 Search Carefully · 3 Stop Search · 4 Regroup / Fall In · 5 Hold (Resume Plan / Follow / Resume) · 6 ROE /
  Speed >> · 7 Go Code >> · 8 Switch to Team >> · 9 Snipers >>. A line fires for the selection while operators
  are selected, else for the ticked teams (`SmartTargetTeamOrders`). Ticks are remembered. 8 > 5 Select Ticked
  Teams puts every ticked AI team into the selection (the SEL chip lights; TEAM page only). 6 > 9 Radio Silence
  (TEAM page only) is ECT's toggle (the NumPad8 key's command; greyed "ECT not loaded" without ECT; on, it carries the three tags).
- **LB third column:** sized by its labels and drawn without a target (under 9 TEAM the target is always the
  commanded team, which the header chip names). Column widths come from the game font's own `StrLen`
  (no 8 % stand-in safety); a label may end where a pinned column 3 begins.
- **Keys:** digits go to the deepest column, one press per key down and up; Backspace back; Escape closes (with
  the pad in use, its B goes back in a submenu); Up/Down and the wheel move the focus; Enter activates it (on
  the TEAM page Enter toggles the focused chip); Shift arms Fast (LB only); a left click activates the line
  under the cursor in any column, a right click the same on Zulu (TEAM lines: queued per team until a Zulu
  reaches that team); a right click on a line that cannot wait (Tag, Select, Select His Team, Stack & Check, the
  trap rows, Comply, the go codes, Switch, Select Ticked Teams, Radio Silence) is refused, the band shows
  "Cannot wait for Zulu" and the page stays. TEAM page: F1-F3 tick a team, F4 all, Left/Right move the chip
  focus; only the release of a key whose press the page took is the page's (F1 held for the full HUD across the
  opening is let go in the game). The Zulu key and
  RB tap stay the stock all-teams Zulu with a page up. `SmartTargetKeyGate` (first of the global interactions)
  hands Escape, Backspace, Shift and the digits to the cascade, and F1-F4 to the TEAM page, before anything ahead
  of the list can take them (OpenRVS's root takes Escape; on the stock path F1, bound to ShowCompleteHud, never
  reached the page; the in-game root opened the operative selector's window on 7). With a game window menu up
  (the Windows cursor shows) or the planning map (G) the gate passes every key on and the page closes (`list
  close menu|map`). A test key (an `_EX` aid) does not pass a page that is up.
- **Pad:** mask bit **4096** while either page is up; menu mode: D-pad, A select, B back/close, X Enter, LT
  right click, L3 Fast, LB the cascade key; RB below its hold time is the stock Zulu, held past it the TEAM
  key (it never pages down with a page up).
- **Dynamic Ops:** Comply presses the key Dynamic Ops' settings bind to Compliance (`DynamicSettings.
  ComplianceKey`, read once: `[Cmd] comply key=<IK_..> from=<class> text=<ini text>`; the launcher moves the
  pack's H to V in our overlay's `DynamicOps.ini`, Pre-Recorded Messages to I). It is sent to `DynamicHUD` once
  the page and every menu are down (`SmartTargetCA.DeferredTick`, from the installer's tick). The row greys "No
  key bound to Compliance", or "Compliance rule off" when `DynamicHUD` would not take the key now (it answers
  for any action but a press without acting).

Game log lines:
- `[Cmd] list open ctx=<ctx> lines=<n,...>`, `[Cmd] list sub <path> <label> lines=...`, `[Cmd] list back`,
  `[Cmd] list close <exit|escape|key|switch|cancel|dead|paused|spectator|menu|map>`, `[Cmd] list grey line=<path>
  reason=<why>`, `[Cmd] list relabel ctx=<ctx> path=<p> lines=...`, `[Cmd] list fire line=<path> label=<l>
  zulu=<b> fast=<b>`, then the order's own line (`[Cmd] order ...`, `[Breach] order ...`);
- `[Cmd] team open ticks=<slots> sel=<n>`, `[Cmd] team tick chip=<n> ticks=<slots>`, `[Cmd] team relabel ticks=
  player= sig=`, `[Cmd] team fire code=<c> label=<l> teams=<slots> zulu=<b>`, `[Cmd] team order team=<slot>
  order=<l> result=ok`, `[Cmd] team queued code=<c> teams=<slots>`, `[Cmd] team zulu source=<menu|stock>
  teams= released= fired=<n>`, `[Cmd] refused: <why>` (`refused: cannot wait for Zulu line=<path> label=<l>`,
  `refused: nobody to select`), `[Cmd] team order team=-1 order=Radio Silence result=<on|off>`;
- `[Cmd] trap_check team= door= traps=<n>`, `[Cmd] stall target=<class> order=<label>` (an object order the
  team never took, after `StallSecs`), `[Cmd] order ... order=Comply sent=<b>`;
- once per open: `[Cmd] cascade drawn size= page=<lb|team> small=<b> x0= y0= w1= w2= w3= x2= x3= rows_top= pitch=
  band_y= right=`, `[Cmd] cascade band key=...`, and on the TEAM page `[Cmd] team drawn ... chips=...`
  and `[Cmd] team chip <slot> rgb=<r,g,b>`;
- with the test aid `bFitCheck=True` under `[SmartTarget.SmartTargetCA]`, once per open of the LB list:
  `[Cmd] cascade fit size= views= worst= gap= ok=<b>` (plus `[Cmd] cascade overlap ...` per label that does not
  fit) and the caption and text fits. It measures every list there can be, which froze the picture for a quarter of
  a second at each open, so it is off in play.

`cascade-test ...` and `team-test ...` rows (once at install) are the layout's geometry and the row builders'
columns for synthetic contexts. live.json's `commands` block adds `team_opens`, `team_fires`, `team_queued`,
`greys` and `fit_ok` (the last fit check, null without the test aid); a `list close switch` is not a cancel.

Test scaffolding commands: `CmdTeamOrder_EX` (the next `SmartTargetCA.TeamOrderPlan` item, `code:mask[:z]`),
`CmdTeamProbe_EX` (`[TeamTest] probe ...`), `CmdTeamKill_EX`, `CmdTeamZuluArm_EX`, `CmdTeamPlanArm_EX`,
`CmdBulletSpent_EX`, `CmdBulletLive_EX`, `CmdBulletPool_EX`, `CmdBulletGrenade_EX` (a terrorist's bullet beside the
player that has hit, one in flight, one never fired, or his gas grenade; `[BulletTest] ...`),
`CmdTrapPlace_EX` (a `SmartTargetTestTrap` at the door ahead), `CmdDeviceRaised_EX` and `CmdDeviceFarUp_EX`
(the same device in the air ahead, and the stock team order on it), `CmdTrapCheck_EX`, `CmdTrapDefuse_EX`,
`CmdComplyProbe_EX` (the `SmartTargetComplyProbe` HUD stand-in), `CmdComplyNow_EX`, `CmdFaceMember_EX`,
`CmdFaceAiMember_EX`, `CmdFaceTerrorist_EX` (press the cascade key in the same frame: the aid turns the player
from a closed door ahead, finds a clear line to the pawn and drops the stale circumstantial query),
`CmdPeekClearOpen_EX`, `CmdOpenDoorStock_EX` (the door ahead opened the stock way), `CmdFaceDoorLeaf_EX` (the
player looks at the nearest door's leaf, open or closed, and the query is refreshed at once: an open door is a
query target only on its leaf, within 132 uu), `CmdTrapRemove_EX` (every test trap taken away),
`CmdKitStripCharges_EX` (the team's breach charges only), `CmdTeamKillSoon_EX` (Gold dies a second later, so it
can die under a page that is up). The probe also logs `fullhud=` (the full HUD), `ploc=` and `strafe=`. Config
`SmartTargetCA.bMenuSpy` logs `[MenuSpy] page= menu= wmouse= map= pauser= uwin= cstate=` on each change.
`SmartTargetComplyProbe` doubles as Dynamic Ops' settings (`ComplySettingsClass`): its config `ComplianceKey` and
`bRuleOn`.

The ROE key (`SmartRoe`, NumPad4 seeded into the overlay profile; the pad's D-pad up tap away from a door)
cycles the team's ROE with a caption (`[SmartTarget] ROE pick: A -> B`, `hud: <Team>: ROE <mode>`).

Test scaffolding commands:
- `CmdFaceDoor_EX` puts the player in front of the nearest closed door;
- `CmdCheckCrack_EX` toggles a forced crack.

`wheel-test ...` lines are the pure rules, layout and door entries, logged once at start, as are the
remaining `decide-test condition ...` rows. live.json's `commands` block counts them:
`{"wheel_opens","list_opens","list_backs","cancels","orders":{label:n},"refusals":{why:n},"checks":{method:n}}`.

Teams: `chips: R=<condition> G=<...> Y=<...> ROE=<AAA> tags=<n> scope=<0-3>`, on every change. Nothing is drawn: the
team chips at the left edge of the HUD, and the `SmartShiftHeld` key that kept them up, are gone. An older profile that
still binds the key does nothing with it.

Tags: `tag cap <n> members` (debug helper), `tag placed <k> of <cap> <pawn>`, `tags free <n>`, `tag refused: tags
full (<k> of <cap>)`, `tag removed <k> <pawn>`. A team holds as many tags as it has living members; a tag on a dead
terrorist goes by itself. `DebugTagAll_EX` (bind it to a key) tags every live terrorist until the cap, or clears them.
## Breach orders (`[Breach] ...`, `breach-test`, `live.json` `breach`)

The team door orders of breach slice A:
Breach Charge & Clear, Breach Charge, Flash & Clear, Breach Charge, Gas & Clear, Breach Charge, Shotgun & Clear,
Shotgun, Flash & Clear,
Peek & Clear, Ease Open, Peek, On My Grenade and Ease Open & Clear (`EaseClear`, the second door tap; no list line).
One entry point, `SmartTargetCA.BreachOrder(team, door,
method, zulu)`; console names `CmdBreachClear_EX`, `CmdBreachFlash_EX`, `CmdBreachGas_EX`, `CmdBreach_EX`,
`CmdShotgunClear_EX`, `CmdShotgunFlash_EX`, `CmdPeekClear_EX`, `CmdEaseOpen_EX`, `CmdPeek_EX`,
`CmdOnMyGrenade_EX` (the player's team, the closed door ahead).

Game log lines (`t=` is seconds since the order):
- `[Breach] order team=<n> door=<D> method=<key> carrier=<pawn> label=<label> zulu=<b> swing=<toward|away>
  locked=<b> lock_hp=<n> deg=<n> group=<n> thrower=<pawn> grenade=<Flash|Gas|none> puller=<pawn> members=<n> t=`;
- the steps, each with the same `team= door= method= carrier=` fields: `move`, `approach who= as=
  dist= lat= depth=` (lateral from the hinge, 128 is the latch jamb; negative depth is the team's side),
  `in_position`, `pick`, `place fallback=<0|1>`, `zulu_wait`, `zulu_go waited=`, `detonate`, `breached`,
  `shoot n= weapon= hit= on_lock_band= lock_hp= door_hp= deg=`, `lock_broken lock_hp_before= lock_hp=`,
  `pull who=`, `door_open how=<push|pull>`, `crack deg= want= rate= gap_uu=`, `contact who= seen_by=`,
  `peek contacts= hostages= traps= killed=`, `close`, `ease deg= max=`, `armed`, `player_grenade grenade=
  fuse=`, `throw grenade= thrower= arc=`, `throw_wait`, `bang`, `flood deg= broken= order=Clear`,
  `entry first= after_flood=`; `flood` and every `still` also carry `team_action=<stock bits> hold=<b>
  player=<depth>,<lat> members=<pawn>:<controller state>:<depth>,<lat>:<action target>;...` (fix pass 2, I4: the
  player left in an open doorway's mouth stalls the stock Clear at its door node);
- review fixes (12-03): `zulu_pressed step=` (a Zulu go code seen at any step), `zulu_go early=1`,
  `charge_on_door reused=1` (a re-issued breach uses the charge already set), `repick who= was= step=` (the
  worker died before the door opened), `peek_as_found`, `door_open how=already` (the door opened before the
  loud step), `hold what=clear_blast who=` and `blast_check center= <pawn>:<dist>:<los><los eye>:<facing x100>`
  (the detonation waits while a friendly is in the stock blast zones), `release who= state=|gadget=put_away`
  (a finished or cancelled order puts its members back), `unlock open_door=1`;
- play bugs (12-03 night): `still step=<name> secs=` every 5 s a step runs, and `stall ... what=<step> watchdog=1`
  then `outcome=failed:stall_<step>` past the step's budget (no order waits silently; the Zulu wait has no budget);
  `shot_result n= lock_hp_before= lock_hp_after= lock_dmg= lock_pellets_min= door_dmg= reached=` (a shell's
  effect once its pellets land; `shoot` logs `lock_hp_before=`); `shot_spot k= line=` (the shooter's spot, the first of
  four with a line to this door's lock); `warn no_line hit=` (no line to this door's lock: back to the spot, `failed:no_line` after
  8 s); `clear_blast moving=<n>` and `approach as=clear_blast` (team members walked out of the charge's blast);
- `[Breach] warn door_moved|worker_in_entry|line_blocked|no_line ...`, `[Breach] stall ... what=<move|approach|place|blast|...>`;
- `[Breach] outcome ... outcome=<entered|flood_no_entry|breached|opened|peeked|held:<why>|failed:<why>|cancelled:<why>>`;
- the doorway caption: while a flood has nobody through, the stock Clear still runs and the
  player stands in the doorway (lateral -24..152, depth -110..48) or within 64 uu of its near door node, from 1.5 s
  into the flood and every 4 s (a `flood_no_entry` ends with "<label> stopped"): the caption "<Team>: Step out of the doorway" and `[Cmd] doorway blocked team= door=
  player=<depth>,<lat> flood_secs= caption=<shown text> shown=<b>`; the cascade's fit check (`bFitCheck`) also logs
  `[Cmd] caption fit size= text=<widest team word> w= box= ok=` (the caption box is 300 of 800 wide);
- `[Breach] refused team= door= method= reason=<why>` plus `[Cmd] refused: <why>`; a started order also logs
  `[Cmd] order ... action=-1 sub=-1 zulu=<b> breach=<key>`;
- `[Breach] status team=<n> text=<CAPS> src=<int|fallback>` (the team status line; stock team state too where
  one exists).

`breach-test ...` lines are the method table, the gear gate and the work spots, logged once at start.
live.json's `breach` block: `{"ordered":{method:n},"outcomes":{"method:outcome":n},"stalls":{step:n},
"refused":{reason:n}}`.

Test scaffolding (`SmartTargetBreachTest`): `CmdBreachSetup_EX` (face the nearest closed door, stand aside),
`CmdBreachZulu_EX` (next order on Zulu), `CmdKitCharge_EX`, `CmdKitFlash_EX`, `CmdKitGas_EX`,
`CmdKitShotgun_EX` (press twice), `CmdPlayerThrow_EX`, `CmdLockDoor_EX`, `CmdKitStrip_EX`, `CmdBreachSetupToward_EX`,
`CmdPlayerOnNode_EX`, `CmdPlayerAside_EX`, `CmdBreachOpenDoor_EX`, `CmdBreachCloseDoor_EX`, `CmdBreachKillWorker_EX`,
`CmdBreachKillFront_EX`, `CmdBreachZuluOnPlace_EX`, and `CmdBreachProbe_EX` (`[BreachTest] probe status="<drawn line>" ... hud="<caption shown now>"` and one line per AI
member: state, weapon, gadget group).

Any other team order stops a running breach order of that team first (`outcome=cancelled:order`): the team rose's
clicks and the command list's query lines, go codes but Zulu, team holds and regroups, Stack & Check, Stack Up, a tap of
the game's Action key at something out of reach.
While the command list is up, stock roses bound to digit keys (the inventory rose on 6) are parked (`[Cmd] list
claims digits from <n> rose(s)`), and Escape and Backspace are the list's on every install path: a global interaction
(`SmartTargetKeyGate`, logged `key gate added`, `key gate first of <n> global interactions`) sees them before the
console hands them to the in-game root. Shift (the pad's L3) toggles Fast for the next order: `[Cmd] list fast on|off`,
`fast=<b>` on `[Cmd] list fire`, `[Cmd] fast held run=1 for 1 s`, `[Cmd] fast released`.

The door tap (the team key's tap on the pad, `F5`):
- First tap: the team stacks, its front man steps to the side of the door as in Peek (`[Breach] in_position
  method=TrapCheck lat= depth=`) and scans it for traps: `[Cmd] trap_check team= door= traps=`, the caption "no trap
  found" or "trap on the door". The door stays shut. The list's Check for Traps is the same order.
- Second tap while the team stands there: Ease Open & Clear (`method=EaseClear`): Ease Open's steps, then the entry of
  Peek & Clear (`ease`, `flood`, `outcome=entered`). A locked door is picked first, as Ease Open does. A door that
  stands ajar takes both taps too: the second eases it on from where it is.
- With the player in the doorway (as above) at the second tap the door does not move: "Step out of the doorway" at once and
  every 4 s (`[Breach] doorway player=<depth>,<lat> deg= secs=`). Once he is out the team goes on by itself
  (`doorway_free waited=`); after 15 s the order ends (`outcome=held:doorway`, "Ease Open & Clear stopped" and the
  stock "can't do that" voice) and the team stands stacked as before: the next tap is a second tap again. Defuse Trap asks
  and waits the same way: `[Cmd] trap wait door= why=doorway`, `[Cmd] trap wait over door= why= secs=`. It goes out only on
  `why=free`. After 15 s it ends as `doorway`, or as `menu` when he is out but a menu or the list was up all along ("Defuse
  Trap stopped"). Any newer order to the team ends it without a word: `order`, `hold` or `follow` as the mod sends one,
  `team_action`, `hold`, `follow` or `zulu` when only the team's state shows it. So do `team_switch`, `dead` and `new_pawn` (the
  player goes on as another man), and `no_trap`.
- A second tap during the check is remembered (`[Cmd] tap next door= order=EaseClear fast=<b>`) and goes out when the
  check ends without a trap; one that does not go out is said ("Ease Open & Clear dropped", `[Cmd] tap dropped door=
  why=`; at a trap only the line, as the team has just told of the trap; the caption of an order that drops it ends in
  ", entry dropped" instead). A tap at that door while Ease Open & Clear runs,
  to the end of the entry, changes nothing, also past 90 deg, where the game calls the door open and its own order would be
  Close (`[Cmd] tap ignored door= running=EaseClear step= deg=`, the caption "Already going in" once). At a door with a known trap the team says so and holds; the front man steps
  back from the frame when the scan finds one (`approach ... as=step_back`), so the man who works the trap can pass.
- Stacked is over with any other order to the team, a team switch, the team following or leaving, or a door that has
  moved more than 10 deg since the check or stands open: `[Cmd] stack forgotten door= by=<order|follow|team_action|team_left|team_switch|door_open>`. The next tap
  is then a first tap.
- The checks run on the breach orders' steps as `method=TrapCheck` and `method=StackCheck`, with outcomes `checked`,
  `trap`, `cancelled:<why>` and `failed:<why>`, and are counted in live.json's `breach` block. A cancelled one also logs
  `[Cmd] check cancelled door= by`, a failed one `[Cmd] stack_check door= method=none why=`. `failed:not_at_door`:
  the front man never reached the side of the door, so nothing was done to it. A check that cannot start says why
  ("<label>: <why>"). A look through a crack that is cancelled sets the leaf back (`[Breach] close deg= to= why=`), and a
  trap first seen through the crack ends the check as `trap`.

Doors: the list's Stack & Check scans for traps, then looks: the heartbeat sensor, else Peek's crack (25 deg, from the
side of the door), look and close (`[Cmd] stack_check_close door= deg=`), also when the team is stacked already; a crack
bumped wide is set back once (`[Cmd] warn door_bumped want= got=`).
At a door that swings toward the team the stack point is back beyond the leaf's reach, and a Close order walks the
closer out of the arc first (`[Cmd] close door= who= safe_spot=1`, `[Cmd] close shut ...`, `[Cmd] close done door=
deg= secs=`). `ack-test <order>: <kind> <signal>` rows pin the pad pulse and hand signal of the order wording.
Stack & Check scans the door for a mod's trap first (Terrorism's door trap, Dynamic Ops' tripwire): with one, no
crack, the caption "trap on the door", the team holds (`[Cmd] stack_check ... traps=<n>`, `[Cmd] stack_check_trap
traps=<n> hold=1`).

Wire Defusal (CE pack): while its panel is up the installer sets mask bit 8192 (by the panel's class name, no compile
dependency; `defuse-test` self-test rows) and the pad sends only its defusal table: D-pad up/right/down/left wires
1-4, Y wire 5, B Escape, A the held Action (control log `defusal_mode on|off`, `defusal_key wire<n>|withdraw`).
With the pad in use (its hint held within 2 s of the panel coming up) SmartTarget draws the pad's key under the
panel, "Pad: D-pad up 1 / right 2 / down 3 / left 4 / Y 5 cut a wire, B withdraw" (`[Cmd] defuse legend True|False`).
A later order, a stack, a group order, Select Team or a team switch drops a pending Close (`[Cmd] close cancelled
door= by= step=`); Select Team and group orders end the taken team's breach (`outcome=cancelled:select|group`).
Fast touches Run only for a fired move (held 0.5 s, then 0; `[Cmd] fast skipped not_a_move` for other lines), and
the list lets the Shift release go on. A door or breach order goes out fast through ECT's run
flag (`bRunToTarget`): `[Cmd] fast approach team= order= run_to_target=True`, held while the team approaches, then
`[Cmd] fast released run_to_target`; without ECT `[Cmd] fast skipped no_run_path` (stock walks every approach).
Every door or breach order fired from the cascade logs its approach once it ends: `[Cmd] approach team= order= fast=
secs= lead=<pawn> lead_moving=<frames> lead_run=<frames> lead_run_share=<0-1> speed_max=<uu/s>
why=<stopped|in_position|no_move|cap|next>` (the lead is the AI member who moved most; running = moving, not walking).
D-pad left and right held 0.4 s are the previous and next team (the profile's PreviousTeam/NextTeam keys; control
log `dpad_item PreviousTeam|NextTeam hold`, or `no_binding`); their taps go out on release.
Team names follow the game's colours: team 0 Red, 1 Green, 2 Gold.

## Door zones, the falling door and the breaching shotgun (`[Zone]`, `[Fall]`, `zone-test`)

Shotgun breaching. In single player every door gets
four hidden, non-blocking, non-ticking touch parts (`SmartTargetDoorZone`): one on each hinge, two on the latch
(one set out on each face; a handle stands up to 20 uu off the leaf). A zone goes when a pellet touches its part,
the shooter is a live pawn with a shotgun in hand (weapon type 3, any shotgun, terrorists included) and stands
within 220 uu, measured flat. Latch: the lock is gone and the door unlocked; a shut door that opens away from the
shooter is pushed open, one that opens toward him stays shut. Latch and both hinges: the door falls flat, away from
the shooter of the last hit, quietly (no debris, no blast, no noise for the AI), as a slab with no collision.
SupplyDrop's own door parts are removed (by class name) when ours are built and 1 s and 3 s later.

Game log lines:
- `[Zone] built doors=<n> parts=<n>` (mission start and every restart), `[Zone] reset`,
  `[Zone] pack_parts removed=<n>`;
- `[Zone] touch door= zone=<latch|hinge_top|hinge_bottom> by=<pawn> weapon_type=<n> dist=<flat uu>
  face=<front|back>` (every bullet that touches a part; front is the side the leaf's normal points to);
- `[Zone] hit door= zone= by= face= dist= gone=<bits 1 latch, 2 top, 4 bottom>`, or
  `[Zone] refused door= zone= why=<range|weapon|gone|broken|shooter|netmode>` (once per shell);
- `[Zone] burst door= zone= effect=<class>` (a stock wood impact at the zone);
- `[Zone] result door= what=<none|latch_open|latch_unlocked|fall>` (`latch_unlocked`: the lock destroyed on a door
  that opens toward the shooter or stands open; `latch_open`: also pushed open);
- `[Fall] arc door= blocked_at=<deg> lat= by= hit= from= in_solid=<the trace started in solid>` (the arc's first
  blocked step, per direction tried);
- `[Fall] drop door= away= reverse=<True: that face was blocked in the arc's first step, the door fell toward the
  shooter> half_h=<pivot under the leaf's middle> face_off=<down face from the hinge plane> floor_at_landing=
  floor_at_door= stop_deg=<arc> rest=<deg@out,up,along;...> charges= debris_removed= yaw= objective=<IObjectDestroyed
  sent> slab=`, then `[Fall] slab settled t=<s> deg= yaw= loc= pivot=<index>`. `rest` lists the slab's pivots: the
  angle (from upright) up to which it turns about each, the pivot's distance out and height from the threshold, and
  its distance up the slab. One entry at 90: flat on a level floor; more: it tipped over a landing's or a step's edge
  onto the floor below (2026-12-05 fix: the slab rests on the highest support under it, never through it).

`zone-test result gone= zone= shut= toward= fallen=: <what>` rows are the result table, logged once at install.

The zone indicator (`SmartTargetZoneHud`, direction C "door edge"): a 33x32 tile on the stock action icon's
virtual 640x480 canvas, right of the icon (X = HalfClipX + 24, Y = ClipY - 74), while the player holds a shotgun
and his aim line meets a zone part of a door whose zone is within 220 uu, with only that door's leaf between
(`SmartTargetDoorZones.ZoneUnderAim`; no shotgun in hand, no query). A hinge column (top and bottom cells on a dim
post) on the side the hinges are on screen, the latch cell in the other column; brackets on the aimed cell; a gone
zone is an outline; all three gone, nothing. Colour: the stock icon's own role (HUDWhite in range, HUDGrey for a
team order). Off with the stock "action icon" HUD option. Lines: `[Zone] aim door= zone= gone=<bits>
hinge=<left|right> role=<white|grey> stock=<in_range|team|none> rect=<x>,<y>,<w>,<h>` (virtual units, once per
change), `[Zone] aim_off`, and once `[Zone] hud canvas real=<w>x<h> virtual=<w>x<h>`. The virtual canvas is
stretched to the window (3.0 x 2.25 at 1920x1080, measured by `game_zone_indicator`).

The team's Shotgun & Clear (`[Breach] ...`, section above) picks a member with the breaching shotgun in an item
slot before one with a shotgun as primary or secondary. Since 2026-12-05 the shooter fires one
shell at the latch on every door, locked or not, with any shotgun, and the next man pulls a door that opens toward
the team; the team order shoots no hinges. New step lines: `zones toward=<b> gun= gone=`; `zone_shot zone=latch n=
gone=` before each `shoot`; `door_open how=fall` (a door that fell while the order ran); `dry who= zone= locked=`
(the gun ran out: the next carrier; with none, the pull when the door is no longer locked, else the order ends
`failed:out_of_ammo`); `zone_spot zone= k= line=0 locked=` (no line for 8 s but the lock is gone: the pull);
`weapon_back who= to=<group> why=<flood|pull|replaced|dry|finished|cancelled|timeout|...>` (the gun put away on every
way out, once per member per order).

Weapon changes of the player's team (2026-12-05, play bug missing a weapon after switching operators):
`[SmartTarget] weapon_switch who= to=<group> queued=<True|sent>` (an order's switch held while the member is still
changing, then sent: two overlapping changes empty a member's hands, R6Rainbow.GetWeapon / ChangingWeaponEnd);
`[SmartTarget] weapon_guard who= player=<b> why=<no_weapon|nothing_pending|group> engine= cur=` (a member found with
no weapon in hand, or changing with nothing to change to, for 0.5 s is given the weapon of his group, else his
primary, else his pistol; the player's is raised in first person; `group`: his group set to the weapon in his hands).
The stock symptom in a game log is `R6PlayerController.SwitchWeapon:01AE Accessed None`.

Backup iron sights of Community Edition 2.6 (`SmartTargetIrons`; no line in any other mod profile):
`[SmartTarget] irons: backup sights watched` (once per level), `irons: <weapon class> side rail <b> eyes <list>` (irons
found on a gun; `True` for the guns of its table, the AKM and the Saiga 9 mm; the eye points, one per sight),
`irons: <weapon class> none on a pistol` (taken off again) and `irons: the sight panel of <weapon class> offers irons
<b>` (the gear screen's panel opened for another sidearm). Tests: `game_ce26_irons` with `RS3_CE26_DATA_DIR`, a player
data folder whose `overhaul` profile has the 2.6 layers; `RS3_BIG_SHOTS=1` makes its pictures 1920x1080.
Limit: on the Saiga 9 mm the eye point of the side rail is fixed; an offset the player stored for this sight with the
pack's alignment tool (`R6WeaponAlignment`) is not applied to it.
The rail is a part of ours (`SmartTargetSideRail`), one mesh per gun and one texture, made by `tools/gen-side-rail.py`
from the places in `SmartTargetIrons.uc`: run it after a change there (`--check` names a stale mesh or texture;
both are the same bytes with Pillow 11.0 to 12.2), then `build.sh`. Its tests: `tools/test_gen_side_rail.py`.

The breaching shotgun is a gear item (`SmartTarget.SmartTargetDescBreachGun`, "Breaching Shotgun"): the launcher
adds `SmartTarget` to the overlay copy of the active `.mod` (`m_aDescriptionPackage`, `m_ALocFile`) and copies the
layer's `SmartTarget.int` to the overlay's `Mods/<mod>/System/` (logged `launch: smart-target: SmartTarget added to
... description packages and loc files`, `... SmartTarget.int copied to ...`).

Test scaffolding: `SmartTargetDoorZoneTest` (`CmdZone*_EX`, `[ZoneTest] ...`: door pick, faces, aim, probes, census,
drops, scene markers, `CmdZoneSafe_EX` god, no mission end and no terrorist sees or hears the player; for the
indicator `CmdZoneHudOff_EX`, `CmdZoneHudHide_EX`, `CmdZonePistol_EX`, `CmdZonePrimary_EX`, `CmdZoneFaceWall_EX`,
`CmdZonePartner_EX`, `CmdZoneFaceNear_EX`) and `SmartTargetBreachGunTest` (`CmdGun*_EX`,
`CmdKitBreachGun_EX`, `CmdGearListProbe_EX`, `[GunTest] ...`).

## Search order (`[Search]` log lines, `search_*` events, `live.json` `search`)

The smart-target mod's Search order sends AI-led teams to sweep the map for the terrorists left.

**Commands** (keyboard: a key bound to the name in `user.ini`, `set input I Search_EX`; pad: the go rose, RB
held or the left trackpad, bottom entry `Search >`, which holds Search, Stop Search and Next Team; the same
commands run from either):

- `Search_EX`: every AI-led team (or the teams of the selected operators, `SelectTeam_EX` first) searches. When
  the map is swept each team gets its rules of engagement back and holds where it finished. Nothing makes a
  swept team follow the player.
- `SearchHold_EX`: an alias of `Search_EX` (the old "search and hold" variant was merged into Search), kept so an
  existing `user.ini` bind keeps working. It is not on the rose.
- `SearchStop_EX`: ends every search.
- Any player order to a searching team (`Hold_EX`, a group order, `SelectTeam_EX`, All Teams Hold) ends its
  search. A team the player leads, or one escorting a hostage, refuses.

A team picking a lock, placing a charge, opening a door or climbing a ladder is working: the stall rule gives
the action 45 s (`search_action`, `search_action_end`) before it cuts it short, and no new pick is made while a
member is in one. A climb that is moving (a member on the ladder has gone up or down in the last 5 s) restarts the
45 s, for the pick and for the cut: a team of four climbs a long ladder single file for longer than that (Embassy's
ground-to-first-floor ladder took 49 s headless), and a pick then cut the last climber off mid-ladder. The restarts
stop 180 s after the climb began (one clock per climb: from the first member on a ladder until nobody has been on one
for 10 s, so a team climbing single file is one climb), and the cut comes at most one budget later (225 s with the
default budget), so a climb that retries for ever cannot hold the order. The team's own climbing flag counts as a
climb too, as 1.60's leader waits in `WaitForTeam` until it is cleared: no pick, re-issue or last-terrorist move is
made while the team climbs, even when for a moment no member is in a ladder state. 1.60's path-finding detour inside
a team climb (`FindPathToTarget` on the way back to `TeamClimbLadder`) also counts as a ladder state. Before both,
a pick in such a moment sent Embassy's leader back down the ladder while his team was still coming up, and a
follower came to rest on his head in the shaft. The hold uses the same clock and cap as the climb, so a stuck flag
cannot hold the order longer. A climbing flag left set with nobody on a ladder for 4 s is finished the way the game finishes a
climb (`search_climb_clear`): while it is set the game skips the team's door entries. A member left in root motion
or on a ladder for 3 s with no ladder or door state (a climb cut short by an order) is put on the nearer end of the
ladder, on his feet (`search_strand_fix`); before that fix he hung mid-air for minutes and fell out of the world when
the player took him over. A member in a ladder state that walks to or waits at a ladder (`ApproachLadder`,
`WaitToClimbLadder`, `TeamClimb*`) while he hangs in the shaft, more than 120 uu from both ends, for 3 s is put on the
end his state aims at (`search_hang_fix`): the state otherwise tries to walk to that end for ever and holds the
ladder for his team. Both watches move only the order's members (a team searching, or one whose search ended in the
last 30 s; the watches keep running for those 30 s after the last search ends), and put a member on the floor under the end node only when that floor is within 100 uu of the node (a
node over the shaft's lip can trace down to the other end's floor), trying points 64 uu beside the node when the
floor under it is not the end's own; on the node itself only when none is.

**Rules the script keeps:** searching teams are forced to Assault (rules of engagement) and get their own back at the
end; they know how many terrorists are left; with exactly one left they know where he is (`search_omniscient`).

**Ini** (`[SmartTarget.SmartTargetSearch]` in `User.ini`): `OmniscientLast=1`, `HintMode=0`, `HintAfter=120`,
`SectorRadius=700`, `FloorHeight=200`, `ClearedFraction=0.85`.

**Game log lines** (`[Search] search_<kind> key=value ...`, no spaces in values). The launcher's log tap
(`devenv/logtap.rs`) turns each into an `events.jsonl` record of the same `kind` (`t` is host seconds, `gt` the
game's seconds) once a second, so the order of two records inside one second is the log's, not the events':

| `kind` | Fields |
|---|---|
| `search_sectors` | `count`, `nodes`, `dropped_nodes`, `merged`, `build_ms`; once, on the first order |
| `search_plan` | `gt`, `team`, `go` (the plan go code it was waiting for, 4 = none), `plan_action`, `leader_state`: what the team was doing when the order took it off its plan; `speed_was` (the team's speed before), `speed` (set by the order) |
| `search_start` | `gt`, `scope` (team numbers: 1 Green, 2 Red, 3 Gold), `left`, `sectors`, `hold_end` (always 1), `roe` (`team:mode`, 0 Assault, 1 Infiltrate, 2 Recon: what each team had before), `careful` (the teams on Search carefully, `2,3`; empty for none) |
| `search_pick` | `gt`, `team`, `sector`, `cost`, `mode` (the team's ROE now), `speed` (0 Blitz, 1 Normal, 2 Cautious), `reason` (nearest, hot, hint, omniscient), `candidates`, `claimed_by_others` |
| `search_cleared` | `gt`, `sector`, `by` (team), `how` (seen, walked), `cleared_total`, `uncleared_total` |
| `search_dirty` | `gt`, `sector`, `reason` (sighting, contact) |
| `search_stall` | `gt`, `team`, `sector`, `state` (the leader's AI state), `secs`, `action=repick` |
| `search_stall_detail` | the same stall: `next` (the leader's NextState), `action` (the team action), `tstate` (team state number), `moveres`, `climbing`, `go`, `zulu` |
| `search_unreachable` | `gt`, `team`, `sector`, `why=no_route`: `FindPathToward` found none, the sector is skipped for that team for 60 s |
| `search_omniscient` | `gt`, `team`, `pawn`, `left=1` |
| `search_revisit` | `gt`, `left`: every sector was cleared with terrorists left, so the set was reset (second pass) |
| `search_action` / `search_action_end` | `gt`, `team`, `state` (LockPickDoor, PlaceBreachingCharge, DetonateBreachingCharge, OpenDoor, Ladder), `sector`, `door_locked`; the end adds `secs` and `how` (finished, interrupted) |
| `search_climb_clear` | `gt`, `team`, `leader_state`: a stuck climbing flag was cleared |
| `search_trypick` | `gt`, `team`, `action` (what holds the pick: a door action, `Ladder`, or empty), `team_climbing` (the team's climbing flag), `block_at` (since when the pick waits, 0 none), `budget`, `pick` (1: nothing holds the pick; the pick itself may still wait on its no-route back-off or find no free sector, so `search_pick` is the line that says one happened), `members` (each member's `state/physics/climbing flag`); logged when it picks and when what it reads changes |
| `search_strand_fix` | `gt`, `team`, `pawn`, `state` (his AI state), `from`, `to` (`x,y,z`), `ladder` (the end he was put at), `total`; or `failed=no_room` and `to`: the spot was blocked, tried again in 3 s |
| `search_hang_fix` | `gt`, `team`, `pawn`, `state` (his ladder state), `phys_was`, `from`, `to` (`x,y,z`), `ladder` (the end he was put at), `total` (shared with `search_strand_fix`); or `failed=no_room` and `to` |
| `search_refused` | `team`, `why` (player_team, escorting, no_leader) |
| `search_end` | `gt`, `team`, `then` (hold for a swept team, else none), `reason` (swept, done, hold, order, cancelled, retired), `secs`, `sectors_cleared_by_team`, `roe_restored`, `speed_restored` (the team's speed after the end, `none` without a team), `left` |
| `search_reset` | `gt`, `teams_ended`: the in-mission restart reset the level; every search ended and the manager dropped its controller and CA (the next order rebinds it) |
| `search_state` (not an event) | once a second while it runs: `teams`, `sectors`, `cleared`, `hot`, `left`, `stalls`, `pass`, `samples`, `sample_ms`, `sample_max_ms` (wall ms the cleared-set scan has cost, whole ms); the latest is `live.json` `search` |

The F10 overlay shows `search: teams 2, sectors 41 (cleared 17, hot 1), left 3` while any team searches. On screen,
the mod's HUD line and the console say `Search: <n> left`, `Area secure. Falling in`, `Search refused: escorting`.

Tests: `crates/rs3-launch/tests/game_search.rs` (Banking House, one run, the commands bound to spare keys; needs
`RS3_SMART_TARGET_LAYER`), `game_search_swept.rs` (the swept ending: the teams hold), `game_search_lock.rs` (locked doors), `game_search_climb.rs` (a stuck climbing flag), `game_search_ladder.rs` (a member stranded on a ladder, three runs: a sector cut at a climb start, a switch of control to a team on a ladder, a plain watch) and `search_source.rs` (the wiring, no game).
`SearchTest_EX`, `SearchArm_EX`, `SearchLock_EX`, `SearchClimbFlag_EX`, `SearchLadderSwitch_EX`, `SearchLadderWatch_EX` and `SearchLadderCut_EX` are the
test scaffolding commands (kill all terrorists but the farthest K, stage by stage; pre-clear the sectors; lock every
door; set the climbing flag; the three ladder tests log `[SearchTest] lw` member lines for 30 s); nothing binds them in a real profile.

The sectors are built in steps on the first order (a script call may run a million loop iterations): `Search: mapping`
shows, then the order starts. Banking House: 115 to 116 sectors from 643 points, 330 to 600 ms of wall time spread over
a few ticks.

## Fast orders (`[Fast]` log lines, `fast_token` events)

A Fast order (Shift or L3 armed in the LB list, or Run held at the no-list tap) is fast until it really ends. Each
team has one token (SmartTarget's `SmartTargetFast`), made before the order is dispatched; the ECT patch
(`ECTFixAI.R6SetMovement`, switch `bFixFast` in ECTFix.ini) turns every walk of the team's members into a run while it
lives, except on ladders, when wounded, in an action (the charge placement included), and while aiming or firing. The player's own Run is never touched.

| Line | Fields |
|---|---|
| `[Fast] token` (event `fast_token`, `phase=token`) | `team`, `gen`, `route` (move, door, breach, stack_check, tap, tap_order, tap_move, tap_fall_in), `state` (`pending` while queued on Zulu, else `active`) |
| `[Fast] go` | `team`, `gen`, `state=active`: the Zulu go code released a pending token |
| `[Fast] end` (event `fast_token`, `phase=end`) | `team`, `gen`, `why` (finish, new_order, team_switch, dead, mission_end, refused), `route`, `promoted` (moves made runs), `exempt` (`ladder:n,wounded:n,action:n,aiming:n,prone:n`), `run_share` (the lead's runs over his Fast-leg samples: a sample while his move is exempt, `ECTFixAI.m_iFastExNow` non-zero, is left out;-12-08), `lead` (the member with the most moving samples, exempt ones included), `lead_moving` (his moving samples), `lead_fast` (his Fast-leg samples), `secs` |
| `[Fast] unsupported controller=<class>` | the team's controller is not ECTFixAI (the stock profile): the order is a normal one |
| `[Fast] unsupported route=group` | a selected group's order: no Fast |

A token ends when the breach runner finishes (an entry or a breach that is followed by the stock Clear hands over to the
team's state), when the team has been idle for 1 s after it moved, after 4 s if it never left idle (never while pending),
when a newer order for the team replaces it, when the player takes the team, or when the team or the mission is over.

## SSE arithmetic guards (`RS3_SSE_FAST`)

The exact-flags SSE lowering (`RS3_SSE_FAST=0`) keeps MXCSR's sticky exception flags exact, so each packed or scalar
add, sub, mul, div and sqrt is guarded by per-lane denormal, infinity, NaN and overflow tests
and a branch to a helper. The Karma solver (Engine.dll, Intel-compiler SSE over 4x4 blocks) is
almost all such ops.

- On by default (`RS3_SSE_FAST=1` or unset): guards are MXCSR's control bits (round to nearest, no FTZ/DAZ, every
  exception masked) and a NaN operand. Result bits are the hardware's; the sticky flags (MXCSR
  bits 0 to 5) of the inline forms are not kept. No 1.60 game DLL reads them (`stmxcsr` is only
  in `msvcr71.dll`).
- `RS3_SSE_FAST=check`: also runs the helper on every inline form, compares the result bit for
  bit and counts differences: `live.json` `jit.sse_fast_mismatches` (0 expected).
- `RS3_SSE_FAST=0` turns it off (the exact-flags lowering).

## x87 compare-and-branch fusion (`RS3_X87_FUSE`)

The game's float compares are `fcom*` (or `ftst`), `fnstsw ax`, `test ah,imm` (condition bits only) or `sahf`, then a
`jcc`. With fusion, when all four (five with the `wait` of `fstsw ax`) are in one translated block, the `jcc` branches on a float compare of the
compare's two operands instead of waiting for the status word to reach AH. The four instructions are still
lifted as without it: the status word is stored, AX gets the `fnstsw` value, EFLAGS are what the tail leaves, so
all guest state is the same; only the branch's dependency chain is shorter. Every other `fnstsw` and every
`fnsave`/`fnstenv` is untouched (`docs/re/x87-status-word-readers.md`).

- `RS3_X87_FUSE=0` (or unset): off. **The default is 0 until the bench verdict**.
- `RS3_X87_FUSE=1`: fused.
- `RS3_X87_FUSE=check`: fused, and the branch from the flags computed too; a difference stops the run with
  an error naming the `jcc`'s address (`x87 fuse mismatch`), and counts in `jit.x87_fuse_mismatch` (0 expected).

`live.json`: `jit.x87_fuse` is the mode (`off`, `on`, `check`); `jit.x87_fused` counts fused sites in the
translations made so far, cumulative like `jit.code` (a re-translation, or a region's spliced copy, counts
again). It is not a count of branches run.

## x87 specialised for CW 0x027F (`RS3_X87_SPEC`)

The game runs almost all the time with the FPU control word 0x027F, or 0x023F as MSVC's `_controlfp` writes it
(53-bit precision, round to nearest, all exceptions masked; bit 6 is reserved). Under it the generic inline
x87 forms' rounding- and precision-control conditions are constant: arithmetic and `fsqrt` are exactly the
f64 operation, `fst m32` is the f32 conversion, `fist(p)` and `frndint` round to nearest. With
specialisation, a translation that has such an instruction checks where it is entered that the control word
is 0x027F in precision, rounding and the six exception masks (`cw & 0x0F3F == 0x023F`; the reserved bits
and the ignored infinity-control bit 12 change nothing) and leaves when it is not; that address is then
translated generically for the rest of the run (as `EXIT_REDO` does for one instruction), and every
translation holding it is made again (a region with it as an inner block then has no guard there). In a translation that can
change the control word itself (`fldcw`, `fninit`, `fnsave`, `fnstenv`, `frstor`, `fldenv`), the check runs
at the top of every block that has something to specialise, and a block's specialised run ends at the first
such instruction. Results, stores, TOP, tags and the status word are the generic path's bit for bit.

- `RS3_X87_SPEC=cw` (or unset): specialised. **The default** since the bench verdict (Embassy
  observe, 10 pairs: frame p50 -4.2 ms against the same binary with it off, "better").
- `RS3_X87_SPEC=0` (or `off`, `false`, `no`): off (the generic forms only). An unrecognised value prints a
  warning and runs with `cw`.
- `RS3_X87_SPEC=check`: specialised, and every specialised instruction checks the control word too; another
  one stops the run with an error naming the instruction (`x87 spec mismatch`), counted in
  `jit.x87_spec.mismatch` (0 expected). This is what catches a missed control-word change.
- `RS3_X87_SPEC_LOG=1`: one stderr line per guard exit (`[x87-spec] guard exit at ...`: address, control word,
  TOP, blocks run so far).

`live.json` `jit.x87_spec`: `mode`; `sites` and `guards` (specialised instructions and guards in the
translations made so far, cumulative like `jit.code`); `guard_exits` (guards that found another control
word); `exit_cws` (those exits by the control word found, hex); `generic_eips` (the addresses translated
generically since, hex); `mismatch`; `top_samples`,
`top_eips` and `top_at_entry` (TOP sampled at about 1 in 64 guard passes, `{eip: {top: count}}` for the 128
most-sampled addresses: the data for the constant-TOP decision, par+ spec 1.3).

### Pawnless terrorist AI guard (`visible_terrorist.rs`)

`AR6TerroristAI::execCallVisibleTerrorist` (R6Engine.dll build 412) calls `APawn::IsAlive` on every
other terrorist AI's pawn without checking there is one. Twi's Tango AI can outlive its pawn, and
that read crashed the game (2026-11-29, Safe House). The call goes through the host: no pawn
counts as not alive. `live.json` `visible_terrorist_skipped` counts the pawnless AIs skipped;
`RS3_VISIBLE_TERRORIST_FIX=0` keeps 1.60's behaviour; the launch prints `[visible-terrorist]`.

### Stale static mesh batches (`staticbatch.rs`)

1.60 draws a static mesh actor from copies made when the level loads, and a script that gives the actor
another mesh leaves them as they are: the old mesh is drawn, and after a garbage collection the game can
crash. The launcher empties the actor's list of copies then, so it is drawn from its own mesh. `live.json`
`static_batch` counts the actors: `mesh_swaps` (another mesh) and `lost_materials` (at a collection, a copy
with a material the actor no longer refers to); `RS3_STATIC_BATCH_FIX=0` keeps 1.60's behaviour; the launch
prints `[static-batch]`. See `docs/re/static-mesh-batches.md`.

### Shadows on the level's walls and floors (`projlist.rs`)

1.60 reserves too little space for a shadow or decal that covers part of a wall wholly, and writes past the end of a
vertex buffer when the shadow comes last in it; the game can crash later. The launcher counts the triangles before the
shadow is drawn. `live.json` `projector_lists` has the lists `drawn`, those `corrected` and the `triangles` they were
short; `RS3_PROJECTOR_LIST_FIX=0` keeps 1.60's behaviour; the launch prints `[projector-list]`. See
`docs/re/projector-draw-lists.md`.

### Briefing voices (`RS3_VOICE_BANK`, `voicebank.rs`)

A mod that asks for a clean-up of the sound banks while the briefing page opens stops the voice that has
just started and unloads all of them. The launcher keeps a marked bank through a clean-up while a voice
speaks from it. `live.json` `voice_banks_kept` counts those; `RS3_VOICE_BANK=0` keeps 1.60's behaviour; the
launch prints `[voice-bank]`. See `docs/re/briefing-voices.md`.

### Script loop limit (`RS3_RUNAWAY_LIMIT`, `runaway.rs`)

1.60 ends the game with "Runaway loop detected" when scripts make more than 1,000,000 jumps in one
tick. A 12-man squad start on a big custom map with a mod pack goes over that without any endless
loop. The launcher raises the limit in the loaded `Core.dll` (build 412 only, in memory only) to
10,000,000, in the test and in the message. `RS3_RUNAWAY_LIMIT=<jumps>` sets another limit (up to
2147483646) and 0 keeps 1.60's; any other value is named in the log and ignored. The game's own
`-norunaway` still turns the message off. `live.json` `runaway_limit` is the limit set (null: 1.60's);
the launch prints `[runaway]`. See `docs/re/runaway-limit.md`.

### A request for 0 bytes (`malloczero.rs`)

The allocator we start the engine with stops the game at a request for 0 bytes; the original's gives a small block. The launcher
takes that check out of the loaded `UCC.exe`, in memory only, and prints `[malloc-zero]`. See `docs/re/malloc-zero.md`.

### Guest access faults (`live.json` `jit.faults`)

Counts of access faults in translated code since start: `access` (all), `to_seh` (given to a
guest exception handler; the rest end the run), `resumed` (a handler continued at the
faulting instruction, which reads the registers there) and `caught` (a catch unwound past the
faulting frame). They decide whether translated code must keep registers exact at every guest
access (translator-v2 spec section 11): if play shows `resumed` at 0, it need not.

### Fast registers (`RS3_FAST_REGS`, `live.json` `jit.fast_regs`)

On by default with MMU checks. Translated code keeps guest registers in host registers and
stores them to `Cpu` only at its exits and helper calls, instead of on every write; ESP and
EBP are still stored on every write. At a guest access fault the others hold the value of the
translation's last store point, so a handler that resumes at the faulting instruction would
see stale values; one that unwinds to its frame (the engine's guard blocks) works. `crash.txt`
says so under `== fault ==`. `RS3_FAST_REGS=0` keeps every register exact at a fault.
`jit.fast_regs` is whether it is in effect.
