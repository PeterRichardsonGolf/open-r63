# Launcher: Keyboard & Mouse and Controller settings

Status: the look and the behaviour are approved (2026-12-25). This text makes them exact. Four questions are open, at the end; the text is written with the recommended answers.

`file:line` was read at commit `23b50a3`. "1.60 script" is the game's own script, "pack script" is Community Edition 2.6.

## What the player gets

- Settings has five sections: **Display, Gameplay, Keyboard & Mouse, Controller, Launcher**. "Controls" is gone.
- The keys of our own functions, and of the window, are set in the launcher. Nobody edits `user.ini` by hand any more.
- A key counts for all profiles. A profile can have its own.
- Nothing the player or a pack bound is overwritten without a clear yes.
- Everything works with the mouse, the keyboard and the pad.

The launcher never writes a `user.ini`. It writes what the player wants. The next start of a profile puts it into that profile's `user.ini`.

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

| Row | Action | Standard key | Key in `user.ini` | Second standard key | Works in |
|---|---|---|---|---|---|
| Team menu | `SmartTeamRose` | ' | `SingleQuote` | F7 | profiles with squad orders |
| Weapon menu | `SmartGunRose` | Keypad * | `GreyStar` | F8 | the same |
| Gear menu | `SmartGearRose` | Keypad 0 | `NumPad0` | Keypad + (question 1) | the same |
| Go-code menu | `SmartGoRose` | F6 | `F6` | none | the same |
| Quick order | `SmartCommand` | F5 | `F5` | none | the same |
| Close menu | `SmartRoseCancel` | F9 | `F9` | none | the same |
| Point aiming | `SmartPointAim` | Keypad / | `GreySlash` | none | the same |
| Rules of engagement | `SmartRoe` | Keypad 4 | `NumPad4` | none | the same |
| Regroup on me | `RegroupOnMe` | 0 | `0` | none | every profile |
| Radio silence | `ToggleRadioSilence` | Keypad 8 | `NumPad8` | none | profiles with our Elite Counter-Terror fixes |

**Checked in the code** (`rs3-pad/src/layout.rs:247-296`, `rs3-launch/src/smarttarget.rs`): nine keys are today's. **Point aiming is F11 in the code**; the window takes F11 for full screen, so the key never reaches the game. It moves to Keypad /. The second standard keys are used when a profile already has another use for the first. Team and weapon menu have theirs today (`rs3-launch/src/lib.rs:629-642`).

**Never listed:** `SmartAim` (F4), `SmartPadHint` (Keypad 3), `SmartShiftHeld` (only old profiles have it), and the eight keys that carry the pad's squad orders (`OUTER_KEYS`, `layout.rs:632`).

### What the box shows

| State | Box | Left of the box |
|---|---|---|
| Has a key | the key's name | |
| No key | "No key", muted | |
| Also read by a mod or by a list of ours | amber | "2 uses", amber |
| Waiting | 250u wide, cyan, "Press a key..." | |
| Does not exist in the chosen profile | muted, cannot be changed | "Not in this profile" |
| All profiles, and it differs somewhere | the key for all profiles | |

### Help panel

Title: the function's name. Then the text, then pairs of a small head and a value.

| Row | Text |
|---|---|
| Team menu | Opens the list of orders for your team. Press the key again to close it. |
| Weapon menu | Opens the menu for your gun: fire mode, sights, light, laser and reload. Hold the key, look at an entry, let go. |
| Gear menu | Opens the menu for what you carry: both guns and both gadgets. Hold the key, look at an entry, let go. |
| Go-code menu | Opens the page of all teams. Press the key again to close it. In multiplayer: the wheel of go codes, while you hold the key. |
| Quick order | Gives the order that fits what you look at. |
| Close menu | Closes an open menu. Nothing is ordered. |
| Point aiming | Turns the gun at your side to aim past it. Press again to go back. Only in packs that have it. |
| Rules of engagement | Changes when your team may shoot. |
| Regroup on me | Calls your team back to you. |
| Radio silence | Your team stops talking on the radio, or talks again. |

Pairs, each only when it applies:

1. STANDARD KEY: "Keypad *".
2. ON A CONTROLLER: "Hold X". The text comes from the pad layout in use (`Layout::targets`), so it cannot go out of date. A function without a button has no such pair.
3. ALSO DOES: what else the key does (section 7).
4. NEEDS: "Num Lock on", for keypad 0 to 9 and keypad `.`.
5. OWN KEYS (All profiles): "Community Edition: F7". One line for each profile that has its own.
6. NOT IN (All profiles): "Community Edition: Keypad 0 is fov there." One line for each profile where the key is in use by something else. Its box is amber too.
7. ALL PROFILES (one profile chosen): "Keypad *", when this profile has its own key.

Message line at rest: "Saved at once. Counts the next time a profile starts."

### Changing a key

Enter, a click or A on a row starts the wait.

- Help text: "Press the key or mouse button you want for this menu." For a function that is no menu: "... for this." Pairs: NOW, "Keypad *"; CHANGED YOUR MIND?, "Esc keeps the key you have."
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
| F4, Keypad 3 | "Open-R63 needs F4 for the controller. Press another key." |
| A key the game has no name for | "The game does not know this key. Press another key." |

Esc is never offered: it cancels. The left mouse button is never offered: it picks in the menus.

**Pressed the same key:** the wait ends, nothing is written. **Pressed a free key:** saved, message "Saved: weapon menu R." **Pressed a key in use:** section 5.

**No key:** Del, or Y on the pad. It needs no question. Message "Saved: weapon menu has no key."

Hints at rest: Enter "Change key", Del "No key", R "Restore standard keys", Esc "Sections". On the pad: A, Y, X, B. F2 does the same as R, because it restores on every other page. On this page F5 does not refresh.

### Restore standard keys

The strip is RESTORE STANDARD KEYS. It is for this page only and asks first:

- Title "RESTORE STANDARD KEYS?"
- All profiles: "These 10 keys go back to the standard for all profiles." List: each function that changes, "Weapon menu: R, back to Keypad *". Box to tick, off: "Also in profiles with keys of their own". Last line: "The game's own keys and the window's keys are not changed."
- One profile: "Community Edition uses the keys for all profiles again." List as above.
- Buttons: RESTORE | CANCEL (focused).

When nothing differs, the message says "These are the standard keys." and there is no dialog. An amber standard key stays amber: restore never takes a key from the game or a pack.

## 5. Dialogs for a key in use

660u wide, buttons in one row. The middle one has the focus. Message: "Nothing is changed yet." Hints: Enter "Choose", Esc "Cancel".

**The game or a pack uses it.** Title "R IS IN USE".

> R is the game's key for Team Hold: your team stops or goes on.
>
> Use R for the weapon menu? Team Hold then has no key until you give it one in the game's Options.

USE R HERE | ANOTHER KEY | CANCEL. ANOTHER KEY goes back to waiting. CANCEL keeps the old key.

- With "All profiles", all profiles are looked at. When they differ, the first line is "R has another use in 2 of your 5 profiles." and the list names them: "Community Edition: Team Hold".
- An action we have no name for is shown as it is written in the file: "R is the pack's key for `rmr`."

**Another function of ours uses it.** Title "F6 IS IN USE". "F6 is the key of the go-code menu. Swap them? The go-code menu then gets Keypad *." Buttons SWAP THEM | ANOTHER KEY | CANCEL. If the row had no key: "The go-code menu then has no key." and USE F6 HERE.

**A key of the window.** As a swap, when "All profiles" is chosen. For one profile: "F11 changes between full screen and window, in every profile. You can change that on the page Window." Buttons ANOTHER KEY | CANCEL.

**A key that carries a squad order of the pad** (9, Insert, M, O, P, `.`, `;`, `\`), when it does so in that profile: "O carries an order of the controller: <name>. Use O for the weapon menu? That order then no longer works on the controller." USE O HERE | ANOTHER KEY | CANCEL.

## 6. Page Window

In the style of Menus & orders: same rows, key boxes, wait, dialogs and strip. There is no picture of it yet. These keys belong to our window and count for all profiles (question 3), so there is no "Keys for" row.

| Row | Name in the file | Standard | Help |
|---|---|---|---|
| Full screen or window | `fullscreen` | F11 | Changes between the full screen and a window while you play. Alt+Enter always does the same. |
| Screenshot | `screenshot` | F12 | Saves a picture, and a mark with the last seconds of the log and the sound. Use it the moment something looks wrong. |
| Info panel | `panel` | F10 | Shows frame rate, sound and controller data over the game. Shift and this key: the small frame-rate counter. |

- Del works here too. Without a key for full screen, Alt+Enter still works. Alt+Enter cannot be changed.
- Shift, Ctrl, Alt and Enter are refused here: "This key is used together with others. Press another key."
- **The game does not get a window key.** So the dialog for a key the game uses says: "The game then no longer sees R. Its own key setting stays as it is." Nothing is removed from any `user.ini`.
- **The screenshot key also reaches the game**, as F12 does today: the game writes its own picture when it has `Shot` on that key.
- **A key set free goes to the game again.** When F10 is freed the help says: "F10 goes to the game again. In Community Edition it opens the pack's performance panel." F12 keeps the game's own `Shot`.
- Mouse buttons are refused: "Only a key of the keyboard works here."
- Strip: RESTORE STANDARD KEYS, for these three.
- The Display mode help names the key in use in place of "F11", and so do the info panel's own lines ("F12 marks, F10 hides").

## 7. Keys with two uses

Some mods read a key themselves, whatever the profile binds. Such a key is allowed. The row is amber and shows "2 uses", the message says it once: "Saved: gear menu F7. In Community Edition, F7 does two things."

Today's list (`RAW_READ_KEYS`, `layout.rs:626`) is 14 names without who or when. It becomes a table: key, in which packs, when, and one sentence for the player. The content comes from `docs/re/keys-in-use.md`. Three kinds of entries:

- **A pack, during play:** F7 and Insert (tuning panel), F8 (sight alignment editor, with some guns), F10 (performance panel), I (weapon inspect), `/` (tilt the gun), V (Dynamic Ops). Amber in "All profiles" when a profile has the pack, and in that profile.
- **A pack, only in a panel or its own game mode:** shown only in the help, not amber.
- **Our own lists:** while the team menu is open it reads F1 to F4 and 0 to 9. Not amber; help: "While the team menu is open, F2 picks a team." So Regroup on me on 0 is not amber.

Sentence for F7: "In Community Edition, F7 opens the weapon tuning panel too. That key is fixed in the mod."

## 8. Where a key is stored

**`keys.json`** in the player's data folder: all profiles, vanilla's own keys, the window.

```json
{
  "version": 1,
  "all":     { "input": { "SmartGunRose": { "key": "R", "instead_of": ["ToggleTeamHold"] } } },
  "vanilla": { "input": { "RegroupOnMe": { "key": "K" } } },
  "window":  { "fullscreen": "F11", "screenshot": "ScrollLock", "panel": null }
}
```

**`mod-profiles/<name>.json`**, new field `keys`: that profile's own keys, `{ "input": { ... } }`, left out when empty.

- Only what differs from the standard is stored, so a later release can change a standard key. `"key": null` means no key.
- `instead_of` is the player's yes to "Use R here": the actions that lose this key. It holds only what the dialog named.
- Why the profile's own file: renaming, removing, restoring and repairing a profile carry it along already (`ModProfile::keep_choices_of`, `modprofile.rs:64`). Why not `settings.toml`: it is flat, and tables in it are ignored (`settings.rs`).
- Written whole or not at all (`setup/copy.rs:241`). A file that cannot be read, or has a newer version, is never written: the page says "Your keys cannot be read" with OPEN FOLDER, and the game starts with the keys the profile has.
- A choice equal to the one for all profiles is removed from the profile, so the profile follows again.
- An unknown action or key name in the file is kept and skipped with a line in the log.

**`user.ini.rs3-keys`** beside each profile's `user.ini`: what the last start wrote. For each function its key, and what stood on that key before. It is how the next start tells our line from the player's.

## 9. How a key reaches the game

At each start, launcher or `rs3 play`, before the game's code runs. One function replaces the twelve separate calls at `lib.rs:620-720` and `:2245`.

1. Take the functions that this profile has (squad orders on; Elite Counter-Terror fixes; every profile for Regroup on me). The others are left alone.
2. Read the profile's `user.ini`, or the file a first start copies: the pack's, else vanilla's, else the game's. The order is today's (`profile_ini.rs:194`, `modprofile.rs:185-215`).
3. Compare with the note:

| Found | Means | Does |
|---|---|---|
| On the key we wrote | nothing happened | go on |
| On another key | the player moved it in the game's Options or by hand | that key becomes this profile's own, in its file |
| Nowhere, its key empty | the player used "Reset to default", or it is a new file | write it again |
| Nowhere, its key in use | the player gave the key to something else | stays without a key; the launcher shows "No key" and who has it |
| No note yet, on the standard key | an older version wrote it | go on |
| No note yet, on another key | cannot tell an old standard from a choice (question 2) | becomes this profile's own |
| No note yet, `SmartPointAim` on F11 | our old standard, which never worked | moves to Keypad / |

4. For each function the wanted key is the profile's own, else the one for all profiles, else the standard.
5. Take our functions off their old keys. Give a key back what `instead_of` took from it, if the key is empty now and that action has no other key.
6. Write each function to its key if the key is empty, or if it holds an action named in `instead_of` and we have not taken that one before. If the key holds anything else, a standard key goes to the second standard key when that is empty; otherwise the function stays where it was, or without a key.
7. Two functions of ours never share a key. A profile's own key wins, then the one for all profiles, then the standard.

- Only `[Engine.Input]` is changed, only lines of our ten actions and of `instead_of`. `[Engine.InputPlanning]`, `Aliases[..]`, all other lines, their order, the line endings and the encoding (one byte per letter, or UTF-16) stay. Today's writer is not safe for UTF-16; the new one uses what `pack_ini.rs:108` has.
- The file is written whole or not at all, and only when it changes. If that fails, the start goes on with the old keys and says so in the log and on the game's picture.
- The internal keys are filled in afterwards, as today, only on empty keys.
- Each line of the outcome goes in the log, the telemetry (`live.json`, `keys`) and the session's folder.
- A replay changes nothing: it runs with the recorded `user.ini`.
- **The pad needs no change of its own.** It sends the key the profile binds (`Layout::with_mods`). But it knows only 76 keys. `GreySlash` and others are missing, and a function there would lose its button. The table grows to every key that can be picked.

The window's keys are read from `keys.json` when the window opens. `RS3_KEYS=standard` starts with the standard window keys and leaves `user.ini` as it is, for a player who locked themselves out.

**The launcher shows the outcome before the start.** It runs the same steps 1 to 7 without writing, for every profile, when Settings opens and after each change. So OWN KEYS, NOT IN and "Not in this profile" are what the start will do.

## 10. The game's own hints

`SmartTargetCmdList.uc` writes two fixed key names into its "TAP" line, and both can be wrong:

- **"F5"** for the quick order (line 1669). It must be the key of `SmartCommand`.
- **"="** for ZULU on the team page (line 1662). It is wrong today: `=` was an old key of the go-code menu, and a press of that key closes the page. The Zulu go code is the game's own `GoCodeZulu`, on `,` by default. The line must show that key.

The key comes from `GetKey`, its name from the game's own table (`Interaction.ConvertKeyToLocalisation`), cut to fit. Without a key the line shows only the label.

The fixed keys inside the open list (F1 to F4, Esc, Backspace) stay.

## 11. Ten window sizes

Every state below is right at 1280x720, 1280x800, 1600x900, 1916x1007, 1920x1080, 2560x1370, 2560x1440, 3840x2040, 3840x2160 and 390x844: at rest, "Keys for" open, waiting, saved, amber, no key, not in this profile, each dialog, restore, unreadable file.

At 390x844 the control is under the label, as for every setting today; the key box takes the row's width, and "2 uses" is on the label's line. Dialog buttons are under each other. Rows scroll by whole rows, and "Keys for" scrolls with them.

A screen reader hears "Weapon menu, Keypad *", and "2 uses" when there are two.

## 12. What a full key page needs later

The game's own list is in 1.60 `R6MenuOptionsControls.uc:22-109`: about 40 functions for a mission and 23 for planning. This build prepares for it, so nothing here is done twice:

- The function table has a page, a section (`input` or `planning`), the action, the standard key, "can be held", and where it exists. New pages are new rows.
- The files store actions by name and have room for `"planning"` beside `"input"`.
- Steps 1 to 7 do not know our ten functions by name. For the game's functions, no standard is written: the pack's or the game's own key is the standard.
- The names for the dialog ("Team Hold") are the later pages' labels.
- The refusal of the left mouse button and the wheel is a column, because Fire and Zoom need them.
- Key capture, key names, conflicts, swap and restore are shared.
- The Buttons page can use the same rows. Its data is the pad layout, which has no file of its own yet.

## 13. Gap audit

| Behaviour relied on | Rests on | If it is different |
|---|---|---|
| A key press runs the text bound to it in `[Engine.Input]` | Native: `UInput::Process`, Engine.dll, RVA 0xb5300 | the feature could not work; it does today |
| `GetKey(action)` gives one key: the lowest number that holds the action; 0 for none | Native 2706, `UInput::GetKey`, Engine.dll, RVA 0xb4130 | so one key for each function. Our writer clears any second one |
| The game's Options take a function off its old key and save `user.ini` at once | Native 2710, `UInput::SetKey`, Engine.dll, RVA 0xb41e0 | the note still sees the change at the next start |
| "Reset to default" removes our binds and saves | Native 544, `ResetKeyboard`, Engine.dll, RVA 0x8f400 | the next start writes them again |
| The Options do not ask before they replace a function of ours | 1.60 script `R6MenuOptionsControls.uc:324-382`: only functions with a name in the game's text are asked about | the launcher shows "No key" and who has it |
| `user.ini` is not written between our edit and the game's reading of it | Our code: the edit is before the game's code runs, and the game lock allows one game | game test |
| Our menus follow the bound key | Our script: `SmartTargetCA.uc:4844-4990`, `SmartTargetRoseBase.uc:339`, `SmartTargetGunRose.uc:560` | a fixed key there is a bug to fix |
| A held menu ends when its key comes up, also on a side mouse button | Our script reads presses and releases by key number. Tried with keys only: **unverified** for mouse buttons | game test; if it fails, menus refuse mouse buttons |
| The Zulu key works while the team page is open | Our script lets keys pass that it does not use: **unverified** for this key | the ZULU line goes away on the keyboard |
| Two hints have fixed key names | Our script: `SmartTargetCmdList.uc:1662, 1669` | section 10 |
| The game can name a key in the player's language | 1.60 script: `Interaction.uc:140`, `R6MenuOptionsControls.uc:193-200` | show the `user.ini` name |
| Point aiming works from any key | Our script: `SmartTargetGunRose.uc:555-560`; the pad uses it today | none needed |
| Nobody uses Keypad / during play | Data and pack script: `docs/re/keys-in-use.md` | shown amber, as any other |
| Nobody uses Keypad + during a mission | Data: only `MapZoomIn` in planning, and two panels | the second standard key is dropped; the row shows "No key" |
| Community Edition's own `user.ini` has `fov` on Keypad 0 | Data: the pack's file, 2.5 and 2.6 | the gear menu gets its first key |
| Which key a mod reads itself | Pack script, listed in `docs/re/keys-in-use.md` | a missing entry means no amber; the key works the same |
| Regroup on me and Radio silence exist | 1.60 script `R6PlayerController.uc:2920`; pack script `ECTPlayerController.uc:135` | the row is hidden where the function is missing |
| The pad presses the bound key | Our code: `layout.rs`, `targets_for`, from `Key::ALL` | the table grows (section 9) |
| Keypad digits with Num Lock off arrive as other keys | Our code: `window/winit_backend/keys.rs`; on Windows **unverified** | the help says NEEDS Num Lock. In the wait we go by the key's place, so the right key is stored |
| F10, F11 and F12 are taken before the game | Our code: `win-api/src/window/mod.rs:105, 724-760, 911`, `winit_backend.rs:284`, `fresh.rs:43` | all of them read one set of keys |
| A recorded session holds only what the game got | Our code: `window/mod.rs:762` ff. | replayed keys skip the window's keys; test |
| The launcher can see the real key, not only its letter | Slint 1.19 offers the window's own events (feature `unstable-winit-030`, already on). We do not use that yet: **unverified** | first step of the plan. If a key cannot be held back from the page, the page ignores keys while it waits |
| Key names follow a US keyboard | Our code: `window/winit_backend/keys.rs` goes by the key's place | on other keyboards the launcher shows the US name. A name of the player's own keyboard is later work |
| Which profile has which functions, without starting it | Our code: `builtin_layers::preview_layers`, `builtin_layers.rs:739` | the row says "Not in this profile" only when it is sure |
| `mod-profiles/*.json` accepts a new field | Our code: unknown fields are ignored | an older version that rewrites the file drops the keys; they fall back to all profiles |

## 14. Where this differs from the approved pictures

| Picture | Here | Why |
|---|---|---|
| Restore is the key R | R, and F2 too | F2 restores on every other page |
| No pad button for "No key" | Y | the pad has no Del |
| Look speeds are "1.00" | "100%" | all other sliders show per cent |
| Gear menu on Keypad 0 everywhere | Keypad + where the pack uses Keypad 0 | otherwise a new Community Edition profile has no gear menu key |
| Ten functions in every profile | "Not in this profile" | vanilla has only Regroup on me |
| Any mouse button | not the left one, not the wheel | both are used inside the menus |

## 15. Questions

1. **Gear menu in Community Edition.** The pack itself uses Keypad 0 for a view setting, so a new profile gets no gear menu key. *Recommended: the pack keeps Keypad 0, and the gear menu goes to Keypad + there. The launcher shows it.*
2. **Older profiles with the team and weapon menu on F7 and F8.** We cannot tell our old standard from the player's own choice. *Recommended: they stay, shown amber with "2 uses" where the pack uses the key too. "Restore standard keys" moves them.*
3. **The three window keys.** *Recommended: the same for all profiles, no choice for each profile.*
4. **A key changed in the game's own Options.** *Recommended: it stays, for that profile only, and the launcher shows it as that profile's own key.*

## Not in this build

Keys of the game itself, planning keys, pad buttons, two keys for one function, combinations such as Ctrl+R, key names of other keyboards.
