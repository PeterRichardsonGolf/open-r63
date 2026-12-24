//! The kinds of fault a native guest call can end or be interrupted with, as the fault handler
//! writes them into the context block and [`super::NativeContext::signal`] reports them. The
//! numbers are those of Linux's signals on every system: crash bundles print them.

/// A memory access the page tables refuse.
pub const ACCESS: i32 = 11;
/// A memory access the system cannot serve (a page of a file that ended).
pub const BUS: i32 = 7;
/// An integer division (by zero, or with a quotient too large), or an unmasked floating-point
/// exception.
pub const ARITHMETIC: i32 = 8;
/// An instruction the CPU does not know.
pub const ILLEGAL: i32 = 4;
/// A breakpoint or a single step.
pub const TRAP: i32 = 5;
/// Not a fault of the guest: the hang watchdog stopped it.
pub const WATCHDOG: i32 = 24;

#[cfg(target_os = "linux")]
const _: () = {
    assert!(ACCESS == libc::SIGSEGV);
    assert!(BUS == libc::SIGBUS);
    assert!(ARITHMETIC == libc::SIGFPE);
    assert!(ILLEGAL == libc::SIGILL);
    assert!(TRAP == libc::SIGTRAP);
    assert!(WATCHDOG == libc::SIGXCPU);
};

/// `exit_eip` after a guest fault.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(crate) const FAULT_EXIT: u32 = 0xFFFF_FFFC;
