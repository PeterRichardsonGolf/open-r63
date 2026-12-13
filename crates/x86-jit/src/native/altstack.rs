//! A roomy signal stack for the thread that runs guest code.
//!
//! The fault handler (`signals.rs`) and a profiler's handler both run with `SA_ONSTACK`. Rust's
//! standard library gives each thread a small alternate stack (sized for its stack-overflow
//! message, a few KiB), and a debug build's handler frames are large. The first native machine
//! on a thread, and every outermost guest call on another thread (a machine moved there), swaps
//! in [`SIZE`] bytes with a guard page below; the thread keeps it until it exits, when it is
//! unregistered (if still registered) and unmapped.

use std::cell::RefCell;

/// The signal stack's size, without the guard page.
pub const SIZE: usize = 64 * 1024;
const GUARD: usize = 4096;

struct AltStack {
    base: *mut libc::c_void,
    previous: libc::stack_t,
}

impl Drop for AltStack {
    fn drop(&mut self) {
        // SAFETY: plain sigaltstack/munmap on the mapping this thread made. It runs at thread exit
        // (a thread-local destructor), outside any signal handler, so nothing executes on the
        // mapping unless the kernel says a handler is on it.
        unsafe {
            let ours: *mut libc::c_void = self.base.cast::<u8>().add(GUARD).cast();
            let mut cur: libc::stack_t = std::mem::zeroed();
            let read = libc::sigaltstack(std::ptr::null(), &mut cur) == 0;
            if read && cur.ss_flags & libc::SS_DISABLE == 0 && cur.ss_sp == ours {
                if cur.ss_flags & libc::SS_ONSTACK != 0 {
                    // A handler is running on it: leak the mapping rather than pull it away.
                    return;
                }
                let restore = if self.previous.ss_flags & libc::SS_DISABLE != 0 {
                    libc::stack_t { ss_sp: std::ptr::null_mut(), ss_flags: libc::SS_DISABLE, ss_size: 0 }
                } else {
                    self.previous
                };
                libc::sigaltstack(&restore, std::ptr::null_mut());
            }
            // Not registered (any more): the standard library's own thread-exit cleanup disables
            // the signal stack before thread-locals are destroyed. Nothing runs on it now.
            libc::munmap(self.base, SIZE + GUARD);
        }
    }
}

thread_local! {
    static STACK: RefCell<Option<AltStack>> = const { RefCell::new(None) };
}

/// Gives the calling thread a signal stack of at least [`SIZE`] bytes. False when one could not
/// be mapped or registered (the thread keeps the stack it had).
pub(crate) fn ensure() -> bool {
    STACK.with(|s| {
        if s.borrow().is_some() {
            return true;
        }
        // SAFETY: reading this thread's signal stack, mapping a private anonymous region and
        // registering it; on any failure the mapping is undone and nothing else changes.
        unsafe {
            let mut previous: libc::stack_t = std::mem::zeroed();
            if libc::sigaltstack(std::ptr::null(), &mut previous) != 0 {
                return false;
            }
            if previous.ss_flags & libc::SS_DISABLE == 0 && previous.ss_size >= SIZE {
                return true;
            }
            if previous.ss_flags & libc::SS_ONSTACK != 0 {
                // A handler is running on the current one: it cannot be replaced now.
                return false;
            }
            let base = libc::mmap(
                std::ptr::null_mut(),
                SIZE + GUARD,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
                -1,
                0,
            );
            if base == libc::MAP_FAILED {
                return false;
            }
            if libc::mprotect(base, GUARD, libc::PROT_NONE) != 0 {
                libc::munmap(base, SIZE + GUARD);
                return false;
            }
            let st = libc::stack_t { ss_sp: base.cast::<u8>().add(GUARD).cast(), ss_flags: 0, ss_size: SIZE };
            if libc::sigaltstack(&st, std::ptr::null_mut()) != 0 {
                libc::munmap(base, SIZE + GUARD);
                return false;
            }
            *s.borrow_mut() = Some(AltStack { base, previous });
            true
        }
    })
}
