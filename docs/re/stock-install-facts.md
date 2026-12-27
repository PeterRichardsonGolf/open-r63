# Stock and played 1.60 install: facts for first-start setup

Facts the first-start setup design rests on (spec `2026-12-17-launcher-first-start-design.md`):
which version the install is, which files depend on the language, what the game writes into
`Save/` and elsewhere while playing, and what proxy DLLs do. Measured 2026-12-17 on the Steam *Rainbow Six 3 Gold* 1.60
build 412 install (English). The game test `crates/rs3-launch/tests/game_setup_facts.rs`
(`stock_facts`) prints the package, language and `Save/` facts below; run it with
`RS3_GAME_DIR` pointing at an install and `-- --nocapture`.

## The stock install

- 1,851 files in 147 folders. Every file carries the same modification date (the date of the
  Steam depot), so a file the game or the player wrote later stands out by its date as well as by
  its size.
- No `system/User.ini`: the player's settings file is `Save/Profiles/user.ini`, and it ships with
  the game (12,053 bytes). `system/RavenShield.ini` ships too (10,520 bytes).
- `system/eax.dll` is the only DLL in the stock install with one of the "proxy" names below.

## Package build values (which version the install is)

All 551 files that start with the package magic parse (`ue_package::PackageSummary::parse`);
none fails.

- **The build field does not single out build 412.** `saved_build` is the build of the editor
  that last saved the package, not the build of the game that ships it. Only **22** packages
  carry 412: the 21 script packages in `system/` (`Core.u`, `Editor.u`, `Engine.u`, `Fire.u`,
  `Gameplay.u`, `IpDrv.u`, `R61stWeapons.u`, `R63rdWeapons.u`, `R6Abstract.u`,
  `R6Characters.u`, `R6Description.u`, `R6Engine.u`, `R6Game.u`, `R6GameService.u`,
  `R6Menu.u`, `R6SFX.u`, `R6WeaponGadgets.u`, `R6Weapons.u`, `R6Window.u`, `UWindow.u`,
  `UnrealEd.u`) and `animations/R6Rainbow_UKX.ukx`.
- 506 other packages carry an older value: 51 distinct values from 88 to 408. The most common
  is 277 (371 packages: maps, sounds, textures and meshes).
- 23 packages have no build field at all (`saved_build` is `None`): 14 of file version 100
  (licensee 4, 7 or 8, for example `textures/Color.utx`, `textures/R6HudFonts.utx`,
  `animations/R6Birds.ukx`) and 9 of version 118 with licensee 8 to 10 (for example
  `animations/R6Flies.ukx`, `textures/DamnPack.utx`, `staticmeshes/TrainingSP_SM_Custom.usx`).

**Consequence for the version check:** "every package says 412" is false, so the design's
contingency applies. Identify 1.60 by the script packages of `system/` (all 412 in 1.60) plus
the stock list's sizes and GUIDs of the core packages and the `Core.dll` shape check. A
package's `saved_build` says nothing about the game version of an asset package, and a mod's
asset package saved by an older editor is normal.

## Language-dependent files

The Steam install is English, which Unreal names `int` (`Language=int` in the `[Engine.Engine]`
section of the stock `system/RavenShield.ini`, line 25).

- 36 `.int` text files: 35 in `system/` (one per script or native package, from
  `ALAudio.int` to `uw.int`) and `system/Res/int/UpgradeLauncher.int`.
- `sounds/int/`: 73 voice banks (`Voices_*.SB0`).
- `Videos/int/`: 8 videos (`RS_Intro`, `RS_Outro` and the intro and outro of Bank,
  MeatPacking and Mountain_High). The other videos in `Videos/` sit outside the language folder.
- `Support/English_UK/`: the manual (`Manual.pdf`, `Manual_Dutch.pdf`) and `readme.txt`.
- `system/Res/int/`: the update launcher's text.

Other languages would use other folder names and extensions in the same places; we have no
other language install to list them from.

## The `Save/` tree

Stock: 114 folders and 142 files.

- `Save/Profiles/user.ini`: the player's settings and key binds.
- `Save/Plan/<map>/<game mode>/*.pln`: 141 stock planning files. 27 map folders, named by the
  map's display name (`Alpine Village`, `(MP) Peaks`, `Room Clearing 1`, …). The 15
  single-player maps have `Hostage Rescue`, `Lone Wolf`, `Mission` (2 plans each) and
  `Terrorist Hunt` (1 plan); the six `(MP)` maps have the same without `Mission`; the six
  training maps (`Hostage Rescue 1` to `3`, `Room Clearing 1` to `3`) have only `Mission`
  (1 plan).
- Not in the stock tree, created by the game when played:
  - `Save/Plan/Backup/Backup.pln`, the planning backup (seen in a played install);
  - `Save/Plan/<map>/<game mode>/<name>.pln`, plans the player saves;
  - `Save/Campaigns/<name>.cmp`, campaign saves: the 1.60 scripts build this path from
    `..\save\campaigns\` (Engine/R6ModMgr.uc:397) and the campaign name plus `.cmp`
    (R6Menu/R6MenuSinglePlayerWidget.uc:268). **Unverified** on a played install: none we
    measured had started a campaign.

## Files the original game writes while playing (the player-written set)

How it was measured: a played Steam install (the original game played on training maps, no
campaign started; it also held hand-placed mod files) was compared with a stock install by path,
size and date. The result was cross-checked against the files the
1.60 code writes into Open-R63's overlay folder when it runs, since the overlay receives every
write the game makes.

Written by the game (the player's, never a mod):

| Path | Seen | Notes |
|---|---|---|
| `Save/Profiles/user.ini` | played install, nearly every overlay | Stock file, rewritten (size changes). |
| `system/RavenShield.ini` | played install, every overlay | Stock file, rewritten (size changes). |
| `system/RavenShield.log` | played install, every overlay | New file. |
| `system/Sound.ini` | played install, some overlays | New file. |
| `Save/Plan/Backup/Backup.pln` | played install, overlays | New file. |
| `ScreenShot/<map>_<date>_<n>.bmp` | played install, overlays | New folder (singular name), the game's screenshot key. |
| `system/Shot*.bmp` | played install, overlays | Numbered screenshot files; which command writes them is not checked. |
| `system/WindowsPos.ini` | played install only | New file (54 bytes); which code writes it is not known. |
| `Save/Campaigns/*.cmp` | script only | See above; **unverified**. |
| `system/Server.ini` (or the file `CurrentServerFile` names) | script only | Server options when hosting (`SaveServerOptions`); **unverified**. |

Not changed by playing: the other stock ini files of `system/` (`Default.ini`, `DefUser.ini`,
`R6ClassDefines.ini`, `R6Credits.ini`, `StartWithLauncher.ini`, …) kept their stock size in
the played install. Their dates had been reset, so the dates prove nothing; the overlay captures show the game does not write them
on a normal run.

Corrections to the spec: the stock install has no `system/User.ini` (the user ini is
`Save/Profiles/user.ini`), and the game's screenshot folder is `ScreenShot/`. `ScreenShots/`
(plural, PNG files) is Open-R63's own screenshot folder in the overlay.

Without a `user.ini` the game makes one: `appInit` (Core.dll) looks for `User.ini` in the folder that
`[Engine.User] ProfilesPath` of `RavenShield.ini` names (stock: `..\Save\Profiles`), and when it is
not there writes the text of `DefUser.ini` to that place before it reads it.

Mods write their own ini files in `system/` while playing (for example the Community Edition
pack's mods). Those belong to the mod profile, not to vanilla.

A played install can also hold files the player put there by hand (a replaced
`RavenShield.exe` or `Core.dll`, a backup folder): those are changed or added files like any
mod's.

## Proxy DLLs and `.asi` plugins

Answer from reading our code (not run): **`rs3 play` does load a proxy DLL placed in the game
folder's `system/`.** It does not filter the names `d3d8`, `ddraw`, `dsound`, `dinput8`,
`winmm` or `wsock32`.

- The game's DLLs are translated from the game folder's `system/`
  (`crates/rs3-launch/src/lib.rs:1938-1939`, wrapped at `lib.rs:2074-2080`). Only `eax.dll` is
  hidden (`crates/rs3-launch/src/media.rs:11`).
- When a translated DLL is loaded, every DLL it imports from that the game's `system/` can
  provide is loaded and translated first (`crates/x86-jit/src/link.rs:198-205`), and its exports
  win over our own implementations (`link.rs:238-243`; resolution order in the comment at
  `link.rs:3-5`). The note "never translated" on our hosted DLL list
  (`crates/win-api/src/lib.rs:217`) holds only while the game folder has no file of that name.
- In the stock 1.60 files `Core.dll` imports `winmm.dll`, `D3DDrv.dll` imports `d3d8.dll` and
  `ddraw.dll`, `WinDrv.dll` imports `dinput8.dll`, `IpDrv.dll` imports `wsock32.dll`, and the
  sound DLLs import `dsound.dll`. So a `system/winmm.dll` or `system/d3d8.dll` in the game
  folder would be loaded in place of ours.
- `LoadLibrary` by name: `winmm`, `wsock32` and `dinput8` always answer with our own module
  (`crates/win-api/src/lib.rs:218-238`, `crates/win-api/src/kernel32/module.rs:16-27, 201-211`).
  Other names, including `d3d8`, `ddraw` and `dsound`, are translated from the game's `system/`,
  with a copy in a mod layer or the overlay as the fallback when the game has none
  (`module.rs:162-199`).
- Mod layers: for imports, only the three DLLs of the DARE sound chain are taken from a layer
  (`media.rs:39-66`). `rs3 mods import` never copies proxy DLLs or `.asi` files into a layer
  (`crates/rs3-launch/src/modimport.rs:76-77, 84, 224-229`).
- `.asi` files: nothing in our loader looks for them. One is loaded only if a loaded proxy DLL
  (an ASI loader such as a `winmm.dll` or `dinput8.dll` proxy) calls `LoadLibrary` on it, and a
  proxy in the game's `system/` would be loaded (above).

**What setup does:** in the Steam folder's tree, setup hides every added `.dll` (proxies such
as `d3d8`, `dsound`, `dinput8`, `winmm` and `wsock32`), every `.asi` file and the ASI loader's
files, for all profiles. The DLL source lookup honours those hidden paths, so none of them is
loaded. The setup summary lists them as turned off, because they would replace parts of
Open-R63.
