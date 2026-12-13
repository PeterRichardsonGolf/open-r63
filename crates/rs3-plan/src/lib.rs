//! Raven Shield planning files (`.pln`): read, check, write.
//!
//! The layout comes from the 1.60 natives (`UR6FileManagerPlanning::execSavePlanning`,
//! `AR6TeamStartInfo::TransferFile`, `AR6RainbowStartInfo::TransferFile`,
//! `UR6PlanningInfo::TransferFile`, `AR6ActionPoint::TransferFile`). See `docs/plan-tool.md`.

mod check;
mod enums;
mod model;
mod scan;
mod spec;
mod wire;

pub use check::{Diagnostic, GoCodeCounts, Report};
pub use enums::{ActionType, MovementMode, MovementSpeed, PlanAction};
pub use model::{Operative, Plan, Rotator, TEAM_NAMES, Team, VERSION, Vec3, Waypoint};
pub use scan::{PlanFile, PlanSummary, Source, scan_dir, summarise};

#[derive(Debug, thiserror::Error)]
pub enum PlanError {
    #[error("truncated at byte {offset}: wanted {wanted} more for {what}")]
    Truncated {
        offset: usize,
        wanted: usize,
        what: &'static str,
    },
    #[error("malformed {what} at byte {offset}")]
    Malformed { offset: usize, what: &'static str },
    #[error("{extra} unread byte(s) after the last team (at byte {offset})")]
    TrailingBytes { offset: usize, extra: usize },
    #[error("unsupported plan version {0} (this tool reads and writes version 7)")]
    UnsupportedVersion(i32),
    #[error("{0}")]
    Spec(String),
    #[error("cannot write: {0}")]
    Unwritable(String),
    #[error("{path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
}
