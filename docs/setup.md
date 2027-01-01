# Setup, mod profiles and script mods

New here? [First start, step by step](first-start.md) takes you through the launcher. This page has the details, and the same steps in a terminal; the short version is in the [README](../README.md#build-and-run). The commands assume that `rs3` is `target/release/rs3`.

## The launcher

`open-r63` opens a window that finds the game and sets it up, imports mod packs, changes the settings and the keys of our own menus and orders, and starts the game. Keep it in one folder with `rs3`: it starts the `rs3` beside it. Setup, importing a pack and starting the game also work in a terminal, as below. Renaming, removing, restoring and repairing a mod profile, its Original HUD switch, the keys, and the check for a new release, are only in the launcher.

**Updates.** The launcher looks for a new release when it starts, unless that is turned off in its Settings. Its News page has the button **Update now** for a newer one. Nothing is installed without that press. The launcher then downloads the release from this project's release page, checks its signature, its size and its checksum, unpacks it beside the program, and starts both new programs once to ask their version. Only then does it put the new files in the place of the old ones and start the new launcher. The old one ends when the window of the new one is open. If anything goes wrong before that, the old files come back.

- It replaces only the files that the release brings. Files of your own in that folder stay, and saves and settings are somewhere else.
- The work is in the folder `open-r63-update` beside the program: `new`, `old` and `journal.json`. After a crash or a power cut the next start of `open-r63` or `rs3` (`rs3 play`, `rs3 setup`, or `play.bat` on Windows) finishes the update or undoes it. The folder goes away when the new version runs.
- The version before is kept in `open-r63-previous`, one version and never more. **Go back** on the News page puts it in the place of the running one, with the same checks, journal and undo as an update, and without the network. The newer version is kept then: the page has the way to it, but the launcher does not offer it by itself any more. Neither direction reads or changes the player folder.
- If a new launcher does not start at all, start it once more: it puts the old version back. If that does not work either, download the version you had from the releases page, unpack all of it into a new folder, and start `open-r63` there. It uses the same saves and settings. Keep `open-r63-update` until that one runs, and copy no files from one folder to the other: what is kept may not be complete. A `READ ME.txt` in `open-r63-update` and `open-r63-previous` says the same.
- When files of two versions are in the folder and the launcher cannot put them back, no game starts from it, and **PLAY**, `rs3 play` and `rs3 setup` say why.
- The button is not there in a build from source, in a folder that the launcher cannot write to, in a system folder, or while a game or a second launcher from the same folder runs. The page then says why, and has the release page. It never asks for administrator rights.
- If security software blocks a new file, the update stops, the page says so, and the old version comes back.
- The folder keeps its name, also when that has an older version in it, so shortcuts and Steam entries go on working.

While an import asks what to do with a mod you have already, Escape cancels the import, and B on a pad skips that mod.

## What `rs3 setup` does

`rs3 setup` finds the game in your Steam libraries, or asks for its folder: the one that holds `System/` and `Maps/`. `--game <folder>` names it.

- It checks that the folder holds version 1.60.
- It makes a mod profile for each mod it finds there, and offers to import a Community Edition pack found next to the game.
- It remembers the folder, so `rs3 play` needs no `--game`.
- Add-on DLLs in the game folder (such as a `d3d8.dll` or an `.asi` plugin) are turned off for Open-R63, since they would replace parts of it.
- If stock files were changed, vanilla starts only after Steam's "Verify integrity of game files" and another `rs3 setup`.
- `--yes` answers every question yes, except copying a mod profile's files again, which needs an answer typed in.

Run `rs3 setup` again after adding mods or a Steam update; `rs3 play` says when the folder changed. Each run also fills in save files missing from the profiles setup made, so a save deleted in Open-R63 can come back after `rs3 setup`.

## Playing without setup

`rs3 play --game "/path/to/Rainbow Six 3 Gold"` runs a game folder directly. The default without setup is `./game`. `rs3 play --help` lists the options, for example `--window 1600x1200`.

## Where your files go

The game's settings, saves and logs go to the player folder: `$RS3_DATA_DIR` if set, else the folder you chose in the launcher's Setup (named in `data-folder.txt` in `$XDG_CONFIG_HOME/rs3`, else `$HOME/.config/rs3`; on Windows in `%LOCALAPPDATA%\rs3`), else `$XDG_DATA_HOME/rs3`, else `~/.local/share/rs3/` (on Windows `%APPDATA%\rs3`). When a folder you chose is not there, because its drive is not connected, Open-R63 says so and makes no new one. The game folder is never written: a player folder inside it is refused. Most settings are in `settings.toml` there; [`devenv.md`](devenv.md) lists them all.

## Mod profiles

`rs3 mods import` copies an extracted Community Edition pack (and, with `--ect`, Elite Counter-Terror) and turns each mod into its own mod profile. It never changes the profiles you have: a mod that is there with other files gets a second profile, such as Zombies (pack).

With `--replace` the pack's copy takes the place of yours, and yours is kept for 30 days (the launcher's Mods page restores it). Your plans and key binds go into the new one, except a `user.ini` that is a link to a file elsewhere: the link stays with the old one, and the new one starts from the `user.ini` of your vanilla profile when there is one, else from the pack's. Your campaign saves stay with the old one and are deleted with it after those 30 days. This also works after an import that made a second profile: that one stays, and you can remove it.

`rs3 mods list` shows the name of each, as the launcher does, and after `profile:` the word for `--profile`. The pack's main mod is RvS: Community Edition by blueq: `--profile overhaul`, after the pack guide's "Overhaul Mod". Mod profiles are the first version of mod support: a better mod and content loader is planned.

```sh
rs3 mods import "/path/to/Rainbow Six 3 Community Edition"
rs3 mods list
rs3 play --profile overhaul
```

If you skipped `rs3 setup`, add `--game "/path/to/Rainbow Six 3 Gold"` to `import` and `play`.

### The original HUD

Some packs bring their own HUD pictures. On the launcher's Mods page each mod profile has the switch **Original HUD**, at LOOK: the profile then uses the game's own `textures/R6HUD.utx`, read from your game folder. It is off until you turn it on, and counts from the next start.

- Only that file changes. HUD fonts, crosshairs and menus stay as the mod has them, and a mod with new HUD code may look odd with the old pictures.
- The choice is one line in the profile's file, `"original_hud": true` in `mod-profiles/<name>.json` in the player folder. It stays when you rename the profile, remove and restore it, or import a newer pack with REPLACE.
- A `textures/R6HUD.utx` of your own in the profile's `overlays/<name>` folder still wins.
- The switch is grey when the mod brings no HUD pictures, and when the file in your game folder is not the one that Steam ships: Steam's "Verify integrity of game files" brings that back. If it is on, you can still turn it off.

## Our own script mods

They are part of the program and on by default. Every mod profile, old or new, plays with SmartTarget (the [squad orders](../README.md#squad-command)), and a profile whose `.mod` sets `m_DefaultRainbowAI=ECTPerformance.ECTOptimizedAI`, such as the pack's main one, plays with ECTFix too. ECTFix patches only that build of Elite Counter-Terror's squad AI, not ECT 2.074. Vanilla always stays as it is.

To play without them, put this line in `settings.toml` in the player folder, or set `RS3_SQUAD_ORDERS=off` for one run:

```toml
squad_orders = off
```

Your mod profiles are not changed either way. The two mods live in `mods/smart-target` and `mods/ect-fix` in the player folder and are updated with the program. To use your own build of one, install it with `rs3 mods smart-target <profile> <package> [--as <new profile>]` or `rs3 mods ect-fix` (a `SmartTarget.int` next to the package is installed with it). Your own copy is never replaced: to get ours back, move its folder out of `mods` (don't delete it: your `ECTFix.ini` and any other files of yours are in its `system` folder, and you can copy them back afterwards). The built-in `vanilla` profile takes no layers: add `--as <new name>` to save the result as a new profile. Our prebuilt packages are in `data/prebuilt/`.
