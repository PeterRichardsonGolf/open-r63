# The loading-screen emblem video (1.60)

How 1.60 shows the spinning emblem (`Videos\R6logo3a.bik`: 100x100, 120 frames, 30 fps, a
4 s loop) while a level loads, and what that means for our back buffer path. Facts come from
the 1.60 DLLs and from an `RS3_TRACE_MOVIE` run on a test machine (Embassy menu path, `ab-new`
profile).

## Who drives it
- The loading screen is painted natively by `UGameEngine::PaintProgress` (Engine.dll). Each
  paint, it opens the emblem through the render device if it is not open, locks the viewport,
  clears, draws the background tiles, asks the render device to show the video frame, draws
  the mission name, unlocks and presents.
- `PaintProgress` is called at fixed steps of `UGameEngine::LoadMap` (and once from `Browse`),
  on the game thread. No Bink thread or timer feeds frames during a load.
- `UD3DRenderDevice::DisplayVideo` (D3DDrv.dll) is the only Bink copy in the game. Each call:
  `BinkWait`; when it says a frame is due, `BinkDoFrame` and `BinkNextFrame` (one frame);
  then always `GetRenderTarget` (device vtable +0x80), `LockRect` of the whole render target, `BinkCopyToBuffer` at the
  video's position with `BINKCOPYALL | BINKNOSKIP`, and `UnlockRect`.
- So the emblem advances at most one frame per paint. A load paints a fixed number of times
  (50 paints for the box's Penthouse load, 28 frames shown), so a slower load spins the emblem
  more slowly. The original should show the same frames over its shorter load (not checked
  against Proton).

## What our d3d8 got wrong (fixed)
- Every paint rewrites the whole 100x100 frame, but our unlock compared the guest's copy with
  its contents at lock time and sent only the changed pixels. After the game's clear and tile
  draws, the unchanged pixels (the wreath, the black background) were missing on the GPU.
  A half-second history of recent video rectangles covered this in menus, where paints come
  every frame, but a load paints a second or more apart, so after the first second only the
  turning globe's box was drawn and the emblem looked cut off.
- Now a back buffer lock fills the locked pixels with a marker, and unlock takes every pixel
  that no longer holds it as written by the game (restoring the rest). After the game drew over
  the back buffer, the whole written rectangle is sent. Bink's 32-bit copies write 0 in the
  padding byte, which the marker never has.
- Anything that locks the back buffer without `READONLY` to read it sees the marker, except
  where the game wrote this frame. D3DDrv's hit testing (`PushHit`/`PopHit`, 0x10011bd0 and
  0x10011e90: `GetRenderTarget`, `LockRect(NULL, 0)`, a 0xFE0D sentinel) reads exactly those
  pixels. It is not editor-only, as an earlier version of this note guessed: the planning map's
  clicks go through it (`UViewport::GetClickResult`, see `planning-click-notes.md`). The marker
  fill skips those pixels, and the hit-test locks are tracked over the hit box only.
- A second `LockRect` of a locked back buffer now fails with `D3DERR_INVALIDCALL`, as in D3D8.
