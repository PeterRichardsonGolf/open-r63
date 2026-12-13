//! Native execution: guest code runs directly on the CPU in 32-bit compatibility mode (Linux
//! x86-64), instead of through the translator.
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
    /// Directly on the CPU in 32-bit compatibility mode (Linux x86-64 only).
    Native,
}

/// Why native execution cannot run here. The launcher logs it and falls back to the JIT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeUnavailable {
    /// Not Linux on x86-64.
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
}

impl fmt::Display for NativeUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Platform => "native execution unavailable on this platform (Linux x86-64 only)",
            Self::NoCompat32 => "the kernel offers no 32-bit code segment (IA32 emulation is off)",
            Self::LdtDenied => "modify_ldt is unavailable (kernel option or seccomp filter)",
            Self::NoFsgsbase => "the CPU or kernel lacks FSGSBASE",
            Self::LowMemoryTaken => "the low 4 GiB of the address space is already in use",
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
    /// The host signal (SIGSEGV, SIGILL, SIGFPE, SIGXCPU for the watchdog...).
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
pub fn probe() -> Result<(), NativeUnavailable> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        linux::probe()
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        Err(NativeUnavailable::Platform)
    }
}

/// What [`crate::Machine::new_native`] checks: everything [`probe`] does except the free low
/// 4 GiB, which the caller's identity memory already holds.
pub(crate) fn check_available() -> Result<(), crate::ExecError> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    let r = linux::check_cpu_and_kernel();
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    let r = Err(NativeUnavailable::Platform);
    r.map_err(|e| crate::ExecError::Host(format!("native execution unavailable: {e}")))
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod run;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod signals;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod altstack;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use signals::{guest_esp, in_guest_code, with_host_fs};
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod stubs;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod cpuid;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod tsc;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod watchdog;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod clock;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod fs_sels;

/// The guest's millisecond clock as native guest code at `at` (see `clock.rs`), falling back to
/// `host` (the host function's thunk) with the host's clock; `None` where native mode does not
/// exist.
pub fn tick_stub(at: u32, host: u32) -> Option<Vec<u8>> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        Some(clock::tick_stub(at, host))
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        let _ = (at, host);
        None
    }
}
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use cpuid::{cpuid_sites, patch_cpuid_range};
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use tsc::virtual_tsc_reads;

/// Guest `rdtsc`s the virtual TSC has answered (none on this platform).
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub fn virtual_tsc_reads() -> u64 {
    0
}

/// Native-mode state a `Machine` owns.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(crate) use run::Native as NativeState;
/// Thunk slots end here in native mode (the page above holds the context block).
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(crate) const NATIVE_THUNK_END: u32 = run::CTX_PAGE;

/// Native mode does not exist here: no value of this type is ever made.
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
#[derive(Debug)]
pub(crate) enum NativeState {}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) const NATIVE_THUNK_END: u32 = crate::THUNK_END;
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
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
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
impl crate::Machine {
    pub(crate) fn run_native(&mut self) -> Result<(), crate::ExecError> {
        unreachable!("no native state on this platform")
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod linux {
    use super::NativeUnavailable;
    use iced_x86::code_asm::*;

    /// `__USER32_CS`: the kernel's 32-bit user code segment.
    pub(crate) const USER32_CS: u64 = 0x23;
    /// `__USER_CS`: the 64-bit user code segment.
    pub(crate) const USER_CS: u64 = 0x33;

    pub(super) fn probe() -> Result<(), NativeUnavailable> {
        fsgsbase()?;
        ldt()?;
        low_memory()?;
        compat32()
    }

    pub(super) fn check_cpu_and_kernel() -> Result<(), NativeUnavailable> {
        fsgsbase()?;
        ldt()?;
        compat32()
    }

    fn fsgsbase() -> Result<(), NativeUnavailable> {
        // The kernel sets HWCAP2_FSGSBASE (bit 1) only when the CPU has it and it is enabled.
        // SAFETY: getauxval only reads the auxiliary vector.
        let hwcap2 = unsafe { libc::getauxval(libc::AT_HWCAP2) };
        if hwcap2 & 2 != 0 {
            Ok(())
        } else {
            Err(NativeUnavailable::NoFsgsbase)
        }
    }

    fn ldt() -> Result<(), NativeUnavailable> {
        let mut buf = [0u8; 16];
        // SAFETY: modify_ldt(0, ...) reads the LDT into `buf`, at most its length.
        let rc = unsafe { libc::syscall(libc::SYS_modify_ldt, 0, buf.as_mut_ptr(), buf.len()) };
        if rc >= 0 {
            Ok(())
        } else {
            Err(NativeUnavailable::LdtDenied)
        }
    }

    fn low_memory() -> Result<(), NativeUnavailable> {
        match guest_mem::GuestMemory::new_identity() {
            Ok(m) => {
                drop(m);
                Ok(())
            }
            Err(_) => Err(NativeUnavailable::LowMemoryTaken),
        }
    }

    /// Far-returns into a 32-bit stub that far-returns straight back, in a forked child.
    fn compat32() -> Result<(), NativeUnavailable> {
        // Assembled before the fork. Assembling allocates and takes locks, and a lock another
        // thread holds at the fork stays locked in the child for ever: the child would hang, and
        // this thread with it.
        let code = assemble(PROBE_PAGE).ok_or(NativeUnavailable::NoCompat32)?;
        // SAFETY: the child only maps a page, copies the stub, runs it and `_exit`s, with no
        // allocation and no lock; the parent waits.
        unsafe {
            let pid = libc::fork();
            if pid < 0 {
                return Err(NativeUnavailable::NoCompat32);
            }
            if pid == 0 {
                // A kernel without a 32-bit code segment kills the child: no core file for it.
                let none = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
                libc::setrlimit(libc::RLIMIT_CORE, &raw const none);
                libc::_exit(if round_trip(&code) { 0 } else { 1 });
            }
            let mut status = 0;
            if libc::waitpid(pid, &mut status, 0) != pid {
                return Err(NativeUnavailable::NoCompat32);
            }
            if libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0 {
                Ok(())
            } else {
                Err(NativeUnavailable::NoCompat32)
            }
        }
    }

    /// Page layout (one page below 2 GiB): the 64-bit entry, the 32-bit stub, the 64-bit landing,
    /// the saved host RSP, and a small stack the 32-bit side uses for its far return.
    /// The child's stub page (fixed: the low 4 GiB may be all reserved by guest memory).
    const PROBE_PAGE: u64 = 0x7FF0_0000;
    const ENTRY: u64 = 0x000;
    const STUB32: u64 = 0x100;
    const LANDING: u64 = 0x200;
    const SAVED_RSP: u64 = 0x300;
    const STACK_TOP: u64 = 0xF00;

    /// Runs the round trip with `code` in this (child) process. It must not allocate or lock (see
    /// `compat32`). Returns false if the page could not be mapped;
    /// a kernel without a 32-bit code segment kills the process with SIGSEGV instead.
    fn round_trip(code: &[(u64, Vec<u8>)]) -> bool {
        // SAFETY: this runs only in the forked child, which exits right after: replacing
        // whatever its copy of the address space holds at PROBE_PAGE (an identity guest
        // reservation, typically) harms nothing. The page sits below 2 GiB so its address fits
        // a sign-extended 32-bit push.
        unsafe {
            let p = libc::mmap(
                PROBE_PAGE as *mut libc::c_void,
                0x1000,
                libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED,
                -1,
                0,
            );
            if p == libc::MAP_FAILED {
                return false;
            }
            for (off, bytes) in code {
                std::ptr::copy_nonoverlapping(
                    bytes.as_ptr(),
                    (p as *mut u8).add(*off as usize),
                    bytes.len(),
                );
            }
            let entry: extern "C" fn() = std::mem::transmute(PROBE_PAGE + ENTRY);
            entry();
            true
        }
    }

    fn assemble(base: u64) -> Option<Vec<(u64, Vec<u8>)>> {
        let saved = base + SAVED_RSP;
        // 64-bit entry: save RSP, switch to the low stack, far-return into the 32-bit stub.
        let mut a = CodeAssembler::new(64).ok()?;
        a.mov(rax, saved).ok()?;
        a.mov(qword_ptr(rax), rsp).ok()?;
        a.mov(esp, (base + STACK_TOP) as u32).ok()?;
        a.push(USER32_CS as i32).ok()?;
        a.push((base + STUB32) as i32).ok()?;
        a.db(&[0x48, 0xCB]).ok()?; // retfq
        let entry = a.assemble(base + ENTRY).ok()?;
        // 32-bit stub: far-return to the 64-bit landing.
        let mut b = CodeAssembler::new(32).ok()?;
        b.push(USER_CS as u32).ok()?;
        b.push((base + LANDING) as u32).ok()?;
        b.retf().ok()?;
        let stub = b.assemble(base + STUB32).ok()?;
        // 64-bit landing: restore RSP and return to the caller of the entry.
        let mut c = CodeAssembler::new(64).ok()?;
        c.mov(rax, saved).ok()?;
        c.mov(rsp, qword_ptr(rax)).ok()?;
        c.ret().ok()?;
        let landing = c.assemble(base + LANDING).ok()?;
        Some(vec![(ENTRY, entry), (STUB32, stub), (LANDING, landing)])
    }
}
