//! CPUID parity in native mode: the guest's `cpuid` answers from the translator's Pentium III
//! table ([`crate::cpuid_table`]) instead of the real CPU, so both backends
//! show the game the same machine.
//!
//! - **Faulting** (where the CPU and kernel offer it): `arch_prctl(ARCH_SET_CPUID, 0)` on the guest
//!   thread makes every `cpuid` there raise SIGSEGV. A guest one (CS `0x23`) is answered from the
//!   table; a host one (CS `0x33`, std's feature detection, a driver) runs for real with faulting
//!   off for that one instruction.
//! - **Patched**: each real `cpuid` in a loaded module's code ([`cpuid_sites`]) becomes `ud2`
//!   (the same two bytes); SIGILL at a recorded site is answered from the table.
//!
//! The handler side ([`emulate`]) touches no thread-local and takes no lock: the recorded sites
//! live in a fixed array of atomics.

use std::sync::atomic::{AtomicU8, AtomicU32, AtomicUsize, Ordering};

use iced_x86::{Decoder, DecoderOptions, Mnemonic};

use super::CpuidMode;
use crate::{ExecError, Machine};

const ARCH_GET_CPUID: libc::c_int = 0x1011;
const ARCH_SET_CPUID: libc::c_int = 0x1012;

/// The process's CPUID path (0: no native machine yet).
static MODE: AtomicU8 = AtomicU8::new(0);
/// Patched `cpuid` sites (guest addresses), `SITE_COUNT` of them.
static SITES: [AtomicU32; MAX_SITES] = [const { AtomicU32::new(0) }; MAX_SITES];
static SITE_COUNT: AtomicUsize = AtomicUsize::new(0);
/// More than the game and every pack mod hold together (about 35 candidate byte pairs).
const MAX_SITES: usize = 512;

fn encode(m: CpuidMode) -> u8 {
    match m {
        CpuidMode::Faulting => 1,
        CpuidMode::Patched => 2,
        CpuidMode::Real => 3,
    }
}

pub(crate) fn mode() -> Option<CpuidMode> {
    match MODE.load(Ordering::Acquire) {
        1 => Some(CpuidMode::Faulting),
        2 => Some(CpuidMode::Patched),
        3 => Some(CpuidMode::Real),
        _ => None,
    }
}

/// Turns CPUID faulting on or off for the calling thread. False when the CPU or kernel lacks it.
pub(crate) fn set_faulting(on: bool) -> bool {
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
    MODE.store(encode(m), Ordering::Release);
    m
}

/// Undoes [`setup`] on the calling thread (a native machine going away).
pub(crate) fn teardown(m: CpuidMode) {
    if m == CpuidMode::Faulting {
        set_faulting(false);
    }
}

/// Real `cpuid` instructions in `code` (loaded at guest address `base`): each `0F A2` that linear
/// decoding reaches as an instruction start from 32, 48 and 64 bytes before it. A pair inside
/// another instruction (an immediate, a displacement) or in data between functions is skipped.
pub fn cpuid_sites(code: &[u8], base: u32) -> Vec<u32> {
    let mut out = Vec::new();
    for i in 0..code.len().saturating_sub(1) {
        if code[i] == 0x0F
            && code[i + 1] == 0xA2
            && [32usize, 48, 64]
                .iter()
                .all(|&back| lands_on_cpuid(code, base, i.saturating_sub(back), i))
        {
            out.push(base.wrapping_add(i as u32));
        }
    }
    out
}

fn lands_on_cpuid(code: &[u8], base: u32, start: usize, target: usize) -> bool {
    let ip0 = u64::from(base) + start as u64;
    let want = u64::from(base) + target as u64;
    let mut d = Decoder::with_ip(32, &code[start..], ip0, DecoderOptions::NONE);
    while d.can_decode() {
        let ip = d.ip();
        let ins = d.decode();
        if ip == want {
            return ins.mnemonic() == Mnemonic::Cpuid;
        }
        if ip > want {
            return false;
        }
    }
    false
}

/// Patches every real `cpuid` in `[start, start + len)` of `m`'s guest memory to `ud2` and records
/// the sites for the handler. Returns how many were patched. Does nothing unless the process's
/// path is [`CpuidMode::Patched`].
pub fn patch_cpuid_range(m: &mut Machine, start: u32, len: u32) -> Result<usize, ExecError> {
    if mode() != Some(CpuidMode::Patched) {
        return Ok(0);
    }
    let mut code = vec![0u8; len as usize];
    m.mem().read_bytes(start, &mut code)?;
    let sites = cpuid_sites(&code, start);
    for &at in &sites {
        let n = SITE_COUNT.load(Ordering::Acquire);
        if n == MAX_SITES {
            return Err(ExecError::Host(format!("native: more than {MAX_SITES} cpuid sites")));
        }
        SITES[n].store(at, Ordering::Release);
        SITE_COUNT.store(n + 1, Ordering::Release);
        m.mem_mut().write_bytes(at, &[0x0F, 0x0B])?;
    }
    Ok(sites.len())
}

/// Patches the executable sections of the module just loaded at `base` (patched path only).
pub(crate) fn module_loaded(m: &mut Machine, base: u32) -> Result<(), ExecError> {
    if mode() != Some(CpuidMode::Patched) {
        return Ok(());
    }
    const IMAGE_SCN_MEM_EXECUTE: u32 = 0x2000_0000;
    let mem = m.mem();
    let nt = base.wrapping_add(mem.read_u32(base + 0x3C)?);
    let sections = u32::from(mem.read_u16(nt + 6)?);
    let table = nt + 24 + u32::from(mem.read_u16(nt + 20)?);
    let mut ranges = Vec::new();
    for i in 0..sections {
        let s = table + 40 * i;
        // A SteamStub image (`.bind`) decrypts its own code at run time: never patch it.
        let mut name = [0u8; 8];
        mem.read_bytes(s, &mut name)?;
        if name.starts_with(b".bind") {
            eprintln!("[native] cpuid: the module at 0x{base:08x} is SteamStub-wrapped: not patched");
            return Ok(());
        }
        let (vsize, rva, flags) = (mem.read_u32(s + 8)?, mem.read_u32(s + 12)?, mem.read_u32(s + 36)?);
        if flags & IMAGE_SCN_MEM_EXECUTE != 0 && vsize != 0 {
            ranges.push((base + rva, vsize));
        }
    }
    let mut n = 0;
    for (at, len) in ranges {
        n += patch_cpuid_range(m, at, len)?;
    }
    if n > 0 {
        eprintln!("[native] cpuid: {n} site(s) patched in the module at 0x{base:08x}");
    }
    Ok(())
}

/// Answers a `cpuid` that trapped, if this signal is one: a guest `cpuid` (faulting) or a patched
/// site (SIGILL) from the table, a host `cpuid` on a faulting thread for real. Returns true when
/// it rewrote the context to continue after the instruction.
///
/// # Safety
/// `uc` is the kernel's `ucontext_t` for this signal; the interrupted RIP points at mapped code.
pub(crate) unsafe fn emulate(sig: libc::c_int, uc: *mut libc::ucontext_t) -> bool {
    // SAFETY: caller contract.
    let g = unsafe { &mut (*uc).uc_mcontext.gregs };
    let cs = g[libc::REG_CSGSFS as usize] as u64 & 0xFFFF;
    let rip = g[libc::REG_RIP as usize] as u64;
    // SAFETY: RIP is the instruction that trapped, so its two bytes are mapped and readable.
    let op = unsafe { std::ptr::read_unaligned(rip as *const [u8; 2]) };
    let guest = cs == u64::from(super::stubs::USER32_CS);
    let answer = match (sig, op, guest, mode()) {
        (libc::SIGSEGV, [0x0F, 0xA2], true, Some(CpuidMode::Faulting)) => {
            crate::cpuid_table(g[libc::REG_RAX as usize] as u32)
        }
        (libc::SIGILL, [0x0F, 0x0B], true, Some(CpuidMode::Patched))
            if is_site(rip as u32) =>
        {
            crate::cpuid_table(g[libc::REG_RAX as usize] as u32)
        }
        (libc::SIGSEGV, [0x0F, 0xA2], false, _) if faulting_here() => {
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

fn is_site(at: u32) -> bool {
    let n = SITE_COUNT.load(Ordering::Acquire);
    SITES[..n].iter().any(|s| s.load(Ordering::Relaxed) == at)
}
