# Launcher: Keyboard & Mouse and Controller settings

Status: the look and the behaviour are approved (2026-12-25). This text makes them exact. Four questions are open, at the end; the text is written with the recommended answers.

`file:line` was read at commit `23b50a3`. "1.60 script" is the game's own script, "pack script" is Community Edition 2.6.

## What the player gets

- Settings has five sections: **Display, Gameplay, Keyboard & Mouse, Controller, Launcher**. "Controls" is gone.
- The keys of our own functions, and of the window, are set in the launcher. Nobody edits `user.ini` by hand any more.
- A key counts for all profiles. A profile can have its own.
- Nothing the player or a pack bound is overwritten without a clear yes.
- Everything works with the mouse, the keyboard and the pad.

The launcher never writes a `user.ini`. It writes what the player wants. The next start of a profile works out the keys from that and from the profile's binds without us, by one rule that has no memory of earlier starts (section 9).

## 1. Sections and pages

| Section | Pages now | Pages later |
|---|---|---|
| Display | none, as today | |
| Gameplay | none, as today | |
| Keyboard & Mouse | Mouse, Menus & orders, Window | Movement, Weapons, Team & map |
| Controller | none | Settings, Buttons |
| Launcher | none, as today | |

- The selected section opens its pages under it, indented. Sections are 42u high and 19 px bold, pages 33u and 17 px. With five or more pages open: 40u and 31u.
- A section with pages has no rows of its own. Selecting it selects its first page: Keyboard & Mouse opens **Mouse**.
- Up and Down walk sections and pages in the order shown. Right, Enter or A goes into the rows. Esc, B or Left goes back. A click on a section or a page selects it.
- The page's name is the title over the rows.
- In the one-column layout (390x844) the list is above the rows, as today.

## 2. Page Mouse

The setting names in `settings.toml` and their values do not change.

| Label | Setting | Control |
|---|---|---|
| Mouse look speed | `look_sensitivity` | slider, `100%` |
| Mouse aim snap (classic) | `mouse_aim_snap` | combo box, first entry "Set in game" |

- Help of Mouse look speed: "How fast you turn with the mouse. It comes on top of Mouse Sensitivity in the game's Options." Pair: STANDARD, `100%`.
- Help of Mouse aim snap: as today.
- Strip: RESTORE MOUSE DEFAULTS. It asks first, as today.
- Hints on the slider: Left "Slower", Right "Faster", R "Restore Mouse defaults", Esc "Sections".

## 3. Section Controller

| Label | Setting | Values shown |
|---|---|---|
| Game pad | `pad` | as today |
| Look speed | `pad_look_sensitivity` | slider, `100%` |
| Aim assist | `aim_assist` | as today |
| Gyro aiming | `gyro` | as today |
| Menus open | `rose_mode` | `hold` = "While held", `toggle` = "After a press" |

- Help of Menus open: "While held: a menu shows while you hold its button. After a press: it stays until you pick, cancel or press again." Pair: COUNTS FOR, "Team, weapon, gear and go-code menus". It is about the pad only (`rs3-pad/src/mapper.rs:323`). On the keyboard the team menu and the go-code menu open and close with a press (`SmartTargetCA.uc:4900-4936`), and the weapon and gear menu show while the key is held.
- The other help texts stay as they are today.
- Strip: RESTORE CONTROLLER DEFAULTS. It asks first, as today.

## 4. Page Menus & orders

### Rows

First the row **Keys for**, a combo box 250u wide, with a line under it: "All profiles", then every profile by its shown name, vanilla first. It opens on "All profiles" each time the launcher starts.

Then ten rows, 35u high. The key is in a box 156u wide at the right.

| Row | Action | Standard key | Key in `user.ini` | Works in |
|---|---|---|---|---|
| Team menu | `SmartTeamRose` | ' | `SingleQuote` | profiles with squad orders |
| Weapon menu | `SmartGunRose` | Keypad * | `GreyStar` | the same |
| Gear menu | `SmartGearRose` | Keypad 0, else Keypad + (question 1) | `NumPad0`, `GreyPlus` | the same |
| Go-code menu | `SmartGoRose` | F6 | `F6` | the same |
| Quick order | `SmartCommand` | F5 | `F5` | the same |
| Close menu | `SmartRoseCancel` | F9 | `F9` | the same |
| Point aiming | `SmartPointAim` | Keypad / | `GreySlash` | the same |
| Rules of engagement | `SmartRoe` | Keypad 4 | `NumPad4` | the same |
| Regroup on me | `RegroupOnMe` | 0 | `0` | every profile |
| Radio silence | `ToggleRadioSilence` | Keypad 8 | `NumPad8` | profiles with our Elite Counter-Terror fixes |

**Checked in the code** (`rs3-pad/src/layout.rs:247-296`, `rs3-launch/src/smarttarget.rs`): nine keys are today's. **Point aiming is F11 in the code**; the window takes F11 for full screen, so the key never reaches the game. It moves to Keypad /. Today F7 and F8 are second standard keys of the team and weapon menu (`rs3-launch/src/lib.rs:629-642`). That ends, because the pack reads both itself.

**Never listed:** `SmartAim` (F4), `SmartPadHint` (Keypad 3), `SmartShiftHeld` (only old profiles have it), and the eight keys that carry the pad's squad orders (`OUTER_KEYS`, `layout.rs:632`).

### What the box shows

| State | Box | Left of the box |
|---|---|---|
| Has a key | the key's name | |
| No key | "No key", muted | |
| Also read by a mod or by a list of ours | amber | "2 uses", amber |
| Waiting | 250u wide, cyan, "Press a key..." | |
| Has another key than the one chosen, because that one is in use | the real key, or "No key" | "R is in use", amber |
| Does not exist in the chosen profile | muted, cannot be changed | "Not in this profile" |
| The profile's folders are missing | muted, cannot be changed | "Profile not complete" |
| All profiles, and it differs somewhere | the key for all profiles | |

### Help panel

Title: the function's name. Then the text, then pairs of a small head and a value.

| Row | Text |
|---|---|
| Team menu | Opens the list of orders for your team. Press the key again to close it. |
| Weapon menu | Opens the menu for your gun: fire mode, sights, light, laser and reload. Hold the key, look at an entry, let go. |
| Gear menu | Opens the menu for what you carry: guns, gadgets and night vision. Hold the key, look at an entry, let go. |
| Go-code menu | Opens the page of all teams. Press the key again to close it. In multiplayer: the wheel of go codes, while you hold the key. |
| Quick order | Gives the order that fits what you look at. |
| Close menu | Closes an open menu. Nothing is ordered. |
| Point aiming | Turns the gun at your side to aim past it. Press again to go back. Only in packs that have it. |
| Rules of engagement | Changes when your team may shoot. |
| Regroup on me | Calls your team back to you. |
| Radio silence | Your team stops talking on the radio, or talks again. |

Pairs, each only when it applies:

1. STANDARD KEY: "Keypad *".
2. ON A CONTROLLER: "Hold X". The text comes from a new small table beside the pad's code; a test does each gesture on the pad and looks which function's key comes out. A function without a button has no such pair.
3. ALSO DOES: what else the key does (section 7).
4. NEEDS: "Num Lock on", for keypad 0 to 9 and keypad `.`.
5. OWN KEYS (All profiles): "Community Edition: F7". One line for each profile that has its own.
6. NOT IN (All profiles): "Community Edition: Keypad 0 is `fov` there; the gear menu is on Keypad +." One line for each profile where the key is in use by something else. The box is amber.
7. WANTED (one profile chosen): "R. Team Hold has it, set in the game." With: "Press R here again to take it."
8. ALL PROFILES (one profile chosen): "Keypad *", when this profile has its own key.

Message line at rest: "Saved at once. Counts the next time a profile starts."

### Changing a key

Enter, a click or A on a row starts the wait.

- Help text: "Press the key or mouse button you want for this menu." For a function that is no menu: "... for this." On the page Window, where mouse buttons cannot be used: "Press a key that types nothing, such as F8 or Scroll Lock." Pairs: NOW, "Keypad *"; CHANGED YOUR MIND?, "Esc keeps the key you have."
- Message: "Waiting for a key: weapon menu." Hint: Esc "Keep Keypad *". With no key now: "Keep no key".
- With the pad: the text begins "Press the key on the keyboard, or a mouse button." and the hint is B. The pad cannot name a key.
- While it waits, the launcher takes every key: F2, F5, Tab, Ctrl+Q and the rest do nothing else. A key that was down before, and repeats, do not count. The key that started the wait has to come up first.
- Esc, a left click, B, or the window losing focus ends the wait. Nothing changes.
- Ctrl, Shift and Alt can be used alone. Combinations cannot.

**Keys that cannot be used.** The wait goes on and the message says why:

| Pressed | Message |
|---|---|
| Windows key | "The Windows key belongs to your system. Press another key." |
| Mouse wheel | "The wheel turns the entries of our menus. Press another key." |
| F4, Keypad 3 | "Open-R63 needs F4 for the controller. Press another key." with the name of the key pressed |
| Right mouse button, for a menu (the first four rows and Close menu) | "The right mouse button picks in our menus. Press another key." |
| A key the game has no name for | "The game does not know this key. Press another key." |

Esc is never offered: it cancels. The left mouse button is never offered: it picks in the menus.

**Pressed the key it really has:** the wait ends, nothing is written. If the row says "is in use", or NOT IN names a profile, the same key counts as a new choice. *Example:* All profiles, gear menu, Keypad 0 again: the dialog asks about `fov` in Community Edition. **Pressed a free key:** saved, message "Saved: weapon menu R." **Pressed a key in use:** section 5.

**No key:** Del, or Y on the pad. It needs no question. Message "Saved: weapon menu has no key." What gets a key because of it is said there too: "Keypad 0 is free for `fov` again in Community Edition."

**While a save runs,** PLAY, Mods and Setup wait: "Saving your keys...". The save works out again what the change does. If that is not what the dialog said, because the files changed meanwhile, nothing is saved. The question comes again if the player still sees that page. If not, the message says "The key of the weapon menu: other keys changed meanwhile. Choose again.", in Settings and on Home.

Hints at rest: Enter "Change key", Del "No key", R "Restore standard keys", Esc "Sections". On the pad: A, Y, X, B. F2 does the same as R, because it restores on every other page. On this page F5 does nothing. While waiting, LB, RB and the rest of the pad do nothing either.

### Restore standard keys

The strip is RESTORE STANDARD KEYS. It is for this page only and asks first:

- Title "RESTORE STANDARD KEYS?"
- All profiles: "These 10 keys go back to the standard for all profiles." List: each function that changes, "Weapon menu: R, back to Keypad *", also those of the other page, and each use of the game's or a pack's that gets its key back or loses it. The key is the one that the function will have: "Go-code menu: B, then no key, because F6 is a key of the window". A profile where it is another one has its own line: "Gear menu in Community Edition: Keypad 0, then Keypad +". So has one with a choice of its own that changes too, and one that stays as it is: "Rules of engagement in Iron Wrath: stay without a key". Every line names two profiles at most, "Alpha, Bravo and 2 more", or one when the names are long. A name that is too long alone is cut with "…", never the end of the line, where the key is. In a small window a line takes two rows. Box to tick, off: "Also in profiles with keys of their own". With it, those profiles follow the keys for all profiles again, and the list says what that does. "No key" in a profile is a key of its own too, also while all profiles have none. Last line: "The game's own keys and the window's keys are not changed.", as far as that is so.
- One profile: "Community Edition uses the keys for all profiles again." List as above.
- Buttons: RESTORE | CANCEL (focused).

When nothing differs, the message says "These are the standard keys." and there is no dialog. An amber standard key stays amber: restore never takes a key from the game or a pack.

## 5. Dialogs for a key in use

660u wide, buttons in one row. The middle one has the focus. Message: "Nothing is changed yet." Hints: Enter "Choose", Esc "Cancel".

**All of it is the difference between two plans.** The dialog does not work out by itself what a change does. The launcher puts the change into the choices, in memory, and runs the plan of section 9 for every profile, as the next start will. What is different afterwards is what the dialog says: each function that gets another key or loses it, each use of the game's or a pack's that loses its key or has it again, with the profiles. No profile is named when it is so in all of them. The leave in `over` is for the uses that lose a key by it, and for those that stay without one, and for nothing else. When nobody else has anything of a change, there is no question. A use that has its key again needs none either; the message says it: "Saved: weapon menu B. R is free for Team Hold again." When the key itself is free but something else changes, the title is "OTHER KEYS CHANGE TOO". A restore uses the same difference. The test `keys_told.rs` puts every function on every key, for all profiles and for each, and compares what is said with what the plan does. It does so with choices picked by hand and with twelve sets made by chance, and counts that no key is passed over.

**The game or a pack uses it.** Title "R IS IN USE".

> R is the game's key for Team Hold: your team stops or goes on.
>
> Use R for the weapon menu? Team Hold then has no key until you give it one in the game's Options.

USE R HERE | ANOTHER KEY | CANCEL. ANOTHER KEY goes back to waiting. CANCEL keeps the old key.

- With "All profiles", all profiles are looked at. When they differ, the first line is "R has another use in 2 of your 5 profiles." and the list names them: "Community Edition: Team Hold".
- An action we have no name for is shown as it is written in the file: "R is the pack's key for `rmr`."

**Another function of ours has it.** The other one gets the key that this one really has, not one that it only wants. Title "F6 IS IN USE". "F6 is the key of the go-code menu. Swap them? The go-code menu then gets Keypad *." Buttons SWAP THEM | ANOTHER KEY | CANCEL. If the row had no key: "The go-code menu then has no key." and USE F6 HERE.

A swap saves both rows at once, in the scope that is chosen, each with leave to stand on what is under its new key. *Example:* the weapon menu is on R over Team Hold, the team menu on '. After the swap in Community Edition, that profile has two keys of its own: team menu R over Team Hold, weapon menu '. Team Hold does not come back in between. The dialog names it: "Team Hold stays without a key." A use that only now loses its key is named with that key: "`fov` then loses Keypad 0 in Community Edition."

**Another function has it in some profiles only.** If that profile chose it itself: "Home is the key of the gear menu in Iron Wrath, and stays it there. Use Home for the weapon menu in the other profiles?" If the function would lose it, that is said: "Keypad + is the key of the gear menu in Community Edition. Use Keypad + for the weapon menu? The gear menu then has no key in Community Edition."

**A key of the window.** No swap, in either direction. "F10 is the key of the info panel, in every profile. Change that on the page Window first." On the page Window: "F6 is the key of the go-code menu. Change that first.", with "in Community Edition" when only that profile has it. Each function that has it is named, with its profiles. Buttons ANOTHER KEY | CANCEL.

**A key that carries a squad order of the pad** (9, Insert, M, O, P, `.`, `;`, `\`), when it does so in that profile: "O carries an order of the controller: <name>. Use O for the weapon menu? That order then no longer works on the controller." USE O HERE | ANOTHER KEY | CANCEL.

## 6. Page Window

In the style of Menus & orders: same rows, key boxes, wait, dialogs and strip. There is no picture of it yet. These keys belong to our window and count for all profiles (question 3), so there is no "Keys for" row.

| Row | Name in the file | Standard | Help |
|---|---|---|---|
| Full screen or window | `fullscreen` | F11 | Changes between the full screen and a window while you play. Alt+Enter always does the same. |
| Screenshot | `screenshot` | F12 | Saves a picture, and a mark with the last seconds of the log and the sound. Use it the moment something looks wrong. |
| Info panel | `panel` | F10 | Shows frame rate, sound and controller data over the game. Shift and this key: the small frame-rate counter. |

- Del works here too. Without a key for full screen, Alt+Enter still works. Alt+Enter cannot be changed.
- **Keys that can be used here:** F1 to F12 without F4, Insert, Home, End, Page Up, Page Down, Pause, Scroll Lock. They type nothing and the test-run card does not use them, so the window can go on taking its keys first. *Example:* N is refused, or a note in a test run could not have an n. Message for all others, mouse buttons too: "Pick a key that types nothing, such as F8 or Scroll Lock."
- A key counts by its place, not only by its number. *Example:* the panel on Insert does not open with keypad 0 when Num Lock is off.
- **The game does not get a window key.** So the dialog for a key the game uses says: "The game then no longer sees R. Its own key setting stays as it is." Nothing is removed from any `user.ini`. For the screenshot key it says: "The game sees R too: each press takes a picture and does Team Hold."
- **The screenshot key also reaches the game**, as F12 does today: the game writes its own picture when it has `Shot` on that key.
- **A key set free goes to the game again.** When F10 is freed the help says: "F10 goes to the game again. In Community Edition it opens the pack's performance panel." F12 keeps the game's own `Shot`.
- Strip: RESTORE STANDARD KEYS, for these three.
- The Display mode help names the key in use in place of "F11", and so do the info panel's own lines ("F12 marks, F10 hides"). A function without a key is left out: "F10 hides".

## 7. Keys with two uses

Some mods read a key themselves, whatever the profile binds. Such a key is allowed. The row is amber and shows "2 uses", the message says it once: "Saved: gear menu F7. In Community Edition, F7 does two things."

Today's list (`RAW_READ_KEYS`, `layout.rs:626`) is 14 names without who or when. It becomes a table: key, in which packs, when, and one sentence for the player. The content comes from `docs/re/keys-in-use.md`. Three kinds of entries:

- **A pack, during play:** F7 and Insert (tuning panel), F8 (sight alignment editor, with some guns), F10 (performance panel), I (weapon inspect), `/` (tilt the gun), V (Dynamic Ops). Amber in "All profiles" when a profile has the pack, and in that profile.
- **A pack, only in a panel or its own game mode:** shown only in the help, not amber.
- **Our own lists:** while the team menu or the team page is open it reads F1 to F4, 0 to 9, Shift, Enter, Backspace and the arrows. Not amber; help: "While the team menu is open, F2 picks a team." So Regroup on me on 0 is not amber.

Sentence for F7: "In Community Edition, F7 opens the weapon tuning panel too. That key is fixed in the mod."

## 8. Where a key is stored

**`keys.json`** in the player's data folder: all profiles, vanilla's own keys, the window.

```json
{
  "version": 1,
  "all":     { "input": { "SmartGunRose": { "key": "R", "over": ["ToggleTeamHold"], "n": 7 } } },
  "vanilla": { "input": { "RegroupOnMe": { "key": null, "n": 8 } } },
  "window":  { "screenshot": "ScrollLock" }
}
```

**`mod-profiles/<name>.json`**, new field `keys`: that profile's own keys, in the same form, left out when empty. Rename, remove, restore and repair carry that file along already (`modprofile.rs:64`). `settings.toml` is flat and cannot hold this.

- `"key": null` is "no key". `{ "n": 9 }` without a key is "as for all profiles": that is what Restore writes for one profile. What is not there is the standard.
- `over` is the player's yes: the uses that may lose this key. It holds only what the dialog named.
- `n` goes up with every save, also when the same key is chosen again: two more than the highest number in the player's files and notes. It says which word is the newest; the gap leaves room for a change in the game. That is why pressing R again always works.
- **Locks:** every save holds the game lock, waits for the launcher's own tidying, and reads the file again before it writes, as for every other change of a profile (`launcher/profiles.rs:162`). *Example:* with the game running, a save says "The game is running, or its files are being changed. Try again when that is done." and the row keeps its key.
- Written whole or not at all. A file that cannot be read, or has a newer version, is never written: the page says "Your keys cannot be read" with OPEN FOLDER and shows the standard keys, those of the window too, and the game starts with the keys the profile has.
- An unknown action or key name is kept and skipped, with a line in the log.

**`user.ini.rs3-keys`** beside each `user.ini`: the note. For each line of ours: what stood there before, and the other keys that had the same use then. Also what the player changed in the game, and the highest `n` this start knew. It is written by the start only, never by the launcher.

## 9. How a key reaches the game

Before the game's code runs, one function works out the binds. It takes the place of the single calls at `lib.rs:620-720` and `:2245`.

**In:** the `user.ini` with its note, the profile's own keys, those for all profiles, the functions this profile has, the window's keys.
**Out:** the new `user.ini` and note, and for each row its key and the reason.

### Step 1: the binds without us

Every line of ours goes out. What stood there before comes back, unless the player has given that use a new key since. *Example:* Team Hold was under R and the player gave it H: R stays empty. But if Team Hold was on R and H from the start, it comes back on R.

Then the player's changes in the game count. Such a change is newer than every choice the last start knew, and older than every choice saved since.

- **Something else is on a key of ours:** it stays, and the choice that stood there has lost its leave until the player chooses again. *Example:* the player puts Team Hold back on R in the game's Options. Team Hold keeps R.
- **One of our functions is where we did not put it:** that is this profile's own key now, with leave for what is there. It is never taken for a use of the game, also when it came onto the key of another function of ours. *Example:* the weapon menu is on R over Team Hold, and the player puts the team menu on R. The team menu has R, Team Hold stays noted under it, and the weapon menu takes its next wish.

### Step 2: each function takes the first of its wishes that is free

Wishes, in this order: this profile's own key, from the launcher or from the game, only the newest; the key for all profiles; the standard key; for the gear menu, Keypad +. "No key" ends the list.

A key is free when nothing is on it without us, or only what the choice may stand on (`over`), and it is no key of the window. All functions try their first kind of wish, then all their second, and so on. Within a kind the newer `n` goes first, then the order of the table. *Example:* two functions with the same key written into `keys.json` by hand: the newer gets it, the other goes to its standard key.

A function whose wishes are all taken has no key, and the row says who has it. Nothing stays "where it was".

### What follows from it

- The same files give the same keys, however often the game starts.
- Every bind of the player or the pack is in the file, or in the note under a line of ours. Take our function away and it is back.
- A key chosen for one profile in the launcher, with a yes in the dialog, is always given. So every state can be left again.
- "Restore to default" in the game's Options also ends the launcher's yes: no choice made before it, for the profile or for all profiles, stands on a use of the game any more, until the player chooses that key again. A choice that takes nothing from the game stays. The start knows such a restore by its result: all our functions are gone from the file at once. When the file had only one, the player may have given just that key away, so then only that function's yes ends. Our functions come back on keys that are empty. *Example:* the weapon menu goes to Keypad *, because R is Team Hold's again. An old bind under our line may come back too when its key is left empty: never lost is worth more than an exact reset.
- **A function this profile no longer has** has no wishes, so its line goes out and the old use is back. *Example:* squad orders off: R is Team Hold's again. Radio silence is the pack's own function, so a profile also has it when we once found a key for it that we did not write. *Example:* a pack with K for Radio silence keeps K, with our layer and without it.

### The files

- **A profile's first start** uses the first of these that is there: its own file (Setup and a mod import put the pack's file there), vanilla's, the top layer's, the game's. That is today's order (`modprofile.rs:191-210`, `profile_ini.rs:194`). New: vanilla's file is copied as it is without us, so vanilla's own keys stay vanilla's. *Example:* Regroup on K over a go code, in vanilla only: a new profile gets the go code on K, and Regroup on its key for all profiles. Launcher and start ask the same function.
- **Vanilla's file or note cannot be read at a profile's first start:** the game starts, nothing is written to that profile's `user.ini`, and the game's picture says so. A mark beside the place of the file (`user.ini.rs3-wait`, with the file that the game began with) makes the next start try again. If the game made a `user.ini` there meanwhile, the profile gets vanilla's file, and what differs in the game's own file from what that one began with (each key, and every other setting) stays as the player set it. The game began with the file of the top layer, else the game's, else its `DefUser.ini`. When there is none of them, or it cannot be read, the mark says so, and vanilla's file is taken as it is.
- **A note that makes no sense** is kept once as `user.ini.rs3-keys.broken`, and the start goes on without it. The game's picture says so.
- **No note yet** (an older version, or a copied file): each function of ours counts as put there by the player, unless it is on its first standard key or on a key of the window. So menus on F7 and F8 stay (question 2), and Point aiming leaves F11.
- **Encoding:** every reader and writer of `user.ini`, also those for the internal keys and for the pad, uses one pair of functions that knows both forms (`pack_ini.rs:108-124`). *Example:* a player name with Greek letters makes the game write UTF-16; the pad then still finds Reload.
- Only lines of `[Engine.Input]` change. Planning keys, `Aliases[..]`, all other lines, their order and the line endings stay.
- **Cut off in the middle:** when `user.ini` has to change, the note is written first, with the old state and a fingerprint of the old file; then `user.ini`; then the note without the old state. If `user.ini` is still the old file, the old state counts. If it is neither the old nor the new file, because the game wrote it since, our lines that stand in it tell which state counts. When only the note changes, it is written once. *Example:* a second start writes nothing.
- If a write fails, the start goes on with the old keys and says so in the log and on the game's picture. The old note is put back, and the internal keys are not filled in either.
- A note that cannot be read is not "no note": nothing is written then.
- **The internal keys** are filled in afterwards, only on empty keys, as today.
- **Whose keys:** a run in a profile's own folder uses the player's keys, also a test run. A run in another folder (headless, `--overlay`) uses the standard keys. *Example:* an automatic test does not change because the player moved a menu.
- **A replay** changes no key. When all keys are set, the start copies `user.ini` into the recording once more, over the copy from before (`lib.rs:2185`). *Example:* the weapon menu was moved to R just before the session; the replay has it on R. A recording from before this change plays with the standard keys. The recording also gets one new optional field, the window's keys; without it they are F11, F12 and F10. *Example:* a session played with the panel on F9 replays with the panel on F9. The recorded input keeps its form.
- `RS3_KEYS=standard` starts with the standard window keys and leaves `user.ini` as it is, for a player who locked themselves out.

The outcome goes in the log and in `live.json` (`keys`). The launcher runs the same function without writing, for every profile, when Settings opens and after each change.

**The pad** sends the key the profile has (`Layout::with_mods`). But it knows only 76 keys and three mouse buttons (`layout.rs:107`); a function on Keypad / would lose its button. Both tables grow to every key that can be picked.

## 10. The game's own hints

`SmartTargetCmdList.uc` writes two fixed key names into its "TAP" line, and both can be wrong:

- **"F5"** for the quick order (line 1669). It must be the key of `SmartCommand`.
- **"="** for ZULU on the team page (line 1662). It is wrong today: `=` was an old key of the go-code menu, and a press of that key closes the page. The Zulu go code is the game's own `GoCodeZulu`, on `,` by default. The line must show that key.

The key comes from `GetKey`, its name from the game's own table (`Interaction.ConvertKeyToLocalisation`), cut to fit. Without a key the line shows only the label.

This is a change of its own, after the gear menu work, because both build the same script package. Until then the TAP line keeps showing "F5" when the key was changed.

The fixed keys inside the open list (F1 to F4, Esc, Backspace) stay.

## 11. Ten window sizes

Every state below is right at 1280x720, 1280x800, 1600x900, 1916x1007, 1920x1080, 2560x1370, 2560x1440, 3840x2040, 3840x2160 and 390x844: at rest, "Keys for" open, waiting, saved, amber, key in use, no key, not in this profile, each dialog, restore, unreadable file.

At 390x844 the control is under the label, as for every setting today; the key box takes the row's width, and "2 uses" is on the label's line. Dialog buttons are under each other. Rows scroll by whole rows, and "Keys for" scrolls with them.

A screen reader hears "Weapon menu, Keypad *", and "2 uses" when there are two.

## 12. What a full key page needs later

The game's own list is in 1.60 `R6MenuOptionsControls.uc:22-109`: about 40 functions for a mission and 23 for planning. This build prepares for it, so nothing here is done twice:

- The function table has a page, a section (`input` or `planning`), the action, the standard key, "can be held", and where it exists. New pages are new rows.
- The files store actions by name and have room for `"planning"` beside `"input"`.
- The two steps do not know our ten functions by name. The game's functions have no standard of ours: without a wish they stay as they are without us.
- The names for the dialog ("Team Hold") are the later pages' labels.
- The refusal of mouse buttons and the wheel is a column, because Fire and Zoom need them.
- Key capture, key names, conflicts, swap and restore are shared.
- The Buttons page can use the same rows. Its data is the pad layout, which has no file of its own yet.

## 13. Gap audit

| Behaviour relied on | Rests on | If it is different |
|---|---|---|
| A key press runs the text bound to it in `[Engine.Input]` | Native: `UInput::Process`, Engine.dll, RVA 0xb5300 | the feature could not work; it does today |
| `GetKey(action)` gives one key: the lowest number that holds the action; 0 for none | Native 2706, `UInput::GetKey`, Engine.dll, RVA 0xb4130 | so one key for each function. Our writer clears any second one |
| The game's Options take a function off its old key and save `user.ini` at once | Native 2710, `UInput::SetKey`, Engine.dll, RVA 0xb41e0 | the note still shows the change at the next start |
| "Restore to default" removes our binds and saves | Native 544, `ResetKeyboard`, Engine.dll, RVA 0x8f400 | the next start writes them again where the key is empty |
| The Options do not ask before they replace a function of ours | 1.60 script `R6MenuOptionsControls.uc:324-382`: only functions with a name in the game's text are asked about | the launcher shows "No key" and who has it |
| `user.ini` is not written between our edit and the game's reading of it | Our code: the edit is before the game's code runs, and the game lock allows one game | game test |
| Our menus follow the bound key | Our script: `SmartTargetCA.uc:4844-4990`, `SmartTargetRoseBase.uc:339`, `SmartTargetGunRose.uc:560` | a fixed key there is a bug to fix |
| A held menu ends when its key comes up, also on a side mouse button | Our script reads presses and releases by key number. Tried with keys only: **unverified** for mouse buttons | game test; if it fails, menus refuse mouse buttons |
| The Zulu key works while the team page is open | Our script lets keys pass that it does not use: **unverified** for this key | the ZULU line goes away on the keyboard |
| Two hints have fixed key names | Our script: `SmartTargetCmdList.uc:1662, 1669` | section 10 |
| The game can name a key in the player's language | 1.60 script: `Interaction.uc:140`, `R6MenuOptionsControls.uc:193-200` | show the `user.ini` name |
| Point aiming works from any key | Our script: `SmartTargetGunRose.uc:555-560`; the pad uses it today | none needed |
| Nobody uses Keypad / during play | Data and pack script: `docs/re/keys-in-use.md` | shown amber, as any other |
| Nobody uses Keypad + during a mission | Data: only `MapZoomIn` in planning, and two panels | Keypad + is dropped; the row shows "No key" |
| Community Edition's own `user.ini` has `fov` on Keypad 0 | Data: the pack's file, 2.5 and 2.6 | the gear menu gets its first key |
| Which key a mod reads itself | Pack script, listed in `docs/re/keys-in-use.md` | a missing entry means no amber; the key works the same |
| Regroup on me and Radio silence exist | 1.60 script `R6PlayerController.uc:2920`; pack script `ECTPlayerController.uc:135` | the row is hidden where the function is missing |
| The pad presses the bound key | Our code: `layout.rs`, `targets_for`, from `Key::ALL` | the table grows (section 9) |
| Keypad digits with Num Lock off arrive as other keys | Our code: `window/winit_backend/keys.rs`; on Windows **unverified** | the help says NEEDS Num Lock. In the wait we go by the key's place, so the right key is stored |
| F10, F11 and F12 are taken before the game | Our code: `win-api/src/window/mod.rs:105, 724-760, 911`, `winit_backend.rs:284`, `fresh.rs:43` | all of them read one set of keys |
| A recorded session holds only what the game got | Our code: `window/mod.rs:762` ff. | the recording names its window keys; test |
| The launcher can see the real key, not only its letter | Slint 1.19 offers the window's own events (feature `unstable-winit-030`, already on). We do not use that yet: **unverified** | first step of the plan. If a key cannot be held back from the page, the page ignores keys while it waits |
| Key names follow a US keyboard | Our code: `window/winit_backend/keys.rs` goes by the key's place | on other keyboards the launcher shows the US name. A name of the player's own keyboard is later work |
| Which profile has which functions, without starting it | Our code: `builtin_layers.rs:739`, `preview_layers`. It tells squad orders but not our Elite Counter-Terror fixes | it tells both; a test compares it with a start |
| `mod-profiles/*.json` accepts a new field | Our code: unknown fields are ignored | an older version that rewrites the file drops the keys; they fall back to all profiles |

## 14. Where this differs from the approved pictures

| Picture | Here | Why |
|---|---|---|
| Restore is the key R | R, and F2 too | F2 restores on every other page |
| No pad button for "No key" | Y | the pad has no Del |
| Look speeds are "1.00" | "100%" | all other sliders show per cent |
| Gear menu on Keypad 0 everywhere | Keypad + where the pack uses Keypad 0 | otherwise a new Community Edition profile has no gear menu key |
| Ten functions in every profile | "Not in this profile" | vanilla has only Regroup on me |
| Any mouse button | not the left one, not the wheel; not the right one for a menu | our menus use them |
| Two functions of ours swap | not with a key of the window: "Change that first" | the window's keys count for all profiles and allow fewer keys |
| Any key for the window | F1 to F12 without F4, and keys that type nothing | the window takes its keys before everything else, also while a note is typed |
| Gear menu: "both guns and both gadgets" | "guns, gadgets and night vision" | that is what the menu has |

## 15. Questions

1. **Gear menu in Community Edition.** The pack itself uses Keypad 0 for a view setting, so a new profile gets no gear menu key. *Recommended: the pack keeps Keypad 0, and the gear menu goes to Keypad + there. The launcher shows it.*
2. **Older profiles with the team and weapon menu on F7 and F8.** We cannot tell our old standard from the player's own choice. *Recommended: they stay, shown amber with "2 uses" where the pack uses the key too. "Restore standard keys" moves them.*
3. **The three window keys.** *Recommended: the same for all profiles, no choice for each profile.*
4. **A key changed in the game's own Options.** *Recommended: it wins, for that profile only, and the launcher shows it. If our key was given to something else there, our function goes to its standard key when that is free, else it has no key, and the launcher offers to take the key again.*

## Not in this build

Keys of the game itself, planning keys, pad buttons, two keys for one function, combinations such as Ctrl+R, key names of other keyboards.
