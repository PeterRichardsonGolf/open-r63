# The loop that plays a full-screen movie (1.60)

`UGameEngine::DisplayGameVideo` (Engine.dll, 0x103a2d80) plays the two start movies, the mission's own
intro and outro, and the last movie. It does not return before the movie is over, so the start movies
play inside the first `UGameEngine::Tick`.

- Each turn draws one frame and asks `UWindowsViewport::KeyPressed` (WinDrv.dll, 0x11102d70). The movie
  ends at the last frame or when that answers yes. A short fade follows.
- `KeyPressed` reads the 256 key bytes of the DirectInput keyboard (`GetDeviceState`) and answers yes
  when any of them has its high bit set, number 0 included. The mouse is only polled, its buttons do
  not count.
- Nothing in the loop takes a window message. `WM_CLOSE` stays in the queue until the movies are over,
  in the original too: closing the window did nothing for as long as they ran.

So while the message to close waits, our DirectInput keyboard reports key number 0 as held
(`crates/win-api/src/dinput8.rs`). No key has that number. Each movie ends at its next frame, the first
tick returns, and the message is handled as in play.
