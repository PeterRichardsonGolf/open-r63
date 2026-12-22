# Setup, mod profiles and script mods

The short version is in the [README](../README.md#build-and-run). This page has the details. The commands assume that `rs3` is `target/release/rs3`.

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

The game's settings, saves and logs go to the player folder: `$RS3_DATA_DIR` if set, else `$XDG_DATA_HOME/rs3`, else `~/.local/share/rs3/`. The game folder is never written. Most settings are in `settings.toml` there; [`devenv.md`](devenv.md) lists them all.

## Mod profiles

`rs3 mods import` copies an extracted Community Edition pack (and, with `--ect`, Elite Counter-Terror) and turns each mod into its own mod profile. `rs3 mods list` shows their names; start one with `--profile`. The pack's main mod, Supply Drops, is the profile named `overhaul`, after the pack guide's "Overhaul Mod". Mod profiles are the first version of mod support: a better mod and content loader is planned.

```sh
rs3 mods import "/path/to/Rainbow Six 3 Community Edition"
rs3 mods list
rs3 play --profile <name>
```

If you skipped `rs3 setup`, add `--game "/path/to/Rainbow Six 3 Gold"` to `import` and `play`.

## Our own script mods

They come prebuilt in `data/prebuilt/`. Add each to a mod profile:

```sh
rs3 mods smart-target <name> data/prebuilt/SmartTarget.u
rs3 mods ect-fix <name> data/prebuilt/ECTFix.u
```

The form is `rs3 mods smart-target <profile> <package> [--as <new profile>]`, and the same for `ect-fix`. A `SmartTarget.int` next to the package (SmartTarget's own strings) is installed with it. The built-in `vanilla` profile takes no layers: add `--as <new name>` to save the result as a new profile. ECTFix patches the squad AI of Elite Counter-Terror's Supply Drops build, which the pack's main profile runs.
