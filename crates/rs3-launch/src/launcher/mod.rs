//! What a launcher needs around a game: starting `rs3 play` as its own process, waiting for it
//! and telling how it ended ([`run`]), and the lock that keeps it to one game at a time
//! ([`lock`]).

pub mod lock;
pub mod run;

pub use lock::GameLock;
pub use run::{ALREADY_RUNNING_EXIT, Ended, LastRun, PlayRequest, play};
