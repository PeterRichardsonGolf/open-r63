Open-R63 for Windows (64-bit)
=============================

Open-R63 runs your own copy of Rainbow Six 3: Raven Shield (Rainbow Six 3 Gold).

This Windows build is an early pre-release. On one PC our test programs pass and the game starts,
but nobody has played a whole mission there yet. It may not start, or may misbehave, on yours.
Please tell us what happens, good or bad (see the end of this file).

You need
--------
- Your own copy of Rainbow Six 3 Gold, version 1.60, installed. The Steam version is the one we
  support. No game files are included here.
- 64-bit Windows 10 or 11, and a graphics card with an up-to-date driver for Vulkan or
  DirectX 12.

Start
-----
1. Unpack the whole zip into a folder of its own, not into the game folder.
   Keep its files together.
2. Double-click open-r63.exe, the launcher. The first time it sets the game up: it looks for it in
   your Steam libraries, or you pick the folder that holds System and Maps. Your game folder is
   only read, never changed.
3. Pick a mod profile and press PLAY.

The programs are not signed, so Windows may warn you about them.

Without the launcher
--------------------
If the launcher does not start, double-click play.bat: it runs setup the first time, in a terminal
window, and then starts the game.

You can do the same by hand in a terminal opened in this folder (in PowerShell, write .\rs3
instead of rs3):

    rs3 setup
    rs3 play

Run "rs3 setup" again after you add mods or Steam updates the game. "rs3 play --help" lists the
options, for example --window 1600x1200; play.bat takes the same options. Online play is not
built yet.

A mission has the resolution set in the game's Options; the launcher's Settings can draw it at the
size of your screen instead, or at one you choose. The game's menus are 4:3 and 640x480: they are
made larger, with black bars beside them on a wide screen.

The two script mods
-------------------
Our own two mods are part of the program. Every mod profile plays with SmartTarget; ECTFix joins
where the mod runs the squad AI of Elite Counter-Terror. The plain game stays as it is.
"rs3 mods list" shows the mod profiles that setup made for you: the name of each, and after
"profile:" the word for --profile.

SmartTarget adds order menus, team pages and smart commands. To have it in the plain game, make a
new profile from the package in the mods folder ("smart" is just a name you choose), then start
that profile:

    rs3 mods smart-target vanilla mods\SmartTarget.u --as smart
    rs3 play --profile smart

The files SmartTarget.u and ECTFix.u in the mods folder are the same two mods, for commands like
the one above; the game does not read them from there.

ECTFix repairs the squad AI of Elite Counter-Terror (its Supply Drops build, which the
Community Edition pack's main mod runs: the profile RvS: Community Edition, --profile overhaul).
It is used only with that mod.

To play without the two mods, put this line in settings.toml (see the next part). It takes
SmartTarget out of the "smart" profile above too:

    squad_orders = off

Saves and settings
------------------
Everything Open-R63 writes goes to one folder: the one you chose in Setup, else %APPDATA%\rs3 (paste
that into the Explorer address bar). A folder you chose is written down in
%LOCALAPPDATA%\rs3\data-folder.txt. In it:

    overlay\Save                     saves of the plain game
    overlays\<profile>\Save          saves of a mod profile
    settings.toml                    your settings, once you change one
    launcher.log                     what the launcher did, for a bug report

Keep that folder when you change to a newer Open-R63. To remove Open-R63, delete the unpacked
folder. If you do not want the saves, delete that folder and data-folder.txt too.

Controllers
-----------
Xbox-style pads, the DualSense and the Steam Controller play through SDL3, which is part of the
program. We have hardly tried them on Windows yet, so keep a mouse and keyboard at hand, and tell us
how yours does. Turn Steam Input off for the game.

Source code
-----------
SOURCES.txt says where to get the exact source code of this build (@TAG@): Open-R63 itself, the
libraries from crates.io, the Rust standard library, and the parts of the C compiler and C library
that are linked in.

Help and licences
-----------------
Bug reports: https://github.com/PeterRichardsonGolf/open-r63/issues
Open-R63 is free software under the GPL, version 3 or later: see LICENSE. CREDITS.md and
THIRD-PARTY-LICENSES.txt name the projects it builds on. The launcher's window is made with Slint
(https://slint.dev), used under the GPL, version 3, so the program open-r63 as a whole is under
version 3. LICENSE-fonts.txt is the licence of its fonts.
Not affiliated with or endorsed by Ubisoft or Red Storm Entertainment.
