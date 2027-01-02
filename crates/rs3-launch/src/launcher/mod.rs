//! What a launcher needs around a game: starting `rs3 play` as its own process, waiting for it
//! and telling how it ended ([`run`]), the lock that keeps it to one game at a time ([`lock`]),
//! the launcher's own log ([`log`]), the changes to mod profiles ([`profiles`]), those to the
//! player's settings file ([`settings_edit`]), and the zip for a bug report ([`report`]).

pub mod lock;
pub mod log;
pub mod profiles;
pub mod report;
pub mod run;
pub mod settings_edit;
pub(crate) mod staging;

pub use lock::GameLock;
pub use run::{ALREADY_RUNNING_EXIT, Ended, LastRun, PlayRequest, last_played, note_played, play};
