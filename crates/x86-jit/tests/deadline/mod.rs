//! A time limit for tests whose failure is a hang: a fault that is answered but not left behind
//! spins for ever, in the guest or in the signal handler. No code under test takes part in it.

use std::io::Write;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;

/// Far above what any test here needs, also on a busy machine.
const LIMIT: Duration = Duration::from_secs(30);

/// Ends the whole test process as failed if it is not dropped within [`LIMIT`].
pub struct Deadline {
    _alive: Sender<()>,
}

impl Deadline {
    /// Make it before the native machine: a new thread inherits a trapped time stamp counter.
    pub fn new() -> Self {
        let (alive, dropped) = channel();
        let test = std::thread::current().name().unwrap_or("a test").to_owned();
        std::thread::spawn(move || {
            if dropped.recv_timeout(LIMIT) == Err(RecvTimeoutError::Timeout) {
                // Written directly: the test harness would keep a printed line to itself.
                let _ = writeln!(std::io::stderr(), "{test} hangs: no end after {LIMIT:?}");
                // SAFETY: ends the process at once, whatever the other threads hold.
                unsafe { libc::_exit(101) };
            }
        });
        Self { _alive: alive }
    }
}
