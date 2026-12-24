//! What native mode needs from the operating system, as one set of functions with the same names
//! on every system that has native mode. Exactly one of the modules here is built, so the
//! compiler checks that it is complete, and a crossing pays for no indirection.

// Open to `signals.rs`, which sets off the watchdog.
pub(super) mod linux;
pub(crate) use linux::{
    ThreadBlocks, Watchdog, check_available, ensure_fault_stack, load_data_segments, probe,
    watchdog_fired,
};
