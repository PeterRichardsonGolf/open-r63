//! A guest stack that overflows, caught while there is still room to say so.
//!
//! Windows writes the record of a fault on the stack that faulted. A guest that runs off its stack leaves no
//! room for that, and the process ends without a word. So every guest stack goes on for [`SPARE`] below
//! the limit the guest knows, all of it real memory:
//!
//! ```text
//!   limit            what the guest takes for the end of its stack
//!   limit - 32 KiB   room for the record of a fault that comes near the limit (the lost FS base)
//!   one page         the guard: the first touch takes it off and is reported
//!   the rest         room for the record of that touch
//! ```
//!
//! The guard is not at the limit itself: Windows cannot write a record over a guard page either, and a
//! fault with the stack pointer just above the limit is an ordinary thing here. The price is that the
//! guest may use 32 KiB more than it asked for before it is stopped.
//!
//! The guest pushes in steps of less than a page (its compiler touches every page of a larger frame),
//! so it cannot step over the guard.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, PAGE_GUARD, VirtualProtect};

use crate::ExecError;

/// Bytes a guest stack has below the limit the guest sees.
pub(crate) const SPARE: u32 = 0x1_0000;
/// The guard page's place below the limit.
const GUARD: u32 = 0x9000;
const PAGE: u32 = 0x1000;

/// The guard pages, 0 for none. A game has a handful of threads.
static GUARDS: [AtomicU32; 64] = [const { AtomicU32::new(0) }; 64];
static HIT: AtomicBool = AtomicBool::new(false);

/// Puts the guard below the stack that ends at `limit`; its [`SPARE`] is mapped and writable.
pub(crate) fn guard(limit: u32) -> Result<(), ExecError> {
    let failed = |why: String| ExecError::Host(format!("native: no guard for the stack at 0x{limit:08x}: {why}"));
    let page = limit.checked_sub(GUARD).filter(|p| p % PAGE == 0).ok_or_else(|| failed("a bad limit".into()))?;
    let slot = GUARDS.iter().find(|g| g.load(Ordering::Relaxed) == 0).ok_or_else(|| failed("too many".into()))?;
    slot.store(page, Ordering::Release);
    let mut old = 0;
    // SAFETY: a page of the guest's memory, which the caller has mapped; the other protections of
    // identity memory are kept (every readable page runs).
    let ok = unsafe {
        VirtualProtect(page as usize as *const _, PAGE as usize, PAGE_EXECUTE_READWRITE | PAGE_GUARD, &raw mut old)
    };
    if ok == 0 {
        slot.store(0, Ordering::Release);
        return Err(failed(std::io::Error::last_os_error().to_string()));
    }
    Ok(())
}

/// The machine goes, and its memory with it.
pub(crate) fn forget() {
    GUARDS.iter().for_each(|g| g.store(0, Ordering::Release));
    HIT.store(false, Ordering::Release);
}

/// For the fault handler: whether `addr` is in one of the guards. It is noted, as the guard is gone now.
pub(super) fn hit(addr: usize) -> bool {
    let ours = addr != 0 && GUARDS.iter().any(|g| {
        let page = g.load(Ordering::Acquire) as usize;
        page != 0 && addr & !(PAGE as usize - 1) == page
    });
    if ours {
        HIT.store(true, Ordering::Release);
    }
    ours
}

/// Whether a guard was touched, by the guest or by a host function that writes on its stack.
pub(crate) fn overflowed() -> bool {
    HIT.load(Ordering::Acquire)
}
