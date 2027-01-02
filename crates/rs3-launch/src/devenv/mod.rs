//! The dev environment shared by the player and tools: a stable player folder, one session
//! folder per run (live telemetry, events, marks, crash bundles, the recorded input), and the
//! F10 overlay. Nothing here may stop the game: a failed write is reported once and skipped.

pub mod casualty;
pub mod cost;
pub mod crash;
pub mod engine_stats;
pub mod features;
pub mod fps_counter;
pub mod frames;
pub mod guest_reflect;
pub mod hitch;
pub mod hostmem;
pub mod jitlist;
pub mod limiter;
pub mod logtap;
pub mod live;
pub mod mark;
pub mod native_death;
pub mod native_marker;
pub mod objects;
pub mod overlay;
pub mod pawn_count;
pub mod pawntrace;
pub mod profile;
pub mod replay;
pub mod rainbow_hit;
pub mod rainbow_stuck;
pub mod team_trace;
pub mod sampler;
pub mod script_prof;
pub mod start_disk;
pub mod watch;
pub mod wheel;
mod paths;
mod session;

pub use paths::{
    Absent, NotChosen, OldSaves, absent_data_dir, absent_data_dir_from, can_choose_data_dir, can_choose_data_dir_from,
    choose_data_dir, choose_data_dir_from, chosen_data_dir, data_dir, data_dir_from, how_to_use_a_copy,
    migrate_legacy,
};
pub(crate) use paths::migrate_legacy_while;
pub use session::{Background, InputRecorder, Session, local_date, local_time, stamp};
