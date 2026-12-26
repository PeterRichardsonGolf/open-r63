# Launcher key settings: implementation plan

**Goal:** the new Settings pages of `docs/superpowers/specs/2026-12-26-launcher-key-settings-design.md` ("the spec"). Read it first; texts, rules and values are there and not repeated here.

**Architecture:** one table says which functions there are. One pure function, `plan`, turns a `user.ini`, the note of the last start and the player's choices into the new `user.ini`. The start writes its result; the launcher only shows it. The window reads its three keys from the same file. The launcher takes real keys from its window's own events.

**Base:** branch `settings-pages`, from `23b50a3`. `file:line` was read there.

## Rules for every task

- Test first: write the test, see it fail for the right reason, write the code, see it pass. One commit for each task.
- Test files are made by hand. No line of a real `user.ini`.
- Never write in the game folder. Never write a `user.ini` from the launcher.
- `cargo test -p <crate>` for the crates touched, then clippy with `-D warnings`. Builds, game tests and pictures run on the build and test machines.
- Mouse, keyboard and pad for each thing a player can do.
- Review after tasks 5, 7, 12 and 14, and of the whole branch before the pull request.

## Where the work is

All tasks are in this repository.

| Part | Folder | Tasks |
|---|---|---|
| Engine host: keys and start | `crates/rs3-pad`, `crates/rs3-launch` | 1 to 6 |
| Engine host: window | `crates/win-api`, `crates/rs3-launch` | 7 |
| Launcher | `crates/rs3-launcher` | 8 to 13 |
| Smart-target scripts | `mods-src/smart-target`, `data/prebuilt` | 14 |
| Documents and checks | `docs`, `README.md`, tests | 15, 16 |

Order: 1, 2, 3, 4, 5, 6 in a row. 7 and 8 need only 2 and 3. 9 to 13 in a row, after 6, 7 and 8. 14 stands alone, but waits for the gear menu work, which changes the same package. Then 15 and 16.

## Watch out for

1. A player's bind lost: every test of task 4 also compares all lines that must not change.
2. A UTF-16 `user.ini`, and one with letters above ASCII in one byte.
3. A key that is down when the wait starts, and Esc while waiting: neither may leave the page.
4. The pad's button after its function moved to a key the table did not have.
5. A window key freed while it is down, and a replay that holds F10.

---

### Task 1: every key has a name and a number

**Files:** `crates/rs3-pad/src/keys.rs`, `crates/rs3-launch/src/keynames.rs` (read only).

- Test: each key the game can name (1.60 `EInputKey`) that the window can send has a `Key` with its number, scan code and `user.ini` name; no number twice, no name twice. This replaces `Key::ALL.len() == 76`.
- Test: with `GreySlash=SmartPointAim` in a profile, `Layout::with_mods` gives R3 the key Keypad /. The same for F2, Keypad +, Mouse Button 4 and Caps Lock.
- Add F1, F2, F3, F10, F12, Keypad / + - 5 6 7 9 and `.`, Backspace, Delete, Pause, Caps Lock, Num Lock, Scroll Lock, `~`, Print Screen, and mouse buttons 4 and 5 as mouse targets.
- Add `Key::shown()`: the player's name ("Keypad *", "'", "Page Up").

**Done when** the pad finds its button for every key that can be picked.

### Task 2: the table of functions and of keys with two uses

**Files:** new `crates/rs3-launch/src/keys/{mod,functions,readers,names}.rs`; `rs3-pad/src/layout.rs:626`; `testrun/runner.rs:575`; `rs3-launch/src/smarttarget.rs`.

- `functions.rs`: `Function { id, page, section, action, label, sentence_name, help, held, standard, second, needs }` with the ten rows of the spec and the three window keys. `needs`: squad orders, Elite Counter-Terror fixes, or nothing.
- `readers.rs`: `Reader { key, packs, when, says, amber }`, from `docs/re/keys-in-use.md`. `RAW_READ_KEYS` goes away; its users ask this table.
- `names.rs`: action to "Team Hold" and its short sentence, for the functions in the game's Options.
- Tests: the standard keys are the ones in the spec, no key twice; no standard key is amber; no internal function in the table; every function in the game's Options has a name.

**Done when** no other place in the code holds a standard key of a listed function.

### Task 3: the player's choices

**Files:** new `keys/choices.rs`; `modprofile.rs` (`keys` field, `keep_choices_of`); `launcher/profiles.rs`.

- `Choices::read(data)`, `set`, `clear`, `restore`, `window`. `keys.json` and the profile's own file as in the spec, section 8.
- Tests: round trip; standard is not stored; same as all profiles is removed; `null` is no key; unknown action, key and field survive a write; a newer version and a broken file are not written; a link stays a link; a failed write leaves the old file.
- Tests in `profiles.rs`: rename, remove, restore and repair keep the keys; an older profile file without the field still loads, and is written back without it.

**Done when** those pass, and no choice is in `settings.toml`.

### Task 4: the plan, as a pure function

**Files:** new `keys/plan.rs`, `keys/ini.rs`.

- `ini.rs`: read and change one line of `[Engine.Input]` in a text; move `decoded` and `encoded` here from `pack_ini.rs:108`.
- `plan(text, note, choices, available) -> Planned { text, note, own, rows }`. `rows` says for each function: its key, own or not, who holds its key, not in this profile.
- One test for each line of the table in the spec, section 9, step 3, and for each of the steps 4 to 7.
- Also: a swap; three functions in a ring; "Use it here" and then away again gives the old bind back; not when the action has another key by then; `instead_of` is not used a second time; a bind of another action on that key is never taken; Keypad 0 with `fov` sends the gear menu to Keypad +; nothing free means "stays where it was".
- A test with random files and choices: no line outside our actions and `instead_of` changes; running it twice changes nothing the second time; no key holds two; planning and alias lines are the same.
- CRLF and LF, UTF-16, one-byte letters, no `[Engine.Input]`, a function on two keys.

**Done when** the function has no file access and all of this passes.

### Task 5: the start uses it

**Files:** `crates/rs3-launch/src/lib.rs:600-720, 2235-2275`, `profile_ini.rs`, `devenv` telemetry, `devenv/replay.rs`.

- One call before the game's code runs takes the place of the single seeds for the ten functions, vanilla included. The internal keys and the pad's order keys are filled in after it, as today.
- Write `user.ini` whole, then the note. If the start is cut off between the two, the next one must come to the same result: test it.
- New own keys (found on another key) go to the profile's file. When that file cannot be written, the note is not written either.
- A failed write: the start goes on, log line and message on the picture.
- A replay skips all of it. So does `RS3_KEYS=standard`, which also starts the window with its standard keys.
- Update `game_smart_keys_kept.rs`; new `tests/keys_start.rs` with made-up folders: new profile from vanilla, from a pack, from the game; an old profile with F7 and F8; point aiming from F11 to Keypad /; F4 still takes `DrawingTool` for the pad; V to I still happens.

**Done when** the old seeds of listed functions are gone, and a start with no choices changes only point aiming (F11 to Keypad /) and the gear menu where Keypad 0 is taken.

### Task 6: what the launcher asks

**Files:** new `keys/view.rs`, exported for the launcher.

- `all(data, game) -> KeysView`: for every profile its shown name, its rows, its packs; the three window keys; why a file cannot be read. It uses `builtin_layers::preview_layers` and `plan`, and writes nothing.
- `uses(view, scope, key) -> Uses`: free, the same key, a function of ours, the window's, an order key of the pad, the game's or a pack's with the profiles, or refused with the message. Readers come with it.
- Tests: a profile that was never started shows what its first start would do; the folder is the same before and after; a layer that is missing makes that profile "not sure", not "not in this profile".

**Done when** the rows for a profile equal what task 5 writes, in one test that runs both.

### Task 7: the window's keys can be chosen

**Files:** `crates/win-api/src/window/{mod,fresh,winit_backend}.rs`, `winit_backend/keys.rs`, `crates/rs3-launch/src/lib.rs` (where the window opens), `devenv/overlay.rs:123`, `crates/win-api/tests/window.rs`.

- `WindowKeys { fullscreen, screenshot, panel }`, each a key or none, given when the window is made. The standard is F11, F12, F10.
- Tests: with other keys, each does its work, once for a press, not on repeats, not after the focus came back with the key held; F10, F11 and F12 then reach the game; Alt+Enter always works; no key means no function; the screenshot key reaches the game and the other two do not; Shift with the panel key is the counter; a test run's claimed keys still win.
- Recorded input: replayed keys skip the window's keys, so a record made with F9 free plays back right when F9 is a window key now. An old record with Shift and F10 still replays.
- The window's lines name the real keys: "F12 marks, F10 hides".
- Make the table from a real key to number and name public, for task 10.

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
- Tests: each state of the spec's box table; the order of the pairs; a pad name from the layout and no pair without one; the list of profiles after a rename; a profile that went away sends "Keys for" back to all profiles.

**Done when** all of it is right at ten sizes and nothing can be changed yet.

### Task 10: press a key

**Files:** `src/app.rs`, `src/input.rs`, `src/keys_page.rs`, `src/state.rs`.

- **First, a trial of an hour:** a hook on the window's own events (`WinitWindowAccessor::on_winit_window_event`) that sees Keypad 0 and 0 as two keys, sees mouse button 4, and can keep Tab and Ctrl+Q from the page. Try it on Wayland, X11 and Windows. If it cannot keep a key back, the page ignores all key input while it waits, and a test covers that.
- The hook maps with the table from task 7 and gives the page a `Pressed(Key)`.
- Tests on the state: start by key, click and pad; the starting key must come up first; repeats do not count; Esc, B, a left click and lost focus end it with nothing changed; each refused key keeps waiting with its message; the same key writes nothing; a free key saves once.

**Done when** a free key can be given with mouse, keyboard and pad.

### Task 11: key in use, no key, restore

**Files:** `src/keys_page.rs`, `src/state.rs` (`Dialog`, `Action`, `Effect::SaveKeys`), `src/app.rs`.

- The dialogs of the spec, section 5, from `Uses`. ANOTHER KEY goes back to waiting. `instead_of` gets exactly the actions that were on the screen; if the files changed since, look again and ask again.
- Del and Y: no key. R, F2 and X: restore, with its list and its box to tick.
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
- Tests: swap with a function of ours; from a profile's own key it is refused; F10 freed names the pack's panel; the Display mode help follows the key; no key for full screen still names Alt+Enter.

**Done when** all three keys can be changed, cleared and restored.

### Task 14: the game's hints name the real key

**Files:** `mods-src/smart-target/Classes/SmartTargetCmdList.uc:1660-1676`, `data/prebuilt/`, `VERSION` in `crates/rs3-launch/src/builtin_layers.rs`, `crates/rs3-launch/tests/smarttarget_cmd_source.rs`, `game_smart_cascade.rs`.

- Take the newest version of these scripts first; the gear menu work changes the same package.
- Quick order: the key of `SmartCommand`. ZULU: the key of `GoCodeZulu`; look first that it works while the page is open. Without a key: only the label. The pad's LB and RB stay.
- Tests: a source test that no function's key is written as text; in the game, the line shows R after the key was moved to R, and a long name does not leave its box.
- Build the package, record it, raise `VERSION`.

**Done when** both lines are right with standard keys, with others, and with none.

### Task 15: documents

**Files:** `README.md:126-134`, `docs/setup.md`, `docs/devenv.md` (Keys, settings, `live.json`), `docs/re/keys-in-use.md`, `NOW.md`.

- README: change keys in the launcher; no more hand edits. Point aiming is Keypad /.
- `keys-in-use.md`: Keypad / and Keypad + are ours; F10, F11 and F12 can be changed; the table in `readers.rs` is made from this file, and a test compares the keys of both.
- `devenv.md`: `keys.json`, the note, `RS3_KEYS`.

**Done when** no text tells a player to edit `user.ini`.

### Task 16: in the game, and the whole thing

**Files:** new `crates/rs3-launch/tests/game_keys.rs`; `crates/rs3-launcher/tests/screens.rs` lists.

- Game tests, vanilla and Community Edition: every function works on a changed key, a held menu also on mouse button 4; its pad button still works; a key changed with `SetKey` becomes the profile's own at the next start; after `ResetKeyboard` ours are back; "Use it here" removes Team Hold and Restore gives it back; the pack's `fov` keeps Keypad 0.
- Pictures of every new state at the ten sizes, looked at by a person: nothing cut off, no text under 4.5:1.
- Play check for the player: change three keys, one of them for one profile only, play, restore. On Linux and on Windows, once with a keyboard that is not a US one.

**Done when** all of it passes, the review has no open serious finding, and both systems were tried.

## Size

16 tasks: 7 for the engine host, 6 for the launcher, 1 for the scripts, 2 for documents and checks. Tasks 4, 5, 10 and 11 are the large ones. Task 8 can ship alone; tasks 1 to 7 change nothing a player sees except point aiming and the gear menu's second key.

If the answers to the open questions differ: question 1 changes one row of the table (task 2), question 2 one line of `plan` (task 4), question 3 the file and the page Window (tasks 3 and 13, about a day), question 4 one line of `plan` (task 4).
