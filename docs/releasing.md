# Releases

How a release is made, signed and, when it is a bad one, replaced. The workflow and `package.sh` are described in
`docs/devenv.md`, "Release archives"; how the launcher installs a release is in
`docs/superpowers/specs/2026-12-31-launcher-update.md`.

The launcher installs only a release whose list is signed (`updates.json` and `updates.json.sig`, Ed25519). A private
key is a person's: it never goes into the repository, to CI, into a chat or to an agent.

## Once: the two keys

The launcher knows a main key and a spare one from the first release that can update itself. A signature by either one is
enough. All steps are for the person who publishes, in a terminal of their own.

1. `tools/release/make-key.sh <file>` for the main key, and once more with another file for the spare one. The files are outside
   of any repository, and each has a passphrase of its own.
2. Put both lines that it prints into `crates/rs3-launch/release-keys.txt`, with a comment that says which is which
   (`<64 digits>  # main`). Commit that. The workflow refuses a tag with fewer than two keys.
3. Take the file of the spare key off this computer, to another drive in another place, with its passphrase kept
   somewhere else again. Keep a copy of the main key's file too.

**The main key is lost.** Make a new one. In `release-keys.txt` the new one takes the place of the lost one, and the
spare one stays. Sign that release, and all until players have it, with the spare key.

**The main key is in other hands.** The same, at once. Launchers that did not update yet still trust the old key, so say
in the notes of the release, and in the repository, that players should update now or download it by hand.
Nobody can offer them a release without the project's GitHub account as well, so check that account too.

**The spare key is lost.** Make a new one, exchange its line, and sign the release with the main key.

## Each release

1. Raise the version, merge to `main`, and push the tag. The workflow makes a draft.
2. `gh release download v0.1.0-pre.2 --dir <empty folder>`
3. `tools/release/sign-update.sh <main key file> <that folder>` checks the archives against `SHA256SUMS`, writes the
   list and signs it. It refuses what the launcher would refuse.
4. `gh release upload v0.1.0-pre.2 <folder>/updates.json <folder>/updates.json.sig`, as the script prints it.
5. Read the notes of the draft. They must still say how to start the version before by hand.
6. Publish the draft.

A release without the two files still shows in the launcher's News, with the release page and without the button.

## A bad release

A tag cannot be moved or deleted, and its number is used up. A bad version is replaced by a higher one, never by other
files under the same number.

1. **Stop it at once.** `gh release edit v0.1.0-pre.3 --draft` takes the release off the public list. The launcher reads that
   list when it starts and offers the newest release in it that is newer than its own, so it does not offer this one any more.
   A launcher that already shows it fails at the download, says so, and changes nothing. One that has the download already
   finishes, and nothing here reaches a player who has updated or downloaded it: see 3. Do not delete the release or the tag.
   Look at the releases page in a private browser window: the release must be gone from it.
2. **If it cannot be made a draft again**, take the signed list away:
   `gh release delete-asset v0.1.0-pre.3 updates.json`, and the same for `updates.json.sig`. The launcher still shows the
   release then, but has no button for it. Put a line at the top of its notes that says not to use it.
3. **Tell the players who have it.** They see nothing by themselves until there is a higher version. Say in the
   repository what is wrong and what to do: Go back on the News page. When the window of the launcher does not open, start it
   once more, and it puts the old version back. When it cannot run at all, only the steps by hand in the README.txt of
   the download help, so put them into that text.
4. **Replace it.** Fix it on `main`, raise the version (`v0.1.0-pre.4`, also when the fix is to take a change out again),
   and make the release as always. Players of the bad version, and those who went back from it, are offered
   it: the launcher keeps quiet only about the version that a player left and older ones.
5. Leave the bad one a draft, with a note in it why. Its number is not used again.

## Rehearsal of an update

A whole update with the real programs, from a server on the same computer. Nothing is published, and the installed game and the
player's own data folder are not touched. Do it before the first release that updates itself, and after a change to the update.

Only a rehearsal build can be sent to another server. It is made with debug assertions, `package.sh` refuses it
without `RS3_REHEARSAL=1`, and it is never published.

### Make the two versions

All of this is in a clean copy of the repository, never in the repository itself.

1. **The keys.** For a first run, two that are thrown away: `tools/release/make-key.sh <file>`, twice. Put both lines that it prints
   into `crates/rs3-launch/release-keys.txt` of the copy, before the first build. The programs are built with these
   keys, so nothing about a key has to be given to them later. **With the real keys**, leave the real
   `release-keys.txt` as it is.
2. **Version `A`** is the one in the copy. Build and pack it:

       export CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true RS3_REHEARSAL=1
       export OPEN_R63_RELEASE=v<version>
       cargo build --release --locked -p rs3-tools -p rs3-launcher --features steam-controller-bundled
       tools/release/package.sh linux-x64 v<version> target/release <releases>/v<version>

   and the same for Windows (`docs/devenv.md`, "Release archives").
3. **Version `B`** is one higher. Raise `version` in `crates/rs3-tools/Cargo.toml` and `crates/rs3-launcher/Cargo.toml`, run
   `cargo update --workspace`, and do step 2 again with the new number.
4. **Sign `B`.** In `<releases>/v<B>`, with both archives in it, `sha256sum open-r63-* > SHA256SUMS`. Then
   `tools/release/sign-update.sh <main key file> <releases>/v<B>`. Do the whole run once more with a list that the spare
   key signed.

A program that was built without the keys of the rehearsal takes one in `OPEN_R63_TEST_KEY` (the 64 digits). It has to be set for
the launcher of `A`, and `B` gets it from there.

### Run it

Unpack `A` into a new folder with a space in its name. Start the server and the launcher from two terminals, with an empty data
folder of its own. On Linux:

    python3 tools/release/test-server.py <releases>
    RS3_DATA_DIR=<new folder> OPEN_R63_TEST_SERVER=8063 ./open-r63

On Windows, in PowerShell (the server needs Python; it can also run on another computer behind
`ssh -R 8063:127.0.0.1:8063`):

    python tools\release\test-server.py <releases>
    $env:RS3_DATA_DIR = "<new folder>"; $env:OPEN_R63_TEST_SERVER = "8063"; .\open-r63.exe

Set the game up in the launcher, or copy a data folder that has it set up. Turn the release check on. Then:

| | Do | It must |
|---|---|---|
| 1 | Open the launcher | Say on Home that `B` is out. |
| 2 | News, **Update now** | Show the download and Restarting, open `B`, and say "Open-R63 is updated to `B`". |
| 3 | Look into the folder | `open-r63-previous` is there, `open-r63-update` is gone, and a file of your own is still there. |
| 4 | Start a mission, save, quit | Work, with the profiles, keys and settings from before. |
| 5 | News, **Go back to `A`** | Open `A`, say "back at `A`", and not mention `B` on Home. |
| 6 | Start the launcher again | Still not mention `B`. News has **Use `B` again**. |
| 7 | Stop the server. **Use `B` again**, then **Go back** | Work without it. |
| 8 | While step 7 says that it puts the files in place or restarts: go to Profiles, and try QUIT, Ctrl+Q, B on a pad and the window's X | Stay open, and end by itself when the other version is open. |
| 9 | Start the server again, and press **Try again** on News (or F5). Then **Update now**, and **Cancel** during the download | Leave `A` as it was. |
| 10 | Update again, and end both launchers by force when it says Restarting | At the next start, or the one after it, open `A` or `B`, whole. Go back to `A` if it is `B`. |
| 11 | Start a game, then try to update and to go back | Say that a game runs, and change nothing. |
| 12 | Keep a copy of `updates.json` in `<releases>/v<B>`. Change one byte in it, then update | Say that the release is not signed. Put the copy back. |
| 13 | Move `v<B>` out of `<releases>`, start the launcher, and look at the main part of News | Not mention `B` there, and have no **Update now**: this is a release that was pulled. **Use `B` again** beside it stays, because that version is kept here. Move `v<B>` back. |
| 14 | As the README says it for a launcher that does not start: unpack the archive of `A` into a new folder, and start it there | Open `A`, with the same saves and settings. |
| 15 | Start with the desktop's or Steam's shortcut after an update | Open the new version. |

On Windows also: look at what Windows and the security software say at steps 2 and 5, and write it down with the
version of both. Do not turn anything off.

Steps 1, 2, 3, 5, 6, 7 and 14, a cut at every step of the swap, and a wrong key or list are also covered by the tests
(`cargo test -p rs3-launch update::` and `--test self_update`), with made-up programs.
