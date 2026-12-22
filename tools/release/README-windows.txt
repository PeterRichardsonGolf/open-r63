Open-R63 for Windows (64-bit)
=============================

Open-R63 runs your own copy of Rainbow Six 3: Raven Shield (Rainbow Six 3 Gold).

This Windows build is a pre-release that has not been tested on real Windows PCs yet. It may not
start, or may misbehave, on yours. Please tell us what happens, good or bad (see the end of this
file).

You need
--------
- Your own copy of Rainbow Six 3 Gold, version 1.60, installed. The Steam version is the one we
  support. No game files are included here.
- 64-bit Windows 10 or 11 and an up-to-date graphics driver.

Start
-----
1. Unpack the whole zip into a folder of its own, not into the game folder.
2. Double-click play.bat. The first time, it runs setup: that looks for the game in your Steam
   libraries. If it finds none, it asks for the folder that holds System and Maps. Then the game
   starts. Your game folder is only read, never changed.

The program is not signed, so Windows may warn you about it.

You can do the same by hand in a terminal opened in this folder (in PowerShell, write .\rs3
instead of rs3):

    rs3 setup
    rs3 play

Run "rs3 setup" again after you add mods or Steam updates the game. "rs3 play --help" lists the
options, for example --window 1600x1200; play.bat takes the same options. Online play is not
built yet.

The two script mods
-------------------
The mods folder holds our own two mods. They go into a mod profile, not into the game folder.

SmartTarget adds order menus, team pages and smart commands. For the plain game, make a new
profile with it ("smart" is just a name you choose), then start that profile:

    rs3 mods smart-target vanilla mods\SmartTarget.u --as smart
    rs3 play --profile smart

If setup made mod profiles for you, "rs3 mods list" shows their names. To add SmartTarget to one
of them:

    rs3 mods smart-target <profile> mods\SmartTarget.u

ECTFix repairs the squad AI of Elite Counter-Terror (its Supply Drops build, which the Community
Edition pack's "overhaul" profile runs). It is of no use without that mod:

    rs3 mods ect-fix overhaul mods\ECTFix.u

Saves and settings
------------------
Everything Open-R63 writes goes to %APPDATA%\rs3 (paste that into the Explorer address bar):

    overlay\Save                     saves of the plain game
    overlays\<profile>\Save          saves of a mod profile
    settings.toml                    your settings, if you make one

Keep that folder when you change to a newer Open-R63. To remove Open-R63, delete the unpacked
folder, and that folder too if you do not want the saves.

Controllers
-----------
Use the mouse and keyboard. The Steam Controller support works only on Linux today.

Source code
-----------
The source code of this program is the repository at the tag @TAG@, with the scripts that
build and pack it:

    https://github.com/PeterRichardsonGolf/open-r63/tree/@TAG@

The libraries built into it (SDL3 is one) come from crates.io. The file Cargo.lock at that tag names
each one with its exact version and checksum. To download the source of all of them, run this in the
unpacked source code (it needs Rust, https://rustup.rs):

    cargo vendor --locked

Help and licences
-----------------
Bug reports: https://github.com/PeterRichardsonGolf/open-r63/issues
Open-R63 is free software under the GPL, version 3 or later: see LICENSE. CREDITS.md and
THIRD-PARTY-LICENSES.txt name the projects it builds on.
Not affiliated with or endorsed by Ubisoft or Red Storm Entertainment.
