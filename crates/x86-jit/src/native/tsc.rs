//! The guest's time-stamp counter in native mode.
//!
//! In play the guest's `rdtsc` reads the real TSC: Core calibrates its seconds per cycle against
//! `timeGetTime` at start-up, so any rate works. A virtual-clock run (`RS3_FIXED_FPS`: tests,
//! A/Bs) must read one clock everywhere, so there `prctl(PR_SET_TSC, PR_TSC_SIGSEGV)` makes
//! every `rdtsc` on the guest thread trap from the first guest instruction:
//! - a guest `rdtsc`/`rdtscp` (CS `0x23`) answers [`crate::guest_ns`], one read each, exactly as the
//!   translator's `rdtsc` does;
//! - a host one (CS `0x33`: the vDSO behind `Instant::now`, the guest clock's own calibration) runs
//!   for real with the TSC enabled for that one instruction.

use std::sync::atomic::{AtomicBool, Ordering};

/// Whether a virtual TSC is on in this process (a native machine asked for it).
static VIRTUAL: AtomicBool = AtomicBool::new(false);
/// Guest `rdtsc`s answered from the guest clock (each one a signal), since the process started.
static GUEST_TRAPS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Guest `rdtsc`s the virtual TSC has answered so far (each cost a signal).
pub fn virtual_tsc_reads() -> u64 {
    GUEST_TRAPS.load(Ordering::Relaxed)
}

pub(crate) fn set_trapping(on: bool) -> bool {
    let mode = if on { libc::PR_TSC_SIGSEGV } else { libc::PR_TSC_ENABLE };
    // SAFETY: prctl(PR_SET_TSC) only changes this thread's TSC-access flag.
    unsafe { libc::prctl(libc::PR_SET_TSC, mode, 0, 0, 0) == 0 }
}

fn trapping_here() -> bool {
    let mut mode: libc::c_int = 0;
    // SAFETY: prctl(PR_GET_TSC) writes this thread's flag into `mode`.
    let ok = unsafe { libc::prctl(libc::PR_GET_TSC, &raw mut mode, 0, 0, 0) == 0 };
    ok && mode == libc::PR_TSC_SIGSEGV
}

/// Turns the virtual TSC on for the calling (guest) thread.
pub(crate) fn setup(virtual_tsc: bool) -> Result<(), crate::ExecError> {
    if !virtual_tsc {
        return Ok(());
    }
    // Not in the fault handler, where a trapped `cpuid` would end the process.
    crate::x87::calibrate_clock();
    VIRTUAL.store(true, Ordering::Release);
    if set_trapping(true) {
        Ok(())
    } else {
        VIRTUAL.store(false, Ordering::Release);
        Err(crate::ExecError::Host(format!(
            "native: PR_SET_TSC refused ({}): no virtual TSC",
            std::io::Error::last_os_error()
        )))
    }
}

/// Undoes [`setup`] on the calling thread.
pub(crate) fn teardown(virtual_tsc: bool) {
    if virtual_tsc {
        set_trapping(false);
        VIRTUAL.store(false, Ordering::Release);
    }
}

/// Answers an `rdtsc`/`rdtscp` that trapped. Returns true when it rewrote the context to continue
/// after the instruction.
///
/// # Safety
/// `uc` is the kernel's `ucontext_t` for this SIGSEGV.
pub(crate) unsafe fn emulate(uc: *mut libc::ucontext_t) -> bool {
    // SAFETY: caller contract.
    let Some(op) = (unsafe { super::signals::trapped_0f(libc::SIGSEGV, uc) }) else {
        return false;
    };
    // SAFETY: caller contract.
    let g = unsafe { &mut (*uc).uc_mcontext.gregs };
    let cs = g[libc::REG_CSGSFS as usize] as u64 & 0xFFFF;
    let rip = g[libc::REG_RIP as usize] as u64;
    let len = match op {
        0x31 => 2,
        // SAFETY: a `0F 01` instruction is at least three bytes long, and this one was decoded.
        0x01 if unsafe { *((rip + 2) as *const u8) } == 0xF9 => 3,
        _ => return false,
    };
    let guest = cs == u64::from(super::stubs::USER32_CS);
    let (t, aux) = if guest {
        if !VIRTUAL.load(Ordering::Acquire) {
            return false;
        }
        GUEST_TRAPS.fetch_add(1, Ordering::Relaxed);
        // A virtual clock is read with atomics alone. Before the frame loop sets one, the guest
        // clock is the host's, read from the TSC ([`setup`] calibrated it): let it run as host
        // code (host FS base, TSC enabled) for this call. The one read of the clock's mode decides:
        // another thread may change it meanwhile.
        let t = if let Some(t) = crate::x87::virtual_ns() {
            t
        } else {
            // SAFETY: `uc` is this signal's context (caller contract).
            unsafe {
                super::signals::with_host_fs(uc.cast(), || {
                    set_trapping(false);
                    let t = crate::x87::host_ns();
                    set_trapping(true);
                    t
                })
            }
        };
        (t, 0)
    } else {
        if !trapping_here() {
            return false;
        }
        set_trapping(false);
        let mut aux = 0u32;
        // SAFETY: rdtsc/rdtscp have no preconditions; the TSC is enabled for this read.
        let t = unsafe {
            if len == 3 {
                std::arch::x86_64::__rdtscp(&raw mut aux)
            } else {
                std::arch::x86_64::_rdtsc()
            }
        };
        set_trapping(true);
        (t, aux)
    };
    g[libc::REG_RAX as usize] = i64::from(t as u32);
    g[libc::REG_RDX as usize] = i64::from((t >> 32) as u32);
    if len == 3 {
        g[libc::REG_RCX as usize] = i64::from(aux);
    }
    g[libc::REG_RIP as usize] = (rip + len) as i64;
    true
}
