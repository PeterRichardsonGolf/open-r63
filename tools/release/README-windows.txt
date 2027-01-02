Open-R63 for Windows (64-bit)
=============================

Open-R63 runs your own copy of Rainbow Six 3: Raven Shield (Rainbow Six 3 Gold).

This Windows build is an early pre-release. Whole missions were played on one PC so far: Windows 11,
an Intel processor, an NVIDIA graphics card and a DualSense pad. Windows 10 and AMD processors are not
tested yet. It may not start, or may misbehave, on yours. Please tell us what happens, good or bad
(see the end of this file).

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

The programs are not signed, so Windows or your security software may warn you about them. Please
do not turn your security software off for them, and leave a file that it has locked away where it
is. Check that you have the file we published: the release page has a file SHA256SUMS, and
"Get-FileHash <the .zip file>" in PowerShell shows the checksum of yours. If they match, tell us
which security software it was and what it said. If they do not, delete the download and tell us.

If the game crashes
-------------------
The game's own code runs directly on your processor where it can (the fast mode). There is a slower
way through a translator, the safe mode. To use it, open Settings, Gameplay, Game speed mode in the
launcher and choose Safe, or put this line in settings.toml (see "Saves and settings"):

    exec = safe

When the fast mode ends without a report, the next start uses the safe mode by itself, and the
launcher says so on the same page. The start after that tries the fast mode again. After a second
such end the safe mode stays, until you choose Automatic again, or update Open-R63.
Please tell us about it in any case, and send launcher.log.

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
size of your screen instead, or at one you choose. The main menus and planning get the same size
then, with black sides on a wide screen; with the game's own resolution they stay at 640x480 and are
stretched. Menus over a mission always fit the screen. The Community Edition's menus fill the
screen; Settings can turn that on or off.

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

Updates
-------
The launcher looks for a new release when it starts (you can turn that off under Settings,
Launcher). When there is one, press Update now on the News page. The launcher then downloads it from
our release page, checks that it is signed by this project, puts it in the place of this one and
starts again. It installs nothing before you press that button. Files of your own in this
folder stay, and so do your saves and settings.

The version before is kept, in the folder open-r63-previous. To return to it, press Go back
on the News page. You can change to the newer one again in the same place, and the launcher
does not offer that one by itself any more.

If an update does not work, the launcher says why and puts the old version back. If its window
does not open after an update, start it once more: it then puts the old version back. When the
new launcher cannot run at all, nothing does that for you. Then start the old version by hand:

1. Close Open-R63 if it still runs.
2. Download the version that you had from the releases page, and unpack all of it into a new, empty
   folder: https://github.com/PeterRichardsonGolf/open-r63/releases
3. Start open-r63.exe there. It uses the same saves and settings.

Keep this folder, with open-r63-update in it, until the other one runs. Copy no files from one to
the other.

To update by hand, unpack the new download into a folder of its own. Shortcuts lead to
the old folder, so make them again.

Controllers
-----------
Xbox-style pads, the DualSense and the Steam Controller play through SDL3, which is part of the
program. On Windows only a DualSense has played whole missions so far, so keep a mouse and keyboard
at hand, and tell us how yours does. Turn Steam Input off for the game.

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
