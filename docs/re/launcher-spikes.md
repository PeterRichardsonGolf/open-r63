# Launcher spikes: a pad beside the window

Can one process show a Slint window and read a game pad? Tried on 2026-12-22 with a throwaway
program, before the launcher was built on it.

## Result
**Use SDL3**, through the versions `rs3-pad` already has. It passed every step on X11 and on
Wayland, so the second choice, `gilrs`, was not tried.

| Part | Version |
|---|---|
| Slint | 1.19.1: winit back end 0.30.13, `renderer-femtovg` and `renderer-software` |
| `sdl3`, `sdl3-sys` | 0.22.1, 0.7.3 (SDL 3.4.20, as a shared library) |
| Pad | an SDL virtual gamepad made in the same process |
| X11 | Xvfb, no window manager |
| Wayland | weston 13.0.0 in a window on Xvfb (it has a keyboard), and weston's headless back end (it has none) |
| Drawing | Mesa on the processor |

## How it was built
- SDL starts its gamepad part only. It never starts SDL video, so SDL has no window and winit has
  the display to itself.
- One thread. A repeating Slint timer of 8 ms polls SDL's event queue in Slint's event loop.
- `slint::run_event_loop_until_quit()`, because the plain loop ends when the last window hides.

## Numbers
20 button presses (down and up) per state. Every one arrived, in every run.

| State | X11 femtovg | X11 software | Wayland femtovg | Wayland software |
|---|---|---|---|---|
| Window has the focus | 20 / 20 | 20 / 20 | 20 / 20 | 20 / 20 |
| Focus taken away | 20 / 20 | 20 / 20 | 20 / 20 | 20 / 20 |
| Window hidden | 20 / 20 | 20 / 20 | 20 / 20 | 20 / 20 |
| Window shown again | 20 / 20 | 20 / 20 | 20 / 20 | 20 / 20 |
| SDL shut down and started again 5 times | 20 / 20 | 20 / 20 | 20 / 20 | 20 / 20 |
| 100 starts: window, 2 presses, close | 100 good | 100 good | 100 good | 100 good |
| Time per start and close: median (slowest) | 235 ms (331) | 180 ms (189) | 232 ms (299) | 187 ms (190) |

- "Focus taken away" differs. On Wayland a second window took the focus. On X11 there was no second
  window: the focus was moved to the root window.
- **What the focus and hidden rows do not show:** how a real pad behaves. The virtual pad is set and
  polled in the same timer call, and SDL has no window here, so nothing in SDL depends on the
  focus. The rows show that the timer and SDL's queue keep running in those states. A real pad
  must be tried by hand.
- All of them closed cleanly: exit code 0, no hang (the limit was 20 s), no process left behind.
- With weston's headless back end the software renderer passed one run of the same states. The
  window never has the focus there. femtovg was not run on it.
- The order does not matter: SDL before the window or after it, both pass (the second order was
  tried on Wayland).
- A key press reached the window beside the pad on X11, and in one of three runs on Wayland. The
  test sent one key right after the focus change and did not look into the others, so keyboard
  input on Wayland still needs a test of its own.

## What the launcher must do
1. **Set `SDL_NO_SIGNAL_HANDLERS=1` before SDL starts.** Without it SDL catches SIGTERM and turns
   it into an event. The spike then ran on for 3.8 s, to its own end, instead of stopping; with
   the hint it stopped in 2 ms. SDL does the same for Ctrl+C (**unverified** here). The other way
   is to treat `SDL_EVENT_QUIT` as a request to quit.
2. Keep `SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS=1`, as `rs3-pad` does. The virtual pad also worked
   without it (tried on X11), but a real pad may not.
3. Ignore pad events while the launcher is hidden: they keep coming. Closing the pad before the
   game starts and opening it again after works.
4. Expect a new winit window after hide and show on Wayland: hiding destroys it there. On X11 it
   stays. Keep no handle to it across a hide.
5. Choose how to link fontconfig. Slint's font code needs its development files at build time. To
   build without them, turn on `fontique`'s `fontconfig-dlopen` feature (0.12.0), which means
   naming that crate, already in Slint's tree, in `Cargo.toml`. The program then opens the
   library when it runs. Setting only the `RUST_FONTCONFIG_DLOPEN` variable does not compile.

`SdlPad::open` opens Steam Controllers only, so the launcher's menu input needs its own opening of
any gamepad.

## Not tested
- A real pad: its driver, permissions, unplugging, and Steam's virtual pad.
- A graphics card's own OpenGL, a full desktop (GNOME, KDE, gamescope), Windows.
- SDL3 linked in statically, as release builds do.
