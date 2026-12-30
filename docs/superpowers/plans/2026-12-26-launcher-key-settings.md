# Launcher key settings: implementation plan

**Goal:** the new Settings pages of `docs/superpowers/specs/2026-12-26-launcher-key-settings-design.md` ("the spec"). Read it first; texts, rules and values are there and not repeated here.

**Architecture:** one table says which functions there are. One pure function, `plan`, first takes our lines out of a `user.ini` (the binds without us), then gives each function the first of its wishes that is free. The start writes its result; the launcher only shows it. The window reads its three keys from the same file. The launcher takes real keys from its window's own events.

**Base:** branch `settings-pages`, from `23b50a3`. `file:line` was read there.

## Rules for every task

- Test first: write the test, see it fail for the right reason, write the code, see it pass. One commit for each task.
- Test files are made by hand. No line of a real `user.ini`.
- Never write in the game folder. Never write a `user.ini` from the launcher.
- `cargo test -p <crate>` for the crates touched, then clippy with `-D warnings`. Builds, game tests and pictures run on the build and test machines.
- Mouse, keyboard and pad for each thing a player can do.
- Review after tasks 5, 7 and 12, and of the whole branch before the pull request.

## Where the work is

All tasks are in this repository.

| Part | Folder | Tasks |
|---|---|---|
| Engine host: keys and start | `crates/rs3-pad`, `crates/rs3-launch` | 1 to 6 |
| Engine host: window | `crates/win-api`, `crates/rs3-launch` | 7 |
| Launcher | `crates/rs3-launcher` | 8 to 13 |
| Documents and checks | `docs`, `README.md`, tests | 14, 15 |
| Smart-target scripts, **a pull request of its own** | `mods-src/smart-target`, `data/prebuilt` | S |

Order: 1, 2, 3, 4, 5, 6 in a row. 7 and 8 need only 2 and 3. 9 to 13 in a row, after 6, 7 and 8. Then 14 and 15. S comes after the gear menu work is in, because both build the same script package; nothing here waits for it.

## Watch out for

1. A player's bind lost: every test of task 4 also compares all lines that must not change.
2. A UTF-16 `user.ini`, and one with letters above ASCII in one byte.
3. A key that is down when the wait starts, and Esc while waiting: neither may leave the page.
4. The pad's button after its function moved to a key the table did not have.
5. A window key freed while it is down, and an old recording that holds F10.
6. A save while the game runs, or while the launcher tidies the profiles.

---

### Task 1: every key has a name and a number, every function its button

**Files:** `crates/rs3-pad/src/keys.rs`, `layout.rs:95-122`, new `gestures.rs`; `rs3-launch/src/keynames.rs` (read only).

- Test: each key the game can name (1.60 `EInputKey`) that the window can send has a `Key` with its number, scan code and `user.ini` name; no number twice, no name twice. This replaces `Key::ALL.len() == 76`.
- Test: with `GreySlash=SmartPointAim`, `Layout::with_mods` gives R3 the key Keypad /. The same for F2, Keypad +, Caps Lock and `Unknown05`.
- Add F1, F2, F3, F10, F12, Keypad / + - 5 6 7 9 and `.`, Backspace, Delete, Pause, Caps Lock, Num Lock, Scroll Lock, `~`, Print Screen. `MOUSE_NAMES` gets five entries, and `Target::name` no longer calls button 5 the middle one. Check that the pad's output can press buttons 4 and 5.
- `Input { Key(Key), Mouse(u8), Wheel }` with `ini_name()` and `shown()` ("Keypad *", "'", "Mouse Button 4").
- `gestures.rs`: action to "Hold X", "Tap LB". Its test drives the `Mapper` with each gesture and looks for the function's key.

**Done when** the pad finds its button for every key that can be picked.

### Task 2: the table of functions and of keys with two uses

**Files:** new `crates/rs3-launch/src/keys/{mod,functions,readers,names}.rs`; `rs3-pad/src/layout.rs:626`; `testrun/runner.rs:575`; `rs3-launch/src/smarttarget.rs`.

- `functions.rs`: `Function { id, page, section, action, label, sentence_name, help, standard: &[Key], refuses, needs }` with the ten rows of the spec and the three window keys. Gear menu: Keypad 0, Keypad +. `needs`: squad orders, Elite Counter-Terror fixes, or nothing.
- `readers.rs`: `Reader { key, packs, when, says, amber }`, from `docs/re/keys-in-use.md`. `RAW_READ_KEYS` goes away; its users ask this table.
- `names.rs`: action to "Team Hold" and its short sentence, for the functions in the game's Options.
- Tests: the standard keys are the ones in the spec, no key twice; no first standard key is amber; no internal function in the table; every function in the game's Options has a name.

**Done when** no other place in the code holds a standard key of a listed function.

### Task 3: the player's choices

**Files:** new `keys/choices.rs`; `modprofile.rs` (`keys` field, `keep_choices_of`); `launcher/profiles.rs`.

- `Choices::read(data)` and `save(data, scope, changes)`: several rows in one save, `n` counted up. `keys.json` and the profile's own file as in the spec, section 8.
- `save` starts with `profiles::begin`, as `set_original_hud` does (`profiles.rs:574`), and reads the file again under the lock.
- Tests: round trip; the same key again gives a new `n`; "as for all profiles"; an unknown action, key and field survive a write; a newer version and a broken file are not written; a failed write leaves the old file; refused while another holds the lock; two saves in a row keep `original_hud`.
- Tests in `profiles.rs`: rename, remove, restore and repair keep the keys; an older file without the field still loads and is written back without it.

**Done when** those pass, and no choice is in `settings.toml`.

### Task 4: the plan, as a pure function

**Files:** new `keys/plan.rs`, `keys/ini.rs`.

- `ini.rs`: read and change lines of `[Engine.Input]`; `decoded` and `encoded` from `pack_ini.rs:108` move here.
- `without_us(binds, note) -> (binds, in_game, lost_leave)` and `plan(binds, note, own, all, layers, window) -> Planned { binds, note, rows }`, with a reason for each row. No file access.
- One test for each example in the spec, section 9, and each line of "What follows from it".
- **Property test**, over random histories. The first binds may have one action on two keys, a pack's own bind of Radio silence with and without our layer, or a menu from an older version. The steps: the player binds an action or one of our functions in the game, also onto a key of another of ours; "Reset to default"; a choice for one profile, a swap, a choice for all, "no key", "as for all profiles"; functions that come and go; starts, some cut off after the note or after `user.ini`. Nothing changes in the game after a save in the launcher until the next start. The state is both files, the note with its old state too. After each start:
  1. every bind of the player or the pack is in the result, or in the note under a line of ours;
  2. a second start changes neither file;
  3. with no function of ours, the result is exactly the binds without us;
  4. the newest word for a profile gets its key, from the launcher (both halves of a swap) or from the game, also a save made between a change in the game and the next start;
  5. an older word for that profile never comes back;
  6. each function of ours has one key at most, and none is on a window key;
  7. a pack's own Radio silence key stays until the player changes it;
  8. after a cut, the next start ends exactly as one without a cut.
- The eight cases that broke earlier rules, by hand: Team Hold on R and H; the pack's Radio silence without our layer; team menu T, moved to G in the game, then K in the launcher; weapon menu R, moved to T in the game, then T given to Reload; the team menu put on R over the weapon menu; a start that changes only the note; a menu that comes back with squad orders while its key was given away; Keypad + chosen in the game before the first note.
- Text tests: CRLF and LF, UTF-16, one-byte letters, no `[Engine.Input]`; all other lines stay.

**Done when** all of it passes, the property test with 100,000 rows. A model of these rules has passed the same checks with 100,000 histories; without any one of the rules for the first six cases it fails.

### Task 5: the start uses it

**Files:** `crates/rs3-tools/src/play_cmd.rs`, `crates/rs3-launch/src/lib.rs:600-720, 804, 989-997, 2235-2275`, `modprofile.rs:191-210`, `profile_ini.rs`, `devenv` telemetry.

- `PlayConfig` gets `keys: Keys`, one of `Standard` (headless, `--overlay`), `Player { own, all, window }` (every run in a profile's own folder, also `rs3 testrun` and vanilla without `--profile`) and `AsIs`, which plans and writes nothing of the ten functions (a replay, and `RS3_KEYS=standard`). A recording without `window_keys` is an old one and gets `Standard`. `play_cmd.rs` sets it; vanilla's own come from `keys.json`.
- One call before the game's code runs takes the place of the single seeds for the ten functions. The internal keys and the pad's order keys are filled in after it.
- `first_file(profile)`: the order in the spec; vanilla's file goes through `without_us`. `resolve_with` uses it.
- `profile_ini`'s three writers and `pad_layout` use `keys::ini`.
- The order of the writes as in the spec. Test a cut at each point: the next start ends the same. Test that a second start writes neither file, also after a start that changed only the note.
- After the last write to `user.ini` (the internal keys and the pad's order keys too), copy it and its note into the session's `start-overlay`. Test: a first start, and one after a change in the launcher, replay with the `user.ini` that the session had.
- `RS3_KEYS=standard` in `play_cmd.rs`: `AsIs`. Test: `user.ini`, note and choices are the same bytes after the start.
- A failed write: the start goes on, log line and message on the picture.
- Tests: `game_smart_keys_kept.rs` is brought up to date; new `tests/keys_start.rs` with made-up folders: new profile from vanilla with keys of its own, from a pack, from the game; an old profile with F7 and F8; point aiming from F11; F4 still takes `DrawingTool`; V to I still happens; squad orders off and on; a UTF-16 file gets its internal keys and the pad its layout; each of the three kinds of `Keys`.

**Done when** the old seeds of listed functions are gone. A start with no choices then changes only point aiming (F11 to Keypad /), the gear menu where Keypad 0 is taken, and new profiles that use ' or Keypad * for something else.

### Task 6: what the launcher asks

**Files:** new `keys/view.rs`; `builtin_layers.rs:739`; `play_cmd.rs:728`.

- `preview_layers` also says whether our Elite Counter-Terror fixes play, counted as if their folder were written.
- `all(data, game) -> KeysView`: for every profile its shown name, its rows with reasons, its packs, or "not complete"; the window's keys; why a file cannot be read. It uses `first_file` and `plan`, and writes nothing.
- `uses(view, scope, function, input) -> Uses`: free, the key it has, a function of ours, the window's, an order key of the pad, the game's or a pack's with the profiles, or refused with the message. Readers come with it.
- Tests: a profile that was never started shows what its first start would do, Radio silence too; the folder is the same before and after.

**Done when** the rows for a profile equal what task 5 writes, in one test that runs both.

### Task 7: the window's keys can be chosen

**Files:** `crates/win-api/src/window/{mod,fresh,winit_backend}.rs`, `winit_backend/keys.rs`, `crates/rs3-launch/src/lib.rs` (where the window opens), `devenv/{overlay,replay}.rs`, `play_cmd.rs`, `crates/win-api/tests/window.rs`.

- `WindowKeys { fullscreen, screenshot, panel }`, each a key with its number and scan code, or none, given when the window is made. The standard is F11, F12, F10. The order in which the window, the test-run card and the game get a key does not change: only keys that type nothing and that the card does not use are allowed.
- Tests: with other keys, each does its work, once for a press, not on repeats, not after the focus came back with the key held; F10, F11 and F12 then reach the game; Alt+Enter always works; no key means no function; the screenshot key reaches the game and the other two do not; Shift with the panel key is the counter; the panel on Insert does not open with keypad 0 and Num Lock off; a key that types, or that the card uses, is refused and falls back to none.
- `replay.json` gets `window_keys`, with F11, F12 and F10 when it is missing; a replay uses it. `RS3_KEYS=standard` gives the window its standard keys whatever `keys.json` says; test it with a key for full screen that is not F11. `input.txt` keeps its form. Tests: an old recording with Shift and F10 plays as before; one made with the panel on F9 and F10 free gives the game its F10.
- The info panel names the real keys, and leaves out what has none.
- `rs3-launch` gives the launcher `input_of(winit event) -> Option<Input>`: keyboard, mouse buttons and wheel. The launcher needs no new dependency.

**Done when** no `VK_F10`, `VK_F11` or `VK_F12` is left outside the standard and the key table.

### Task 8: the sections and pages, without keys yet

**Files:** `crates/rs3-launcher/src/settings_page.rs`, `ui/settings.slint`, `tests/{screens,pages,names}.rs`, `tests/page_states/mod.rs`.

- `Section { name, pages }`, `Page { name, items }`. Controls becomes Keyboard & Mouse (Mouse) and Controller. New labels as in the spec, sections 2 and 3.
- `about` no longer asks for section number 2.
- Tests: walking up and down through sections and pages; Left, Esc and B; a click on a page; every setting of today is still on one page and saves the same value; restore of one page leaves the other alone; ten sizes, and the narrow one.

**Done when** the page can ship as it is, with empty pages not shown.

### Task 9: the page Menus & orders, to look at

**Files:** new `src/keys_page.rs`; `settings_page.rs`, `facts.rs`, `ui/settings.slint` (key box, "2 uses", muted row, the line under "Keys for").

- Rows, "Keys for", boxes and help panel from `KeysView`. Reading goes to the worker, as the other facts; until then "Reading...".
- Tests: each state of the spec's box table; the order of the pairs; a pad name from `gestures.rs` and no pair without one; the list of profiles after a rename; a profile that went away sends "Keys for" back to all profiles.

**Done when** all of it is right at ten sizes and nothing can be changed yet.

### Task 10: press a key

**Files:** `src/app.rs`, `src/input.rs`, `src/keys_page.rs`, `src/state.rs`.

- **First, a trial of an hour:** a hook on the window's own events (`WinitWindowAccessor::on_winit_window_event`) that sees Keypad 0 and 0 as two keys, sees mouse button 4, and can keep Tab and Ctrl+Q from the page. Try it on Wayland, X11 and Windows. If it cannot keep a key back, the page ignores all key input while it waits, and a test covers that.
- The hook maps with `input_of` from task 7 and gives the page a `Pressed(Input)`: key, mouse button or wheel.
- While it waits, `State::act` gives the page every action first, before tabs and quit (`state.rs:621-636`); only Back does something.
- Tests on the state: start by key, click and pad; the starting key must come up first; repeats do not count; Esc, B, a left click and lost focus end it with nothing changed; each refused key keeps waiting with its message; the key it has writes nothing; the same key when the row says "in use", or when NOT IN names a profile, goes on to the dialog; a free key saves once; LB, RB, Ctrl+Q and Ctrl+1 while waiting do nothing.

**Done when** a free key can be given with mouse, keyboard and pad.

### Task 11: key in use, no key, restore

**Files:** `src/keys_page.rs`, `src/state.rs` (`Dialog`, `Action`, `Effect::SaveKeys`), `src/app.rs`.

- The dialogs of the spec, section 5, from `Uses`. ANOTHER KEY goes back to waiting. `over` gets exactly the actions that were on the screen; if the files changed since, look again and ask again.
- Del and the pad's Y: no key. Y and F5 are the same action today (`menu.rs:17`, `input.rs:38`), so the page looks at which of the two was used, and F5 does nothing.
- Saves run on the worker after the tidying, as changes of a profile do (`app.rs:599`). "The game is running" keeps the key on the screen.
- A swap is one save of two rows. R, F2 and X: restore, with its list and its box to tick.
- After a save: read again, then the message. A failed save keeps the old key on the screen and says why.
- Tests: every dialog, every button, by keyboard, mouse and pad; the focus starts on the safe button; swap for all profiles and for one; restore for all, with and without the box; "These are the standard keys."

**Done when** each sentence of section 5 has a test.

### Task 12: two uses

**Files:** `src/keys_page.rs`.

- Amber, "2 uses", ALSO DOES, NOT IN, OWN KEYS and the message that says it once.
- Tests: F7 with and without the pack; for all profiles when only one has it; Regroup on me on 0 is not amber; Keypad 0 taken by a pack.

**Done when** the fourth picture's state is there, word for word.

### Task 13: the page Window

**Files:** `src/keys_page.rs`, `settings_page.rs` (help of Display mode).

- Three rows from the same parts. Its own refusals and its own sentence for a key the game uses. No "Keys for".
- Tests: a key of a function of ours is refused, also when only one profile has it there, and the other way round; a key that types is refused; F10 freed names the pack's panel; the Display mode help follows the key; the screenshot key has its own sentence, because the game sees it too; no key for full screen still names Alt+Enter.

**Done when** all three keys can be changed, cleared and restored.



### Task 14: documents

**Files:** `README.md:126-134`, `docs/setup.md`, `docs/devenv.md` (Keys, settings, `live.json`), `docs/re/keys-in-use.md`, `NOW.md`.

- README: change keys in the launcher; no more hand edits. Point aiming is Keypad /.
- `keys-in-use.md`: Keypad / and Keypad + are ours; F10, F11 and F12 can be changed; the table in `readers.rs` is made from this file, and a test compares the keys of both.
- `devenv.md`: `keys.json`, the note, `RS3_KEYS`.

**Done when** no text tells a player to edit `user.ini`.

### Task 15: in the game, and the whole thing

**Files:** new `crates/rs3-launch/tests/game_keys.rs`; `crates/rs3-launcher/tests/screens.rs` lists.

- Game tests, vanilla and Community Edition: every function works on a changed key, a held menu also on mouse button 4; its pad button still works; a key changed with `SetKey` becomes the profile's own at the next start; after `ResetKeyboard` ours are back on empty keys; "Use it here" removes Team Hold and Restore gives it back; Team Hold put back on R in the game keeps R, and pressing R again takes it; the pack's `fov` keeps Keypad 0.
- Pictures of every new state at the ten sizes, looked at by a person: nothing cut off, no text under 4.5:1.
- Play check for the player: change three keys, one of them for one profile only, play, restore. On Linux and on Windows, once with a keyboard that is not a US one.

**Done when** all of it passes, the review has no open serious finding, and both systems were tried.

### Task S: the game's hints name the real key (its own pull request)

**Files:** `mods-src/smart-target/Classes/SmartTargetCmdList.uc:1660-1676`, `data/prebuilt/`, `VERSION` in `crates/rs3-launch/src/builtin_layers.rs`, `crates/rs3-launch/tests/smarttarget_cmd_source.rs`, `game_smart_cascade.rs`.

- Starts from the scripts with the gear menu work in them.
- Quick order: the key of `SmartCommand`. ZULU: the key of `GoCodeZulu`; look first that it works while the page is open. Without a key: only the label. The pad's LB and RB stay.
- Tests: a source test that no function's key is written as text; in the game, the line shows R after the key was moved to R, and a long name does not leave its box.
- Look at the help text of the gear menu again: it must name what the menu has by then.
- Build the package, record it, raise `VERSION`.

**Done when** both lines are right with standard keys, with others, and with none.

**With the scripts, when they come into this repository:**
- `VERSION` in `builtin_layers.rs` goes up in the same commit as the new package. Without it a player who has the older layer keeps it. The test that pins it to the files' bytes gets the new value.
- The help text of the gear menu (`crates/rs3-launch/src/keys/functions.rs`, `SmartGearRose`) also names treating the wounded. The menu then has the two guns, night vision, the two gadgets under "Equipment", "Treat" with a man's name, and "Treat Me". Proposal: "Opens the menu for what you carry: guns, gadgets and night vision. You also treat the wounded with it. Hold the key, look at an entry, let go." The pictures of the page are looked at again after that: the text is longer.
- The help texts of Zulu's key and of the quick order do not change: the pages in the game now read the same keys as the launcher shows.

## Size

15 tasks and one of its own: 7 for the engine host, 6 for the launcher, 2 for documents and checks, and S for the scripts. Tasks 4, 5, 10 and 11 are the large ones. Task 8 can ship alone.

If the answers to the open questions differ: question 1 changes one row of the table (task 2), question 2 one rule of `without_us` (task 4), question 3 the file and the page Window (tasks 3, 6 and 13, about a day), question 4 one rule of `without_us` (task 4).
