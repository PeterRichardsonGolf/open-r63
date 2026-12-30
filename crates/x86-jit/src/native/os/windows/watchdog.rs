//! The native hang watchdog, as `os/linux/watchdog.rs` describes it, with a helper thread in the place of
//! the timer signal. Every [`TICK`] the helper asks how much CPU time the game's thread has used. When the
//! running call has used its allowance, the helper marks it, and takes a guest that spins in its own code
//! to the landing; the run loop ends any other one at its next crossing. It tries again each tick
//! until the call has ended.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use super::suspend::{ThreadHandle, redirect_to_landing};

const TICK: Duration = Duration::from_millis(50);

/// The call the watchdog looks at, by number; 0 is none.
static ARMED: AtomicU64 = AtomicU64::new(0);
/// The last call that used up its allowance. A number of its own for every call means that a late
/// helper can never stop the next one.
static FIRED: AtomicU64 = AtomicU64::new(0);
static CALLS: AtomicU64 = AtomicU64::new(0);

/// Whether the watchdog went off since a call was last armed.
pub(crate) fn fired() -> bool {
    let call = ARMED.load(Ordering::Acquire);
    call != 0 && FIRED.load(Ordering::Acquire) == call
}

/// `call` has used its allowance; false when it is not the one that runs now. Asked while the game's
/// thread stands still, so the answer holds until that goes on.
fn mark(call: u64) -> bool {
    let same = ARMED.load(Ordering::Acquire) == call;
    if same {
        FIRED.store(call, Ordering::Release);
    }
    same
}

/// The watchdog of the thread that made it.
#[derive(Debug)]
pub(crate) struct Watchdog {
    pub(crate) limit: Duration,
    /// Dropped to end the helper.
    alive: Option<Sender<()>>,
    helper: Option<JoinHandle<()>>,
}

impl Watchdog {
    pub(crate) fn new(limit: Duration) -> Result<Self, crate::ExecError> {
        let failed = |e| crate::ExecError::Host(format!("native watchdog: {e}"));
        let thread = ThreadHandle::current().map_err(failed)?;
        let (alive, ended) = channel::<()>();
        let helper = std::thread::Builder::new()
            .name("native watchdog".into())
            .spawn(move || {
                // The call seen last, and the CPU time at its start (or at most a tick later).
                let (mut call, mut start) = (0, Duration::ZERO);
                while ended.recv_timeout(TICK) == Err(RecvTimeoutError::Timeout) {
                    let now = ARMED.load(Ordering::Acquire);
                    let Some(used) = thread.cpu_time() else { continue };
                    if now != call {
                        (call, start) = (now, used);
                    } else if call != 0 && used.saturating_sub(start) >= limit {
                        redirect_to_landing(&thread, || mark(call));
                    }
                }
            })
            .map_err(failed)?;
        Ok(Self { limit, alive: Some(alive), helper: Some(helper) })
    }

    /// Starts the allowance for one outermost call.
    pub(crate) fn arm(&self) {
        ARMED.store(CALLS.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Release);
    }

    pub(crate) fn disarm(&self) {
        ARMED.store(0, Ordering::Release);
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.disarm();
        self.alive = None;
        if let Some(helper) = self.helper.take() {
            let _ = helper.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_helper_does_not_stop_the_next_call() {
        let w = Watchdog::new(Duration::from_secs(3600)).unwrap();
        assert!(!fired());
        w.arm();
        let first = ARMED.load(Ordering::Acquire);
        w.arm();
        let second = ARMED.load(Ordering::Acquire);
        assert!(!mark(first) && !fired());
        assert!(mark(second) && fired());
        w.arm();
        assert!(!fired(), "a new call");
        w.disarm();
        assert!(!mark(second) && !fired());
    }
}
