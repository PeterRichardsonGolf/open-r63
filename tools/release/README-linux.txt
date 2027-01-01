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
- For the launcher's window: a desktop with X11 or Wayland.

Start
-----
1. Unpack the archive anywhere except inside the game folder. Keep its files together.
2. Start open-r63, the launcher: with a double click, or in a terminal with ./open-r63
3. The first time it sets the game up: it looks for it in your Steam libraries, or you pick the
   folder that holds System and Maps. Your game folder is only read, never changed.
4. Pick a mod profile and press PLAY.

To have the launcher in your desktop's menu, open a terminal in the unpacked folder and run this
(again if you move the folder; its path must not have any of these signs: " $ ` % \):

    mkdir -p "$HOME/.local/share/applications"
    here=$(printf %s "$PWD" | sed 's/[&|]/\\&/g')
    sed "s|^Exec=.*|Exec=\"$here/open-r63\"|; s|^Icon=.*|Icon=$here/open-r63.svg|" \
        open-r63.desktop > "$HOME/.local/share/applications/open-r63.desktop"

Without the launcher
--------------------
You can set up and play in a terminal opened in the unpacked folder too. Run setup once, then play:

    ./rs3 setup
    ./rs3 play

Run ./rs3 setup again after you add mods or Steam updates the game. ./rs3 play --help lists the
options, for example --window 1600x1200. Online play is not built yet.

A mission has the resolution set in the game's Options; the launcher's Settings can draw it at the
size of your screen instead, or at one you choose. The main menus and planning get the same size
then, with black sides on a wide screen; with the game's own resolution they stay at 640x480 and are
stretched. Menus over a mission always fit the screen. The Community Edition's menus fill the
screen; Settings can turn that on or off.

The two script mods
-------------------
Our own two mods are part of the program. Every mod profile plays with SmartTarget; ECTFix joins
where the mod runs the squad AI of Elite Counter-Terror. The plain game stays as it is.
"./rs3 mods list" shows the mod profiles that setup made for you: the name of each, and after
"profile:" the word for --profile.

SmartTarget adds order menus, team pages and smart commands. To have it in the plain game, make a
new profile from the package in the mods folder ("smart" is just a name you choose), then start
that profile:

    ./rs3 mods smart-target vanilla mods/SmartTarget.u --as smart
    ./rs3 play --profile smart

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
Everything Open-R63 writes goes to one folder: the one you chose in Setup, else ~/.local/share/rs3
(or $XDG_DATA_HOME/rs3). $RS3_DATA_DIR names another one for a single start. A folder you chose is
written down in $HOME/.config/rs3/data-folder.txt (or $XDG_CONFIG_HOME/rs3/data-folder.txt). In it:

    overlay/Save                     saves of the plain game
    overlays/<profile>/Save          saves of a mod profile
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
3. Start open-r63 there. It uses the same saves and settings.

Keep this folder, with open-r63-update in it, until the other one runs. Copy no files from one to
the other.

To update by hand, unpack the new download into a folder of its own. If the launcher
is in your desktop's menu, make that entry again.

Controllers
-----------
Xbox-style pads, the DualSense and the Steam Controller play through SDL3, which is part of the
program. We have not tried every pad, so tell us how yours does.

Your user must be allowed to open a Steam Controller. For that, install the rule in this folder once:

    sudo cp 70-rs3-steam-controller.rules /etc/udev/rules.d/
    sudo udevadm control --reload
    sudo udevadm trigger

Then unplug the controller and plug it in again. Turn Steam Input off for the game.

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
