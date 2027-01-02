# Open-R63

Open-R63 is a free, open-source engine that runs your own copy of *Tom Clancy's Rainbow Six 3: Raven Shield* (Rainbow Six 3 Gold, 1.60) natively on Linux, with no Proton or Wine. The Windows version is early, and macOS is planned.

It runs the game's own code and files from your install, and replaces everything around them: the Windows parts, graphics, sound and input. More of the game's code is being rewritten in Rust over time. No game code is included here, and your install is left untouched. There are two programs: `open-r63`, the launcher window, and `rs3`, the engine that it starts.

**It is early.** The first pre-releases for Linux and Windows are on the [Releases page](https://github.com/PeterRichardsonGolf/open-r63/releases), or you [build it yourself](#build-and-run). New here? [Get started](#get-started).

## What works

| | Today |
|---|---|
| **Terrorist Hunt and single missions** | Playable |
| **Campaign** | Missions work, but nobody has played the whole campaign from start to finish yet. [Tell us](https://github.com/PeterRichardsonGolf/open-r63/issues) if you get stuck |
| **Community Edition pack, Elite Counter-Terror** | Playable, with [a few known gaps](#community-edition-compatibility) |
| **Linux** (x86-64 PC) | Tested |
| **Steam Deck** | Should run, not tested yet. Its built-in controls were not tried either |
| **Windows** | Early. Whole missions were played on one PC, with Windows 11, an Intel processor, an NVIDIA graphics card and a DualSense pad. Windows 10 and AMD processors are not tested yet, so [tell us](https://github.com/PeterRichardsonGolf/open-r63/issues) how yours does |
| **macOS** | Planned. [We need people with a Mac](#help-wanted) |
| **Steam Controller** (the 2026 one) | Supported, with gyro aiming |
| **Xbox, DualSense and similar controllers** | Work through SDL3, with the same layout as the Steam Controller. A DualSense and an 8BitDo pad in XInput mode were played by hand. We have not tried every pad, so [tell us](https://github.com/PeterRichardsonGolf/open-r63/issues) how yours does |
| **Online play** | Not there yet. The first step is the original networking with OpenRVS servers |

The step from one campaign mission to the next (saving, loading, the state of your men) has no automated test yet either.

Every open item is in the [roadmap](docs/roadmap.md).

## Community Edition compatibility

Open-R63 is compatible with the Rainbow Six 3 Community Edition pack, set up per blueq's Steam guide: <https://steamcommunity.com/sharedfiles/filedetails/?id=3387648081>. That pack is our main mod-compatibility test. We test most with version 2.6. Version 2.6.1 imports, starts and plays too, but has had less testing.

Known gaps:

- The effects on the Shaders page of 2.6.1 do not show in Open-R63.
- The pack's `.asi` plugin (R6TeammateCollision) is not loaded. A built-in version of the teammate collision rule is planned.
- The pack's `Mods/RavenShield.mod` is not part of the base profile, so the plain Raven Shield mod uses the stock game's `RavenShield.mod`, without the pack's additions (OpenRVS beacon, BloodSplats, RealSmoke and others).
- Some mods (Mercenaries 2, Unlock Mods, Iron Wrath 2, and Zombies from packs before 2.6) each run as their own mod profile, not from the in-game Mods menu. Pick them in the launcher.
- The pack's Discord Rich Presence (its `wsock32.dll` proxy) is not loaded.
- The guide's optional `user.ini` additions (lower recoil, `hold_zoom`, `irons`) go in the profile's own `user.ini`, `overlays/<profile>/Save/Profiles/user.ini` in the player folder ([where it is](docs/setup.md#where-your-files-go)), not the one in the game folder.

Thanks to **blueq** for the Community Edition pack and its guide, and to the **Tactical Gaming Network** ([tactical-gaming.net](https://tactical-gaming.net)), the community Discord where the pack lives and where Raven Shield players, modders and server hosts gather.

## You need your own copy

You need your own copy of the game at version 1.60, build 412. The Steam version of *Rainbow Six 3 Gold* is the one we officially support at this time. Other copies patched to 1.60 may work, but we have not tested them.

This project ships no game files and does not help with unofficial copies.

## Get started

You do not need a terminal:

1. Install *Rainbow Six 3 Gold* in Steam.
2. Download the newest release for [Windows or Linux](https://github.com/PeterRichardsonGolf/open-r63/releases), and unpack all of it into a folder of its own, not into the game folder.
3. Start `open-r63` (`open-r63.exe` on Windows). The first time, it finds your game, checks it and sets it up. Your game folder is only read, never changed.
4. Choose a profile and press **PLAY**.

The launcher tells you about a newer release and installs it when you press **Update now** on its News page. The version before is kept then, and **Go back** on the same page returns to it.

**[First start, step by step](docs/first-start.md)** explains each screen, how to add the Community Edition, and what to do when something goes wrong. You can also build Open-R63 from source (next section).

## Build and run

**You need:**
- Linux on x86-64.
- Rust 1.96 or newer (the project builds and tests with 1.100).
- A Vulkan driver.
- `pkg-config` and the ALSA development files (for sound).
- Optional, for controllers: the system SDL3 library and its development files.

**Build:**

```sh
cargo build --release
```

The programs are `target/release/open-r63` and `target/release/rs3`. Keep them in one folder: the launcher starts the `rs3` beside it.

**The launcher:** `target/release/open-r63` opens a window that finds the game and sets it up, imports mod packs, changes the settings and starts the game. Setup, importing a pack and starting the game also work in a terminal, as follows. The commands assume you are in the repository folder.

**Run in a terminal.** First run setup once, then play:

```sh
target/release/rs3 setup
target/release/rs3 play
```

`rs3 setup` finds the game in your Steam libraries (or asks for its folder), checks its version, and makes a mod profile for each mod it finds. It also offers to import a Community Edition pack found next to the game. The game folder is never written.

**Mods.** Each mod gets its own **mod profile**. Import an extracted Community Edition pack, then start a profile by name:

```sh
target/release/rs3 mods import "/path/to/Rainbow Six 3 Community Edition"
target/release/rs3 mods list
target/release/rs3 play --profile <name>
```

[`docs/setup.md`](docs/setup.md) has the details: what setup does, where saves and settings go, what an import does with a mod you have already, the original HUD in a mod profile, Elite Counter-Terror, and how to turn off or replace our own script mods (SmartTarget and ECTFix).

**How the game's code runs.** The game's own program code is 32-bit. Open-R63 can run it directly on your processor (fast), or through a translator (slower, and it works in more places). On Linux and Windows (x86-64) it runs directly where it can. The launcher has a setting for it: **Settings**, **Gameplay**, **Game speed mode**, where Automatic is the usual way and Safe always uses the translator. It also shows how the last run ran, and why. Safe is this line in `settings.toml`:

```toml
exec = safe
```

Direct mode on Windows is new, and only one PC has played with it so far. If the game crashes there, choose Safe. If a run in direct mode ends without a report, the next start uses the translator by itself and says why in the log and in the launcher. The start after that tries direct mode again. After a second such end the translator stays, until you choose Automatic again in the launcher, or update Open-R63.

The environment variable `RS3_EXEC` (`jit` is the translator) is there for tests. It wins over the launcher and `settings.toml`.

Windows security software may object to a downloaded Open-R63: the program is not signed, and in direct mode it switches between 64-bit and 32-bit code, which few programs do. Please do not turn your security software off for it, and leave a file that it has locked away where it is. Check that you downloaded the file we published: each release has a file `SHA256SUMS` with the checksums of its downloads, and `Get-FileHash <the .zip file>` in PowerShell shows yours. If they match, [open an issue](https://github.com/PeterRichardsonGolf/open-r63/issues) that names the security software, what it said and the release. If they do not match, delete the download and tell us.

**Controllers** (optional, needs SDL3):

```sh
cargo build --release -p rs3-tools -p rs3-launcher --features steam-controller
target/release/rs3 play --game "/path/to/Rainbow Six 3 Gold" --pad on --gyro zoomed
```

Without a system SDL3, use `--features steam-controller-bundled` instead: it builds SDL3 from source (needs `cmake`, a C compiler, and the X11 and udev development files) and links it in.

## Features beyond the original

| | Original 1.60 | Open-R63 |
|---|---|---|
| **Runs on** | Windows | Linux natively; Windows early, macOS planned |
| **Controller** | Basic joystick input, off by default | Steam Controller and Xbox-style pads, with a layout of our own, menu control and gyro aiming |
| **Widescreen** | Stretched 4:3 HUD | HUD in its original proportions on any screen shape, with a size setting |
| **Menus** | 4:3, 640x480 | Sharp text at the size of the screen, 4:3 with black sides or filling the screen; for the main menus, set Resolution in the launcher's settings to the size of the screen |
| **Picture quality** | Low-resolution character shadows | SMAA, MSAA up to 8x, 16x anisotropic filtering (finer shadows come with the next pre-release) |
| **Field of view** | Fixed | Adjustable, with zoom and scopes kept in proportion |
| **Squad orders** | One order rose | Order lists, team pages and roses, group select, Fast and Search orders |
| **Doors** | Open, breach, grenade | More entries, plus shotgun breaching on latch and hinges |
| **Mods** | Files go into the game folder | Each mod has its own profile, with its own HUD pictures or the original ones; the game folder is never changed |

### Controller
- **Steam Controller, and any pad that SDL3 knows as a gamepad**, such as Xbox and DualSense pads. We have not tried every pad, nor the Steam Deck's own controls. Trackpads work on the Steam Controller only, and gyro aiming on pads whose gyro SDL3 can read.
- **One pad plays at a time:** press a button on another one and it takes over. The setting `pad_device` (`auto`, `steam` or `gamepad`) says which ones count.
- **Pads without grips** have three chords for what sits on the Steam Controller's grips: hold B and move the right stick for the fluid posture, Y while LT is pulled for the sight's second function, and View with D-pad left or right to switch between teammates.
- The layout covers moving, aiming, leaning, posture, reloading, gear and team orders.
- **Order and gear roses** opened by holding a button, with quick taps for the orders you use most.
- **Gyro aiming**, optional, for example only while zoomed.
- **Menus work from the pad:** it acts as the mouse while a menu is open.

### Squad command
These come from **SmartTarget**, our script mod, with mouse and keyboard or a pad. It is on in every mod profile ([how to turn it off](docs/setup.md#our-own-script-mods)).
- **Default keys:** `F5` quick order, `'` (the key left of Enter on a US keyboard) team menu with the orders, `F6` go-code menu with the page of all teams, keypad `*` weapon menu, keypad `0` gear menu, keypad `4` rules of engagement, keypad `/` point aiming, `F9` closes an open menu. These are the names in the launcher. A key you already use is left alone.
- **Change any of these keys in the launcher**, under Settings, Keyboard & Mouse, Menus & orders: for all profiles or for one. It tells you when a key is in use, and by what. With the game closed; the change counts the next time a profile starts.
- **Played an older version?** Your order and gun menus stay on `F7` and `F8`, which the Community Edition 2.6 also uses for its own editors. The launcher shows such a key in amber; give the menu another one there.
- **Quick order:** aim at a door, a spot or a person, and one key gives the order that fits. At a door, the first tap stacks the team and checks for traps with the door shut; the second eases it open and clears the room.
- **Team page:** pick one or more teams, then search, hold, regroup or change their rules of engagement.
- **Group select:** give an order to the operators you choose instead of the whole team.
- **Search order:** AI teams sweep the map for the last terrorists.
- **Fast orders:** the team runs until the order is done (needs Elite Counter-Terror).
- **More ways through a door:** breach and clear with charge, flash, gas or shotgun, or peek, ease it open, or go in on your own grenade.
- **Shotgun breaching:** shoot out the latch, or the latch and both hinges, and the door falls.

**ECTFix**, our second script mod, fixes ladder and door stalls in Elite Counter-Terror's squad AI.

### Graphics, sound and feel
- **Native speed on Linux and Windows:** the game's own 32-bit code runs directly on your CPU.
- **EnhancedRS3's fixes, built in:** smooth zoom, mouse sensitivity for aiming and menus, an FPS limit, mouse buttons 4 and 5, and skipped intros.
- **Picture settings:** brightness, contrast, saturation and centred optics.
- **EAX 3 reverb** without special sound hardware.

### For players and modders
- **Start a mission directly** from the command line, without the menus.
- **`rs3 plan`** reads, checks and writes planning files.
- **Every session keeps a log** and a recording of your input, with screenshots on F12 (the launcher can change that key) and a crash report if something goes wrong. It all stays on your computer.

Most settings are in `settings.toml` in the player folder. [`docs/devenv.md`](docs/devenv.md) lists them all.

## Help wanted

- **Testers.** Windows was played on one PC only, so reports from Windows 10, from AMD processors and from other PCs help most. Steam Deck and Mac are untested on real hardware. Reports from different graphics cards, older PCs and ultrawide screens help too, and so do your favourite mods and custom maps.
- **Mac owners and developers.** We have no Mac to build or test on. Even "it fails here, with this error" is useful. For a port, the built-in x86 translator is the starting point, and Apple silicon is the biggest job.
- **Networking people and server hosts.** See [Online play: help wanted](docs/online-help-wanted.md). We also want to hear whether the original networking is enough, or whether you would want a new system as well.
- **Developers, modders and co-maintainers.** The [roadmap](docs/roadmap.md) lists the open work.

**The best way to reach us is here on GitHub:** [Discussions](https://github.com/PeterRichardsonGolf/open-r63/discussions) for questions and ideas, [Issues](https://github.com/PeterRichardsonGolf/open-r63/issues) for bugs. "Report a problem" at the bottom of the launcher (or F1) packs the logs into one zip, takes your name and folders out, and opens the bug form with your version and system filled in. It sends nothing by itself.

## Contributing

Contributions are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first: it has the project's hard rules. Questions and ideas go to GitHub Discussions; bugs go to Issues. Everyone follows the [Code of Conduct](CODE_OF_CONDUCT.md). Report security problems as [SECURITY.md](SECURITY.md) says.

## Credits

This project stands on more than 20 years of Raven Shield community work. See [CREDITS.md](CREDITS.md).

## Licence

GPL-3.0-or-later. See [LICENSE](LICENSE).

## Not affiliated

Not affiliated with or endorsed by Ubisoft or Red Storm Entertainment. *Rainbow Six*, *Raven Shield* and related names are trademarks of their owners.
