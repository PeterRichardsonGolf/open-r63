Open-R63 for Linux (x86-64)
===========================

Open-R63 runs your own copy of Rainbow Six 3: Raven Shield (Rainbow Six 3 Gold) on Linux.
This is a pre-release: expect rough edges.

You need
--------
- Your own copy of Rainbow Six 3 Gold, version 1.60, installed. The Steam version is the one we
  support. No game files are included here.
- A 64-bit Linux system with glibc 2.35 or newer (Ubuntu 22.04 or later, or a system of that age).
- A graphics driver with Vulkan.
- The ALSA library, libasound.so.2. Most desktop systems have it. If rs3 says it is missing, install
  the package libasound2 or libasound2t64 (Debian, Ubuntu) or alsa-lib (Fedora, Arch).

Start
-----
1. Unpack the archive anywhere except inside the game folder.
2. Open a terminal in the unpacked folder and run setup once:

       ./rs3 setup

   It looks for the game in your Steam libraries. If it finds none, it asks for the folder that
   holds System and Maps. Your game folder is only read, never changed.
3. Play:

       ./rs3 play

Run ./rs3 setup again after you add mods or Steam updates the game. ./rs3 play --help lists the
options, for example --window 1600x1200. Online play is not built yet.

The two script mods
-------------------
Our own two mods are part of the program. Every mod profile plays with SmartTarget; ECTFix joins
where the mod runs the squad AI of Elite Counter-Terror. The plain game stays as it is.
"./rs3 mods list" shows the names of the mod profiles that setup made for you.

SmartTarget adds order menus, team pages and smart commands. To have it in the plain game, make a
new profile from the package in the mods folder ("smart" is just a name you choose), then start
that profile:

    ./rs3 mods smart-target vanilla mods/SmartTarget.u --as smart
    ./rs3 play --profile smart

The files SmartTarget.u and ECTFix.u in the mods folder are the same two mods, for commands like
the one above; the game does not read them from there.

ECTFix repairs the squad AI of Elite Counter-Terror (its Supply Drops build, which the Community
Edition pack's "overhaul" profile runs). It is used only with that mod.

To play without the two mods, put this line in settings.toml (see the next part). It takes
SmartTarget out of the "smart" profile above too:

    squad_orders = off

Saves and settings
------------------
Everything Open-R63 writes goes to ~/.local/share/rs3 (or $XDG_DATA_HOME/rs3, or the folder named
in $RS3_DATA_DIR):

    overlay/Save                     saves of the plain game
    overlays/<profile>/Save          saves of a mod profile
    settings.toml                    your settings, if you make one

Keep that folder when you change to a newer Open-R63. To remove Open-R63, delete the unpacked
folder, and that folder too if you do not want the saves.

Steam Controller
----------------
Your user must be allowed to open the controller. Install the rule in this folder once:

    sudo cp 70-rs3-steam-controller.rules /etc/udev/rules.d/
    sudo udevadm control --reload
    sudo udevadm trigger

Then unplug the controller and plug it in again. Turn Steam Input off for the game. Other
controllers are not supported yet.

Source code
-----------
SOURCES.txt says where to get the exact source code of this build (@TAG@): Open-R63 itself, the
libraries from crates.io, the Rust standard library, and the parts of the C compiler and C library
that are linked in.

Help and licences
-----------------
Bug reports: https://github.com/PeterRichardsonGolf/open-r63/issues
Open-R63 is free software under the GPL, version 3 or later: see LICENSE. CREDITS.md and
THIRD-PARTY-LICENSES.txt name the projects it builds on.
Not affiliated with or endorsed by Ubisoft or Red Storm Entertainment.
