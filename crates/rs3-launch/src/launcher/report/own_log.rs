//! `RavenShield.log`, which the game writes itself into the overlay of the profile that is played. The
//! session gets a copy of it at the end of a run; a game that dies without a word leaves only this one.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::{MANY, began, runs, spelled};

pub(super) const NAME: &str = "RavenShield.log";
const NOT_CERTAIN: &str = "it is not certain that this run wrote it";
/// The session's files are written about once a second.
const A_MOMENT: Duration = Duration::from_secs(3);
/// While a map loads the session's files stand still, but the game goes on with its log.
const LOADING: Duration = Duration::from_secs(120);

/// When a run was there: the start, the last sign of it in its session, and whether it came to an end
/// that this program saw.
struct Span {
    start: SystemTime,
    last: SystemTime,
    ended: bool,
}

impl Span {
    fn of(name: &str, session: &Path) -> Option<Self> {
        let start = began(name)?;
        let files = std::fs::read_dir(session).ok()?.flatten().filter_map(|e| e.metadata().ok());
        let last = files.filter(|m| m.is_file()).filter_map(|m| m.modified().ok()).fold(start, SystemTime::max);
        Some(Self { start, last, ended: session.join("game-log.txt").is_file() })
    }
}

enum Whose {
    Ours,
    Another,
    NotCertain,
}

/// The bytes of the log that the run of this name wrote; an error is the reason why one that may be
/// its own does not go in.
pub(super) fn of_run(data: &Path, run: &str, game: Option<&Path>) -> Result<Option<Vec<u8>>, String> {
    let sessions = data.join("sessions");
    let Some(ours) = Span::of(run, &sessions.join(run)) else {
        return Ok(None);
    };
    let others = runs(data).into_iter().filter(|r| r.name != run);
    let others: Vec<Span> = others.filter_map(|r| Span::of(&r.name, &sessions.join(&r.name))).collect();
    let mut found = Vec::new();
    for log in logs(data, game) {
        let Some(at) = log.symlink_metadata().ok().and_then(|m| m.modified().ok()) else {
            continue;
        };
        match whose(at, &ours, &others) {
            Whose::Ours => found.push(log),
            Whose::Another => {}
            Whose::NotCertain => return Err(NOT_CERTAIN.into()),
        }
    }
    let Some(log) = found.pop() else { return Ok(None) };
    if !found.is_empty() {
        return Err(NOT_CERTAIN.into());
    }
    let bytes = super::read(&log, super::TOO_LARGE)?;
    // Another run can have begun to write it meanwhile.
    let at = log.symlink_metadata().ok().and_then(|m| m.modified().ok());
    match at.map(|at| whose(at, &ours, &others)) {
        Some(Whose::Ours) => Ok(bytes),
        _ => Err(NOT_CERTAIN.into()),
    }
}

/// Whose log it is that was last written at `at`.
fn whose(at: SystemTime, ours: &Span, others: &[Span]) -> Whose {
    if at < ours.start || ours.ended && at > ours.last + A_MOMENT {
        return Whose::Another;
    }
    let mut certain = at <= ours.last + LOADING;
    for o in others.iter().filter(|o| o.start <= at) {
        if o.start >= ours.start && o.start >= ours.last {
            // It began when there was no more of ours.
            return Whose::Another;
        }
        // One that began in the middle of ours, or was still there with it.
        certain &= o.start < ours.start && (o.last <= ours.start || o.last + A_MOMENT < at);
    }
    if certain { Whose::Ours } else { Whose::NotCertain }
}

/// Every such log in the profiles' overlays. The game never writes into its own folder here, so what
/// is there comes from the original game, also when an overlay leads there.
fn logs(data: &Path, game: Option<&Path>) -> Vec<PathBuf> {
    let mut overlays = vec![data.join("overlay")];
    let of_profiles = std::fs::read_dir(data.join("overlays")).into_iter().flatten().flatten();
    overlays.extend(of_profiles.map(|e| e.path()).take(MANY));
    let game = game.and_then(|g| g.canonicalize().ok());
    let in_game = |folder: &PathBuf| match (&game, folder.canonicalize()) {
        (Some(game), Ok(folder)) => folder.starts_with(game),
        _ => false,
    };
    let systems = overlays.iter().flat_map(|o| spelled(o, "system")).filter(|s| !in_game(s));
    systems.flat_map(|s| spelled(&s, NAME)).collect()
}

/// Whether `copy`, the session's `game-log.txt`, is made from this log, as the end of a run does it.
pub(super) fn is_copied(log: &[u8], copy: &[u8]) -> bool {
    let text = String::from_utf8_lossy(log);
    crate::bound_log(&text, crate::GAME_LOG_KEEP, crate::GAME_LOG_HEAD).as_bytes() == copy
}
