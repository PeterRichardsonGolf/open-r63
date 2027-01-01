# First start: from the download to your first mission

This page takes you through the launcher step by step. You do not need a terminal. If you build Open-R63 yourself, start with the [README](../README.md#build-and-run) and come back at step 3.

**In short:** install the game in Steam, unpack Open-R63 into a folder of its own, start `open-r63`, follow Setup, pick a profile, press **PLAY**.

## 1. What you need

- **Your own copy of Rainbow Six 3 Gold**, version 1.60 (build 412). The Steam version is the one we support, and it has that version already.
- **Windows:** 64-bit Windows 10 or 11, and a graphics card with an up-to-date driver for Vulkan or DirectX 12. The Windows version is early: only Windows 11 on one PC has played whole missions so far.
- **Linux:** a 64-bit PC, a system as new as Ubuntu 22.04 or newer, and a graphics driver with Vulkan.
- **Room on the drive.** The plain game needs very little. A mod profile has its own copy of the mod's files, so a large pack can need several gigabytes. Setup shows the size before it copies.

**Install the game in Steam first.** You do not have to start it there. On Linux, Steam may not offer to install a Windows game: open the game's **Properties**, then **Compatibility**, and choose a Proton version. Proton is only needed for that download; Open-R63 does not use it.

## 2. Download and unpack

1. Open the [Releases page](https://github.com/PeterRichardsonGolf/open-r63/releases) and take the newest one. Under **Assets**, choose the file whose name ends in:
   - `windows-x64.zip` for Windows
   - `linux-x64.tar.gz` for Linux
2. Unpack **all of it** into a folder of its own, for example `Open-R63` in your documents. Do not start it from inside the zip, and do not put it into the game folder.
3. Keep the files together. `open-r63` is the launcher, and it starts the `rs3` beside it.

## 3. Start the launcher

- **Windows:** double-click `open-r63.exe`.
- **Linux:** double-click `open-r63`, or run `./open-r63` in a terminal in that folder.

**If Windows or your security software warns you:** the programs are not signed yet, so a warning can come. Do not turn your security software off, and leave a file that it has locked away where it is. First check that you have the file we published: the release has a file `SHA256SUMS`, and this line in PowerShell shows the checksum of yours:

```powershell
Get-FileHash "open-r63-<version>-windows-x64.zip"
```

If they match, [tell us](https://github.com/PeterRichardsonGolf/open-r63/issues) which security software it was and what it said. If they do not match, delete the download and tell us.

## 4. Setup

The first time, the launcher opens Setup. The mouse, the keyboard and most game pads work in it. Its steps are listed on the screen:

1. **Find the game.** The launcher looks in your Steam libraries. Choose the game and press **USE THIS FOLDER**. If it is not in the list, press the button to pick a folder, and choose the one that holds `System` and `Maps`.
2. **Check the files.** It checks that the game is version 1.60. If it is another version or files are missing, the screen says so, and what to do.
3. **Make mod profiles.** Press **MAKE MOD PROFILES**. This copies your saves and key binds and, if you have put mods into the game folder, those mods. Each mod becomes a profile of its own.
4. **Run Steam's Verify.** This comes only when mods have changed the game's own files. Wait until the copy is done, then in Steam open Rainbow Six 3, **Properties**, **Installed Files**, **Verify integrity of game files**. Come back and press **CHECK AGAIN**. The mods then no longer work from your Steam folder, but their profiles in Open-R63 have their own copies. You can also press **PLAY MOD PROFILES NOW** and do this later; only the plain game waits for it.
5. **Import a pack (optional).** If a Community Edition pack is next to the game, Setup offers to import it. **NOT NOW** skips this.
6. **Done.** **GO TO PROFILES** opens the list of what you can play.

Open-R63 only reads your game folder and never changes it.

## 5. Play

Choose **Vanilla**, the plain game, or a mod profile, and press **PLAY**. For a first try, Terrorist Hunt on a small map is quick.

Good to know in the game:

- The game's own menus are 4:3 and are shown larger, with black bars beside them on a wide screen; those of the Community Edition fill the screen. Both can be changed under **Settings**, **Display**. A mission has the resolution from the game's Options; the launcher can draw it at the size of your screen instead, under **Settings**, **Display**, **Resolution**.
- In a mod profile, `F5` is the quick order: aim at a door, a spot or a person, and it gives the order that fits. The [README](../README.md#squad-command) lists the other keys.
- `F12` takes a screenshot and marks the moment in the log. That helps a lot in a bug report.
- The campaign's missions work, but nobody has played the whole campaign to its end yet. Tell us if you get stuck.
- Online play does not work yet.

## Mods and the Community Edition

You do not copy mods into the game folder. Each mod is a profile of its own, and you switch between them in the launcher.

1. Get the Rainbow Six 3 Community Edition from [blueq's Steam guide](https://steamcommunity.com/sharedfiles/filedetails/?id=3387648081) and unpack it into any folder.
2. In the launcher, open **Mods** and press **IMPORT A PACK FOLDER**.
3. Choose the unpacked folder. The launcher lists the mods in it and the space they need. If you have one of them already, it asks whether to keep both, replace yours or skip it.
4. When it is done, the new profiles are in the list. The pack's main mod is **RvS: Community Edition**.

### When a new version of the pack comes out

Open-R63 plays its own copy of the pack, so a new version does nothing until you import it.

1. Download the new version and unpack it into a new, empty folder. It must be the whole pack, not only the changed files.
2. In the launcher, open **Mods**, press **IMPORT A PACK FOLDER** and choose the new folder. Mods that did not change are left alone.
3. For each mod that changed, the launcher asks what to do:
   - **REPLACE** is right for most players. The new version takes the place of yours and keeps your plans and key binds. **It does not take your campaign saves along.**
   - **KEEP BOTH** adds the new version as a second profile and changes nothing of yours. Choose it if you are in the middle of a campaign, and finish that one in the old profile.
4. Play a mission. If the new version gives you trouble, the replaced profile is under **Removed profiles** on the Mods page for 30 days, with its campaign saves: press **RESTORE**.

A brand-new pack version may need a newer Open-R63 too. If it does not work, go back to the old profile and [tell us](https://github.com/PeterRichardsonGolf/open-r63/issues) which version it was.

A few things of the pack do not work yet: see the [known gaps](../README.md#community-edition-compatibility).

## Controllers

Xbox-style pads, the DualSense and the Steam Controller need no setup, in the launcher or in the game. An 8BitDo pad works in XInput mode. We have not tried every pad. **Settings**, **Controller** has gyro aiming and how the menus open.

If a pad does nothing, or every press counts twice, turn Steam Input off for the game.

## If something goes wrong

| What you see | What to do |
|---|---|
| **Raven Shield was not found in Steam** | Press **PICK THE FOLDER** and choose the folder that holds `System` and `Maps`. |
| **This is another version** | Let Steam finish updating the game, then press **CHECK AGAIN**. Only 1.60 (build 412) works. |
| **A game file is missing** | In Steam, run **Verify integrity of game files**, then press **CHECK AGAIN**. |
| **The launcher opens, but the game cannot start because `rs3` is missing** | The files were separated. Unpack the whole download again, into one folder. |
| **The launcher does not open** | On Windows, double-click `play.bat`; on Linux, run `./rs3 setup` and then `./rs3 play`. Then tell us. |
| **The game crashes or does not start** | Choose **Safe** under **Settings**, **Gameplay**, **Game speed mode**. It is slower. Then tell us, please: that helps us fix the fast mode. |
| **Not enough space for the copies** | Press **CHOOSE ANOTHER FOLDER** and pick one on a drive with more room. |

**Tell us about it:** press **Report a problem** at the bottom of the launcher, or `F1`. It packs the logs of a run into one zip, takes your name, player names, folders and network addresses out, and opens the bug form with your version and system filled in. Nothing is sent by itself: look through the zip, then add it to the form. If the launcher does not open, write an [issue](https://github.com/PeterRichardsonGolf/open-r63/issues) with your system, your graphics card, the profile you played and what you did just before. Questions are welcome in the [Discussions](https://github.com/PeterRichardsonGolf/open-r63/discussions).

## A newer version

**From v0.1.0-pre.2 on**, the launcher installs a newer release for you: open **News** and press **Update now**. Your saves, settings and mod profiles are not touched. The version before is kept then, and **Go back** on the same page returns to it.

**From v0.1.0-pre.1** the first change is by hand: download the new release, unpack it into a new folder and start its `open-r63`. Your saves, settings and mod profiles are in the Open-R63 folder (`%APPDATA%\rs3` on Windows, `~/.local/share/rs3` on Linux, or the folder you chose in Setup), not in the unpacked one, so they are there again. You can delete the old unpacked folder afterwards.

More details are in [Setup, mod profiles and script mods](setup.md).
