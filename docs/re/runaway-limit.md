# The script loop limit (Core.dll 1.60 build 412)

"Runaway loop detected (over 1000000 iterations)" is not always an endless loop. On a big custom map
with a mod pack, starting a mission with 12 men and no waypoints is enough.

## What the original does

`Jump` (`execJump`, RVA `0x1c410`) and `JumpIfNot` (`execJumpIfNot`, RVA `0x1c480`) add 1 to one counter
(RVA `0xcea78`) and compare it, signed, with 1,000,000. Above that they look for `-norunaway` on the
command line. With the switch the counter only starts again at 0. Without it they log the message as a
critical error, which ends the game.

The limit is an immediate number in four places: the two compares (`0x1c416`, `0x1c486`) and the message
argument of each (`0x1c43e`, `0x1c4af`).

`GInitRunaway` sets the counter to 0. `Engine.dll` calls it when a map loads and at the start of
`ULevel::Tick`, so all script in one tick shares the budget.

## Where a squad start spends it

- All teams without a first waypoint start at one insertion point. Each man is tried at that point first
  and then at the next offset until he fits. 12 men take 81 tries there, 69 of them failures.
- A failed try destroys its pawn, and 1.60's `R6Pawn.Destroyed` walks every actor of the level: 1 jump
  per actor.
- A man who fits runs the pack's `OpticsRainbow.PostBeginPlay`, which walks every actor too: 3 jumps per
  actor.

That is 105 jumps per actor for 12 men, plus about 273,000 for the rest of that tick. Counted in our
engine:

| Map (12 men, no waypoints) | Jumps in the tick |
|---|---|
| IG_Embassy (1,651 actors) | 431,398 |
| DisgruntledCustomers2012 (7,377 actors) | 1,047,181 |
| yAmsterdamCS | 1,073,094 |

The original game was started twice on DisgruntledCustomers2012 with the pack and 12 men, without
`-norunaway`. It got past the squad start without this message. Its count was not measured, so why is open.

## Fix (`crates/rs3-launch/src/runaway.rs`)

All four numbers become 10,000,000 in the loaded module, before the first script runs. The file on disk is
not touched. Checked first are the module's header and, in both functions, the entry, the test, the store of
the counter, the branch, the message's number and the call that logs it, with all four numbers. The code
between the branch and the message, which looks for `-norunaway`, is not compared. If one check fails,
nothing is changed and the log says so.

If a write fails, 1.60's number goes back in the place that failed and in those before it. If that fails too,
the log names the places.

Why 10,000,000: the largest start counted is 1,073,094 jumps. A worse one was estimated, not run: a map with
10,000 actors where each of 12 men goes through all 24 offsets makes about 3,400,000. The limit is about three
times that. 4,000,000 would hold for it too, with little room.

`RS3_RUNAWAY_LIMIT` sets another limit, 0 keeps 1.60's. The largest is 2,147,483,646: the comparison is
signed, so no count is ever above 2,147,483,647.

## How long a real endless loop takes to stop

Four test scripts, each an endless loop in a mod actor, native execution, release build, one run each. All
stopped with the message and the right number.

| Loop body | 10,000,000 | 4,000,000 |
|---|---|---|
| empty | 0.03 s | 0.01 s |
| a sum, a test and a script function call | 0.44 s | 0.16 s |
| a walk over every actor | 0.17 s | 0.07 s |
| a 3,000-unit `Trace` | 11.7 s | 4.4 s |

So the message for a true endless loop now comes after 0.03 s to 11.7 s in these four. The time depends on what
the loop calls, as only jumps are counted, and nothing here limits the time itself. The limit allows ten times
the jumps of 1.60. How long the original takes for the same loops was not measured.
