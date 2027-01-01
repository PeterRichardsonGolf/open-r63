//! `rs3`: package inspection, native-table extraction, the conformance gate, and running
//! game executables translated.

#[cfg(test)]
#[allow(dead_code)]
#[path = "../../rs3-launch/src/test_fs.rs"]
mod test_fs;
mod conformance;
mod features_cmd;
mod glibc_compat;
mod inspect;
mod natives_cmd;
mod oracle_cmd;
mod plan_cmd;
mod play_cmd;
mod run_cmd;
mod setup_cmd;
mod testrun_cmd;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{CommandFactory, Parser, Subcommand};
use rs3_launch::update::{self, Settled};

/// `rs3 --version`: the version and the commit it was built from (`unknown` outside git).
const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), " (", env!("RS3_GIT"), ")");

#[derive(Parser)]
#[command(name = "rs3", about = "Raven Shield 1.60 engine tools", version = VERSION)]
struct Cli {
    /// Without a command, `rs3` starts the launcher.
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
// Parsed once per run; the size of the largest variant (Play) does not matter.
#[allow(clippy::large_enum_variant)]
enum Command {
    /// Print a package's summary and, optionally, its tables and one export's properties.
    Inspect {
        file: PathBuf,
        #[arg(long)]
        names: bool,
        #[arg(long)]
        imports: bool,
        #[arg(long)]
        exports: bool,
        /// Export name whose leading property block to print.
        #[arg(long)]
        props: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Print `dll,class,function,index,rva` for every exported exec native.
    Natives {
        #[arg(required = true)]
        dlls: Vec<PathBuf>,
    },
    /// Print `dll function` for every function the hosted DLLs offer (see `tools/missing-imports.py`).
    #[command(hide = true)]
    HostExports,
    /// Parse every package under a directory; exit non-zero on any failure.
    Conformance {
        #[arg(long, default_value = "game")]
        game: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Normalise the game's own log (RavenShield.log / UCC.log) for comparison and commit.
    OracleLog { log: PathBuf },
    /// Play Raven Shield translated (R3: up to the main menu).
    Play {
        /// The game folder (default: the one `rs3 setup` found, else `./game`).
        #[arg(long)]
        game: Option<PathBuf>,
        /// Writable overlay (default: `RS3_OVERLAY_DIR`, else the player folder's `overlay/`,
        /// see `docs/devenv.md`; headless runs use `.run/overlay`).
        #[arg(long)]
        overlay: Option<PathBuf>,
        /// No window: an in-memory 640x480 window (diagnostics, tests).
        #[arg(long)]
        headless: bool,
        /// Stop after this many frames.
        #[arg(long)]
        frames: Option<u64>,
        /// Log every Direct3D 8 call to this file.
        #[arg(long)]
        d3d_trace: Option<PathBuf>,
        #[arg(long)]
        stats: bool,
        /// `wgpu` (default) or `null` (records draws, renders nothing).
        #[arg(long, default_value = "wgpu")]
        renderer: String,
        /// No sound (the game runs with `-nosound`).
        #[arg(long)]
        no_audio: bool,
        /// Host window size, e.g. `1600x1200` (default: 4:3 fitted to the screen). The game's
        /// own resolution is scaled into it.
        #[arg(long)]
        window: Option<String>,
        /// Also write the mixed audio to this WAV file (what you hear), for diagnosis.
        #[arg(long)]
        record_audio: Option<PathBuf>,
        /// Input script (see `rs3_launch::Script`): events by frame and named screenshots.
        #[arg(long)]
        script: Option<PathBuf>,
        /// Save the back buffer as `shot-<frame>.png` (in the overlay) after these frames.
        #[arg(long, value_delimiter = ',')]
        screenshot_after_frames: Vec<u64>,
        /// A pad: `auto` (use one if found), `on` (also say when none is), or `off`.
        /// Needs a build with `--features steam-controller`. Without the flag, `pad` in
        /// `settings.toml` counts (`auto` when it has none).
        #[arg(long)]
        pad: Option<String>,
        /// Which pad drives the game: auto (the one that is used), steam (a Steam Controller) or
        /// gamepad (any other). Without the flag, `pad_device` in the settings file counts.
        #[arg(long)]
        pad_device: Option<String>,
        /// Gyro aiming with a pad that has a gyro: `off`, `zoomed` or `always`. Without the flag,
        /// `gyro` in `settings.toml` counts (`off` when it has none).
        #[arg(long)]
        gyro: Option<String>,
        /// The game's own auto-aim level (0 off, 1 low, 2 medium, 3 high) while the pad aims.
        /// The player's own level in the game stays as it is.
        /// Without the flag, `aim_assist` in `settings.toml` counts (1 when it has none).
        #[arg(long)]
        aim_assist: Option<u8>,
        /// Wait for the display's refresh at each frame: `on` or `off` (uncapped; may tear).
        /// Without the flag, `vsync` in `settings.toml` counts (on when it has none).
        #[arg(long)]
        vsync: Option<String>,
        /// Run under `samply` (CPU profile, translated code named by guest address); the
        /// profile goes to the player folder's `profiles/`.
        #[arg(long)]
        cpu_profile: bool,
        /// Launch profile (mod layers, mod keyword, private overlay): see `rs3 mods list`.
        /// Exclusive with `--overlay`.
        #[arg(long)]
        profile: Option<String>,
        /// Start this single-player map (its package name, e.g. `Embassy`) from the main menu,
        /// without the menus: no planning screen, the plan's teams go in at once.
        #[arg(long)]
        map: Option<String>,
        /// The `--map` game type: a class name or `hunt`, `mission`, `hostage`, `lonewolf`,
        /// `practice`, `training` (default: the plan's own; Terrorist Hunt without one).
        #[arg(long, requires = "map")]
        game_type: Option<String>,
        /// The `--map` plan (`.pln`): a path, or a path under a tree's `Save/Plan` such as
        /// `"(Classic) Embassy/Terrorist Hunt/00_OBSERVE_MS.pln"` (default: the map's own plan; the
        /// last plan, `Backup/Backup.pln`, only when named). Another map's plan is refused.
        #[arg(long, requires = "map")]
        plan: Option<String>,
        /// Replay a recorded session folder (its `replay.json`, `input.txt`, `dt.txt`,
        /// `start-overlay/`): same layers, mod, start state, input and frame deltas. Use with
        /// `--headless --renderer null --no-audio` on a test machine. See `docs/devenv.md`.
        #[arg(long)]
        replay: Option<PathBuf>,
        /// Where `--replay` finds the layer folders by name (default: the player folder's `mods/`).
        #[arg(long)]
        layers_dir: Option<PathBuf>,
        /// With `--replay`: the overlay to start from, instead of the session's `start-overlay/`
        /// (a session recorded before replay recording has none; give a copy of the profile's
        /// overlay, e.g. `overlays/overhaul`).
        #[arg(long)]
        start_overlay: Option<PathBuf>,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// TEST RUN: play test lists in the game (a card says what to check; NumPad7
    /// pass, NumPad8 fail, NumPad9 note, NumPad5 skip, NumPad6 again, Delete back), or `lint` them.
    /// See `docs/devenv.md`.
    Testrun {
        /// List files (`test-runs/*.toml`), or `lint` followed by list files (none: every list).
        args: Vec<String>,
        /// Play every list in `test-runs/` that has a test not done.
        #[arg(long)]
        pending: bool,
        /// Launch profile for every list (default: the first list's own; lists of another
        /// profile are left pending).
        #[arg(long)]
        profile: Option<String>,
        /// Host window size, e.g. `1600x1200`.
        #[arg(long)]
        window: Option<String>,
        /// The game folder (default: the one `rs3 setup` remembered, else `./game`).
        #[arg(long)]
        game: Option<PathBuf>,
    },
    /// Print which of a mod pack's listed features the player used: seen, not seen or problem.
    /// See "Feature log" in `docs/devenv.md`.
    Features {
        /// Session names or folders, joined into one table (default: the newest session).
        sessions: Vec<String>,
        /// Everything as one JSON object, also the missing functions that were never called.
        #[arg(long)]
        json: bool,
    },
    /// Launch profiles (mod layers + mod keyword + private overlay).
    Mods {
        #[command(subcommand)]
        command: ModsCommand,
    },
    /// Read, list, check and write planning files (`.pln`); JSON in and out for scripts.
    Plan {
        #[command(subcommand)]
        command: plan_cmd::PlanCommand,
    },
    /// Maintain a profile's overlay (its private copies of the game's ini files).
    Overlay {
        #[command(subcommand)]
        command: OverlayCommand,
    },
    /// First-start setup: find the game folder (Steam's install unless `--game`), check it is
    /// the stock 1.60 game, make a mod profile for each mod found and remember what it found, so
    /// `rs3 play` needs no `--game`. Never writes in the game folder.
    #[command(args_conflicts_with_subcommands = true)]
    Setup {
        #[command(subcommand)]
        command: Option<SetupCommand>,
        /// The game folder (default: the one the last setup used, else Steam's install).
        #[arg(long)]
        game: Option<PathBuf>,
        /// Answer yes to every question (nothing is read from the keyboard).
        #[arg(long)]
        yes: bool,
    },
    /// Run a game executable translated (R2: UCC.exe). RavenShield.exe is refused (SteamStub).
    Run {
        #[arg(long, default_value = "game")]
        game: PathBuf,
        /// Writable overlay that receives every guest write (default: `RS3_OVERLAY_DIR`, else
        /// `.run/overlay`). Refused if it is inside the game directory.
        #[arg(long)]
        overlay: Option<PathBuf>,
        /// Print telemetry (blocks, OS calls, VFS opens, heap, threads, SEH) to stderr.
        #[arg(long)]
        stats: bool,
        exe: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

#[derive(Subcommand)]
enum SetupCommand {
    /// Print the stock list (`data/stock-1.60.csv`) of a stock game folder: every file's path,
    /// size and header facts. Reads the folder only.
    Stocklist {
        #[arg(long, default_value = "game")]
        game: PathBuf,
    },
}

#[derive(Subcommand)]
enum OverlayCommand {
    /// Merge the profile's layer `RavenShield.ini` with the changes in the overlay's copy. Shows
    /// the diff and writes nothing, unless `--apply` (which saves the old file beside it first).
    ReseedIni {
        /// The launch profile (see `rs3 mods list`).
        #[arg(long)]
        profile: String,
        /// The game folder (default: the one `rs3 setup` remembered, else `./game`).
        #[arg(long)]
        game: Option<PathBuf>,
        /// Merge into this overlay instead of the profile's own (a headless run's, say).
        #[arg(long)]
        overlay: Option<PathBuf>,
        /// Write the merged file (the old one is kept as `RavenShield.ini.bak-<time>`).
        #[arg(long)]
        apply: bool,
    },
}

#[derive(Subcommand)]
enum ModsCommand {
    /// Print each profile with its layers and mod keyword.
    List,
    /// Add the smart-target layer (orders at any point under the crosshair) to a profile. The
    /// package is the compiled `SmartTarget.u` (see `mods-src/smart-target/build.sh`).
    SmartTarget {
        /// The profile to add the layer to (`vanilla` needs `--as`).
        profile: String,
        /// The compiled `SmartTarget.u`.
        package: PathBuf,
        /// Save the result as this new profile instead of changing `profile`.
        #[arg(long = "as")]
        as_name: Option<String>,
    },
    /// Add the ECT squad-AI patch layer (`ECTFixAI`, fixes for ladder and door stalls) to a
    /// profile whose mod is Elite Counter-Terror's Supply Drops build. The package is the
    /// compiled `ECTFix.u` (see `mods-src/ect-fix/build.sh`).
    EctFix {
        /// The profile to add the layer to (`vanilla` needs `--as`).
        profile: String,
        /// The compiled `ECTFix.u`.
        package: PathBuf,
        /// Save the result as this new profile instead of changing `profile`.
        #[arg(long = "as")]
        as_name: Option<String>,
    },
    /// Copy a Community Edition pack (and optionally ECT) into mod layers and write one
    /// launch profile per mod. Your profiles stay as they are: a mod that you have with other
    /// files gets a second profile, such as `zombies (pack)`.
    Import {
        /// The extracted pack folder.
        pack: PathBuf,
        /// The extracted ECT folder (has `StandaloneFiles/VanillaVersion`).
        #[arg(long)]
        ect: Option<PathBuf>,
        /// The game folder, to leave out files the game already has (default: the one
        /// `rs3 setup` remembered, else `./game`).
        #[arg(long)]
        game: Option<PathBuf>,
        /// Put the pack's copy of a mod in the place of yours when the files differ. Yours is kept
        /// under Removed profiles for 30 days, and its plans and key binds go into the new one. Its
        /// campaign saves stay with the removed copy and are deleted with it.
        #[arg(long)]
        replace: bool,
    },
}

/// Starts the launcher, which is beside `rs3` in the download. Where it is not, prints the help,
/// as for a wrong command.
fn start_launcher() -> ExitCode {
    let file = update::program(update::LAUNCHER);
    let launcher = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join(file)))
        .filter(|p| p.is_file());
    let Some(launcher) = launcher else {
        eprintln!("{}", Cli::command().render_help());
        return ExitCode::from(2);
    };
    match std::process::Command::new(&launcher).spawn() {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("rs3: {}: {e}", launcher.display());
            ExitCode::FAILURE
        }
    }
}

/// Finishes or undoes an update of the launcher that was cut short: the launcher may be the file that is
/// missing, and then this is the program that can bring it back. `false`: files are missing or mixed.
fn after_an_update() -> bool {
    let exe = std::env::current_exe().ok();
    let Some(folder) = exe.as_deref().and_then(Path::parent) else {
        return true;
    };
    match update::settle(folder, env!("CARGO_PKG_VERSION"), false) {
        Settled::Nothing | Settled::New { .. } => {}
        Settled::Undone { to, .. } => {
            eprintln!("rs3: the update to {to} was cut short, so the version before is back");
        }
        Settled::NotBack(why) => {
            eprintln!(
                "rs3: an update was cut short, and files are missing or mixed, so nothing was started. {why} Try \
                 again: each start puts the files back if it can. If that does not help, unpack the whole release \
                 again into a new folder and start that one."
            );
            return false;
        }
        Settled::ByHand(why) => eprintln!("rs3: {why}"),
    }
    true
}

fn host_exports() -> Result<ExitCode, Box<dyn std::error::Error>> {
    for (dll, name) in rs3_launch::host_exports()? {
        println!("{dll} {name}");
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    // Before anything else allocates or loads a library.
    rs3_launch::backend::hold_guest_memory();
    let command = Cli::parse().command;
    if matches!(command, None | Some(Command::Play { .. } | Command::Setup { .. }))
        && !after_an_update()
        && command.is_some()
    {
        return ExitCode::FAILURE;
    }
    let Some(command) = command else {
        return start_launcher();
    };
    #[cfg(feature = "steam-controller")]
    // SAFETY: no thread has been started yet, so none reads the environment now.
    unsafe {
        std::env::set_var(rs3_pad::sdl::ALLOW_STEAM_COPY, "1");
    }
    let in_data_dir = matches!(
        command,
        Command::Play { .. }
            | Command::Testrun { .. }
            | Command::Features { .. }
            | Command::Mods { .. }
            | Command::Overlay { .. }
            | Command::Setup { command: None, .. }
    );
    if in_data_dir && let Some(absent) = rs3_launch::devenv::absent_data_dir() {
        eprintln!("rs3: {absent}");
        return ExitCode::FAILURE;
    }
    // The lock and the run's files go there before anything else is known.
    if in_data_dir
        && let Err(e) = rs3_launch::setup::run::guard_data_place(&rs3_launch::devenv::data_dir())
    {
        eprintln!("rs3: {e}");
        return ExitCode::FAILURE;
    }
    let result = match command {
        Command::Plan { command } => return plan_cmd::run(command),
        Command::Inspect {
            file,
            names,
            imports,
            exports,
            props,
            json,
        } => inspect::run(
            &file,
            inspect::Options {
                names,
                imports,
                exports,
                props,
                json,
            },
        ),
        Command::Natives { dlls } => natives_cmd::run(&dlls),
        Command::HostExports => host_exports(),
        Command::Conformance { game, json } => conformance::run(&game, json),
        Command::OracleLog { log } => oracle_cmd::run(&log),
        Command::Play {
            game,
            overlay,
            headless,
            frames,
            d3d_trace,
            stats,
            renderer,
            no_audio,
            window,
            record_audio,
            script,
            screenshot_after_frames,
            pad,
            pad_device,
            gyro,
            aim_assist,
            vsync,
            cpu_profile,
            profile,
            map,
            game_type,
            plan,
            replay,
            layers_dir,
            start_overlay,
            args,
        } => play_cmd::run(play_cmd::Options {
            cpu_profile,
            profile,
            map,
            game_type,
            plan,
            replay,
            layers_dir,
            start_overlay,
            no_audio,
            window,
            record_audio,
            pad,
            pad_device,
            gyro,
            aim_assist,
            vsync,
            script,
            game,
            overlay,
            headless,
            frames,
            d3d_trace,
            stats,
            renderer,
            screenshot_after_frames,
            args,
            test_run: None,
        })
        .map_err(Into::into),
        Command::Testrun { args, pending, profile, window, game } => {
            testrun_cmd::run(testrun_cmd::Options { args, pending, profile, window, game }).map_err(Into::into)
        }
        Command::Features { sessions, json } => features_cmd::run(&sessions, json).map_err(Into::into),
        Command::Mods { command: ModsCommand::List } => play_cmd::mods_list().map_err(Into::into),
        Command::Mods { command: ModsCommand::EctFix { profile, package, as_name } } => {
            play_cmd::mods_ect_fix(&profile, &package, as_name.as_deref()).map_err(Into::into)
        }
        Command::Mods { command: ModsCommand::SmartTarget { profile, package, as_name } } => {
            play_cmd::mods_smart_target(&profile, &package, as_name.as_deref()).map_err(Into::into)
        }
        Command::Mods { command: ModsCommand::Import { pack, ect, game, replace } } => {
            play_cmd::mods_import(&pack, game.as_deref(), ect.as_deref(), replace).map_err(Into::into)
        }
        Command::Overlay {
            command: OverlayCommand::ReseedIni { profile, game, overlay, apply },
        } => play_cmd::reseed_ini(&profile, game.as_deref(), overlay.as_deref(), apply).map_err(Into::into),
        Command::Setup { command: None, game, yes } => setup_cmd::run(game, yes).map_err(Into::into),
        Command::Setup { command: Some(SetupCommand::Stocklist { game }), .. } => {
            match rs3_launch::setup::stocklist::StockList::generate_noting(&game) {
                Ok((csv, unparsed)) => {
                    print!("{csv}");
                    for p in &unparsed {
                        eprintln!("warning: {p} starts like an Unreal package but does not parse; listed as other");
                    }
                    if !unparsed.is_empty() {
                        eprintln!("{} files listed as other although they start like a package", unparsed.len());
                    }
                    Ok(ExitCode::SUCCESS)
                }
                Err(e) => Err(e.into()),
            }
        }
        Command::Run {
            game,
            overlay,
            stats,
            exe,
            args,
        } => run_cmd::run(run_cmd::Options {
            game,
            overlay,
            stats,
            exe,
            args,
        })
        .map_err(Into::into),
    };
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("rs3: {e}");
            ExitCode::FAILURE
        }
    }
}
