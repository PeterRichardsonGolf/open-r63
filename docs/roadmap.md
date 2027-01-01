# Roadmap

Where the project stands and what is left. `NOW.md` holds the short current state; this file is the plan of record.

Sizes: S under a day, M a few days, L one to two weeks, XL several weeks.

## Priorities

1. **Performance toward par with the original, with exact speed-ups only.** No nerfs: budgets or caps are opt-in settings, off
   by default, and named as nerfs. The cost that grows with pawn count is line checks, not shadows.
   - Native execution is the default on Linux and Windows x86-64 (`RS3_EXEC=jit` runs the translator). The x87 control-word
     specialisation is on by default.
   - The octree walk on the host is exact (check mode: 317,686 line checks, 0 mismatches) but slower on the fight scene.
     Next: profile a host run. The suspect is host-to-guest calls per box hit (`GetPrimitive`, `LineCheck`, `PushBytes`). If
     so, park it (off by default) and make host-guest calls cheaper in the JIT.
   - Then, each exact: the pawn shadows' cost found and ported; the ragdoll physics loop on the host; a native `AllActors`
     iterator; cheaper host-guest calls; three JIT proposals (cheaper block exits, call/return chaining, fewer flag spills).
   - Bench scenes: the observe scene no longer reaches Embassy, and a direct `map` script start leaves the gear menu's
     weapon video playing (about 21% of a frame in marker compares) (S each).
2. **No game hashes in the source.** Done: the FNV-1a gates in `hle.rs`, `hle/math.rs`, `hle/skin.rs` and `hle/trisort.rs` are
   gone, and so are the literal opcode runs of the D3DDrv block copy, the hit-test lock hint and the script profiler's
   call-outs. Every gate is now the module's PE header numbers (`data/pe-identity-1.60.csv`) plus structural facts (length,
   call targets, import slots, data RVAs, internal branches; decoded instructions where a hook needs them), in
   `hle/identity.rs`. The default ports also take first-use verification: their first 1000 calls on the player's machine
   are compared with the translated original; a call that differs gets the original's result and turns the port off. The
   outcome (on or off) goes in `~/.local/share/rs3/cache/hle-verified.json` under the port's host code version and a
   local fingerprint of the code it checked, never in git. `tests/hle_identity.rs` fails on any 64-bit literal in the HLE
   sources. The same gates cover the JIT's `_ftol` replacement and the game-code hooks (centre optics, FOV, pick adjust,
   widescreen reticle, HUD name fit, crouch test, shadow probe) and the reflector's `FName::GetEntry`. A byte grep over
   every crate's `src`, `tests`, `examples` and `build.rs` is a tripwire: it flags comma-separated runs of 8+ `0xNN`
   literals, string literals of 16+ hex digits, and small byte-array constants that add up to 8+ bytes in a file, outside
   a short, reasoned allow-list (our own stubs, GUIDs, scancodes, test vectors); other spellings of bytes are not caught.
3. **More Community Edition parity** and the **widescreen HUD and menus** (sections below).
4. **Backlog order:** collision, Fast orders, bind pages with the native bridge and overrides, door-jam leftovers, the own
   AI, then team heal, knife, operator faces.
5. **Backlog items that each need a spec first:** record/replay at the platform boundary with a state-checksum drift finder;
   settings origin tags (Original vs Enhancement); a network test kit for multiplayer; a renderer and UI audit.

## In progress

| Work | State |
|---|---|
| Octree walk on the host | Built, exact, slower on the fight scene; profiling is next (above) |
| Own AI framework, slices 1-2 | Most tasks done and reviewed. The navmesh is parked: its gate failed, so the AI runs with `ai_nav` forced off and a mesh fix follows the slices |
| Testing environment | Four parts: fixed game time, locked run folders, a load gate, a suite runner. The first tasks are done |
| Fast orders | Merged. Needs a play test |
| Breach fixes | Merged (hole decal at the latch, including a door at 90 degrees and the Bank's swung leaf; shotgun out; no Bank crash). Needs a play test |

## Milestones

The translate-first design's R-milestones replaced the engine design's M0-M7 (translate the original DLLs, then rewrite
function by function). The asset and map viewers were dropped.

| Milestone | Status | Evidence / gap |
|---|---|---|
| R0 package reader, natives table, `rs3` CLI | done | `ue-package/tests/game.rs`; `data/natives-1.60.csv` |
| R1 translator spike | done | `x86-jit/tests/golden/` against Wine |
| R2 Core boots (UCC) | done | `x86-jit/tests/game_ucc.rs` |
| R3 window + main menu | done | `rs3-launch/tests/game_launch.rs`, `game_parity.rs` |
| R4 single-player mission + sound | done; campaign loop untested | `game_mission.rs`; no campaign/save test |
| R4b movies (Bink) | done | `tests/bink.rs`; loading-emblem marker fill |
| Audio on the device clock | done | `crates/dsound/src/engine.rs`; winmm `waveOut` through the mixer |
| Dev environment | done | `rs3-launch/src/devenv/`; crash bundles name the script stack, objects and heap blocks in registers; replay from launch (`replay.json`, seed, dt); object census; F12 `draws.jsonl` |
| Translator v2 / perf | built; **par not met** | MMX/SSE lowering, x87 lazy, host skinning, Core math HLE, flat chaining, `RS3_SSE_FAST` (default on), inline MMX mixer ops, short REP strings, fast registers (default on), JIT seed. Exact register recovery at faults failed |
| Controllers | done for the Steam Controller; other pads built | `rs3-pad`; controls (D-pad rule, acks, swipe), controller menu mode phase 1. Xbox-style and DualSense pads play through SDL3 with the same layout; tested with virtual pads, not with every real one |
| R5 parity + mods + platforms | partial | Mod profiles; most EnhancedRS3 settings shipped (below). Widescreen UI and macOS not done. Windows: whole missions played on one PC (Windows 11, Intel, NVIDIA), directly on the processor; Windows 10 and AMD processors not tested |
| R6 multiplayer (original 1.60 protocol) | not started | `win-api/src/winsock.rs` named traps; `WSASocketA/W` fail offline |
| R7 distribution | started | Steam finder and build check in `rs3 setup`; release workflow (`.github/workflows/release.yml`), run once by hand on 2026-12-22; `tools/check-glibc.sh`. GPL-3.0-or-later (`LICENSE`); CI (`.github/workflows/ci.yml`) builds, tests and lints on Linux |
| R7+ function-by-function rewrite | begun | On the host, exact under `RS3_HLE_CHECK`: skinning, Core math, triangle sort, `FConvexVolume` Box/SphereCheck, D3DDrv block copy and array constructor, the octree walk (slower, see Priorities). Collision leaves and the ray-box leaf alone lost (parked / reverted) |

## Design decisions
- Par with the original and EnhancedRS3 parity come first, then what only some gamepads have.
- ECT keeps its full-auto-only SMGs and LMGs; a client default-fire-mode setting covers weapons with more than one mode (open).
- Stuck squad AI is fixed in the engine or AI, not with a pad binding.
- VoiceMod stays in the pack's main mod profile; `bReticleGlassMask=False` in the overlay stays.
- No hashes of Ubisoft's or the pack's bytes in the repository (addresses and lengths only; fingerprints are computed on
  the player's machine).
- Beat native, not just par. Prove each change exact and read deterministic counters; play judges feel. Benchmarks compare
  numbers only within one machine, and a long A/B on a shared machine is not trusted.
- The fast-move badge is off the LB team rose; group tags have no foot ring, anchor on the head and do not show through walls.
- The LB order wheel is retired; the 8-way command wheels of the modern commands replace it (phase 1: the door wheel and
  Stack & Check).
- Fast registers are on by default. Search carefully (teams clear rooms cautiously) is built.
- Parity, never hiding: broken content is fixed to match the original (the Eotech 2018 stays unhidden). Stock FOV is
  `fov = 0`.
- No nerfs: performance work keeps the output identical; any reduction is opt-in, off by default.
- The Fast order goes out as a normal order, with a log line, when no ECT is loaded; a Fast token's run share counts only
  the Fast legs (the charge placement is exempt; the lead stays the pawn it was).
- In a test scenario, teammates are on only when it needs them.
- Native default on Linux first, then on Windows (since 2026-12-28), then the JIT proposals. The JIT stays the way back on both, and the macOS path.
- The navmesh is parked after its gate failed. The own AI continues without it; climbs only, not gated.

## Open work by area

Grouped by area, not by priority.

### Performance
| Item | Status | Evidence |
|---|---|---|
| Where the frame goes | measured | Frame about 74% translated code spread thin; particles' line checks grow with pawn count; shadows off gains about 1 ms (not 40%); AI script about 1%; Karma 25% of a kill frame before `RS3_SSE_FAST` |
| Plan tool `rs3 plan` | done | `crates/rs3-plan/`; reachability not checked; no MCP server |
| Bench scenes | done, two gaps | Scenes `stand`, `fight`, `observe`, `observe-rooms` (all 58 Embassy rooms), `map-stand`, `map-fight`, with `RS3_FIXED_FPS`. Gaps: see Priorities 1. The fight scene is not deterministic |
| Octree walk on the host | built, slower | See Priorities |
| Host-guest call cost | not started | Every host function that calls back into the game pays a full exit; the octree walk's loss points here (M-L) |
| Pawn shadows, ragdoll loop, `AllActors` | not started | Exact ports only (Priorities) |
| `fucompp`/`fnstsw`/`sahf` fusion, side exits for other helpers | not started | (M-L) |
| Disk cache of machine code, worker translation, AOT | not started | JIT seed and per-run list done (`devenv/jitlist.rs`) (L each) |
| Render-submission thread; audio and file I/O off the game thread | not started | Measure first (M) |
| Native profiler of the original | partial | Run under Proton; the tail of the profile is unreviewed |
| Hitch diagnostics (`RS3_KEA_NOSSE`, sampler EBP walk) | unmerged | |
| Opt-in shadow distance cap | not started | A **nerf**: opt-in only, off by default (S) |
| SMC write watch, VEH memory checks, JIT arena limits | not started | need unverified (S-M each) |

### EnhancedRS3 parity and client settings
| Item | Status | Evidence |
|---|---|---|
| `settings.toml`, anisotropy, FPS limit, skip intros, mouse 4/5, brightness, SMAA, colour grade | done | `rs3-launch/src/settings.rs`, `d3d8/src/gpu/smaa.rs` |
| FOV setting | done | `fov.rs`; `fov = auto` is `FieldOfView = 1`; a new player has `auto-unless-mod` |
| Widescreen hip reticle, HUD weapon-name fit, planning lag, alt-tab GPF | done | `reticle.rs`, `hudfit.rs` |
| Centred optics (`CenterOptics`) | done | not checked in play; overlays stay 16:9-stretched (EnhancedRS3's 4:3 confinement is separate) |
| Eotech 2018 sight | done (parity) | Ring oval fixed; at stock FOV it lines up as in retail; low glass at 106 FOV matches the original under Proton |
| Native execution on x86-64 | steps 0-3 done; default on Linux and Windows x86-64 | `RS3_EXEC` unset means `auto`. Runs the game's 32-bit code directly on the CPU in a 32-bit code segment, as Wine's WoW64 does under Proton, instead of translating it. On Windows, where one PC has played whole missions with it, a run that ends without a report sends the next one to the JIT. The JIT stays the way for macOS |
| Exterior sweep order | idea | A Search variant for Terrorist Hunt: an AI-led team sweeps the map's outdoor areas, the most tedious part of big maps, while the player clears inside. Builds on the Search order (ECT-driven, no waypoints). Open: how the game marks outdoor space (zone or navigation-point flags in 1.60), the order of the sweep, what the team does when done (M) |
| Rainbow count cost | not started | Measurement only (no nerf): bench series, Embassy observe, 1 team (4 operators) vs 3 teams (12), 10 pairs. Needs a 1-team copy of the observe plan. Prior evidence: AI scripts ~0.2 ms; per-pawn cost is shadows (projectors), skinning, line checks; terrorists and fights dominate (S) |
| Map menu QoL | not started | The mission and map lists are long and flat (the CE pack plus custom maps: 170+ maps). Categories (campaign, pack, custom, Iron Wrath, Athena Sword, shoot house `[SH]`, Thunt-only), search by name, and filters (game mode, planning works, size), plus hiding maps without moving files. Pad and mouse and keyboard both. Script-side or launcher-side is open (M) |
| Retail pad mod | not started | Our pad layout and roses on the original game (Steam, under Proton or Windows) as UnrealScript: 1.60 `WinDrv` has DirectInput joystick input (`UseJoystick`, off by default) that reaches script as `IK_Joy1..16` and `JoyX/Y/Z/R/U/V`. One package with `SmartTarget.u`: tap/hold, roses, menu awareness, door notches, aim friction, read from game state. XInput parity is enough; no gyro, no trackpads. First check under Proton that `UseJoystick=True` delivers the buttons and both triggers (DirectInput's XInput path often puts LT and RT on one axis). Design ideas: a D-pad command wheel, a posture toggle, aim assist (M) |
| Sight alignment fixes | not started | The HK416A5 + Eotech 2018 sights sit wrong on retail too, so ours matches. Fix later as opt-in pack-content corrections (default stays retail): survey every gun and sight pair for misaligned ones, then correct their offsets (S-M) |
| Reticle switching on every sight | not started | In the pack only `LegacyHolo` (the Eotech 2018), `LegacyHybrid`, `LegacyECOS`, `OpticsScope` and `OpticsRomeo` override `AltTap`; the EXPS3 (`OpticsEotecheb`/`et`), Aimpoint, RMR, FastFire and others inherit `OpticsBase.AltTap`, which only logs. `R6ReticleColors`' panel colours only the red-dot and ACOG families. Plan: our own opt-in script layer (pack files untouched): tap Alt aimed steps through reticles, hold cycles colour, as the 2018 does. Reuse only what the pack ships: its sights' reticle shaders and textures (`optics20_t`, `opticsaddon_t`), the 2018's patterns and `R6ReticleColors`' colour variants. The Aimpoint's dot is too small, so it gains the pack's bigger dots (S-M) |
| MSAA | done | `msaa` |
| Shadow resolution | done | `shadow_resolution`, `shadow_detail`, up to 2048 |
| Aim and menu sensitivity | done | `look_sensitivity`, `cursor_sensitivity` |
| Hold/toggle aim and lean, dash speed, unlock-all, `autoexec` | partial | only the pad follows `bHoldAim` (M) |
| Zoom snap, own shadow after pause, crosshair when zoomed | done | `zoom_ramp`, `own_shadow`, `hide_crosshair_zoomed` |
| Zoom after operator change, HUD edge artifact | not reproduced | zoom: candidate `OpticsBase.Tick` screen-ratio cache, untested (S-M each) |
| EAX 3 reverb, display mode, native render size, key names, spark timer, fps auto | done | hit-test batching not built; multiplayer fixes are notes for M6 |
| Credits in the client | partial | `CREDITS.md`; no in-client display (S) |

### Widescreen HUD and menus (XL)
| Item | Status | Evidence |
|---|---|---|
| In-mission HUD at 640x480 proportions, sharp text, clean tile edges (EnhancedRS3 port) | done | `hudwide/`, `widescreen_hud` |
| Stock rose round and at its 640x480 proportion; optics, device masks and NV cone confined to 4:3 | done | `game_hud_wide_rose`, `game_hud_wide_optics` |
| HUD size (`hud_scale`) and the ultrawide area (`hud_max_aspect`) | done | `game_hud_wide_size` |
| Original HUD: a switch per mod profile, the game folder's `textures/R6HUD.utx` in place of the mod's | done | the launcher's Mods page; `original_hud.rs` |
| Automatic FOV for the aspect ratio | spec next | - |
| Menus, cutscenes and the console window at the game's resolution | not started (display modes: every common resolution is listed and the desktop mode is always found) | L |

### CE parity
| Gap | Status | Size |
|---|---|---|
| R6HitMarker cue (`waveOut`) | done; no scripted scene fires at a terrorist, so unexercised | - |
| DARE proxy chain, forwarded exports, UCRT/SSE2 in mod DLLs | done | - |
| PMCCommand and Zombie Extraction textures | done (importer) | - |
| CE observer helmet camera shows the helmet | done | - |
| ASI plugin `R6TeammateCollision` | not loaded: launcher ASI step or native hooks | M / L |
| Pack's `Mods/RavenShield.mod` (OpenRVS, render and smoke fixes) | copy into `ce-base/Mods` | S |
| Zombies, Merc2, ModU, Iron Wrath 2 in the in-game Mods menu | layer them in, or document the profile switch | S |
| Guide user.ini aliases (recoil, `hold_zoom`, `irons`) | optional overlay merge | S |
| EnhancedRS3 OwnShadow, ShadowResolution, ZoomRamp, SparkThrottle | reproduce each first | S-M each |
| Discord presence (`wsock32` proxy) | low value | S-M |

### Mods
| Item | Status | Evidence |
|---|---|---|
| A better mod and content loader | idea, needs a spec | Replaces today's mod profiles (one launch profile per mod) |
| Overlay ini seeding, `reseed-ini`, mod-switch return, modded-profile bench | done | `ini_seed.rs` |
| Tango AI never loaded (class default copied down) | done | the original's behaviour not compared |
| ECTFix companion patch and AI fixes | done | `mods-src/ect-fix/`; never run headless or played |
| Mission leak (mod Interactions keep level actors, `NotifyLevelChange` delivered; the server list page's `OS` emptied at a level change) | done | 8-mission accumulation not run |
| Gadget hiding (`hidden_gadgets`) | mechanism kept, unused | parity chosen (Eotech 2018 unhidden) |
| Boot into a third-party mod without OpenRVS | not started | still `ForceStartMod` (S-M) |
| Missing-class safety (log, fall back to vanilla) | not started | (M) |
| All-profile check | not started | `game_modprofile.rs` has 2 tests (M) |
| Default fire-mode setting | not started | (S-M) |
| Proxy DLLs refused at import only | partial | no load-time guard found (S) |
| Custom Map Pack in game; SupplyDrop.mod lists the missing `R6TacticalAI` | open | |

### Squad AI and orders
| Item | Status | Evidence |
|---|---|---|
| Stuck squad AI (crouch test, `PickActorAdjust` assert) | done | the red-team ladder stall is covered by ECTFix's ladder wait |
| SmartTarget mod: roses, smart commands, group select, group tags, order voices, "can't do that" retry | done | `mods-src/smart-target/`; play feel unchecked for most |
| Search order (AI-led sweep for the last terrorists; Search carefully) | done | a moving climb is never cut and a hung member is put back; ECT ladders (Residential Trauma), voice/HUD text, pad on hardware unchecked |
| Leader death: teammates hesitate | telemetry only | `[ECTFix] squad` lines |
| Teammates stuck in doors or on each other | telemetry only | `rainbow_stuck`; no stock-ECT vs ECTFix A/B |
| Regressions reported between play builds | not reproduced | `RS3_FIXED_FPS` and a pinned MXCSR make a bisect repeatable |
| Own AI framework, slices 1-2 | in progress | See In progress. Radio barks later |
| Fast order | merged, play test pending | ECT-driven run pace for a team order; breach-token and charge-placement fixes done |
| Breach fixes (hole at the latch incl. 90 degrees and the Bank's swung leaf, shotgun out, no Bank crash) | merged, play test pending | |
| Why stock `MoveToward` ends a running leg early near a teammate | open | Fast orders work around it |

### Renderer, audio, video
| Item | Status | Evidence |
|---|---|---|
| Crosshair vanishing after an operator switch | fixed host-side (`reticle_guard`) | play check open |
| Black streaks, sky wedge, white Reap-IR lens | open | take an F12 mark at the artefact and read `draws.jsonl` |
| Heat vision through the Reap-IR | telemetry only | `vision_state`; Proton oracle of the same view not done |
| Planning screen blank on a custom map | done | `Clear` honours viewport and rects |
| Fog | not started | `d3d8/src/gpu/shader.rs` (M) |
| Cube maps | done 2026-12-21: reflections on scope glass and gun metal | |
| Programmable vertex shaders, state blocks | not started | declarations done (M each, when used) |
| ps.1.4 | partial | terrain translator; coverage unverified (M) |
| EAX, 3D cones, Doppler | EAX 3 reverb (listener, room, per-voice send bus) done; cones and Doppler not started | (L) |
| Music through loading screens | not started | The starved-stream symptom is mitigated (the stream goes quiet instead of looping), but no code gives the stream thread turns during a level load: `run_other_threads` is called only from the per-frame loop. Idea: pump it from the loading-progress call (M) |
| Icy-blue left hand in lessons | not started | (S-M) |
| `BinkGetSummary` divide by zero on the CE `RS_Intro.bik` | open | |

### Crashes and stability
| Item | Status | Evidence |
|---|---|---|
| Oil_Refinery mission start (SupplyDrop) | fixed | New heap blocks read as zero (`RS3_HEAP_ZERO=0` turns it off); 1.60's static-mesh batcher reads `m_Batches` past its count |
| Search after a restart; pawnless Tango AI in `CallVisibleTerrorist` | fixed | |
| GPF in `InteractionMaster.Process_Tick` | not reproduced | crash bundles now carry what it lacked |
| Second scripted mission after a foreign Embassy plan (8/8) | open | `FLevelSceneNode::Render` on a destroyed `R6PlanningCtrl`; the menu flow never hits it |

### Input
| Item | Status | Evidence |
|---|---|---|
| Roses, door rose, hold-to-aim, D-pad door taps, gear-rose night vision, advanced commands, LB double tap, aim-assist lock | done | `rs3-pad`, `SmartTarget*.uc`; most unchecked in play; LB tap window (0.25 s) and lock friction (0.35) are guesses |
| Controller menu mode | phase 1 done | phase 2 focus model (Training/Campaign buttons) open (M) |
| Team colour on the host wheel | open | (S) |
| Controller prompts in help text | not started | (M) |
| Xbox-style pads and DualSense | built, through SDL3 | One pad plays at a time (`pad_device`); chords for what sits on the Steam Controller's grips; gyro aiming where SDL3 reads the gyro. Open: a test with real pads of each kind; the DualSense's touchpad and mute button (M) |
| Steam Deck's own controls | not tried | (M) |
| WM_CHAR | done (US layout) | no Caps/NumLock |

### AI commander (idea), opt-in, later
An LLM commander directs the squad live; the squad AI still fights. Not started.
- **Stage 1:** observe and call go codes, hold and regroup through the session `control` file,
  fed by the guest reader and watcher (`devenv/guest_reflect.rs`, `watch.rs`).
- **Stage 2:** write a plan at level load with `rs3 plan write`.
- **Stage 3:** command the other team.

End goal: multiplayer-quality matches with bots, ECT-level squad AI on each side, bots in M6 slots.

### Online (R6), distribution
- Sockets over `std::net` (L); R6GameService and the 2020 patched-DLL decision, server list, join
  by IP (L-XL); dedicated server (L); interop with the original and community servers (M).
- Steam library finder, 1.60 build 412 check (by facts, no hashes), first-run flow (M-L).
- Windows: reports from Windows 10, from AMD processors and from more PCs (S); Steam Deck (M-L); macOS and ARM64 (XL).
- Licence: done (GPL-3.0-or-later). CI with clippy: written, first run on GitHub pending (S).

### Tests, docs, housekeeping
- **Testing environment:** fixed game time at 20 fps, locked run folders, a load gate, a suite runner (four parts).
- **Backlog items, none started, each needs its own spec first:**
  - Record/replay at the platform boundary, with a state-checksum drift finder (M-L).
  - Settings origin tags: mark each setting Original or Enhancement (S-M).
  - A network test kit for multiplayer: fake links, bad-connection links and a lab table (M-L).
  - A renderer and UI audit: decals, gamma at load, UI clip restore, font lookup per text run (M).
- Campaign loop test: new campaign, plan, mission, save, reload (M).
- Guest bugs from `docs/ue-gap.md`: `set Engine.Actor DrawScale 1.0` gives a guest Critical;
  `demoplay` fails; `memstat` totals look fixed; menu replay after Open Entry fails.
- Minor translator gaps: `punpckl*` m32 over-reads 64 bits.
- Unverified: GPU device lost after 27 offscreen renderers in one test binary (worked around).
