//! How Linux answers a `cpuid` of the guest:
//!
//! - **Faulting** (where the CPU and kernel offer it): `arch_prctl(ARCH_SET_CPUID, 0)` on the guest
//!   thread makes every `cpuid` there raise SIGSEGV. A guest one (CS `0x23`) is answered from the
//!   table; a host one (CS `0x33`, std's feature detection, a driver) runs for real with faulting
//!   off for that one instruction.
//! - **Patched** (see `native/cpuid.rs`): SIGILL at a recorded site is answered from the table.
//!
//! The handler side ([`emulate`]) touches no thread-local and takes no lock.

use crate::native::CpuidMode;
use crate::native::cpuid::{is_site, mode, set_mode};
use crate::native::stubs::USER32_CS;

const ARCH_GET_CPUID: libc::c_int = 0x1011;
const ARCH_SET_CPUID: libc::c_int = 0x1012;

/// Turns CPUID faulting on or off for the calling thread. False when the CPU or kernel lacks it.
fn set_faulting(on: bool) -> bool {
    // SAFETY: arch_prctl(ARCH_SET_CPUID, n) only changes this thread's CPUID-faulting flag.
    unsafe { libc::syscall(libc::SYS_arch_prctl, ARCH_SET_CPUID, if on { 0 } else { 1 }) == 0 }
}

/// Whether the calling thread has CPUID faulting on.
fn faulting_here() -> bool {
    // SAFETY: arch_prctl(ARCH_GET_CPUID) only reads this thread's flag (1: cpuid enabled).
    unsafe { libc::syscall(libc::SYS_arch_prctl, ARCH_GET_CPUID, 0) == 0 }
}

/// Picks and sets up the CPUID path on the calling (guest) thread: `wanted`, or faulting where
/// it works and patched sites elsewhere. A wanted faulting the machine lacks becomes patched.
pub(crate) fn setup(wanted: Option<CpuidMode>) -> CpuidMode {
    let m = match wanted {
        Some(CpuidMode::Real) => {
            eprintln!(
                "[native] CPUID: the real CPU answers the game (RS3_NATIVE_CPUID=real): the \
                 game sees another machine than under the JIT"
            );
            CpuidMode::Real
        }
        Some(CpuidMode::Patched) => CpuidMode::Patched,
        Some(CpuidMode::Faulting) | None => {
            if set_faulting(true) {
                CpuidMode::Faulting
            } else {
                eprintln!("[native] CPUID faulting unavailable here: patching the game's cpuid sites");
                CpuidMode::Patched
            }
        }
    };
    set_mode(m);
    m
}

/// The per-thread half of [`setup`], on another thread the machine moved to.
pub(crate) fn thread(m: CpuidMode) {
    if m == CpuidMode::Faulting {
        set_faulting(true);
    }
}

/// Undoes [`setup`] on the calling thread (a native machine going away).
pub(crate) fn teardown(m: CpuidMode) {
    if m == CpuidMode::Faulting {
        set_faulting(false);
    }
}

/// Answers a `cpuid` that trapped, if this signal is one: a guest `cpuid` (faulting) or a patched
/// site (SIGILL) from the table, a host `cpuid` on a faulting thread for real. Returns true when
/// it rewrote the context to continue after the instruction.
///
/// # Safety
/// `uc` is the kernel's `ucontext_t` for this signal.
pub(super) unsafe fn emulate(sig: libc::c_int, uc: *mut libc::ucontext_t) -> bool {
    // SAFETY: caller contract.
    let Some(op) = (unsafe { super::signals::trapped_0f(sig, uc) }) else {
        return false;
    };
    // SAFETY: caller contract.
    let g = unsafe { &mut (*uc).uc_mcontext.gregs };
    let cs = g[libc::REG_CSGSFS as usize] as u64 & 0xFFFF;
    let rip = g[libc::REG_RIP as usize] as u64;
    let guest = cs == u64::from(USER32_CS);
    let answer = match (sig, op, guest, mode()) {
        (libc::SIGSEGV, 0xA2, true, Some(CpuidMode::Faulting)) => {
            crate::cpuid_table(g[libc::REG_RAX as usize] as u32)
        }
        (libc::SIGILL, 0x0B, true, Some(CpuidMode::Patched))
            if is_site(rip as u32) =>
        {
            crate::cpuid_table(g[libc::REG_RAX as usize] as u32)
        }
        (libc::SIGSEGV, 0xA2, false, _) if faulting_here() => {
            let (leaf, sub) = (g[libc::REG_RAX as usize] as u32, g[libc::REG_RCX as usize] as u32);
            set_faulting(false);
            // Faulting is off for this one instruction.
            let r = std::arch::x86_64::__cpuid_count(leaf, sub);
            set_faulting(true);
            [r.eax, r.ebx, r.ecx, r.edx]
        }
        _ => return false,
    };
    // 32-bit results zero-extend into the 64-bit registers, as the instruction does.
    g[libc::REG_RAX as usize] = i64::from(answer[0]);
    g[libc::REG_RBX as usize] = i64::from(answer[1]);
    g[libc::REG_RCX as usize] = i64::from(answer[2]);
    g[libc::REG_RDX as usize] = i64::from(answer[3]);
    g[libc::REG_RIP as usize] = (rip + 2) as i64;
    true
}
