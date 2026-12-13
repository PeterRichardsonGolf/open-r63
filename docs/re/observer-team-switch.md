# Changing the observed team in observer mode

Play report (2026-11-27): in our engine the observed team or operator cannot be changed in
observer mode; in the original game with the same Community Edition pack it can.

## How the game switches the observed operator

Observer mode is 1.60 `R6PlayerController`'s `CameraPlayer` state. Entering it sets
`bOnlySpectator` (and leaving it clears it); the controller has no pawn. Three inputs change what
is observed:

- **NextTeam / PreviousTeam** (default `PageUp` / `PageDown`): the state's own `ChangeTeams`
  views the first member of the next team. It does nothing while the controller's camera mode
  is the free camera (mode 3).
- **NextMember / PreviousMember** (default `End` / `Home`): the state cycles the view through
  the current team only. Also blocked in camera mode 3.
- **The operative selector** (`OperativeSelector`, `7`, held): a UWindow page with one column
  per team. A click on an operative runs `R6GameInfo.ChangeOperatives`, which for a spectator
  repeats `ChangeTeams` and `NextMember` until that operative is the view target (again not in
  camera mode 3).

The CE pack's `R6CinematicObserver` adds an interaction on the local player. While the player
is observing (spectator, no pawn, `CameraPlayer`, no menu, console closed) it takes these keys
before the game's bindings (its ini, `system/R6CinematicObserver.ini`):

- `NextOperatorKey` / `PreviousOperatorKey`, `PageUp` / `PageDown`: the next or previous live
  operator of **any** team (it walks every `R6Rainbow`). The game's NextTeam never runs.
- Left mouse cycles the camera: the game's own camera modes, then the mod's free, helmet and gun
  cameras, which set the controller's camera mode to 3. Right mouse cycles slow motion and
  a freeze. Its own cameras are why the game's member and team switches stop working there,
  and why `PageUp` / `PageDown` are the switch that always works.

## What the original was played with

The Steam Input layout made for the original game keeps the
host-style wheel on the left pad, and its up-left slot is `PageUp` = NextTeam. RB held opens the
smart-target go-code rose separately.

## What our pad did

With the smart-target mod on, the left pad opens the mod's go-code rose and the host wheel is
never shown, so no pad control sent `PageUp` or `PageDown`: the team switch was gone from the pad
entirely. Our session confirms it: in the observer mission the input log has no
`PageUp`, `PageDown`, `Home` or `End` at all, but twelve left-pad touches that opened the rose
(`=`), then several View holds (`7`, the operative selector) with right-trigger clicks.

Headless checks on our engine (Embassy observer scene, Community Edition profile): keyboard `PageUp`,
`End` and `PageDown` each change the observed operator (the CE hook), the console's `NextTeam`
changes the observed team, and the operative selector changes team when the click lands on an
operative. So the game side works; the pad could not reach it.

## The fix

The launcher reads the local controller each frame (through the smart-target installer's
`ViewportOwner`, then `UPlayer::Actor` at 0x34): observing is `bOnlySpectator` (bit 14 of the
dword at 0x524; `AR6PlayerController::UpdateCircumstantialAction` tests `0x24000` there) with
no pawn (0x3d8). While observing, the left pad is the host wheel again, even with the mod: up-left
is `PageUp`, as in the Steam Input layout. In play the left pad still opens the go-code rose.

## Not checked

- The operative selector with the pad: its cursor moves with mouse counts times the profile's
  mouse sensitivity (at most 10/32 here, so about 0.31 pixel per count), from wherever it was
  last. A View hold with a trigger click and no stick movement clicks wherever the cursor
  happens to be. Whether the original starts it elsewhere was not checked.
- Our own replay diverged in the planning menus, so it could not reproduce the session.
