//! Native execution: guest code runs directly on the CPU in 32-bit compatibility mode (Linux and
//! Windows on x86-64), instead of through the translator.
//!
//! This module holds what both sides need first: [`probe`], which says whether this machine can
//! run guest code natively at all. Everything here is unavailable on other platforms, where
//! [`probe`] reports [`NativeUnavailable::Platform`] and the launcher keeps the JIT.

use std::fmt;

/// Which engine runs guest code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecMode {
    /// The translator (every platform; the default).
    Jit,
    /// Directly on the CPU in 32-bit compatibility mode (Linux and Windows on x86-64).
    Native,
}

/// Why native execution cannot run here. The launcher logs it and falls back to the JIT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeUnavailable {
    /// Neither Linux nor Windows, or not on x86-64.
    Platform,
    /// The kernel offers no 32-bit code segment (built without IA32 emulation, or booted with
    /// `ia32_emulation=false`).
    NoCompat32,
    /// `modify_ldt` is missing or blocked (a seccomp filter, or a kernel without it).
    LdtDenied,
    /// The CPU or kernel lacks FSGSBASE (`rdfsbase`/`wrfsbase` from user mode).
    NoFsgsbase,
    /// Something already lives in the low 4 GiB, where guest memory must sit.
    LowMemoryTaken,
    /// Windows on a processor that only imitates this kind of program (an ARM one).
    Processor,
    /// A rule Windows set for this process forbids what native mode does.
    ProcessRule(&'static str),
    /// The small guest function that runs first went wrong; the part of it that did.
    SelfTest(&'static str),
    /// The run has a virtual clock, which native mode cannot give the game on Windows yet.
    VirtualClock,
}

impl fmt::Display for NativeUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Platform => "native execution unavailable on this platform (only Linux and Windows on x86-64)",
            Self::NoCompat32 => "the kernel offers no 32-bit code segment (IA32 emulation is off)",
            Self::LdtDenied => "modify_ldt is unavailable (kernel option or seccomp filter)",
            Self::NoFsgsbase => "the CPU or kernel lacks FSGSBASE",
            Self::LowMemoryTaken => "the low 4 GiB of the address space is already in use",
            Self::Processor => "the processor is not an Intel or AMD kind (x86-64)",
            Self::ProcessRule(rule) => {
                return write!(f, "Windows set a rule for this program that forbids it: {rule}");
            }
            Self::SelfTest(part) => {
                return write!(f, "a small 32-bit test failed at the start: {part}");
            }
            Self::VirtualClock => "a run with a virtual clock needs a time stamp counter of its own, which Windows does not have yet",
        })
    }
}

impl std::error::Error for NativeUnavailable {}

/// How native mode answers the guest's `cpuid`. Our rule (2026-12-02): always the JIT's
/// Pentium III table ([`crate::cpuid_table`]), so both backends show the game the same machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpuidMode {
    /// CPUID faulting (`arch_prctl(ARCH_SET_CPUID, 0)`): every `cpuid` on the guest thread
    /// traps, and the handler answers a guest one from the table.
    Faulting,
    /// No faulting here: each real `cpuid` in a loaded module is replaced by `ud2` (same two
    /// bytes), and the handler answers it from the table.
    Patched,
    /// The real CPU answers (`RS3_NATIVE_CPUID=real`, diagnostics only; logged loudly).
    Real,
}

impl CpuidMode {
    /// `faulting`, `patched` or `real` (telemetry's `exec.cpuid`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Faulting => "faulting",
            Self::Patched => "patched",
            Self::Real => "real",
        }
    }
}

/// Choices made when a native machine starts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NativeOptions {
    /// The CPUID path; `None` picks faulting where the CPU and kernel offer it, else patched.
    pub cpuid: Option<CpuidMode>,
    /// The guest's `rdtsc` reads the guest clock ([`crate::guest_ns`], as the translator's
    /// does) instead of the real TSC: for virtual-clock runs (tests, replays), where the game
    /// must calibrate and read one clock. Costs a signal per read; play never asks for it.
    pub virtual_tsc: bool,
}

/// The guest's registers at the last native fault (or watchdog stop), for crash bundles: the
/// 32-bit context from the signal frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeContext {
    pub eip: u32,
    pub eflags: u32,
    /// EAX, ECX, EDX, EBX, ESP, EBP, ESI, EDI.
    pub gpr: [u32; 8],
    /// What stopped it: one of the numbers in [`fault`].
    pub signal: i32,
}

/// `/tmp/perf-<pid>.map` lines for a guest module's exports, so `perf` names native guest code:
/// `<addr> <size> <module>!<name>`, hex, sorted, each running to the next export (the last to the
/// module's end). Exports outside the image (forwarders' targets) are skipped.
pub fn perf_map_lines(module: &str, base: u32, size: u32, exports: &[(String, u32)]) -> String {
    let end = u64::from(base) + u64::from(size);
    let mut v: Vec<(u32, &str)> = exports
        .iter()
        .filter(|(_, a)| (u64::from(base)..end).contains(&u64::from(*a)))
        .map(|(n, a)| (*a, n.as_str()))
        .collect();
    v.sort();
    v.dedup_by_key(|e| e.0);
    let mut out = String::new();
    for (i, &(a, name)) in v.iter().enumerate() {
        let next = v.get(i + 1).map_or(end, |n| u64::from(n.0));
        out.push_str(&format!("{a:x} {:x} {module}!{name}\n", next - u64::from(a)));
    }
    out
}

/// Checks, without side effects that outlive the call, whether guest code can run natively:
/// FSGSBASE, `modify_ldt`, a free low 4 GiB, and a real far return into 32-bit code and back
/// (run in a forked child, so a kernel without a 32-bit code segment costs a child, not us).
/// On Windows the processor, FSGSBASE and the rules set for the process; the memory is reserved long
/// before, and [`crate::Machine::native_self_test`] runs the code.
pub fn probe() -> Result<(), NativeUnavailable> {
    #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
    {
        os::probe()
    }
    #[cfg(not(all(any(target_os = "linux", windows), target_arch = "x86_64")))]
    {
        Err(NativeUnavailable::Platform)
    }
}

/// What [`crate::Machine::new_native`] checks: everything [`probe`] does except the free low
/// 4 GiB, which the caller's identity memory already holds.
pub(crate) fn check_available() -> Result<(), crate::ExecError> {
    #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
    let r = os::check_available();
    #[cfg(not(all(any(target_os = "linux", windows), target_arch = "x86_64")))]
    let r = Err(NativeUnavailable::Platform);
    r.map_err(|e| crate::ExecError::Host(format!("native execution unavailable: {e}")))
}

pub mod fault;
#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
mod os;
#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
mod run;
#[cfg(all(windows, target_arch = "x86_64"))]
pub use os::{Regs, ThreadHandle, fs_repairs, read_registers, read_registers_with};
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use os::{STACK_SPARE, guard_stack, self_test};
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use os::{guest_esp, in_guest_code, with_host_fs};
#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
mod stubs;
#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
mod cpuid;
#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
mod tsc;
#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
mod clock;

/// The guest's millisecond clock as native guest code at `at` (see `clock.rs`), falling back to
/// `host` (the host function's thunk) with the host's clock; `None` where native mode does not
/// exist.
pub fn tick_stub(at: u32, host: u32) -> Option<Vec<u8>> {
    #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
    {
        Some(clock::tick_stub(at, host))
    }
    #[cfg(not(all(any(target_os = "linux", windows), target_arch = "x86_64")))]
    {
        let _ = (at, host);
        None
    }
}
#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
pub use cpuid::{cpuid_sites, patch_cpuid_range};
#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
pub use tsc::virtual_tsc_reads;

/// Guest `rdtsc`s the virtual TSC has answered (none on this platform).
#[cfg(not(all(any(target_os = "linux", windows), target_arch = "x86_64")))]
pub fn virtual_tsc_reads() -> u64 {
    0
}

/// Native-mode state a `Machine` owns.
#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
pub(crate) use run::Native as NativeState;
/// Thunk slots end here in native mode (the page above holds the context block).
#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
pub(crate) const NATIVE_THUNK_END: u32 = run::CTX_PAGE;

/// Native mode does not exist here: no value of this type is ever made.
#[cfg(not(all(any(target_os = "linux", windows), target_arch = "x86_64")))]
#[derive(Debug)]
pub(crate) enum NativeState {}
#[cfg(not(all(any(target_os = "linux", windows), target_arch = "x86_64")))]
pub(crate) const NATIVE_THUNK_END: u32 = crate::THUNK_END;
#[cfg(not(all(any(target_os = "linux", windows), target_arch = "x86_64")))]
impl NativeState {
    pub(crate) fn install(_: &mut crate::Machine, _: NativeOptions) -> Result<Self, crate::ExecError> {
        Err(crate::ExecError::Host(
            NativeUnavailable::Platform.to_string(),
        ))
    }
    pub(crate) fn crossings(&self) -> u64 {
        match *self {}
    }
    pub(crate) fn teb_selectors(&self) -> usize {
        match *self {}
    }
    pub(crate) fn cpuid_mode(&self) -> CpuidMode {
        match *self {}
    }
    pub(crate) fn virtual_tsc(&self) -> bool {
        match *self {}
    }
    pub(crate) fn module_loaded(_: &mut crate::Machine, _: u32) -> Result<(), crate::ExecError> {
        Ok(())
    }
    pub(crate) fn last_context(&self) -> Option<NativeContext> {
        match *self {}
    }
    pub(crate) fn x87_top_nonzero(&self) -> u64 {
        match *self {}
    }
    pub(crate) fn watchdog_kick(&mut self) {
        match *self {}
    }
    pub(crate) fn set_watchdog(
        &mut self,
        _: Option<std::time::Duration>,
    ) -> Result<(), crate::ExecError> {
        match *self {}
    }
}
#[cfg(not(all(any(target_os = "linux", windows), target_arch = "x86_64")))]
impl crate::Machine {
    pub(crate) fn run_native(&mut self) -> Result<(), crate::ExecError> {
        unreachable!("no native state on this platform")
    }
}
