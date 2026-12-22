# Keys in use: the game, our layers and Community Edition 2.6

Which keys are read by whom, so that a default of ours never lands on a key somebody else reads. Read
2026-12-22 from the 1.60 script, the script packages and config files of Community Edition 2.6, and our own
sources. "Fixed" means the script compares the key itself, whatever `[Engine.Input]` in `user.ini` says.
"Bound" means an `[Engine.Input]` line, which the player can change.

An interaction that sits in the interaction master's global list gets a key before the game's own menus and
before the bindings. Several of the pack's readers do, so a key they take never reaches us.

## Read during play

| Key | Who reads it | When |
|---|---|---|
| F1, F2, F3 | bound: `ShowCompleteHud`, `ToggleAutoAim`, `VotingMenu` | always |
| F4 | ours: `SmartAim` (takes the place of `DrawingTool`, multiplayer only) | always |
| F5 | ours: `SmartCommand` | always |
| F6 | ours: `SmartGoRose` | always |
| **F7** | pack, fixed: `R6ModernHandling.R6HandlingRender` opens and closes its tuning panel | always |
| **F8** | pack, fixed: `R6AKM.AKMToolKey` and `R6WeaponAlignment.FitKey` open the sight alignment editor and swallow the key | single player, with a gun that has the editor (AKM, AKS-74U, Desert Eagle, M1911) |
| F9 | ours: `SmartRoseCancel`; 1.60 `WindowConsole` passes it to the game while a menu is up | always |
| F10 | host: the dev overlay, the game never sees it; pack, fixed: `R6SupplyHub.HubPerformance` | always |
| F11, Alt+Enter | host: fullscreen toggle, the game never sees them in a window; ours: `SmartPointAim` is bound to F11 | always |
| F12 | host: screenshot and mark; bound: `Shot` | always |
| **Insert** | pack, fixed: the same tuning panel as F7; ours: `Cover_EX` (pad on) | always |
| Home, End | bound: `PreviousMember`, `NextMember` (also the pad's lower grips) | always |
| PageUp, PageDown | bound: `NextTeam`, `PreviousTeam` | always |
| I | pack, fixed: weapon inspect (`R6HandlingRender`); ours: `PreRecMessages` (multiplayer), moved from V | always |
| V | pack: `R6DynamicOps` `ComplianceKey` (H in the pack's ini, V in our copy) | Dynamic Ops |
| `/` | pack: `WeaponCantKey` in `R6ModernHandling.ini` | always |
| `=` `-` | bound by the pack: `rmr`, `irons`; `-` also skips a song (`R6MenuSong`, menus) | always |
| keypad 0, 1, 2 | bound by the pack: `fov` presets; ours: 0 `SmartGearRose`, 2 `SmartShiftHeld` where free | always |
| keypad 3, 4 | ours: `SmartPadHint`, `SmartRoe` | always |
| keypad 8 | ours: `ToggleRadioSilence` (with ECTFix) | always |
| keypad `+` | bound: `MapZoomIn` | planning |
| 0 | ours: `RegroupOnMe` | always |
| 9, M, O, P, `.`, `;`, `\` | ours: the other `_EX` squad commands | with a pad |
| 1 to 8, the other letters, `,`, `[`, `]`, Space, Shift, Ctrl, Alt, Tab, Pause | bound: the game's own commands | always |
| `~` | 1.60: the console key | always |
| Escape, mouse buttons, wheel | 1.60 consoles and roses, and most panels | always |

## Read only inside a panel, a menu or another game mode

| Keys | Who reads them | When |
|---|---|---|
| F6, Escape, Enter, arrows, wheel, middle mouse, Backspace, Delete | `R6HandlingRender` | its tuning panel is open |
| F4 to F9, Shift, Ctrl, Escape, R, arrows, PageUp, PageDown, End, keypad 3, 9, `+`, `-` | `AlignmentInput`, `FitEditor` | the alignment editor is open |
| 1 to 6, Enter, Backspace, Escape, Space, arrows, mouse | `R6IntelTask.IntelDesktop` | an intel desktop is open |
| 1, 5, keypad 1, 5, Escape, mouse | `R6WireDefusal`, `CEMissions.CEPlantPanel` | a defusal or planting panel is open |
| WASD, Shift, Alt, F6 to F9, Backspace, PageUp, PageDown, mouse | `R6CinematicObserver` | observing after death |
| all but Escape and `~` or Pause | `R6FinalKillCam`, `R6ECTFadeRender` | the final camera, a screen fade |
| F4 to F11, K, L, V, arrows, Enter, Tab, Escape | `R6Terrorism` (`Terrorism.ini`) | its own game mode |
| F5, Caps Lock | `R6OTS` (`R6OTS.ini`) | its controller; the 2.6 mod file has it off |
| I, and a revive key that is empty by default | `R6ZombieExpedition` | its own game mode |
| 0 to 9, F1 to F4, arrows, Shift, Enter, Backspace, Escape, mouse | ours: `SmartTargetCmdList` | our team menu is open |
| keypad 5 to 9, keypad `.`, Delete | ours: the test-run card | a test run |
| keypad `*`, `+`, `-` | 1.60 `R6MenuCreditsWidget`: stop, faster, slower | the credits screen |
| all keys that type a character, `'` and keypad `*` among them | ours: the test-run note box | a note is being written |
| any key | `R6ModernMenus`, `R6MenuOptionsControls` | a key is being set in the options |

Nobody reads `'`, keypad `*`, keypad `/`, Num Lock or Scroll Lock during play, and neither the game's nor the
pack's profile binds them.

## The keys of the team and gun menus

They were F7 and F8. The keys looked at first are all taken:

| Key | Why not |
|---|---|
| F6 | our go-code menu |
| F9 | our menu cancel key; also passed through by the 1.60 console |
| F11 | our point aim, and the host's fullscreen toggle |
| Insert | the pack's tuning panel, the same as F7 |
| Home | the game's `PreviousMember`, which a lower grip of the pad sends |

So the defaults are:

- **Team menu (`SmartTeamRose`): `'`** (`SingleQuote`). Unbound in both profiles, read by nobody during
  play, on the main part of the keyboard.
- **Gun menu (`SmartGunRose`): keypad `*`** (`GreyStar`). Unbound in both profiles, read by nobody during play,
  next to the keypad 0 of the gear menu and the keypad 4 of the rules of engagement.

The pad sends the key the profile has, so it needs no change. When the player uses the new key for something
else, the menu goes on its old key.

**A profile that already has the menus on F7 or F8 keeps them.** An earlier version wrote the same line that
a player would write by hand, so the two cannot be told apart. With Community Edition 2.6, F7 then also opens
the tuning panel, and F8 opens the alignment editor instead of the gun menu with the guns above. To move to the
new keys, empty the F7 and F8 lines in the profile's `Save/Profiles/user.ini`; the next start fills in the new
ones.

## Left as they are

- `Insert=Cover_EX` meets the pack's tuning panel in the same way.
- F11 for point aim reaches the game only where the host does not take it for fullscreen.
- F4 to F9 meet the keys of `R6Terrorism` in that mode.
