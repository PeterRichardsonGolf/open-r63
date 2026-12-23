# Pads on Windows, with and without Steam

What Windows, SDL and Steam do with a pad, for finding pads through SDL on every system and for
using a Steam Controller while Steam runs. Facts only. "Not measured yet" needs a person with the
pad in hand; the rest names its evidence.

## How to run

Build: `cargo build --release -p rs3-pad --features steam-controller-bundled --example probe`
(for Windows with `--target x86_64-pc-windows-gnu`).

- `probe --pads 20`: every pad that SDL lists, with its ids, type and path, whether it opens and how
  long that takes, coming and going, and the reports per second. What is done with the pads is not
  written.
- `probe --steam 64 --log name` (Windows): a window that asks for one move after the other. The log
  `name-<time>.log` beside the program has each mouse and key event that reached the window (raw
  input: device, its path, extra information; low-level hooks: the injected flag), the pad's state
  beside them, and a count by step and origin at the end. In the first three steps the pad is not
  opened, so that they show what it and Steam do by themselves.
- `probe --steam 60 --real --log name`: the same with the real mouse and keyboard.

Started without arguments, the program reads them from `<program>.args` beside it, so Steam can
start it as a non-Steam game with nothing to type. The hooks are only there while the window is in
front, and only key numbers are written.

Before SDL starts, the probe sets `SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS=1`,
`SDL_NO_SIGNAL_HANDLERS=1` and `SDL_JOYSTICK_HIDAPI_STEAM=1`, empties
`SDL_GAMECONTROLLER_IGNORE_DEVICES` and `..._EXCEPT`, and puts
`SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD=1` into its environment so that Steam's virtual pad
is listed as well.

## Measured

2026-12-22, Windows 11, SDL 3.4.20 linked in, three runs of `--pads` and a short one of `--steam`,
**Steam not running**, started from a remote shell, which has no desktop. Connected: the Steam
Controller's Puck receiver (28de:1304), whose pad sent nothing, and an 8BitDo pad, which was being
used in the first run and was off in the last one.

| Question | Answer | Evidence |
|---|---|---|
| Time to start SDL | 0.1 ms for `sdl3::init`; 194 to 240 ms with its gamepads, in four runs | `init 0.1 ms, with its pads 207.9 ms` |
| Are the pads listed right after the start | the 8BitDo pad yes | `1 pad(s) listed right after` |
| 8BitDo pad in XInput mode | 2dc8:3106, a gamepad, type `xboxone`, path `XInput#0`; opens in under 0.1 ms; no gyro, no trackpads | `pad 1 is there`, `pad 1 opened in 0.0 ms` |
| Does it report to a program without a window | yes, buttons and sticks: 5 to 65 updates a second in use | `pad 1 per second` |
| Its reports while nobody plays | 0 to 7 updates a second: SDL passes on changes only, so silence does not mean that the pad is gone | the second and third run |
| Does a Puck whose pad sends nothing show a pad | no | only the 8BitDo pad was listed |
| Raw input from a remote shell | none: Windows lists 0 devices there | `Windows lists 0 input devices` |
| Does the Steam Controller open and report, Steam closed | not measured yet | |
| Does it open and report beside Steam | not measured yet | |
| Do the reports of an open but untouched Steam Controller arrive | not measured yet | |
| Steam's virtual pad: ids, path, Steam handle | not measured yet | |
| How Steam's mouse moves and keys are marked | not measured yet | |
| The same, started by Steam: is the real pad hidden, what is set in the environment | not measured yet | |
| Who wins on the pad's mouse and keyboard mode | not measured yet | |
| How a real mouse and keyboard are marked | not measured yet | |
| Unplugging and plugging in | not measured yet | |

The Puck is four pad slots. Windows shows a mouse, a keyboard and a vendor device for each
(interfaces 2 to 5), also while no pad is listed.

## From SDL's source (3.4.20), not measured

- A pad behind a Puck is listed only when its first report or its "connected" message is read
  (`SDL_hidapi_steam_triton.c`). It can come after the start, so the list right after the start is
  not enough: the "added" events have to be read.
- SDL switches the Steam Controller's mouse and keyboard mode off every 3 s, but only while the pad
  is open.
- On Windows the device is opened for shared reading and writing (`hidapi/windows/hid.c`).
- A plain hint loses to an environment variable of the same name. Steam hides pads through the
  environment, so our hints need the priority `SDL_HINT_OVERRIDE` (`SDL_hints.c`).
- Steam's virtual pad (28de:11ff) is left out of SDL's lists unless
  `SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD` is 1 in the environment; a hint does not do it.
- In a program started by Steam, SDL gives a virtual pad the vendor and product id of the pad
  behind it (`SteamVirtualGamepadInfo`). The ids alone then do not tell the two apart.
  `SDL_GetGamepadSteamHandle` and the path are there to try.
