# The Community Edition's high-resolution menu pictures

On a screen of 900 lines or more the pack (2.6 and 2.6.1) replaces the game's menu fonts and
pictures by larger ones. The work is done by its own DLL, `system/R6CEMenuHD.dll`, which runs in
our translated code against the game's `Core.dll` and `Engine.dll`.

## What the log says
- Script: class `HDResources` in `R6CEMenuHD.u`. It calls the native `Enhance` once per picture
  and logs `HDRES failed <picture> reason <n>` for each answer that is not 1, then
  `HDRES summary <done>/<all> <size> KB`.
- 2.6 asks for 72 pictures, 2.6.1 for 49. Only 2.6.1 logs `HDRES 161 shared map reserve`.
- The original program with 2.6 at 1920x1080 logs `72/72 130816 KB`.

## What the DLL answers (read in the DLL)
`Enhance` (exported slot at RVA 0xe004, code at 0x17f0) answers 1 for done and a negative number
for each way to fail:

| Answer | Meaning |
|---|---|
| -1 | bad arguments, or a function of Core or Engine not found |
| -2, -3 | the source picture has no data, or a size or format it does not take |
| -10 | the target is not the 4x4 picture it should be |
| -6 | no memory |
| -8, -9 | the source could not be read, or is empty |
| -4, -5 | the target could not be made in the new size |
| -11, -12 | the drawing itself failed |
| -7 | the target's data is not its own at the end |

It never answers 0. **`reason 0` means that the pack's DLL did not run**: a stand-in that answers
0 to every call is in its place. `UpdateBackdrop` (the page backgrounds) is different: there 0 is
the pack's own answer for "draw it the old way".

## Stand-ins
Before our Windows layer had what the pack's two new DLLs import, data folders for tests and play
builds were made with stand-ins for both. Such a folder gives 0 of 72 with any build. With the
pack's own files the same program gives 72 of 72, the same size in KB and the same page numbers in
the `HDGRID` lines as the original program.

| DLL | Pack's own | Stand-in | Lost with the stand-in |
|---|---|---|---|
| `R6CEMenuHD.dll` | 51,712 bytes | 8,095 or 4,608 bytes | large menu fonts and pictures, page backgrounds, the pack's pointer |
| `R6CommunityCoop.dll` | 849,920 bytes | 15,357 bytes | co-op: lobby links, network, Steam, the file and map checks |

`game_ce26_start` refuses a data folder with a stand-in: the stand-ins import from `kernel32.dll`
only, the pack's own files also from `gdi32.dll` and `steam_api.dll`.

## Which code can run the pack's own DLLs
- The public line can, since `6dff0ae` ("The launcher window, and mod imports with it", #5), which
  is in v0.1.0-pre.1. It has the functions both DLLs import: slim locks and condition variables,
  fiber-local storage, one-time initialisation, the newer C runtime, `GetGlyphOutlineW`,
  `GetTextFaceW`, the Crypt functions, name lookup and the `steam_api.dll` exports.
- The local branch `play-6` (`cb755aa0`) and the play builds before it cannot: they lack those
  functions and need the stand-ins. A build that joins `play-6` with the public line must take
  them from there, and its data folder must get the pack's own two files.

## Our own pages with the larger fonts
Our pages draw with the game's `Rainbow6` fonts, which the pack's own `R6CEMenuHD.dll` enlarges.
Compared in the Bank mission after the main menu was drawn, at 1920x1080 and 2560x1440 with the
menus at the screen's resolution, stand-in against the pack's own file: the command list, the TEAM
page with its ROE column, the gear and gun roses, the door wheel, the operative tags, the ROE caption
and the defuse legend. The list and the TEAM page were also compared with the pad's hints; the pad's
list was seen on a teammate, not at a door. The letters are sharper. Every text the mod measures for
its fit has the same width and height, none is too large for its place, and nothing is cut or moved.
Pack 2.6.1 (49 of 49 pictures) looks the same as 2.6.
