# Test lists (TEST RUN)

One TOML file per feature: the tests a tester plays in the running game with `rs3 testrun`
(`docs/devenv.md`, section "TEST RUN").
Write a list with the feature and commit it with the code; a tester runs it; tools read the
results from the player folder (`test-runs/results/<list id>.jsonl`).

```toml
id = "door-fall"              # the results file's name
feature = "Falling door"      # shown on the card
profile = "overhaul"          # launch profile (none: vanilla); `--profile` overrides it

[[test]]
id = "front-door"             # unique in the list
rev = 1                       # raise it when the feature changes: a passed test is played again
title = "Front door falls away from you"
check = ["The door lands flat inside the bank", "Nothing clips through the floor"]   # 1 to 3 lines, 60 characters at most
map = "Bank"
plan = "Banking House/Mission/BNK_MISSION.pln"    # under a tree's Save/Plan; default: the map's own
steps = ["wait 2", "aid CmdBreachSetup_EX"]
# optional: game = "<type>", observer = true, card = "top-left" | "bottom-left" | "bottom-right",
# keep_mission = true (same map, plan and game as the test before: no reload)
# free_play = true (the tester stages the scene: no setup steps needed)
# shows = ["log text"] (lines the setup must write to the game log; the preflight's scene pass)
```

Scene steps run after the mission is in play, each after the one before:

| Step | What it does |
|---|---|
| `wait <seconds>` | waits, in game time |
| `aid <Name>` | runs a smart-target command or test aid by name (`SmartTargetCmds.uc`'s table), no key binding needed |
| `console <text>` | types a console command |
| `key <vk> down\|up` | a key, by Win32 virtual-key code |
| `click <x> <y>` | a left click in menu coordinates |

Write check lines as what the tester should see, not how the code works. Before committing, run
`rs3 testrun lint` from the repository root: it checks ids, check lines, revs, maps and plans
(with the game folder at `game/`), profiles (those in the player folder) and aid names.

The preflight gate (`rs3 testrun preflight`, also run before any list is played) refuses a list
whose card asks about a scene nothing stages (no step besides `wait`, unless `free_play = true`),
a key pressed and never released, or a `keep_mission` that does not continue the test before.
After a headless run of a test's setup, `rs3 testrun preflight-log <list> <test-id> <game-log>`
checks that every `shows` line was logged and that no script warning names one of its aids.
`tools/test-run-preflight.py <list> <test-id>` does both steps: it runs the test's setup headless (aids as keys bound in
a scratch copy of the profile's `user.ini`, `wait` as game-time frames) and then calls `preflight-log` on the game log
it wrote; its exit code is the gate's (see its header).
