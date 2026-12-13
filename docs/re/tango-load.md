# Why Twi's Tango AI never took effect (2026-11-28)

Claim (read-only review): in our runs the terrorists never use `UpgradeTangoAI`; every script
warning names `R6TerroristAI`. Verified live, then fixed.

## Measured (headless Embassy under the Community Edition layers, test machine, `RS3_WATCH`)

- `TangoAIMod0` is spawned and its `StringToSend` reads "Twi's upgraded Tango AI active ..."
  (frame 76). The package loads, the actor runs: not a package-load failure, not a missing spawn.
- `Default__R6Terrorist.ControllerClass`: `R6TerroristAI` at frame 0, `UpgradeTangoAI` at frame 76.
  The write lands (so class defaults are not reset by LoadMap, and the OpenRVS single-player route
  does reach the actor).
- `R6TerroristPawn`, `R6TParamilitary01` and the mission's `R6MP1TMilitant01..04` keep
  `R6TerroristAI` in their own defaults. All 35 terrorist controllers are `R6TerroristAI<n>`;
  none is `UpgradeTangoAI`.

## Root cause

A class's defaults are its own copy, taken from its parent when the class loads (`UClass::Defaults`
at offset 0x4dc of the class object, `UObject::InitClassDefaultObject`). `R6TerroristPawn` and
`R6TParamilitary01` were loaded at boot (frame 0), the mission pawns inherit from `R6TerroristPawn`,
and the mod writes only `R6Terrorist.default` after the mission is up. Nothing copies the
new value down, so `R6Terrorist.CommonInit` still spawns `ControllerClass` = `R6TerroristAI`.

This is a property of the game's own class loading, not something our host adds, so the original
very likely behaves the same in single player. **Not verified**: the original under Wine/Proton was
not run (a slower machine is on hold, the local Wine prefix only loads `Core.dll`, and
`RavenShield.exe` carries SteamStub). The pack's author tested it on a dedicated server, where
`ServerActors` spawn at level start and the load order may differ.

Suspects ruled out: defaults reset on LoadMap (no: the value stays), actor spawned after the
terrorists (it ran at frame 76, before they spawned at 122, but that does not matter), OpenRVS
not reaching the spawn (it does), package load failure (no).

## Fix (a deliberate compatibility extension)

`crates/rs3-launch/src/class_default_fix.rs`: for a profile whose layers ship `system/TangoAI.ini`,
the launcher watches `R6Terrorist`'s default `ControllerClass` (two guest reads, at most 10 times
a second). When it changes it copies the new value into every loaded subclass whose default is a
value the parent has held (the one before the first write, and each value written since, so a
second change of the parent reaches the subclasses the first one changed). A subclass whose value
is anything else (its own controller) is never touched. Equality with the parent's old value does
not prove the subclass merely inherited it, so there is an opt-out: class names in `RS3_TANGO_KEEP`
(comma separated) or one per line in a layer's `rs3-tango-keep.txt` keep the stock controller
(`class_default_kept` event, once per class; the launch log lists the names). Classes loaded later
are caught by repeated passes: one a second after the object count changed, and in any case on a
back-off schedule (1, 2, 4 ... 30 s), because a class can load into a freed table slot without the
count changing. Each copy is a `class_default` event in `events.jsonl`. `RS3_TANGO_PROPAGATE=0`
turns it off.
Test: `tests/game_tango.rs` (RED with the fix off, GREEN with it on).

## Tooling added on the way

`RS3_WATCH="Default__Class.prop"` reads class defaults (`docs/devenv.md`, Watching script state).
