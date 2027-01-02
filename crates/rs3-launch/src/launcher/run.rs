//! Starts `rs3 play` as its own process, waits for it and tells how it ended.
//!
//! A windowed `rs3 play` writes `<data>/last-run.json` ([`LastRun`]) as the last thing it does, and
//! takes the one before away when it starts: after a crash that writes nothing there is none.
//! The launcher gives each run a name of its own (`RS3_RUN_ID`), which the file repeats, so a file
//! another run left is never taken for this one's.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::PlayOutcome;

/// The exit code of an `rs3 play` that found another game running (and did nothing).
pub const ALREADY_RUNNING_EXIT: u8 = 75;

/// The environment variable that names the run.
const RUN_ID: &str = "RS3_RUN_ID";

/// The game to start.
#[derive(Debug, Clone)]
pub struct PlayRequest {
    /// The `rs3` program.
    pub rs3: PathBuf,
    pub profile: String,
    pub game_dir: PathBuf,
}

/// How a game ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    Quit,
    /// The game asked to be started again (a mod's Save & Restart).
    Restart,
    AlreadyRunning,
    Crashed {
        /// The session's `crash.txt`, when there is one.
        report: Option<PathBuf>,
        /// The session's folder, also when the game died without a report.
        session: Option<PathBuf>,
        reached_menu: bool,
    },
    /// The graphics card was lost in play: what the player is told.
    GraphicsLost(String),
    /// The game never started (no such profile, the program missing...): why, for the player.
    CouldNotStart(String),
}

/// `<data>/last-run.json`: how the last windowed `rs3 play` ended.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastRun {
    /// The name the launcher gave the run; none when the game was started from a terminal.
    run: Option<String>,
    pub profile: Option<String>,
    pub ok: bool,
    pub restart: bool,
    pub reached_menu: bool,
    /// The session's `crash.txt`.
    pub report: Option<PathBuf>,
    /// Why the game never started, as `rs3 play` prints it.
    pub error: Option<String>,
    /// What ran the game's code, `native` or `jit`, and why not natively when that was wanted.
    pub exec: Option<String>,
    pub exec_reason: Option<String>,
    /// Why the game had to stop, for the player, when the graphics card was lost in play.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphics_lost: Option<String>,
    /// The game was started: a failure from here on is a crash.
    #[serde(skip)]
    started: bool,
}

impl LastRun {
    /// This process's run, not ended well until [`Self::record`] says so.
    pub fn begin(profile: Option<&str>) -> Self {
        Self {
            run: std::env::var(RUN_ID).ok(),
            profile: profile.map(str::to_string),
            ..Self::default()
        }
    }

    /// Call right before the game starts.
    pub fn game_started(&mut self) {
        self.started = true;
    }

    /// Takes over the command's result: the error of a run whose game never started.
    pub fn finish<T>(&mut self, result: &Result<T, String>) {
        if !self.started {
            self.error = result.as_ref().err().cloned();
        }
    }

    /// Takes over how the game ended.
    pub fn record(&mut self, out: &PlayOutcome) {
        self.ran_by(out.exec, out.exec_reason.as_deref());
        self.ok = out.exit.is_ok();
        self.restart = out.restart;
        self.reached_menu = out.reached_menu;
        self.report = out.crash.clone();
        // Without a graphics device the game never got to run: that is a failed start.
        match &out.gpu_trouble {
            Some(t) if t.lost => self.graphics_lost = Some(t.text.clone()),
            Some(t) => self.error = Some(t.text.clone()),
            None => {}
        }
    }

    fn ran_by(&mut self, exec: &str, reason: Option<&str>) {
        self.exec = Some(exec.to_owned());
        self.exec_reason = reason.map(str::to_owned);
    }

    /// Where it lives in the data folder.
    pub fn path(data: &Path) -> PathBuf {
        data.join("last-run.json")
    }

    /// Writes it whole: a reader sees the old file or the new one.
    pub fn write(&self, data: &Path) -> io::Result<()> {
        let text = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        crate::setup::copy::write_whole(&Self::path(data), &text)
    }

    /// Takes away what the last run wrote.
    pub fn forget(data: &Path) -> io::Result<()> {
        match std::fs::remove_file(Self::path(data)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// What the last run wrote.
    pub fn read(data: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(Self::path(data)).ok()?).ok()
    }

    /// What the run named `run` wrote, if it did.
    fn of_run(data: &Path, run: &str) -> Option<Self> {
        Self::read(data).filter(|l| l.run.as_deref() == Some(run))
    }
}

/// The file in a profile's overlay whose modified time says when the profile was last played. It
/// moves with the overlay when the profile is renamed, removed or restored.
const PLAYED: &str = ".last-played";

/// Notes that the profile with this overlay is being played now. A note that cannot be written
/// only leaves the old one.
pub fn note_played(overlay: &Path) {
    let _ = std::fs::create_dir_all(overlay)
        .and_then(|()| std::fs::write(overlay.join(PLAYED), "The profile was last played then.\n"));
}

/// When the profile with this overlay was last played, if it was.
pub fn last_played(overlay: &Path) -> Option<SystemTime> {
    overlay.join(PLAYED).metadata().ok()?.modified().ok()
}

/// Runs the game and waits until it has ended.
pub fn play(req: &PlayRequest) -> Ended {
    run_child(play_command(req), &crate::devenv::data_dir())
}

fn play_command(req: &PlayRequest) -> Command {
    let mut cmd = Command::new(&req.rs3);
    cmd.args(["play", "--profile", &req.profile, "--game"])
        .arg(&req.game_dir);
    cmd
}

/// Runs `cmd`, an `rs3 play` on the data folder `data`.
fn run_child(mut cmd: Command, data: &Path) -> Ended {
    let started = SystemTime::now();
    let nanos = started
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let run = format!("{}-{nanos}", std::process::id());
    cmd.env(RUN_ID, &run).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Ended::CouldNotStart(why_not_started(Path::new(cmd.get_program()), &e)),
    };
    let status = child.wait();
    let session = || session_of(data, child.id(), started);
    if let Some(last) = LastRun::of_run(data, &run) {
        return match last {
            LastRun {
                error: Some(why), ..
            } => Ended::CouldNotStart(why),
            LastRun {
                graphics_lost: Some(why),
                ..
            } => Ended::GraphicsLost(why),
            LastRun {
                ok: false,
                report,
                reached_menu,
                ..
            } => Ended::Crashed {
                session: report
                    .as_ref()
                    .and_then(|r| r.parent())
                    // A bare name has none.
                    .filter(|p| p.file_name().is_some() && p.is_dir())
                    .map(Path::to_path_buf)
                    .or_else(session),
                report: report.filter(|r| r.is_file()),
                reached_menu,
            },
            LastRun { restart: true, .. } => Ended::Restart,
            _ => Ended::Quit,
        };
    }
    match status {
        Ok(s) if s.code() == Some(ALREADY_RUNNING_EXIT.into()) => Ended::AlreadyRunning,
        // `rs3 play` succeeds only at its very end: it quit, but the file could not be written.
        Ok(s) if s.success() => Ended::Quit,
        _ => {
            let session = session();
            Ended::Crashed {
                report: session
                    .as_ref()
                    .map(|s| s.join("crash.txt"))
                    .filter(|r| r.is_file()),
                reached_menu: session.as_ref().is_some_and(|s| reached_menu(s)),
                session,
            }
        }
    }
}

fn why_not_started(rs3: &Path, e: &io::Error) -> String {
    let rs3 = rs3.display();
    match e.kind() {
        io::ErrorKind::NotFound => {
            format!(
                "The program that runs the game is missing: {rs3}. Unpack the whole download again."
            )
        }
        io::ErrorKind::PermissionDenied => {
            format!("The system does not allow the program that runs the game to start: {rs3}.")
        }
        _ => format!("The program that runs the game did not start: {rs3} ({e})."),
    }
}

/// The newest session folder (`<yyyymmdd-hhmmss>-<pid>`, `.2` after it or not) that process `pid`,
/// started at `started`, made.
fn session_of(data: &Path, pid: u32, started: SystemTime) -> Option<PathBuf> {
    let first = crate::devenv::stamp(started);
    let all = std::fs::read_dir(data.join("sessions")).ok()?.flatten();
    let theirs = all.filter_map(|e| {
        let name = e.file_name().into_string().ok()?;
        let (stamp, owner, n) = super::report::of_name(&name)?;
        let folder = e.file_type().is_ok_and(|t| t.is_dir());
        (folder && owner == pid && stamp >= first.as_str()).then(|| ((stamp.to_string(), n), e.path()))
    });
    theirs.max().map(|(_, path)| path)
}

/// Whether the session has the `reached_menu` event. Its last line may be cut short.
fn reached_menu(session: &Path) -> bool {
    std::fs::read(session.join("events.jsonl")).is_ok_and(|b| {
        b.split(|&c| c == b'\n')
            .filter_map(|l| serde_json::from_slice::<serde_json::Value>(l).ok())
            .any(|e| e["kind"] == "reached_menu")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAND_IN: &str = "RS3_TEST_STAND_IN";
    const DATA: &str = "RS3_TEST_DATA";

    /// Not a test by itself: the child program of the tests below. It ends the way `STAND_IN`
    /// says, on the data folder `DATA`.
    #[test]
    fn stand_in_game() {
        let Ok(how) = std::env::var(STAND_IN) else {
            return;
        };
        let data = PathBuf::from(std::env::var_os(DATA).unwrap());
        // A session as `rs3 play` leaves it.
        let session = |menu: bool, crash: bool| {
            let s = crate::devenv::Session::create(&data, 20);
            s.event("start", serde_json::json!({}));
            if menu {
                s.event("reached_menu", serde_json::json!({"frame": 9}));
            }
            if crash {
                s.write_atomic("crash.txt", b"the report");
            }
            s.path("crash.txt")
        };
        let mut last = LastRun::begin(Some("overhaul"));
        match how.as_str() {
            "quit" => {
                last.ok = true;
                last.reached_menu = true;
                last.write(&data).unwrap();
            }
            "restart" => {
                last.ok = true;
                last.restart = true;
                last.write(&data).unwrap();
            }
            "error" => {
                last.game_started();
                last.reached_menu = true;
                last.report = Some(session(true, true));
                last.finish(&Err::<(), _>("it failed".into()));
                last.write(&data).unwrap();
                std::process::exit(1);
            }
            how if how.starts_with("error-and-names ") => {
                last.game_started();
                session(true, false);
                last.report = how.split_once(' ').map(|(_, report)| report.into());
                last.finish(&Err::<(), _>("it failed".into()));
                last.write(&data).unwrap();
                std::process::exit(1);
            }
            "error-before-a-session" => {
                last.write(&data).unwrap();
                std::process::exit(1);
            }
            "graphics-lost" => {
                last.game_started();
                last.reached_menu = true;
                last.graphics_lost = Some("the card is gone".into());
                last.finish(&Err::<(), _>("it failed".into()));
                last.write(&data).unwrap();
                std::process::exit(1);
            }
            "never-started" => {
                last.finish(&Err::<(), _>("the reason".into()));
                last.write(&data).unwrap();
                std::process::exit(1);
            }
            "error-after-asking-for-a-restart" => {
                last.restart = true;
                last.write(&data).unwrap();
                std::process::exit(1);
            }
            "exit-code-of-a-refusal-but-it-ran" => {
                last.ok = true;
                last.write(&data).unwrap();
                std::process::exit(ALREADY_RUNNING_EXIT.into());
            }
            "refused" => std::process::exit(ALREADY_RUNNING_EXIT.into()),
            "killed" => std::process::abort(),
            "killed-in-play" => {
                session(true, false);
                std::process::abort();
            }
            "killed-after-the-report" => {
                session(false, true);
                std::process::abort();
            }
            "quit-but-nothing-written" => {}
            other => panic!("{other}"),
        }
        std::process::exit(0);
    }

    /// The second session of one process in one second has a number behind it.
    #[test]
    fn the_session_of_a_process_with_a_number_behind_it() {
        let d = tempfile::tempdir().unwrap();
        let sessions = d.path().join("sessions");
        let started = SystemTime::now();
        let stamp = crate::devenv::stamp(started);
        let make = |name: String| {
            std::fs::create_dir_all(sessions.join(&name)).unwrap();
            sessions.join(name)
        };
        make(format!("{stamp}-47110"));
        make(format!("{stamp}-9.4711"));
        make("20200101-000000-4711.2".into());
        make("notes-4711".into());
        make(format!("{stamp}-4711.bak"));
        make(format!("{stamp}-x-4711"));
        std::fs::write(sessions.join(format!("{stamp}-4711.3")), "no folder").unwrap();
        assert_eq!(session_of(d.path(), 4711, started), None);
        let first = make(format!("{stamp}-4711"));
        assert_eq!(session_of(d.path(), 4711, started), Some(first));
        let second = make(format!("{stamp}-4711.2"));
        assert_eq!(session_of(d.path(), 4711, started), Some(second));
        make(format!("{stamp}-4711.9"));
        let tenth = make(format!("{stamp}-4711.10"));
        assert_eq!(session_of(d.path(), 4711, started), Some(tenth));
    }

    #[test]
    fn a_report_that_is_named_without_its_folder() {
        let d = tempfile::tempdir().unwrap();
        for report in ["crash.txt", "./crash.txt", "/crash.txt", "/not/there/crash.txt"] {
            let how = format!("error-and-names {report}");
            let Ended::Crashed { session: Some(s), report: None, .. } = stand_in(&how, d.path()) else {
                panic!("a crash with its session")
            };
            assert_eq!(s.parent(), Some(&*d.path().join("sessions")), "{report}");
        }
    }

    fn stand_in(how: &str, data: &Path) -> Ended {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "launcher::run::tests::stand_in_game",
            "--nocapture",
        ])
        .env(STAND_IN, how)
        .env(DATA, data);
        run_child(cmd, data)
    }

    fn crashed(report: Option<PathBuf>, reached_menu: bool) -> Ended {
        Ended::Crashed {
            report,
            session: None,
            reached_menu,
        }
    }

    #[test]
    fn a_game_that_quits() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(stand_in("quit", d.path()), Ended::Quit);
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(d.path().join("last-run.json")).unwrap())
                .unwrap();
        assert_eq!(json["profile"], "overhaul");
        assert_eq!(
            (&json["ok"], &json["restart"], &json["reached_menu"]),
            (&true.into(), &false.into(), &true.into())
        );
        assert!(json["report"].is_null());
        assert_eq!(
            std::fs::read_dir(d.path()).unwrap().count(),
            1,
            "no temporary file left"
        );
    }

    #[test]
    fn an_error_exit_with_a_report() {
        let d = tempfile::tempdir().unwrap();
        let Ended::Crashed {
            report: Some(report),
            session: Some(session),
            reached_menu: true,
        } = stand_in("error", d.path())
        else {
            panic!("a crash with a report, after the menu")
        };
        assert_eq!(std::fs::read(&report).unwrap(), b"the report");
        assert_eq!(report.parent(), Some(&*session));
        assert_eq!(
            stand_in("error-before-a-session", d.path()),
            crashed(None, false),
            "not the earlier run's report"
        );
    }

    #[test]
    fn a_killed_game_is_a_crash() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(stand_in("killed", d.path()), crashed(None, false));
        let Ended::Crashed {
            report: None,
            session: Some(session),
            reached_menu: true,
        } = stand_in("killed-in-play", d.path())
        else {
            panic!("its session says the menu came up")
        };
        assert!(session.join("events.jsonl").is_file() && session.starts_with(d.path().join("sessions")));
        let Ended::Crashed {
            report: Some(report),
            session: Some(_),
            reached_menu: false,
        } = stand_in("killed-after-the-report", d.path())
        else {
            panic!("the report this run's session left")
        };
        assert_eq!(std::fs::read(report).unwrap(), b"the report");
        assert_eq!(
            stand_in("killed", d.path()),
            crashed(None, false),
            "the sessions before it are not its own"
        );
    }

    #[test]
    fn a_restart_the_game_asked_for() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(stand_in("restart", d.path()), Ended::Restart);
        assert_eq!(
            stand_in("error-after-asking-for-a-restart", d.path()),
            crashed(None, false)
        );
    }

    #[test]
    fn a_last_run_from_before_the_backend_was_noted_still_reads() {
        let old = r#"{"run":"a","profile":null,"ok":true,"restart":false,"reached_menu":true,"report":null,"error":null}"#;
        let last: LastRun = serde_json::from_str(old).unwrap();
        assert!(last.ok && last.exec.is_none() && last.exec_reason.is_none());
        let d = tempfile::tempdir().unwrap();
        let mut now = LastRun::begin(None);
        now.ran_by("jit", Some("no room"));
        now.write(d.path()).unwrap();
        let back: LastRun = serde_json::from_slice(&std::fs::read(LastRun::path(d.path())).unwrap()).unwrap();
        assert_eq!((back.exec.as_deref(), back.exec_reason.as_deref()), (Some("jit"), Some("no room")));
    }

    #[test]
    fn an_old_last_run_is_not_read_as_this_runs() {
        let d = tempfile::tempdir().unwrap();
        let old = [
            LastRun {
                ok: true,
                restart: true,
                ..LastRun::default()
            },
            LastRun {
                run: Some("another".into()),
                ok: true,
                restart: true,
                ..LastRun::default()
            },
        ];
        for old in old {
            std::fs::write(LastRun::path(d.path()), serde_json::to_vec(&old).unwrap()).unwrap();
            assert_eq!(
                stand_in("killed", d.path()),
                crashed(None, false),
                "{old:?}"
            );
            assert_eq!(
                stand_in("refused", d.path()),
                Ended::AlreadyRunning,
                "{old:?}"
            );
            assert_eq!(
                stand_in("quit-but-nothing-written", d.path()),
                Ended::Quit,
                "{old:?}"
            );
        }
    }

    #[test]
    fn a_run_that_fails_before_the_game_starts() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(
            stand_in("never-started", d.path()),
            Ended::CouldNotStart("the reason".into())
        );
    }

    #[test]
    fn a_graphics_card_lost_in_play() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(
            stand_in("graphics-lost", d.path()),
            Ended::GraphicsLost("the card is gone".into())
        );
    }

    #[test]
    fn an_error_is_kept_only_when_the_game_never_started() {
        let failed: Result<(), String> = Err("the reason".into());
        let mut never = LastRun::default();
        never.finish(&failed);
        assert_eq!(never.error.as_deref(), Some("the reason"));
        let mut played = LastRun::default();
        played.game_started();
        played.finish(&failed);
        assert_eq!(
            played.error, None,
            "a game that started and failed is a crash"
        );
    }

    #[test]
    fn a_refused_second_start() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(stand_in("refused", d.path()), Ended::AlreadyRunning);
        assert_eq!(
            stand_in("exit-code-of-a-refusal-but-it-ran", d.path()),
            Ended::Quit
        );
    }

    #[test]
    fn a_program_that_is_not_there() {
        let d = tempfile::tempdir().unwrap();
        let rs3 = d.path().join("rs3");
        let Ended::CouldNotStart(why) = run_child(Command::new(&rs3), d.path()) else {
            panic!("it cannot start")
        };
        assert!(
            why.contains("missing") && why.contains(&*rs3.to_string_lossy()),
            "{why}"
        );
        assert!(!why.contains("os error"), "{why}");
    }

    #[test]
    fn the_command_is_a_windowed_play_of_the_profile() {
        let cmd = play_command(&PlayRequest {
            rs3: "bin/rs3".into(),
            profile: "overhaul".into(),
            game_dir: "my game".into(),
        });
        assert_eq!(cmd.get_program(), "bin/rs3");
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            ["play", "--profile", "overhaul", "--game", "my game"]
        );
    }

    #[test]
    fn a_folder_that_cannot_be_written_is_an_error_and_leaves_no_half_file() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(LastRun::path(d.path())).unwrap();
        assert!(LastRun::default().write(d.path()).is_err());
        assert_eq!(
            std::fs::read_dir(d.path()).unwrap().count(),
            1,
            "no temporary file left"
        );
    }

    #[test]
    fn playing_a_profile_is_noted_in_its_overlay() {
        let d = tempfile::tempdir().unwrap();
        let overlay = d.path().join("overlays/Zombies");
        assert_eq!(last_played(&overlay), None);
        note_played(&overlay);
        let played = last_played(&overlay).expect("a time");
        let ago = SystemTime::now().duration_since(played);
        assert!(ago.map_or(true, |a| a.as_secs() < 60));
    }
}
