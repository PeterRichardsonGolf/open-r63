//! CPUID parity in native mode: the guest's `cpuid` answers from the translator's Pentium III
//! table ([`crate::cpuid_table`]) instead of the real CPU, so both backends
//! show the game the same machine.
//!
//! Where the system can make every `cpuid` of the guest trap, its fault handler answers
//! ([`CpuidMode::Faulting`], see `os/`). Elsewhere the sites are **patched**, which is what this
//! file does: each real `cpuid` in a loaded module's code ([`cpuid_sites`]) becomes `ud2` (the same
//! two bytes), and the handler answers an illegal instruction at a recorded site from the table.
//! The recorded sites live in a fixed array of atomics, so that the handler can read them.

use std::sync::atomic::{AtomicU8, AtomicU32, AtomicUsize, Ordering};

use iced_x86::Mnemonic;

use super::CpuidMode;
use super::sites::{code_sections, sites};
use crate::{ExecError, Machine};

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

/// Sets the process's CPUID path for a new native machine and forgets the sites of an earlier one
/// (one lives at a time).
pub(crate) fn set_mode(m: CpuidMode) {
    SITE_COUNT.store(0, Ordering::Release);
    MODE.store(encode(m), Ordering::Release);
}

/// Real `cpuid` instructions in `code` (loaded at guest address `base`), see [`sites`].
pub fn cpuid_sites(code: &[u8], base: u32) -> Vec<u32> {
    sites(code, base, Mnemonic::Cpuid)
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
    let Some(ranges) = code_sections(m, base)? else {
        eprintln!("[native] cpuid: the module at 0x{base:08x} is SteamStub-wrapped: not patched");
        return Ok(());
    };
    let mut n = 0;
    for (at, len) in ranges {
        n += patch_cpuid_range(m, at, len)?;
    }
    if n > 0 {
        eprintln!("[native] cpuid: {n} site(s) patched in the module at 0x{base:08x}");
    }
    Ok(())
}

/// Whether `at` is a patched site. The fault handler asks: no lock, no thread-local.
pub(crate) fn is_site(at: u32) -> bool {
    let n = SITE_COUNT.load(Ordering::Acquire);
    SITES[..n].iter().any(|s| s.load(Ordering::Relaxed) == at)
}

/// Whether the illegal instruction at `at` is a patched `cpuid`: a recorded site that still holds
/// the `ud2`. Sites stay recorded when their module is gone, and other code may lie there by then.
///
/// The second byte is read only after a first one that needs it: a one-byte instruction may end
/// its page.
///
/// # Safety
/// The CPU has fetched the instruction at `at` and found it illegal.
#[cfg_attr(
    not(any(windows, test)),
    allow(dead_code, reason = "Linux reads the bytes itself")
)]
pub(crate) unsafe fn is_patched_cpuid(at: u32) -> bool {
    let p = at as usize as *const u8;
    // SAFETY: caller contract; `0F` is never a whole instruction, so the CPU fetched the next byte.
    is_site(at) && unsafe { p.read() == 0x0F && p.add(1).read() == 0x0B }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn only_a_site_that_still_holds_its_ud2_is_a_cpuid() {
        const PAGE: usize = 0x1000;
        // SAFETY: two fresh pages below 2 GiB; the second is then made inaccessible.
        let page = unsafe {
            let p = libc::mmap(
                std::ptr::null_mut(),
                2 * PAGE,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_32BIT,
                -1,
                0,
            );
            assert_ne!(p, libc::MAP_FAILED);
            assert_eq!(libc::mprotect(p.add(PAGE), PAGE, libc::PROT_NONE), 0);
            p.cast::<u8>()
        };
        let base = page as usize as u32;
        let (first, last) = (base, base + PAGE as u32 - 1);
        for at in [first, last] {
            let n = SITE_COUNT.fetch_add(1, Ordering::AcqRel);
            SITES[n].store(at, Ordering::Release);
        }
        let holds = |at: u32, code: &[u8]| {
            // SAFETY: the bytes lie in the first page, and `is_patched_cpuid` reads what is there.
            unsafe {
                std::ptr::copy_nonoverlapping(code.as_ptr(), at as usize as *mut u8, code.len());
                is_patched_cpuid(at)
            }
        };
        assert!(holds(first, &[0x0F, 0x0B]), "the patch");
        assert!(!holds(first, &[0x0F, 0xFF]), "another illegal instruction");
        assert!(!holds(first + 0x10, &[0x0F, 0x0B]), "the game's own `ud2`");
        // At the end of the page: reading on would end the process.
        assert!(
            !holds(last, &[0xC4]),
            "a first byte that is not the patch's"
        );
        // SAFETY: the mapping made above.
        unsafe { libc::munmap(page.cast(), 2 * PAGE) };
    }
}
