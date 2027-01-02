# NOW

Updated: 2026-12-31. The short current state. Every open item is in the plan of record, `docs/roadmap.md`.

## What works
- **Single player** on Linux x86-64: missions and Terrorist Hunt, on the stock 1.60 game, the Community Edition pack and
  Elite Counter-Terror.
- **The native backend** is the default on Linux and Windows x86-64: the game's own 32-bit code runs directly. `exec = safe`
  in `settings.toml` (Safe in the launcher) runs the translator instead, which macOS will use.
- **The launcher** (`open-r63`): a window for mouse, keyboard and pad that finds the game and sets it up, keeps the mod
  profiles (import, rename, remove, restore, repair), changes the settings and the keys of our
  menus and orders, starts the game, and installs a new release. Setup, importing and starting the game also work with `rs3` in a terminal; the other changes of a profile and the
  release check do not. It is in the first pre-releases for Linux and Windows.
- **Mod profiles**, the widescreen HUD, most of EnhancedRS3's fixes, controllers (the Steam Controller, and Xbox-style
  pads through SDL3, not tried with every pad), and our two script mods,
  SmartTarget and ECTFix (prebuilt in `data/prebuilt/`).
- **Recent (0.1.0-pre.2):** the launcher installs a new release and goes back to the one before, "Report a problem" makes a zip
  without personal details, the start on Windows takes a fraction of the time, the slow frame ten times a second is gone, and graphics
  pipelines are built ahead of play.

## What is open
- **Online play** is not built. Work has started on the original networking with OpenRVS. Help is wanted: `docs/online-help-wanted.md`.
- **The campaign:** its missions work, but nobody has played it from start to finish yet, and the campaign loop (new campaign, save, reload) has no automated test.
- **Platforms:** On Windows whole missions were played on one PC (Windows 11, Intel, NVIDIA, a DualSense pad); an 8BitDo pad in XInput mode works too. Windows 10
  and AMD processors are not tested. Steam Deck is not tested yet, and macOS is planned.
- **Speed:** matching the original in every scene is still the main performance goal.
- **In progress:** our own squad and enemy AI (slices 1-2), and a testing environment with fixed game time.

## Where things are
- Plan of record: `docs/roadmap.md`. Where a run writes its data: `docs/devenv.md`.
