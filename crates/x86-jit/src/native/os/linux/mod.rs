//! Linux on x86-64: signals, `modify_ldt`, and timers on the thread's CPU clock.

mod altstack;
mod cpuid;
mod fs_sels;
mod probe;
mod signals;
mod thread_block;
mod tsc;
mod watchdog;

/// The stubs this system needs.
pub(crate) const STUB_KIND: crate::native::stubs::StubKind = crate::native::stubs::StubKind::Linux;

pub(crate) use altstack::ensure as ensure_fault_stack;
pub(crate) use cpuid::{setup as cpuid_setup, teardown as cpuid_teardown, thread as cpuid_thread};
pub(crate) use probe::{check_available, probe};
pub(crate) use signals::install as install_faults;
pub use signals::{guest_esp, in_guest_code, with_host_fs};
pub(crate) use thread_block::ThreadBlocks;
pub(crate) use tsc::{setup as tsc_setup, teardown as tsc_teardown, thread as tsc_thread};
pub(crate) use watchdog::{Watchdog, fired as watchdog_fired};

/// Loads DS and ES with `__USER_DS` on the calling thread: 64-bit code ignores them and the
/// kernel keeps them, while every 32-bit memory access uses them.
pub(crate) fn load_data_segments() {
    // SAFETY: loading the user data selector, which is always valid.
    unsafe {
        std::arch::asm!("mov ds, {0:x}", "mov es, {0:x}", in(reg) 0x2Bu32);
    }
}
