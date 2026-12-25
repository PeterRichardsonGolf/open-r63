# Contributing to Open-R63

Thank you for helping. Bug reports, fixes, features, tests and docs are all welcome. Online play is the biggest open area: see [Online play: help wanted](docs/online-help-wanted.md). We also have no Mac, so macOS testers and developers are very welcome.

Questions and ideas go to GitHub Discussions. Bugs and feature requests go to Issues, through the forms. Everyone follows the [Code of Conduct](CODE_OF_CONDUCT.md).

## Hard rules

These keep the project legal and open. A pull request that breaks one is closed, however good the code.

- **No game or mod files.** Never commit anything from the game, its DLC or a mod: packages, DLLs, maps, textures, sounds, ini files. The folders that hold them (`game/`, `dlc/`, `mods/`, `reference/`) are git-ignored. Test fixtures are synthetic bytes you write yourself.
- **Test fixtures are synthetic.** Build fixture bytes by hand; never cut them from game files.
- **1.60 is the version that counts.** When another source disagrees with the 1.60 DLLs, headers or bytecode, follow 1.60.
- **No hashes of game or mod bytes.** Name things by facts instead: names, addresses, lengths, counts.
- **No decompiled or non-public code.** Never paste decompiler or disassembler output, game script, or source that you may not redistribute.
- **Reimplement what you learn; never copy it.** This applies to open-source references too, unless their licence allows it and you credit them in the source and in [CREDITS.md](CREDITS.md).
- **Tests come with changes.** A fix comes with a test that fails without it. Game behaviour is tested with scripted headless runs (`rs3 play --headless --script ...`), not by hand only.
- **Keep personal data out.** Logs and crash reports can hold your home folder path or user name. Remove them before you paste a log into an issue, a commit or a test.

## Licence of contributions

The project is GPL-3.0-or-later. Your contribution comes in under the same licence (inbound = outbound). There is no contributor licence agreement and no sign-off line.

## Setup

- Rust 1.96 or newer; the project builds, tests and lints with 1.100.
- Build with `cargo build --release`. See the [README](README.md) for the system libraries.
- Lint with `cargo clippy -- -D warnings`. Pull requests must pass it. Run clippy from the same 1.96+ toolchain: an older `cargo-clippy` on `PATH` cannot build Cranelift.
- Some tools also use `i686-w64-mingw32-gcc`, `wine` (as a test oracle) and `dotnet`/`mono` (UELib cross-checks).

### Tests and your own game files

Many tests read the game's own files, so they need your own install of *Rainbow Six 3 Gold* 1.60 (build 412).

- `RS3_GAME_DIR` points the game tests at your install (default `./game`).
- `RS3_DLC_DIR` points them at the Iron Wrath files (default `./dlc/iron-wrath`).
- `RS3_SKIP_GAME_TESTS=1` skips every test that needs game files. CI runs this way.
- `RS3_REQUIRE_GAME=1` makes a game test fail, and say what is missing, where it would be skipped. Tests that skip on their own, without `common::skipped`, do not know it yet.
- `RS3_SKIP_GPU_TESTS=1` skips the tests that need a GPU.

The simplest setup is a `game` link in the repository folder that points at your install. The game folder is only read, never written.

`docs/devenv.md` explains where each run writes its logs, crash reports and recorded input, and how to replay a session.

## Our script mods (`mods-src/`)

`mods-src/smart-target` and `mods-src/ect-fix` are our own UnrealScript. Their compiled packages are committed under `data/prebuilt/` and built into the program, so players need no compile environment (see the README). After changing one, raise `VERSION` in `crates/rs3-launch/src/builtin_layers.rs`, or players keep the older layer.

Changing these mods needs an UnrealScript compile environment for Raven Shield 1.60 (see each folder's `build.sh`). You do not need one to contribute: send the `.uc` change, and a maintainer rebuilds the package on merge, in the same commit as the source change. Your pull request's package check fails until then; that is expected. The package check (`tools/prebuilt-digest.py --check`) covers each mod's classes, SmartTarget's textures and `SmartTarget.int`, and ECTFix's stubs, and it checks that `data/prebuilt/SmartTarget.int` matches the source copy and that each committed package's bytes match the ones recorded when it was built.

## Pull requests

- One topic per pull request. Say what changed, why, and how you tested it.
- Keep player-facing features usable with both mouse and keyboard and a gamepad.
- `docs/roadmap.md` is the plan of record. Check it before starting something big, and open a Discussion for large changes.

## AI-assisted contributions

AI-assisted contributions are welcome under the same rules. You are responsible for what you submit: read it, test it, and check it against the hard rules above.
