//! What native mode needs from the operating system, as one set of functions with the same names
//! on every system that has native mode. Exactly one of the modules here is built, so the
//! compiler checks that it is complete, and a crossing pays for no indirection.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(windows)]
use windows as system;

/// For host signal handlers (a profiler's timer), which only Linux has.
#[cfg(target_os = "linux")]
pub use linux::{guest_esp, in_guest_code, with_host_fs};
pub(crate) use system::{
    STUB_KIND, ThreadBlocks, Watchdog, check_available, cpuid_setup, cpuid_teardown, cpuid_thread,
    ensure_fault_stack, install_faults, load_data_segments, probe, tsc_setup, tsc_teardown,
    tsc_thread, watchdog_fired,
};
#[cfg(windows)]
pub use windows::{Regs, ThreadHandle, fs_repairs, read_registers, read_registers_with};
#[cfg(windows)]
pub(crate) use windows::{STACK_SPARE, forget_guards, guard_stack, self_test, stack_overflowed};
