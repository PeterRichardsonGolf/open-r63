# The launcher updates itself

The launcher finds a newer release, and on a press of UPDATE NOW it downloads that release, checks it,
puts it in the place of the old one and starts again. It never does that without the press.

The code is `crates/rs3-launch/src/update/`; the page is `crates/rs3-launcher/src/news.rs`; the
release side is `tools/release/`.

## What a release carries
`updates.json` (format number, version, tag, and for each platform the archive's name, size, SHA-256
and main program) and `updates.json.sig`, the 64 bytes of an Ed25519 signature of exactly those bytes.
The public keys are in `crates/rs3-launch/release-keys.txt`.
The signature is checked before a byte of the list is read. The version must be the one that was
offered and newer than the running one.

## Two keys
The program knows two public keys from the first release that can update itself: the main one and a spare
one, whose private half is kept in another place. A signature by either one is enough. The release workflow refuses a
tag whose `release-keys.txt` has fewer than two.

- The main key is lost: the next release is signed with the spare one, and brings a new spare one.
- The main key is in other hands: the same, and that release leaves the main one out. Launchers that did not
  update yet still trust it, so the release page says so and asks for a download by hand.

## The folder of an update
Everything happens in `open-r63-update/` inside the program folder, so that every move is a rename on
one drive:

| In it | What |
|---|---|
| `lock` | Held (an operating-system lock) by the process that updates, until the new launcher is open. |
| `download` | The archive, until it is unpacked. |
| `new/` | The unpacked release. |
| `old/` | The files that were replaced, by their names. |
| `journal.json` | Which files are swapped, from which version to which, and how far it is. |
| `reserve` | 256 KiB of nothing, written before the first rename. The undo deletes it first, so its journal has room on a drive that is full by then. |

## Gap: which program runs when `open-r63` itself is half swapped (point 4)
| Question | Answer |
|---|---|
| Can the name `open-r63` be missing for a moment? | On Linux no: the old file gets a second name in `old/` (a hard link), then the new one is renamed over it in one step. On Windows a running program cannot be replaced, only renamed, so there are two renames, and a power cut can fall between them. A drive without hard links is as on Windows. |
| Who repairs that? | `rs3`, which looks at the journal at its start as the launcher does. `rs3`, or `play.bat`, puts `open-r63` back. `open-r63` is swapped last, when `rs3` is whole, so never are both missing. |
| Finish or undo? | One rule: when every new file is in its place the swap is done, else it is undone. The old files are all there, and the old version is known to work here. |
| And when the undo is cut short? | What is to be done is read from the files, not from a counter: a file in `old/` goes back, a new file that replaced nothing goes away. Doing it twice is the same as once. |
| What if the undo itself fails? | It goes on with the other files and keeps the journal. The next start tries again. `old/` is never deleted before all of it is back. |
| Whose journal is it? | It names both versions. A program of a third version (the player unpacked another download over it) does not touch the files, and removes the folder. |
| Is the journal trusted? | Its names go through the same check as an archive's. One that names something outside the folder is not used. |
| What if it cannot be read, or is gone? | Old files whose place is empty go back. The others stay in `old/`: nobody can tell which version they belong to. The launcher says so on its News page, with the steps by hand (they are in `READ ME.txt` in the folder too), and there is no update until the player has deleted the folder. |
| What if a later version wrote it, with another format? | It is left alone, with its own `READ ME.txt`, and News has the same steps. |
| Can the undo leave a program's place empty? | Not for longer than the two renames on Windows take. When the old file cannot be moved there, the new one goes back into its place. When that fails too, the undo stops: the other program still stands, is not moved, and puts the files back when it is started. |
| Does it follow links? | No. A file is replaced or removed only when all folders on the way to it are plain ones, no links or junctions. A new file under a link stops the swap before it begins, and an old one that is to go is left alone. An undo does not touch a file whose folder became a link since: it says so, and the old file stays in `old/` until a plain folder is there again. |

The new files and the journal are written and flushed to the drive before the first rename. On Linux the names in
every folder that a file was moved out of or into are flushed before the journal says `placed` or `undone`, also when
the next start finds all files in place. Some drives cannot do that and report an error; the swap goes on then. On
Windows the order of the renames is left to the file system.

## Gap: the restart (point 5)
The old launcher stays until the new one is open:

1. All files are in place. The journal says `placed`.
2. The old launcher gives up its one-launcher lock, starts the new one, and waits. Its window says Restarting.
3. The new launcher opens its window, writes `opened` in the journal, and says that it is updated.
4. The old launcher sees that and ends. The new one then keeps the old files (see the next part) and deletes
   the folder of the update. On Windows the old program can be moved to another folder only once it has
   ended, so this is tried for a while, and again at the next start.

If the new one ends, or has no window after two minutes, the old one ends it, puts the old files
back, takes its lock again and says so. So the player gets the old version back without doing anything.

The player cannot end the old launcher during the swap and the restart: it is the one that puts the old files back.
The window and the thread that updates agree on that at one point (`Stop`): either the player's stop came first and
nothing was moved, or the swap has begun, and then QUIT, B, Ctrl+Q, the window's X and an open question do not end the
launcher, and the open page says that it has to stay. A Cancel that comes too late is forgotten.

If the old launcher is gone too (a power cut), the new one counts its starts in the journal. When it
finds that an earlier start opened no window, it puts the old version back and starts that. It does the same
at once when it cannot open a window. On Windows it does not wait for the old version that it starts, because its own file
can be deleted only when it has ended. For Steam, the shortcut's program has ended then.

The last way out, for a new program that does not even load: the README and the notes of a release say how to start the
old version by hand. The player downloads that release again, unpacks all of it into a new folder and starts it there.
Copying the old files back is no way: after a cut they are not all in one place, and the files that the new version
added stay. To make all that unlikely, both new programs are run with `--version` before anything is swapped.

When files of two versions are in the folder and cannot be put back, `rs3 play` and `rs3 setup` end with an error, and
PLAY is off. When only the journal cannot be read, the game still starts.

A new launcher that the player closes in its first second had its window open, so it says so before it ends, and the old
one does not undo the update.

The game lock is in the player's folder. When that folder is not there, or empty, the update takes no lock and makes
nothing. When it was there at the start of the update and is gone at the swap, the update stops.

The new process gets no handles or files of the old one: its input and output are the null device, and
on Linux all others are marked to close. On Windows the old one's own input and output are marked as not handed on. It keeps the environment (`RS3_DATA_DIR`) and the working folder.

## Going back
Exactly one previous version is kept, in `open-r63-previous/` inside the program folder:

| In it | What |
|---|---|
| `files/` | The files that the update replaced, by their names. |
| `previous.json` | Their version, the version that replaced them, the size and SHA-256 of each, and the files and folders that the update added. |

It is made from `open-r63-update/old` after the new launcher's window is open: the list is written, the kept
version of the update before is deleted, `old` is renamed to `files`, and the list is moved beside it.
The journal stays until then, so the next start goes on where this one was cut short. An update that is undone
does not touch the version that is kept.

GO BACK TO <version> is on the News page, in the panel beside the notes, whenever the kept version is whole and
was replaced by the version that runs. It needs no network, no key and no newer release. A press does
what an update does, with the same code:

1. The same looks as before an update: the folder can be written, no game and no second launcher.
2. The kept files are copied to `open-r63-update/new`, and each must have its size and SHA-256. The kept ones stay
   where they are.
3. Both programs are asked `--version`.
4. The swap with its journal, from the running version to the kept one. Files that the update had added are moved to
   `old` like the replaced ones, because the older version did not have them.
5. The restart, the wait for the window, and the undo when it does not open.

| Question | Answer |
|---|---|
| What is kept then? | The newer version, by the same rule: what was just replaced. So there is always one, and the way is open in both directions. Its button says USE <version> AGAIN. |
| Is the newer version offered again? | Not by itself: Home does not mention it, and News says that the player went back from it, with OPEN RELEASE PAGE as the first button and UPDATE NOW after it. A release that is newer than that one is offered as always. |
| Where is that remembered? | Nowhere else: a kept version that is newer than the running one is one that the player went back from. The same holds when the old files were copied back by hand. |
| Which version reads the journal? | The older one finishes the going back, and the newer one an update. So the journal and `previous.json` keep their format 1; a later version may only add fields that an older one can leave out. |
| What if the older one does not open its window? | As with an update: the newer one comes back and says so. |
| What if the player unpacked another download over the folder? | The kept version is not beside the version that it names, so there is no button. The next update replaces it. |
| Can it go back to a version without this? | No: such a version never made an update, so nothing is kept of it. |

Neither direction reads or changes the player's data folder: saves, settings, mods and profiles are not part of a
release. A newer version may have written a settings file that the older one does not know. An older version
starts with it all the same: it leaves what it does not know in `setup.json`, and takes the default for what it cannot
read. A test starts the launcher's state from a data folder where every settings file is from "a later version".

## A bad release
A tag cannot be moved or deleted, and a version that is out stays out. A bad one is taken out of the list and
replaced by a higher number; `docs/releasing.md` has the steps. The launcher offers the newest release in GitHub's
list that is not a draft, so it stops offering the bad one as soon as that is a draft again; without `updates.json`
there is no UPDATE NOW either. Players who have it use GO BACK, and get the higher number as any other update.

## Gap: when there is no button (point 6)
| Case | How it is known |
|---|---|
| A development build | The release workflow sets `OPEN_R63_RELEASE` to the tag when it compiles. Without it, or with another version, the build is no release. |
| No key | `release-keys.txt` is empty. |
| The release has no list | GitHub's answer names the files of the release. |
| The folder cannot be written | A file is made, renamed and deleted there. System folders of Linux (`/usr`, `/nix`, `/app`, `/snap`...) are the package manager's also when they can be written. |
| A game or a second launcher from this folder | The programs that run now: `/proc/*/exe` on Linux, the process list on Windows. It finds them with any data folder. The process itself and its parent do not count: on Windows a launcher that draws with the processor is the child of one that could not use the graphics card. |
| Something changes the player's files | The lock of the game (`game.lock`) is held during the swap. |

This is looked at when News opens, when the player presses Y, at the press, and once more right before the swap.
It never asks for administrator rights.

## Security software (point 7)
A file that disappears, or a system error that says so (Windows errors 5, 225, 226, 1260, 4551), is
reported as blocked, with the name of the file. The old version is put back. The page does not suggest turning
anything off. A file that the launcher writes has no mark of a download, and it neither adds nor removes one.

## What stays as it is
- `RS3_DATA_DIR`, Steam and desktop shortcuts: the folder and the names of the programs do not change. So
  a folder that was named after its first version keeps that name.
- Files of the player in the program folder stay. A file of the release that the player has edited is replaced, as when
  a download is unpacked over the old one.
- A file that a new release does not have any more stays.
- Going back leaves a file of the player in a folder that the update had made, and that folder.

## Limits
List 64 KiB, archive 400 MB and exactly the signed size, 1000 files, 1.5 GB unpacked. Names are plain ASCII, with one
top folder. Downloads go to `github.com/<project>/releases/download/<tag>/`, over HTTPS, and follow a
redirect only to `*.githubusercontent.com`. The release check is HTTPS only too, also after a redirect.

## Tests
Each refusal, a failure at every step of the swap, and a stop after every single step, for a drive with and
without hard links. One whole update from a local server with made-up archives (`tests/self_update.rs`),
also built for Windows. The same for going back: whole ones there and forward again, a failure and a stop at every step,
kept files that are damaged. The server and the key of the tests exist only in code that is compiled with debug
assertions. So do the variables `OPEN_R63_TEST_SERVER` and `OPEN_R63_TEST_KEY`, with which the rehearsal in
`docs/releasing.md` runs the real programs against a server on the same computer.
