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
  input: device, its path, flags, extra information; low-level hooks: the injected flag), the pad's
  state beside them, and a SUMMARY with one block for each step at the end. In the first three steps
  the pad is closed, so that they show what it and Steam do by themselves. "Closed" means only that
  `SDL_OpenGamepad` was not called: SDL has the device open all the same, to see whether a pad is
  there.
- `probe --steam 60 --real --log name`: the same with the real mouse and keyboard.

To read a log: raw events and those of the hooks share one running number, and `time` is Windows'
own time of the event in ms, for matching the two. A 0 in the SUMMARY was measured. What was not is
"unknown": a step that was not reached or never in front, a hook that could not be set, a hook that
saw nothing although raw events came (Windows drops slow hooks without a word), and the updates of a
pad that is not open. "No device (handle 0)" is all that Windows says about such an event, not who
made it. `GAP` lines show when the window's messages had to wait for more than 200 ms.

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
Controller's Puck receiver (28de:1304), whose pad sent nothing, and an 8BitDo pad, which was off in
the last run.

| Question | Answer | Evidence |
|---|---|---|
| Time to start SDL | 0.1 ms for `sdl3::init`; 194 to 240 ms with its gamepads, in four runs | `init 0.1 ms, with its pads 207.9 ms` |
| Are the pads listed right after the start | the 8BitDo pad yes | `1 pad(s) listed right after` |
| 8BitDo pad in XInput mode | 2dc8:3106, a gamepad, type `xboxone`, found through XInput; opens in under 0.1 ms; no gyro, no trackpads | `pad 1 is there`, `pad 1 opened in 0.0 ms` |
| Does it report to a program without a window | yes, 0 to 65 updates a second | `pad 1 per second` |
| Does a Puck whose pad sends nothing show a pad | no | only the 8BitDo pad was listed |
| Raw input from a remote shell | no device was listed; whether the list was empty or could not be read was not told apart then | `Windows lists 0 input devices` |
| Does the Steam Controller open and report, Steam closed | not measured yet | |
| Does it open and report beside Steam | not measured yet | |
| Do the reports of an open but untouched Steam Controller arrive | not measured yet | |
| Steam's virtual pad: ids, path, Steam handle | not measured yet | |
| Is a copy listed as an Xbox pad without a Steam handle, and how late are its presses | not measured yet; the game assumes less than 0.25 s | |
| How Steam's mouse moves and keys are marked | not measured yet | |
| The same, started by Steam: is the real pad hidden, what is set in the environment | not measured yet | |
| Who wins on the pad's mouse and keyboard mode | not measured yet | |
| How a real mouse and keyboard are marked | not measured yet | |
| Unplugging and plugging in | not measured yet | |

The Puck's interfaces 2 to 5 each have a mouse, a keyboard and a vendor device, also while no pad is
listed. Evidence: `Get-PnpDevice -PresentOnly` on the same day shows `MI_02` to `MI_05` of
28de:1304 with `COL01` as mouse, `COL02` as keyboard and `COL03` as vendor device. SDL reads
pads from the same four interfaces (`SDL_hidapi_steam_triton.c`).

## From SDL's source (3.4.20), not measured

- A pad behind a Puck is listed only when its first report or its "connected" message is read
  (`SDL_hidapi_steam_triton.c`). It can come after the start, so the list right after the start is
  not enough: the "added" events have to be read.
- SDL passes on changes only (`SDL_joystick.c`): no updates from a pad does not mean that it is
  gone.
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
- For the Steam Controller SDL writes two settings: its mouse and keyboard mode (off, every 3 s while
  the pad is open) and its gyro (on or off when we ask). It writes nothing about the trackpads. When
  the pad is closed it writes nothing; its comment says that the pad switches its mouse and keys on
  again by itself (`SDL_hidapi_steam_triton.c`). How long that takes is not measured.
- SDL does not ask for the ignore list for its own virtual joysticks, so tests with virtual pads
  cannot show a hidden pad.

## When the game's window loses the focus

What the game does, from its 1.60 DLLs (WinDrv `ViewportWndProc`, `UpdateInput`; Engine
`UInput::ResetInput`, `PreProcess`, `UEngine::InputEvent`), read and not measured:

- On `WM_KILLFOCUS` and on `WM_SETFOCUS` it forgets which keys are down and clears the held input
  variables. It sends no release for them.
- Key messages and mouse data that come after that still count, with or without the focus. A key that
  goes up then is passed to the interactions (menus and roses) as ever; a key binding ignores it, as
  the key is no longer down to it.
- So a rose does get its key's release, and gives the order that is highlighted. The pad cancels the
  rose first.

What we do: everything that the pad holds goes up, a Steam Controller is closed with its gyro off,
and on Linux its desktop devices are let go. When the focus is back, the devices are taken first (not
while one of the pad's own keys is down), then the pad is opened. For the first 0.1 s it counts as not
back yet, so that what is held on it is known and is no new press. A Steam Controller that came while
the window had no focus, or before the first frame, is taken the same way. On Linux so is one that comes
while one of its own keys is down; on Windows that key is not known, and the pad is opened at once.

Open, for the session with the pad:

- No sign is known by which a report would show that somebody changed the pad's modes. The game writes
  them when the pad is opened, and SDL writes the mouse and keyboard mode every 3 s. Nothing else is
  repeated.
- Whether Steam's own layout uses the gyro and switches it on again after we have switched it off.
- How a mouse move or a key that Steam makes out of the pad is told from a real one. Nothing is dropped
  yet. "No device" alone may be the wrong rule: a remote player's input may look the same.
- The name of the Steam setting in the advice line is not checked against Steam's present menus.
