# Open-R63

Open-R63 is an open-source engine that runs your own copy of *Tom Clancy's Rainbow Six 3: Raven Shield* (Rainbow Six 3 Gold, 1.60) natively on Linux, with Windows and macOS planned.

It runs the game's own code and files from your install, and replaces everything around them: the Windows parts, graphics, sound and input. More of the game's code is being rewritten over time. No game code is included here, and your install is left untouched. There are two programs: `open-r63`, the launcher window, and `rs3`, the engine that it starts.

## Status

- **Single player and the mods work well.** Missions and Terrorist Hunt play on the stock game and with the Community Edition pack and Elite Counter-Terror. The full campaign loop (new campaign, save, reload) has no automated test yet.
- **Online play is not built yet.** Networking is switched off on purpose: the multiplayer menu opens with no servers. We would love help from people who know networking. See [Online play: help wanted](docs/online-help-wanted.md).
- **Platforms tested today:** Linux on x86-64 PCs.
  - Steam Deck runs x86-64 Linux, so the Linux build is expected to work, but it has not been tested on a Deck yet. The Deck's built-in controls have no native support yet.
  - Windows: the code builds for Windows but has not been tested on Windows hardware.
  - macOS: planned, and we need help. None of us has a Mac, so this port depends on people who do. See [Help wanted](#help-wanted).

The plan of record, with every open item, is [`docs/roadmap.md`](docs/roadmap.md).

## Community Edition compatibility

Open-R63 is compatible with the Rainbow Six 3 Community Edition pack, set up per blueq's Steam guide: <https://steamcommunity.com/sharedfiles/filedetails/?id=3387648081>. That pack is our main mod-compatibility test.

Known gaps, checked against the code on 2026-12-11:

- The pack's `.asi` plugins (R6ActiveRagdoll, R6TeammateCollision) are not loaded. A built-in version of the teammate collision rule is planned.
- The pack's `Mods/RavenShield.mod` is not part of the base profile, so the plain Raven Shield mod uses the stock game's `RavenShield.mod`, without the pack's additions (OpenRVS beacon, BloodSplats, RealSmoke and others).
- Some mods (Zombies, Mercenaries 2, Unlock Mods, Iron Wrath 2) each run as their own mod profile (`--profile zombies`, `merc2`, `modu`, `ironwrath2`), not from the in-game Mods menu.
- The pack's Discord Rich Presence (its `wsock32.dll` proxy) is not loaded.
- The guide's optional `user.ini` additions (lower recoil, `hold_zoom`, `irons`) go in the profile's own `user.ini`, `overlays/<profile>/Save/Profiles/user.ini` in the player folder (see "Run" below), not the one in the game folder.

Thanks to **blueq** for the Community Edition pack and its guide, and to the **Tactical Gaming Network** ([tactical-gaming.net](https://tactical-gaming.net)), the community Discord where the pack lives and where Raven Shield players, modders and server hosts gather.

## You need your own copy

You need your own copy of the game at version 1.60, build 412. The Steam version of *Rainbow Six 3 Gold* is the one we officially support at this time. Other copies patched to 1.60 may work, but we have not tested them.

This project ships no game files and does not help with unofficial copies.

## Download

There is no download yet: today you build Open-R63 from source (next section). When pre-releases for Linux and Windows are ready, they will appear on the [Releases page](https://github.com/PeterRichardsonGolf/open-r63/releases). The `README.txt` inside each one says how to start.

## Build and run

**You need:**
- Linux on x86-64.
- Rust 1.96 or newer (the project builds and tests with 1.100).
- A Vulkan driver.
- `pkg-config` and the ALSA development files (for sound).
- Optional, for the Steam Controller: the system SDL3 library and its development files.

**Build:**

```sh
cargo build --release
```

The programs are `target/release/open-r63` and `target/release/rs3`. Keep them in one folder: the launcher starts the `rs3` beside it.

**The launcher:** `target/release/open-r63` opens a window that finds the game and sets it up, imports mod packs, changes the settings and starts the game. While an import asks what to do with a mod you have already, Escape cancels the import, and B on a pad skips that mod. Setup, importing a pack and starting the game also work in a terminal, as follows. Renaming, removing, restoring and repairing a mod profile, and the check for a new release, are only in the launcher. The commands below assume you are in the repository folder and that `rs3` is `target/release/rs3`.

**Run.** First run setup once, then play:

```sh
target/release/rs3 setup
target/release/rs3 play
```

`rs3 setup` finds the game in your Steam libraries (or asks for its folder, the one that holds `System/` and `Maps/`; `--game <folder>` names it). It checks that the folder holds version 1.60, makes a mod profile for each mod it finds there, offers to import a Community Edition pack found next to the game, and remembers the folder, so `rs3 play` needs no `--game`. Add-on DLLs in the game folder (such as a `d3d8.dll` or an `.asi` plugin) are turned off for Open-R63, since they would replace parts of it. If stock files were changed, vanilla starts only after Steam's "Verify integrity of game files" and another `rs3 setup`. `--yes` answers every question yes, except copying a mod profile's files again, which needs an answer typed in. Run `rs3 setup` again after adding mods or a Steam update; `rs3 play` says when the folder changed. Each run also fills in save files missing from the profiles setup made, so a save deleted in Open-R63 can come back after `rs3 setup`.

`rs3 play --game "/path/to/Rainbow Six 3 Gold"` still runs a game folder directly, without setup (the default without setup is `./game`). `rs3 play --help` lists the options, for example `--window 1600x1200`. The game's settings, saves and logs go to the player folder: `$RS3_DATA_DIR` if set, else the folder you chose in the launcher's Setup (named in `data-folder.txt` in `$XDG_CONFIG_HOME/rs3`, else `$HOME/.config/rs3`; on Windows in `%LOCALAPPDATA%\rs3`), else `$XDG_DATA_HOME/rs3`, else `~/.local/share/rs3/` (on Windows `%APPDATA%\rs3`; see [`docs/devenv.md`](docs/devenv.md)). When a folder you chose is not there, because its drive is not connected, Open-R63 says so and makes no new one. The game folder is never written: a player folder inside it is refused.

**Mods.** `rs3 mods import` copies an extracted Community Edition pack (and, with `--ect`, Elite Counter-Terror) and turns each mod into its own **mod profile**. It never changes the profiles you have: a mod that is there with other files gets a second profile, such as Zombies (pack). With `--replace` the pack's copy takes the place of yours, and yours is kept for 30 days (the launcher's Mods page restores it). Your plans and key binds go into the new one; your campaign saves stay with the old one and are deleted with it after those 30 days. This also works after an import that made a second profile: that one stays, and you can remove it. `rs3 mods list` shows the name of each, as the launcher does, and after `profile:` the word for `--profile`. The pack's main mod is RvS: Community Edition by blueq: `--profile overhaul`, after the pack guide's "Overhaul Mod". Mod profiles are the first version of mod support: a better mod and content loader is planned.

```sh
rs3 mods import "/path/to/Rainbow Six 3 Community Edition" --game "/path/to/Rainbow Six 3 Gold"
rs3 mods list
rs3 play --game "/path/to/Rainbow Six 3 Gold" --profile overhaul
```

**Our own script mods** are part of the program and on by default. Every mod profile, old or new, plays with SmartTarget (the squad orders below), and a profile whose `.mod` sets `m_DefaultRainbowAI=ECTPerformance.ECTOptimizedAI`, such as the pack's main one, plays with ECTFix too. ECTFix patches only that build of Elite Counter-Terror's squad AI, not ECT 2.074. Vanilla always stays as it is.

To play without them, put this line in `settings.toml` in the player folder, or set `RS3_SQUAD_ORDERS=off` for one run:

```toml
squad_orders = off
```

Your mod profiles are not changed either way. The two mods live in `mods/smart-target` and `mods/ect-fix` in the player folder and are updated with the program. To use your own build of one, install it with `rs3 mods smart-target <profile> <package> [--as <new profile>]` or `rs3 mods ect-fix` (a `SmartTarget.int` next to the package is installed with it). Your own copy is never replaced: delete its folder to get ours back.

**Steam Controller** (optional, needs SDL3):

```sh
cargo build --release -p rs3-tools -p rs3-launcher --features steam-controller
target/release/rs3 play --game "/path/to/Rainbow Six 3 Gold" --pad on --gyro zoomed
```

Without a system SDL3, use `--features steam-controller-bundled` instead: it builds SDL3 from source (needs `cmake`, a C compiler, and the X11 and udev development files) and links it in.

## Features beyond the original

| | Original 1.60 | Open-R63 |
|---|---|---|
| **Runs on** | Windows | Linux natively; Windows and macOS planned |
| **Controller** | Basic joystick input, off by default | Steam Controller, with its own layout, menu control and gyro aiming |
| **Widescreen** | Stretched 4:3 HUD | HUD in its original proportions on any screen shape, with a size setting |
| **Picture quality** | Low-resolution character shadows | SMAA, MSAA up to 8x, 16x anisotropic filtering, shadows up to 1024 pixels |
| **Field of view** | Fixed | Adjustable, with zoom and scopes kept in proportion |
| **Squad orders** | One order rose | Order lists, team pages and roses, group select, Fast and Search orders |
| **Doors** | Open, breach, grenade | More entries, plus shotgun breaching on latch and hinges |
| **Mods** | Files go into the game folder | Each mod has its own profile; the game folder is never changed |

### Controller
- **Steam Controller** today, through SDL3. Other gamepads, including Xbox, DualSense and the Steam Deck's own controls, are not supported yet.
- The layout covers moving, aiming, leaning, posture, reloading, gear and team orders.
- **Order and gear roses** opened by holding a button, with quick taps for the orders you use most.
- **Gyro aiming**, optional, for example only while zoomed.
- **Menus work from the pad:** it acts as the mouse while a menu is open.

### Squad command
These come from **SmartTarget**, our script mod, with mouse and keyboard or a pad. It is on in every mod profile (see "Our own script mods" above).
- **Default keys:** `F5` smart command, `'` (the key left of Enter on a US keyboard) order menu, `F6` team page, keypad `*` gun menu, keypad `0` gear menu, `F9` closes an open menu. A key you already use is left alone.
- **No keypad?** With the game closed, open `overlays/<profile>/Save/Profiles/user.ini` in the player folder (see "Run" above). Under `[Engine.Input]`, change `GreyStar=SmartGunRose` to `GreyStar=` and write `SmartGunRose` after the `=` of a key you don't use. The gear menu moves the same way (`NumPad0=SmartGearRose`).
- **Smart commands:** aim at a door, a spot or a person, and one key gives the order that fits.
- **Team page:** pick one or more teams, then search, hold, regroup or change their rules of engagement.
- **Group select:** give an order to the operators you choose instead of the whole team.
- **Search order:** AI teams sweep the map for the last terrorists.
- **Fast orders:** the team runs until the order is done (needs Elite Counter-Terror).
- **More ways through a door:** breach and clear with charge, flash, gas or shotgun, or peek, ease it open, or go in on your own grenade.
- **Shotgun breaching:** shoot out the latch, or the latch and both hinges, and the door falls.

**ECTFix**, our second script mod, fixes ladder and door stalls in Elite Counter-Terror's squad AI.

### Graphics, sound and feel
- **Native speed on Linux:** the game's own 32-bit code runs directly on your CPU.
- **EnhancedRS3's fixes, built in:** smooth zoom, mouse sensitivity for aiming and menus, an FPS limit, mouse buttons 4 and 5, and skipped intros.
- **Picture settings:** brightness, contrast, saturation and centred optics.
- **EAX 3 reverb** without special sound hardware.

### For players and modders
- **Start a mission directly** from the command line, without the menus.
- **`rs3 plan`** reads, checks and writes planning files.
- **Every session keeps a log** and a recording of your input, with screenshots on F12 and a crash report if something goes wrong. It all stays on your computer.

Most settings are in `settings.toml` in the player folder. [`docs/devenv.md`](docs/devenv.md) lists them all.

## Help wanted

- **Mac owners and developers.** We have no Mac to build or test on. Nobody has tried building Open-R63 on one yet, so even "it fails here, with this error" is useful. Developers are welcome to take on the port: the built-in x86 translator is the starting point, and Apple silicon is the biggest job.
- **Networking people.** Online play is not built yet. See [Online play: help wanted](docs/online-help-wanted.md).
- **Testers on Windows and Steam Deck.** Both are untested on real hardware.

Say hello in GitHub Discussions, or look for issues labelled `help wanted`.

## Contributing

Contributions are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first: it has the project's hard rules. Questions and ideas go to GitHub Discussions; bugs go to Issues. Everyone follows the [Code of Conduct](CODE_OF_CONDUCT.md). Report security problems as [SECURITY.md](SECURITY.md) says.

## Credits

This project stands on more than 20 years of Raven Shield community work. See [CREDITS.md](CREDITS.md).

## Licence

GPL-3.0-or-later. See [LICENSE](LICENSE).

## Not affiliated

Not affiliated with or endorsed by Ubisoft or Red Storm Entertainment. *Rainbow Six*, *Raven Shield* and related names are trademarks of their owners.
