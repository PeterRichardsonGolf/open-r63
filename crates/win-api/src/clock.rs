//! The guest's clock for waits and the wall clock. Normally the host's monotonic clock; under
//! `RS3_FIXED_FPS` a virtual one (`x86_jit::set_virtual_clock`) the launcher sets once a frame,
//! so which guest thread wakes in which frame, when multimedia timers fire and what the guest
//! reads as the time do not depend on how fast the host runs. A sleep with nothing else to run
//! jumps the virtual clock to its deadline instead of waiting.

use std::sync::OnceLock;
use std::time::Duration;

/// A point on the guest's clock, in nanoseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Instant(u64);

fn host_ns() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64
}

impl Instant {
    pub fn now() -> Instant {
        Instant(x86_jit::virtual_clock_now().unwrap_or_else(host_ns))
    }

    pub fn saturating_duration_since(self, earlier: Instant) -> Duration {
        Duration::from_nanos(self.0.saturating_sub(earlier.0))
    }
}

impl std::ops::Add<Duration> for Instant {
    type Output = Instant;
    fn add(self, d: Duration) -> Instant {
        Instant(self.0.saturating_add(d.as_nanos().min(u128::from(u64::MAX)) as u64))
    }
}

/// Starts (`Some(ns)`) or ends (`None`) the virtual clock; on a running one it starts a frame at
/// `ns`: the clock never goes back, and a `ns` it has already passed is counted
/// (`x86_jit::virtual_clock_behind`).
pub fn set_virtual(ns: Option<u64>) {
    match ns {
        Some(n) if x86_jit::virtual_clock_now().is_some() => x86_jit::set_virtual_clock_monotonic(n),
        _ => x86_jit::set_virtual_clock(ns),
    }
}

/// Waits until `d`: the host sleeps (at most a second at a time; the caller re-checks); a
/// virtual clock jumps to `d`.
pub(crate) fn sleep_until_host(d: Instant) {
    if let Some(now) = x86_jit::virtual_clock_now() {
        // A jump is not a miss: it moves the clock ahead only.
        if d.0 > now {
            x86_jit::set_virtual_clock(Some(d.0));
        }
        return;
    }
    let left = d.saturating_duration_since(Instant::now());
    std::thread::sleep(left.min(Duration::from_secs(1)));
}

/// [`sleep_until_host`], for tests.
pub fn sleep_until(d: Instant) {
    sleep_until_host(d);
}

/// Whether the guest's clock is the virtual one.
pub fn is_virtual() -> bool {
    x86_jit::virtual_clock_now().is_some()
}
