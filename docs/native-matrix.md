# Native execution: the feature matrix in both modes

Step 2's gate: every row passes in headless game tests with the JIT and natively.
The tests are the normal suite's; only the backend differs:

- JIT: `tools/test-jit.sh -p rs3-launch` (`RS3_EXEC=jit`; until 2026-12-09 the default everywhere; since then
  native is on Linux x86-64, and since 2026-12-28 on Windows x86-64, so plain `cargo test` there runs natively, falling back to the JIT only if the machine refuses).
- Native: `tools/test-native.sh -p rs3-launch` (`RS3_EXEC=native`, and `RS3_EXEC_REQUIRE=1` so a refused native
  start fails instead of passing on the JIT).

Both runs use the normal suite's smart-target env (`RS3_SMART_TARGET_LAYER`, `RS3_REQUIRE_SMARTTARGET=1`).

| Row | Tests | JIT | Native |
|---|---|---|---|
| Boot to menu, Training | `game_native_boot`, `game_launch`, `game_mission` | green | green |
| Embassy, Oil Refinery + SupplyDrop, ECT AI (`ECTFix`), Iron Wrath | `game_map_start`, `game_ladder_team`, `game_search*`, `game_modprofile`, `game_cqb_entry`, `game_mod_maps` | green | green |
| Pad (XInput, DualSense, Steam Controller), M&K, every rose, D-pad holds, the map | `game_menu_pad`, `game_smart_cmd_wheel*`, `game_smart_gear_rose`, `game_smart_roe`, `game_smart_cmds`, `game_smart_cmd_list*`, `game_smart_cmd_fixes` | green | green (`game_smart_cmd_fixes`: see notes) |
| Smart target, aim assist, optics, FOV, reticle, HUD fit, pick adjust, visible terrorist, obscam, crouch test, gadget hide, class defaults | `game_smart_*`, `game_aim_lock`, `game_center_optics`, `game_reticle*`, `game_observer_cam`, `game_gadget_hide`, `game_tango`, `game_holo_window`, `game_heat_vision`, `reachable_crouch` | green except `game_smart_stack_check` (both modes) | green except `game_smart_stack_check` (fails under the JIT too, see notes) |
| Search order, mission leak, menu cap, render-hud list (F12), marks, input record and replay | `game_search*`, `game_mission_leak`, `game_render`, `game_devenv`, `game_watch` | green | green |
| Audio (dsound/EAX), video (media), the F10 panel | `game_devenv`, `game_engine_stats`, `backend_pick` (F10 backend line) | green | green |
| Settings and profile ini | `game_modprofile`, `game_launch` | green | green |
| Every other game test (fidelity row) | the rest of `crates/rs3-launch/tests/game_*.rs` | green (`game_breach` 42/42) | green (`game_breach` 42/42) |

Runs (test machine, 2026-12-05/06; native runs n1 to n4 on the branch's code as it reached each fix, the last of each
binary on d9f5655f or later):
- Native: every rs3-launch test binary but `game_breach` green, plus `RS3_NATIVE_CPUID=patch` `game_native_boot`
  (17 `cpuid` sites patched in 6 modules, boot and mission). `game_smart_cmd_fixes` and `game_smart_pick` failed
  once in n3 (the player shot in scene 2; another operative in the sampled ray) and passed on the rerun: both run
  on the host clock with no fixed seed, so their scenes scatter run to run in either mode.
- JIT (j2, every binary but `game_breach`, code d9f5655f): 92 binaries green. `game_observer_cam` failed once
  (the helmet camera never reached) and passed on the rerun; `game_smart_pick` failed in 2 of 3 JIT runs and 1 of
  2 native runs: it is flaky in both modes, not a backend difference.
- `game_smart_stack_check::the_team_holds_after_the_check_and_a_second_tap_does_not_send_open_and_clear` fails in
  both modes on this branch (the second check is a crack, not the heartbeat sensor): not a backend difference.

Native fixes the matrix needed (each with a synthetic test): the millisecond clock (`timeGetTime`,
`GetTickCount`) natively through the host, not the `rdtsc` stub; the hang watchdog's allowance per frame;
`game_hle` asserting the native port set.
- `game_breach`: JIT 42/42 (15,203 s). Native 42/42: 35 on d9f5655f, then the 7 the watchdog had stopped (Core's
  calibration under the virtual clock) on 244fbf43.
- Not rerun on the final head (244fbf43): the native fixed-rate binaries other than those 7 (`game_ladder_team`,
  `game_search*`, `game_smart_tags`, `game_smart_voice`, 35 breach tests) passed on d9f5655f, before the native
  clock stub; play-clock runs are unaffected by it.

## 2026-12-23: the Linux parts behind one interface

What native mode needs from Linux (signals, segments, `cpuid`, the time stamp counter, the reservation of the low 4 GiB) moved
behind `x86-jit/src/native/os/` and `guest-mem/src/vm.rs`, so that another system can be added. Nothing was meant to
change on Linux; these runs check that.

Tests, all natively on c90f503, all passed, none ignored: `game_native_boot` 1, `game_mission` 3, `game_devenv` 6, `game_mod_maps` 2,
`game_load_slices` 1, `game_hle` 1, `backend_pick` 9, `backend_fallback` 1, and the native tests of `guest-mem`, `x86-jit` and the
sampler.

Frame times: the Embassy observer scene on screen at 1920x1080, both builds natively, 5 paired rounds on one machine whose display
runs at 60 Hz. Medians of the rounds; the interval is the 90% interval of the mean paired difference (after minus before), and its upper end is
the largest slowdown these rounds leave likely, not a hard limit. "Inconclusive" means that a slowdown above the margin is not ruled
out.

| Builds | Number | Before | After | 90% interval | Result |
|---|---|---|---|---|---|
| e241c6e, e6fa0d2 (no translation list natively) | frame p50 | 16.690 ms | 16.700 ms | -0.072 to 0.053 ms | inconclusive (margin 0.051 ms) |
| | frame p99 | 22.968 ms | 22.780 ms | -5.787 to 2.087 ms | no change found; no margin was set |
| | game thread CPU a frame | 15.248 ms | 14.891 ms | -1.080 to 0.961 ms | inconclusive (margin 0.051 ms) |
| e6fa0d2, c90f503 (the interface) | frame p50 | 16.704 ms | 16.674 ms | -0.039 to 0.014 ms | not worse (margin 0.049 ms) |
| | frame p99 | 24.317 ms | 22.347 ms | -1.756 to 0.463 ms | no change found; no margin was set |
| | game thread CPU a frame | 15.541 ms | 14.846 ms | -0.962 to 0.128 ms | inconclusive (margin 0.049 ms) |

The display's rate holds the frame p50 near 16.7 ms, so that number would hide a small change; the CPU time does not have this
limit.

Crossings between the game's code and ours, e6fa0d2 against c90f503. The limit was 2% on the median of
`exec.crossings_per_frame` on screen, and **that number missed it**:

- On screen the median in the measured window was 11136 before and 11640 after, +4.5%. (All crossings divided by all frames: 11480
  and 11702, +1.9%.) The scene plays out differently every time: rounds of one build alone lie up to 14% (before) and 17% (after)
  apart. Five such rounds can neither show a difference of 2% nor rule one out.
- An extra check, made after that: with a fixed frame time and seed (`RS3_FIXED_FPS=20`, `RS3_SEED`, a recorded Embassy fight with a
  mod profile, 7600 frames, no renderer), two runs of each build made exactly the same number of crossings: 72,627,883, or 9556 a
  frame. The step was accepted on this check, not on the number on screen.

## 2026-12-24: the native tests on a Windows PC

The native tests of `x86-jit` now run on Windows as well, and all of `guest-mem`'s. Run with `tools/windows/run-native-tests.ps1` on
Windows 11 (10.0.26200) with an Intel Core i7-14700F: three rounds in a row, 112 of 112 tests each. On Linux the same list
passes too.

- Windows drops the FS base when it switches threads, and the repair works: 166 repairs in one two-second test that sleeps
  and spins in turn (105 to 218 in earlier runs).
- A privileged instruction in the game's code is an illegal instruction on Windows and a protection fault on Linux.
- Not run on Windows, because the parts are missing there: the hang watchdog (2 tests), the virtual time stamp counter
  (`native_tsc`, `native_moved`, `native_first_clock`, 2 tests of `native_visibility`).
- One processor and one Windows version so far. No AMD processor, no Windows 10.

### The game itself, natively, on the same PC

`rs3 play --headless` with `RS3_EXEC=native RS3_EXEC_REQUIRE=1`, drawn by the graphics card, no sound, each run once. All ended by themselves
without an error, and `exec.backend` was `native`.

| Run | Frames | Exit code |
|---|---|---|
| Training through the menus | 2112 | 0 |
| Penthouse, terrorist hunt, with a fight | 5002 | 0 |
| Embassy with the community pack, terrorist hunt, with a fight | 9002 | 0 |

Not covered: a window on a real desktop, sound, a mouse or a pad, a whole mission, frame times against the translator.

## 2026-12-25: mods on Windows, directly on the processor

One Windows 11 PC (26200), x86-64, runs without a window or sound; the picture was drawn. Each mod profile of the Community Edition pack
started a mission by `map`, and console steps called the terrorists to the team. 4,000 frames in each mode, one run each, on a
program built from 7fcc4f7. All twelve ended by themselves with exit code 0.

| Profile | Map | Calls answered by a terrorist, native / translator | Script warnings, native / translator |
|---|---|---|---|
| overhaul (Supply Drops, Elite Counter-Terror, SmartTarget) | Embassy | 105 / 105 | 252 / 224 |
| ironwrath | Docks | 39 / 39 | 46 / 44 |
| ironwrath2 | Docks | 36 / 27 | 11,501 / 11,499 |
| modu | penthouse | 99 / 102 | 34 / 758 |
| athenasword | Embassy | 0 / 0 | 36 / 36 |
| merc2 | penthouse | 0 / 0 (it does not know the command) | 3,880 / 3,880 |

- The runs had no fixed seed and no fixed frame time, so equal numbers were not to be expected. The warnings are the mods' own; why
  ModU has more of them in the translator was not looked into.
- One longer run, natively: the overhaul fight for 7 minutes, 31,600 frames, until the time limit of the test ended it. The game's heap was
  289 MB after 160 s and 299 MB at the end.
- The pack's own libraries (`r6modernmenus`, `r6communitycoop`, `r6inteltask`, `r6arcadeaudio`, `r6hitmarker`, `mp2game`) were
  loaded and ran directly. No profile needed the translator, so there is no list of libraries that do.
- Not tested: Zombies (no profile of its own on that PC), Merc 2 through its own menu, and mods that are not in the pack.

## 2026-12-25: frame times on Windows, directly on the processor against the translator

The same PC (Core i7-14700F, GeForce RTX 5060), one program for both, 1920x1080, no window and no sound; the picture was drawn.
`tools/windows/ab-frames.ps1` ran five rounds a scene, changed the order every round, and gave each mode one run beforehand that does not
count, so the translator knew the code already. `tools/perf/frame-ab.py` left out the frames before 900. Times are in milliseconds.

| Scene | Native p50 / p95 / p99 | Translator p50 / p95 / p99 | p99, native minus translator (90%) | Frames over 33 ms, native / translator |
|---|---|---|---|---|
| Penthouse, original game | 1.15 / 1.55 / 2.57 | 17.38 / 39.00 / 52.30 | -49.6 (-49.8 to -49.2) | 1 / 889 of 10,510 |
| Embassy as observer, overhaul profile | 2.40 / 2.85 / 3.25 | 19.41 / 40.73 / 55.02 | -51.8 (-54.8 to -49.3) | 1 / 1,022 of 10,510 |
| Embassy, a fight nobody dies in, overhaul profile | 5.54 / 8.02 / 9.44 | 105.62 / 175.34 / 202.18 | -183.3 (-197.4 to -166.8) | 1 / 5,505 of 5,510 |
| Embassy, a fight with deaths, overhaul profile | 5.61 / 8.06 / 9.76 | 54.09 / 109.18 / 137.49 | -126.4 (-133.0 to -120.1) | 0 / 5,165 of 5,510 |

- The fights end at frame 2,000 and the other two scenes at 3,000. A first series of the fights was stopped by the script's time limit,
  then 400 s, because one run of the translator took nearly that long. Its rounds are not in the table; both fights were measured again whole.
- The fights call every terrorist to the team at once, which is more than an ordinary mission asks for.
- Not measured: a window on a real desktop, sound, a mission of the pack's 2.6 version, a whole mission, another PC. Times from another
  machine must not be compared with these.

## 2026-12-28: whole missions on Windows, directly on the processor

The same PC, with a window, sound and a DualSense pad, the Community Edition pack's main profile (2.6): two missions, one of them at
3840x2160. Both runs ended by themselves without an error, and the logs show no fallback to the translator. Since this day native execution is
the default on Windows x86-64. Not covered: another PC, Windows 10, an AMD processor.
