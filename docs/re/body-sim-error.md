# A body that is destroyed when its physics fails (1.60)

Why a player who died could end up without a body, with an empty team and no way to take over another man.
`Engine.dll` and the scripts of build 412.

## What the game does
- RVA 0x5e800 looks at the bodies of one group of the Karma physics at each step. A speed or a force that is no
  number (infinite, or NaN) sets the speeds and forces of the group to zero and logs `(Karma:) SimError!`.
- For each actor of the group it reads the flags of its `KarmaParams` (+0x4c). `bDestroyOnSimError` is bit 0x80 and
  is set in the class defaults; no script of 1.60 changes it. Those actors go into a list, and the caller destroys them.
- `R6Pawn.Destroyed` calls `ResetTeam` of the player's team manager, so the team has no men any more.
- `R6GameInfo.ChangeTeams` returns at once for a player without a pawn, so "next team" does nothing.
- After one such error the body lies still: the game gives it no further step until something moves it.

## Seen
One force made infinite in the body of a player who has just died: his team goes from 3 men to 0. Where the broken
number came from in the player's session (a deadly fall from a ladder on Embassy) is not known.

## The fix
`crates/rs3-launch/src/bodykeep.rs` clears the flag at its test (RVA 0x5ea74) for an actor in
`PHYS_KarmaRagDoll`. Crates and other physics objects are destroyed as before. `live.json` `bodies_kept`
counts it; `RS3_BODY_KEEP=0` leaves the game's own way. Tests: `tests/game_body_kept.rs`.
