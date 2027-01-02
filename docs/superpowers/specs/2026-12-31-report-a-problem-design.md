# Launcher: "Report a problem"

Status: the behaviour is approved (2026-12-31). This text makes it exact.

## What the player gets

- "Report a problem" stands at the bottom of every page of the launcher, Setup too. F1 and the pad's View button do the same. The crash window, and the windows "can't start" and "the game stopped", have it as a button.
- The launcher makes one zip in the player folder's `reports/`, `open-r63-report-<date>-<time>.zip` (UTC, as the sessions' names).
- The window lists the files with their sizes, and names each file that was left out, with the reason. It opens the zip's folder first and the bug form on GitHub after that.
- The launcher sends nothing. It makes no request: it opens the form's address in the web browser, and the player attaches the zip there. The window says that the page is public.

It works without a finished setup, without a session and while a game runs.

## 1. The windows

1. **REPORT A PROBLEM.** What it does; that nothing is sent; that the bug page is public. The run that goes in: its day and time, and whether it crashed. MAKE THE ZIP, OLDER RUN, NEWER RUN, CLOSE. After a crash the run that crashed is chosen, else the newest. The launcher remembers which runs crashed, so one that died without a crash report is marked too.
2. **MAKING THE ZIP.** CLOSE closes it; a zip that is finished after that stays in `reports/`.
3. **THE ZIP IS READY.** The list and what was left out. OPEN THE FOLDER, OPEN THE BUG FORM, CLOSE.
4. **THE BUG FORM.** Whether a browser opened cannot be known, so the form's address is always shown, whole and with the fields it fills in, as it is opened and copied. COPY THE ADDRESS, OPEN THE FOLDER, CLOSE. Windows 3 and 4 both say that the cleaning cannot know every name, that the player looks into the zip before attaching it, and which folder it is in.

A zip that cannot be written (no room, no right) gives the reason in the window. Nothing half-written stays.

In a window that is too low for one of these the buttons stay where they are and the text over them scrolls: with the wheel, with the up and down keys and with a pad. Down goes to the end of the text, and of a long list in it, and then on to the next button; Up goes back through the buttons first. This holds for every dialog of the launcher. A dialog never lies on the line at the bottom with the version and "Report a problem".

## 2. What goes in

A list of names, never "everything in the folder". A name that is no plain file (a link, a folder) is left out.

| In the zip | From | Most that is kept |
|---|---|---|
| `report.txt` | written here, see section 5 | |
| `launcher.log`, `launcher.log.old` | player folder | 256 KB each (their own limit) |
| `settings.toml` | player folder | 64 KB, else left out; the settings as the program reads them, never the lines |
| `session/crash.txt` | session | 1 MB |
| `session/game-log.txt` | session | 6 MB |
| `session/events.jsonl` | session | 8 MB |
| `session/live.json` | session | 1 MB, else left out |
| `session/mem.csv` | session | 3 MB |
| `session/dt.txt` | session | 3 MB |
| `session/RavenShield.log` | the played profile's overlay, see below | 6 MB, or 1 MB beside a `game-log.txt` |

Together that is under GitHub's 25 MB before it is packed. Of a file that is longer the oldest part is cut, and the file says so in its first line. A file over 64 MB is not read. Files that are only read to know something (`setup.json`, `last-run.json`, profiles, `user.ini`) are read up to 1 MB.

`RavenShield.log` is the log that the game writes itself, into `system/` of the overlay of the profile that is played (`overlay/` or `overlays/<profile>/`, in any letter case). `game-log.txt` is the copy of it that the end of a run makes; when it is the same text, the log goes in once. It goes in only when the chosen run wrote it, which its time tells:

- Written before the run began, after the end that the program saw, or after a later run began: it is of another run, and nothing is said of it.
- Written while two runs were there, more than two minutes after the last sign of a run that has no end, or two of them in the time of one run: it is left out, and the list says that it is not certain.
- The log in the game's own folder is of the original game and never goes in: this program does not let the game write there.

**Network games.** The game's scripts write the names of the others in its log, in free sentences: who was kicked, who voted, who is an administrator, and a changed password (1.60 `R6PlayerController.uc`, `R6MultiPlayerGameInfo.uc`, `R6GameReplicationInfo.uc`). No list of patterns can know all of them. So the texts of a run that joined or hosted a network game stay out and are named: `game-log.txt`, `RavenShield.log`, and the part of `crash.txt` with the end of the log. `report/others.rs` decides that for the run as a whole:

- Marks, looked for in the whole of every log and not in the end that is kept: a `Browse:` or `LoadMap:` with a host before the map, `?listen`, `?AuthID`, the lines of the engine's network driver, of the online service's login, and of the scripts that only run with other players. One in any of the logs is enough.
- Without a mark, at least one log must be whole: it begins with the engine's first line, was not cut in the middle, and lost no line for its length. Else nobody knows what the missing part said, and all of them stay out. So does the log's end in a crash report without any log.
- A mission, Custom Mission and Terrorist Hunt alone have none of the marks (578 logs of real runs looked through). The game class is no mark, and neither are the OpenRVS lines on its server list: both are there in a run alone.

Never in it: `crash.dmp` and other memory copies, pictures, sound, `input.txt`, `replay.json`, `marks/`, `start-overlay/`, saves, `user.ini`, `setup.json`, game files, mod files, keys, signatures.

## 3. Gap audit: what each file holds

Read in real sessions and in the code that writes them.

| File | Rests on | Personal data it can hold |
|---|---|---|
| `launcher.log` | `launcher/log.rs` | Home and user name are out already. Names of other folders stay. A name with a space in a quoted Windows path was only partly caught. |
| `crash.txt` | `lib.rs` `write_crash`, `cpu_section`; `devenv/crash.rs` | 80 lines of the game log (player name), the command line, paths in a panic's text. **Copies of memory**: heap blocks, stack words, the word each register points to. |
| `game-log.txt` | the game's own log | Player name in `?Name=` and `Login:`, names of the player's files, folder paths. Computer and user in it are ours (`RS3`, `Player`). |
| `RavenShield.log` | the same log, in the overlay (`lib.rs` `game_log`) | The same. |
| `events.jsonl` | `devenv/session.rs`; the `start` event | Full paths of the player folder (`layers`), the command line, notices, values of the game that the player watches, notes of test runs. |
| `live.json` | `lib.rs` | Watched values. Cleaned like the events. |
| `mem.csv`, `dt.txt` | numbers | None. Only our own line of names and lines of numbers with as many columns go in; an unfinished last line does not. |
| `settings.toml` | `settings.rs` | Comments and unknown keys, which the player can write. |
| profiles | `modprofile.rs` | A name the player typed. |
| `last-run.json` | `launcher/run.rs` | A path in `report` and in `error`. Only the reason goes in, cleaned. |

Unknown or not certain:

- **No log of a real network game** was at hand. The marks rest on the 1.60 scripts and the strings of the 1.60 DLLs.
- **The form's address.** GitHub's documentation describes the query for text fields. For a drop-down it does not, so the system stands in "Platform details" as well.
- **A game that dies without a word** leaves no `game-log.txt`: it is written at the end of a run. The report then has the game's own `RavenShield.log`, without the last lines, up to 4 KB, that the game had not written yet.
- **On Windows** Explorer takes an address with a query for a folder. The form is opened with `rundll32 url.dll,FileProtocolHandler`. If that fails too, the window has the address.
- **The graphics card** stands in the session's `gpu` event. With no session, or none in its events, it comes from the system, never from another run: `/sys` and the driver's version file on Linux, the registry on Windows.

## 4. Cleaning

In doubt a text goes. Where a file is ours, what we know goes in, and nothing else:

- **`events.jsonl`, `live.json`:** numbers, and strings of the fields listed in `report/known.rs`. Any other string becomes `<removed>`, and so does a watched value that is no number.
- **`crash.txt`:** the parts that `report/crash.rs` lists, line by line, in the order that the program writes them. A line of the error or of the game's log can look like the first line of a part: it stays text. The config part is the last one of its name, and no later part begins before it. Of the registers `eip`, `esp`, `ebp` and the address of the fault stay. Every other register, return address and stack word stays only as a place in a library (`core.dll+0x10`), else it is "not in a library". Heap rows and unknown parts stay out, and the file says how many lines did.
- **Command lines** (the start event, the crash report, the game log's `Command line:`): a short list of options, `ResX=` and `ResY=` with a number. Everything else is `<removed>`.
- **Settings and `RS3_EXEC`:** the values as parsed.

Each file is read once: names are looked for in the same bytes that go into the zip, and so is whose `RavenShield.log` it is.

Of a text file (the launcher's logs, the crash report, the game's logs) three kinds of line go before any pattern sees them: the first one after a cut, a last one without an end, for half a name is not known, and one over 64 KB. The file says how many were too long.

The game log is read as UTF-16, or line by line as UTF-8 or one byte for each letter, as the game writes it on many systems. A letter that is cut at the end is dropped only when other letters show that the file is UTF-8. Which letters the bytes from 0x80 up stand for in one byte for each letter depends on the system. So when a known name or folder has a letter outside of ASCII, the lines with such bytes are dropped there, and the file says how many.

Then what is left is cleaned. It is done on the decoded strings of a JSON file, so escaped backslashes cannot hide a path. The order:

1. **Paths.** One that begins at a root (`/x`, `~`, `X:\`, `\\host`, `//host`, `file://`, `\\?\`) is cut to `<folder>/name.ext`. The name stays only when it has no space and an ending of the game's files or ours; saves, plans and `.ini` files carry names the player gave, so theirs go. A short name (`SAMFOX~1`, also behind a dot, and `SAMFOX~1.TOW` with an ending that is of no file) goes anywhere, also below the player folder and the game folder. The player folder and the game folder become `<data>` and `<game>` and keep what is below them, but for a `Save` folder. Either kind of slash, any number of them, any letter case. An unquoted path with spaces goes on to the last slash before a colon, a quote or the next path. Web addresses stay, without a user in them. A line with `%2F`, `%5C` or `%40` is decoded first.
2. **Named values.** `Name=`, `Login:`, `ServerName`, `CD-Key` and the like. A password goes up to the end of its line.
3. **Addresses.** Mail, IPv4, IPv6 (also with an IPv4 end), MAC, Steam ids (each number that Steam can give to an account, 76561197960265728 to 76561202255233023). A port behind one stays. Four numbers with dots are a version only in what we write about the driver and the system: the `driver` field, the lines of the crash report with the graphics card and with Windows, the first lines of `report.txt`, the form's address. In any other text they are an address, whatever stands before them.
4. **Names.** The user, their full name (on Windows from `GetUserNameExW`, else `NetUserGetInfo`), the computer and every player name found in the `user.ini` files (in every spelling of their folders and names, in the game folder too) or in the session, also with `%20` in it. In any letter case; with a space, `_`, `-`, `.`, `%20` or nothing between the words. In a name that has a sign or a space in it (`Al[+]Li`, `Al[1]`), signs of any kind can stand between its words: as many as it has there itself, at least three and at most 16. An accent written as a letter of its own counts as part of the letter before it. A name of one letter goes only where a line calls it a name. Four letters or more also inside a longer word, two or three only as a word of their own. Common words (`player`, `user`, `deck`, `steamdeck`) stay outside of paths.
5. **A second look** by other code, which puts accents together and decodes `%41` first. If one of the names, the home folder, the player folder, the game folder or a users' folder is still in the text, the file is left out. A folder with a name like `home` in a web address, or below the player or game folder, is no users' folder. What `%41` stands for can never become one of our own signs for what was taken out.

At most 200 names of players are looked for, and at most 300 `user.ini` files are read. With more than that nobody knows which names are in a text: every file that can have one is left out and named, and the reasons of the last run do not go into `report.txt`. The settings and the numbers still go in. The same is done when a `user.ini` is there but is over 1 MB or cannot be read: names that could not be read are not the same as no names.

A file is left out and named when it is not text, is too large, cannot be read, or fails the second look. A line of a `.jsonl` file that is not JSON, as the last one of a running game, is dropped.

What it cannot know: a name that is neither the player's nor the computer's, in the middle of a sentence. The form's own check about personal data stays.

## 5. `report.txt`

Version and commit, system, processor, graphics card and driver, screen size. Which way the game's code runs, and why not the fast one. How the last run ended. The profiles with their mods: those that setup names by their name, the player's own as "profile 1". The installed mods. Which session it is. The files in the zip, and those left out with the reason.

## 6. The form

`https://github.com/<project>/issues/new?template=bug_report.yml&version=…&platform=…&platform-details=…`. Every value is percent-encoded; the name of the graphics card is cleaned and then cut to 80 characters, the whole at most 1,800. No log text is in it.

`.github/ISSUE_TEMPLATE/bug_report.yml` gets a field `version`, and asks for the launcher's zip first. Without the launcher it asks for the parts of a crash report that have no memory in them, not for the file. The checks stay.

## 7. Code

- `rs3-launch`, `launcher/report.rs`: the list, the sizes, the zip's file, the form's address. `report/clean.rs`: section 4. `report/known.rs` and `report/crash.rs`: what is known of our own files. `report/others.rs`: whether other players can be named in the logs. `report/own_log.rs`: whose `RavenShield.log` it is. `report/zip.rs`: a zip with deflate from `flate2`, which the tree has. `report/computer.rs`: the system. No new dependency.
- `rs3-launcher`, `report_page.rs`: the windows, drawn with the launcher's dialog. They lie over any other window.

## 8. Tests

- A table of cases for the cleaning, for both systems.
- One of every secret in every file: none is in the finished zip, looked for in the unpacked bytes, with either slash, in any case.
- Only listed names go in, with a full session folder beside them.
- No session, no player folder, half-written files, a file that is no text, a file that is a link, a session in use, a game log in other encodings.
- 4 MB of one sign: the time grows with the length. As many names as are looked for in a long log, and thousands of different names in one: with a limit on the time.
- The game's own log: of the chosen run, of another one, of two at a time, in the game's folder, the same as the copy, too long.
- Network games: each mark at the beginning, in the middle and at the end of a log, in one of the logs only, in UTF-16; a log that is not whole; a run alone, which stays in.
- Half lines, lines that are too long, a `user.ini` that cannot be read, letters of an unknown character set, a file that changes while the report is made.
- The size limits, and that nothing is overwritten.
- The form's address: encoded, short, no log text.
- The windows: keyboard, mouse and pad; the crash window; every window size, also one hardly higher than wide.
