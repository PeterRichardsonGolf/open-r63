//! The native hang watchdog (the translator's block budget has no native counterpart): a
//! thread-CPU-time timer armed for each outermost guest call. When a call has used its allowance,
//! SIGXCPU marks it; the run loop then ends the call with an error at the next crossing, or the
//! signal handler takes a guest that spins without crossing straight to the fault landing. The
//! timer keeps firing every [`REPEAT`] after the first expiry, so a signal that lands in the stubs
//! is followed by one that does not.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Set by SIGXCPU while an armed call runs; cleared when a call is armed.
static FIRED: AtomicBool = AtomicBool::new(false);
const REPEAT: Duration = Duration::from_millis(50);

/// The signal handler's side: the armed call has used its allowance.
pub(in crate::native) fn fire() {
    FIRED.store(true, Ordering::Release);
}

/// Whether the watchdog went off since a call was last armed.
pub(crate) fn fired() -> bool {
    FIRED.load(Ordering::Acquire)
}

/// The watchdog's timer on the guest thread.
#[derive(Debug)]
pub(crate) struct Watchdog {
    /// The `timer_t` (a pointer-sized id), kept as an integer so the machine stays `Send`.
    timer: usize,
    pub(crate) limit: Duration,
}

fn timespec(d: Duration) -> libc::timespec {
    libc::timespec {
        tv_sec: d.as_secs() as libc::time_t,
        tv_nsec: d.subsec_nanos() as libc::c_long,
    }
}

impl Watchdog {
    /// A timer on the calling thread's CPU clock that sends it SIGXCPU.
    pub(crate) fn new(limit: Duration) -> Result<Self, crate::ExecError> {
        // SAFETY: a zeroed sigevent is valid; the fields set are the ones the kernel reads for
        // SIGEV_THREAD_ID. timer_create writes the timer id.
        unsafe {
            let mut sev: libc::sigevent = std::mem::zeroed();
            sev.sigev_notify = libc::SIGEV_THREAD_ID;
            sev.sigev_signo = libc::SIGXCPU;
            sev.sigev_notify_thread_id = libc::gettid();
            let mut timer: libc::timer_t = std::ptr::null_mut();
            if libc::timer_create(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut sev, &raw mut timer) != 0 {
                return Err(crate::ExecError::Host(format!(
                    "native watchdog timer: {}",
                    std::io::Error::last_os_error()
                )));
            }
            Ok(Self { timer: timer as usize, limit })
        }
    }

    fn set(&self, value: Duration, interval: Duration) {
        let it = libc::itimerspec {
            it_interval: timespec(interval),
            it_value: timespec(value),
        };
        // SAFETY: `timer` is ours and alive; a relative setting.
        unsafe { libc::timer_settime(self.timer as libc::timer_t, 0, &raw const it, std::ptr::null_mut()) };
    }

    /// Starts the allowance for one outermost call.
    pub(crate) fn arm(&self) {
        FIRED.store(false, Ordering::Release);
        self.set(self.limit, REPEAT);
    }

    pub(crate) fn disarm(&self) {
        self.set(Duration::ZERO, Duration::ZERO);
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        // SAFETY: deleting the timer this value owns.
        unsafe { libc::timer_delete(self.timer as libc::timer_t) };
    }
}
