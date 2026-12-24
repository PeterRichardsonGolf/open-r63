# Who asks for which picture size

Why the menus are 640x480 and a mission is not, and how `render_size` tells them apart
(`crates/rs3-launch/src/nativesize.rs`). Checked in the 1.60 script and in Engine.dll and WinDrv.dll
of build 412; addresses are offsets from the module's base.

## The script's requests
A script asks through the canvas: `m_iNewResolutionX`, `m_iNewResolutionY` and
`m_bChangeResRequested`.

| Where | Asks for |
|---|---|
| `R6Console.LeaveR6Game` (a mission is left, by any way) | 640x480 |
| `R6MenuDebriefingWidget.ShowWindow` | 640x480 |
| `R6MenuDebriefingWidget.HideWindow` | 0x0 |
| `R6Console.StartR6Game` (a mission starts; not on a restart in place) | 0x0 |

`HideWindow` runs only when the mission is played again from the debriefing, so its 0x0 is right. The
debriefing's Options keep the debriefing in the root's list and do not hide it, and closing them shows
it again (640x480). Its other buttons go to `LeaveR6Game`, which replaces the root and asks for 640x480
after that. A game test presses them.

Nothing asks for a size when the game starts, in planning, in the Escape menu or in the operative
selector: those stay at the size they are opened at. The Escape menu and the Options opened from it are
therefore drawn at the mission's size, unscaled, in its middle.

## What the engine makes of them
`UGameEngine::Draw` looks at the request at the end of a frame (0xae390).

- With 0 for either number it reads `R6ScreenSizeX` and `R6ScreenSizeY` from the player's profile,
  writes them **into the canvas's two fields**, and sets its first argument slot (`[ebp+8]`, not needed
  any more) to 1. Otherwise that slot is 0.
- Then it calls `SetRes(viewport, x, y, fullscreen)` of the render device. The call returns to 0xae597.

So in a mission the canvas holds the player's resolution, which may be 640x480 itself. The numbers do
not tell a mission from a menu; the slot does. The hook reads it when `SetRes` returns to 0xae597.

## The other callers of `SetRes`
- `UClient::UpdateGraphicOptions` (0x876a0): only with `m_bChangeResolution`, which the Options set when
  they are open inside a mission. It is also set when they are opened from the debriefing.
- WinDrv: `TryRenderDevice` at the start, `EndFullscreen`, and the console's `SETRES`.

At the start `UGameEngine::Init` (0xa37a0) writes 640x480 over the four viewport sizes that the client
read from `RavenShield.ini`, so the main menu opens at 640x480 whatever the ini says (checked in a run
with 1280x720 there).

None of them says that something else is shown now, so the hook keeps what the last request of `Draw`
said, and gives 640x480 or the mission's size by that. Before the first request it is the main menu.

## The mouse
The game confines the pointer from its first `SetRes` until it closes, in the menus too, and moves its
own pointer by what the mouse moves (`MouseX += MouseScale * Delta`), within the canvas. While the host
has the pointer grabbed, the window's scale has no part in it, so a change of size cannot put the
pointer beside what it hits. Without a grab (a window before the first click in it, or a system that
refuses the grab) the host's pointer is mapped into the picture, and the game moves by the difference.
As 640x480 is stretched over the screen, the pointer moves faster in the menus than in the Escape menu.

## EnhancedRS3
Its `DisplayMode` gives the monitor's size to every `SetRes`. Its `menu_resolution.cpp` drops the
script's request in `Draw` and scales the canvas while the menus are drawn, with text from the larger
strikes. That keeps the menus sharp, scales the Escape menu too, and is a much larger change.
