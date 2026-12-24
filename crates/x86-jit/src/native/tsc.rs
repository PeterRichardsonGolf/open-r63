//! The guest's time-stamp counter in native mode: how many reads the guest clock answered. How a
//! read gets there is the system's part (`os/`).

use std::sync::atomic::{AtomicU64, Ordering};

/// Guest `rdtsc`s answered from the guest clock (each one a signal), since the process started.
static GUEST_TRAPS: AtomicU64 = AtomicU64::new(0);

/// Guest `rdtsc`s the virtual TSC has answered so far (each cost a signal).
pub fn virtual_tsc_reads() -> u64 {
    GUEST_TRAPS.load(Ordering::Relaxed)
}

/// One more. The fault handler calls it: no lock, no thread-local.
#[cfg_attr(windows, allow(dead_code, reason = "no virtual counter there yet"))]
pub(crate) fn count_read() {
    GUEST_TRAPS.fetch_add(1, Ordering::Relaxed);
}
