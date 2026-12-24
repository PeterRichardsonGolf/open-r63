//! Windows on x86-64: one vectored exception handler, and the FS base set by hand.
//!
//! Still missing, and refused with an error when asked for: the hang watchdog and the virtual
//! time stamp counter.

mod cpuid;
mod faults;
mod probe;
mod thread_block;

pub(crate) use cpuid::{setup as cpuid_setup, teardown as cpuid_teardown, thread as cpuid_thread};
pub use faults::fs_repairs;
pub(crate) use faults::install as install_faults;
pub(crate) use probe::{check_available, probe, self_test};
pub(crate) use thread_block::ThreadBlocks;

use crate::ExecError;
use crate::native::NativeUnavailable;
use crate::native::stubs::StubKind;

/// The stubs this system needs.
pub(crate) const STUB_KIND: StubKind = StubKind::Windows;

/// Windows has no stack of its own for faults: it reports them on the stack that faulted.
pub(crate) fn ensure_fault_stack() -> bool {
    true
}

/// Loads DS and ES with the user data selector on the calling thread: 64-bit code ignores them,
/// while every 32-bit memory access uses them.
pub(crate) fn load_data_segments() {
    // SAFETY: loading the user data selector, which is always valid.
    unsafe {
        std::arch::asm!("mov ds, {0:x}", "mov es, {0:x}", in(reg) 0x2Bu32);
    }
}

pub(crate) fn tsc_setup(virtual_tsc: bool) -> Result<(), ExecError> {
    if virtual_tsc {
        return Err(ExecError::Host(NativeUnavailable::VirtualClock.to_string()));
    }
    Ok(())
}

/// Nothing to do on another thread: [`tsc_setup`] never turned a virtual counter on.
pub(crate) fn tsc_thread(_virtual_tsc: bool) {}

pub(crate) fn tsc_teardown(_virtual_tsc: bool) {}

/// The hang watchdog, of which there is none yet: [`Watchdog::new`] always fails.
#[derive(Debug)]
pub(crate) struct Watchdog {
    pub(crate) limit: std::time::Duration,
}

impl Watchdog {
    pub(crate) fn new(_limit: std::time::Duration) -> Result<Self, ExecError> {
        Err(ExecError::Host(
            "native: no hang watchdog on Windows yet".into(),
        ))
    }

    pub(crate) fn arm(&self) {}

    pub(crate) fn disarm(&self) {}
}

pub(crate) fn watchdog_fired() -> bool {
    false
}
