# NOW

Updated: 2026-12-26. The short current state. Every open item is in the plan of record, `docs/roadmap.md`.

## What works
- **Single player** on Linux x86-64: missions and Terrorist Hunt, on the stock 1.60 game, the Community Edition pack and
  Elite Counter-Terror.
- **The native backend** is the default on Linux x86-64: the game's own 32-bit code runs directly. `RS3_EXEC=jit` runs the
  translator instead, which Windows uses and macOS will.
- **The launcher** (`open-r63`): a window for mouse, keyboard and pad that finds the game and sets it up, keeps the mod
  profiles (import, rename, remove, restore, repair), changes the settings and the keys of our
  menus and orders, starts the game and tells of a new release. Setup, importing and starting the game also work with `rs3` in a terminal; the other changes of a profile and the
  release check do not. It is not in a release yet.
- **Mod profiles**, the widescreen HUD, most of EnhancedRS3's fixes, controllers (the Steam Controller, and Xbox-style
  pads through SDL3, not tried with every pad), and our two script mods,
  SmartTarget and ECTFix (prebuilt in `data/prebuilt/`).
- **Recent:** the Fast order, and a round of fixes to the breaching tools.

## What is open
- **Online play** is not built. Work has started on the original networking with OpenRVS. Help is wanted: `docs/online-help-wanted.md`.
- **The campaign loop** (new campaign, save, reload) has no automated test.
- **Platforms:** On Windows our test programs pass on one PC and the game starts and loads a map without a window, but
  nobody has played a whole mission there with a window and sound. Steam Deck is not tested yet, and macOS is planned.
- **Speed:** matching the original in every scene is still the main performance goal.
- **In progress:** ready-made downloads with the launcher in them, our own squad and enemy AI (slices 1-2), and a testing environment with fixed game time.

## Where things are
- Plan of record: `docs/roadmap.md`. Where a run writes its data: `docs/devenv.md`.
