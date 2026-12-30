//! The guest's time-stamp counter in native mode: how many reads the guest clock answered, and the
//! **patched** path for a system that cannot make `rdtsc` itself trap for one thread (Windows).
//!
//! There, and only in a run with a virtual clock, each real `rdtsc` (two bytes) and `rdtscp`
//! (three) in a loaded module's code becomes `ud2`, plus a filler byte (`int3`, which nothing runs)
//! for the second. The fault handler answers the illegal instruction at a recorded site from the guest clock. In play nothing
//! is patched and the game reads the real counter. Where the system can trap (Linux, see `os/`)
//! nothing is patched either.
//!
//! Limits, all of which leave the real counter: an instruction with a prefix, code that a library
//! writes or unpacks after it was loaded, and a call into a library before it is loaded to the end
//! (two that import each other).

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use iced_x86::Mnemonic;

use super::sites::{code_sections, sites};
use crate::native::ExecMode;
use crate::{ExecError, Machine};

/// Guest `rdtsc`s answered from the guest clock (each one a trip through the fault handler), since
/// the process started.
static GUEST_TRAPS: AtomicU64 = AtomicU64::new(0);

/// Whether modules are patched: a native machine with a virtual clock lives, on such a system.
static PATCHING: AtomicBool = AtomicBool::new(false);
/// Patched sites: the guest address, and the length of the instruction above it (`<< 32`).
static SITES: [AtomicU64; MAX_SITES] = [const { AtomicU64::new(0) }; MAX_SITES];
static SITE_COUNT: AtomicUsize = AtomicUsize::new(0);
const MAX_SITES: usize = 1024;

/// Guest `rdtsc`s the virtual TSC has answered so far (each cost a signal or an exception).
pub fn virtual_tsc_reads() -> u64 {
    GUEST_TRAPS.load(Ordering::Relaxed)
}

/// One more. The fault handler calls it: no lock, no thread-local.
pub(crate) fn count_read() {
    GUEST_TRAPS.fetch_add(1, Ordering::Relaxed);
}

/// Turns the patched path on or off for the modules loaded from now on, and forgets the sites of an
/// earlier machine: one native machine lives at a time, and the next one's code may lie elsewhere.
#[cfg_attr(not(windows), allow(dead_code, reason = "Linux makes the instruction trap"))]
pub(crate) fn set_patching(on: bool) {
    PATCHING.store(false, Ordering::Release);
    SITE_COUNT.store(0, Ordering::Release);
    PATCHING.store(on, Ordering::Release);
}

/// Patches every real `rdtsc` and `rdtscp` in `[start, start + len)` of `m`'s guest memory and
/// records the sites for the handler. Returns how many were patched. Does nothing unless the
/// patched path is on and `m` is the native machine. On an error nothing was patched.
pub fn patch_tsc_range(m: &mut Machine, start: u32, len: u32) -> Result<usize, ExecError> {
    if !PATCHING.load(Ordering::Acquire) || m.exec_mode() != ExecMode::Native {
        return Ok(0);
    }
    let mut code = vec![0u8; len as usize];
    m.mem().read_bytes(start, &mut code)?;
    let found: Vec<(u32, &[u8])> =
        [(Mnemonic::Rdtsc, &[0x0F, 0x0B][..]), (Mnemonic::Rdtscp, &[0x0F, 0x0B, 0xCC][..])]
            .into_iter()
            .flat_map(|(want, new)| sites(&code, start, want).into_iter().map(move |at| (at, new)))
            .collect();
    if SITE_COUNT.load(Ordering::Acquire) + found.len() > MAX_SITES {
        return Err(ExecError::Host(format!("native: more than {MAX_SITES} rdtsc sites")));
    }
    for &(at, new) in &found {
        record(at, new.len() as u32);
        m.mem_mut().write_bytes(at, new)?;
    }
    Ok(found.len())
}

/// Remembers a site; the caller made sure of the room. One that is known already (a module loaded where another was) is overwritten.
fn record(at: u32, len: u32) {
    let n = SITE_COUNT.load(Ordering::Acquire);
    let entry = u64::from(len) << 32 | u64::from(at);
    if let Some(known) = SITES[..n].iter().find(|s| s.load(Ordering::Relaxed) as u32 == at) {
        known.store(entry, Ordering::Release);
        return;
    }
    SITES[n].store(entry, Ordering::Release);
    SITE_COUNT.store(n + 1, Ordering::Release);
}

/// Patches the executable sections of the module just loaded at `base` (patched path only).
pub(crate) fn module_loaded(m: &mut Machine, base: u32) -> Result<(), ExecError> {
    if !PATCHING.load(Ordering::Acquire) {
        return Ok(());
    }
    let Some(ranges) = code_sections(m, base)? else {
        eprintln!("[native] rdtsc: the module at 0x{base:08x} is SteamStub-wrapped: not patched");
        return Ok(());
    };
    let (mut n, mut left) = (0, 0);
    for (at, len) in ranges {
        n += patch_tsc_range(m, at, len)?;
        let mut code = vec![0u8; len as usize];
        m.mem().read_bytes(at, &mut code)?;
        left += code.windows(2).filter(|w| *w == [0x0F, 0x31]).count();
        left += code.windows(3).filter(|w| *w == [0x0F, 0x01, 0xF9]).count();
    }
    if n + left > 0 {
        eprintln!(
            "[native] rdtsc: {n} site(s) patched in the module at 0x{base:08x}, {left} place(s) with \
             the same bytes left alone"
        );
    }
    Ok(())
}

/// The length of the `rdtsc` or `rdtscp` that was patched at `at`, if the illegal instruction there
/// is one: a recorded site that still holds the `ud2`, while the patched path is on. Sites stay
/// recorded when their module is gone, and other code may lie there by then. No lock, no
/// thread-local.
///
/// # Safety
/// The CPU has fetched the instruction at `at` and found it illegal.
#[cfg_attr(not(windows), allow(dead_code, reason = "Linux makes the instruction trap"))]
pub(crate) unsafe fn patched_len(at: u32) -> Option<u32> {
    if !PATCHING.load(Ordering::Acquire) {
        return None;
    }
    let n = SITE_COUNT.load(Ordering::Acquire);
    let entry = SITES[..n].iter().map(|s| s.load(Ordering::Relaxed)).find(|&s| s as u32 == at)?;
    let p = at as usize as *const u8;
    // SAFETY: caller contract; the second byte is read only after `0F`, which is never a whole
    // instruction, so the CPU fetched the next byte too.
    let holds = unsafe { p.read() == 0x0F && p.add(1).read() == 0x0B };
    holds.then_some((entry >> 32) as u32)
}

#[cfg(test)]
mod tests {
    use iced_x86::code_asm::*;

    use super::*;

    /// Forty bytes of ground, the pattern inside an immediate, then the two real instructions.
    fn code() -> (Vec<u8>, u32, u32) {
        let mut a = CodeAssembler::new(32).unwrap();
        for _ in 0..40 {
            a.nop().unwrap();
        }
        a.mov(eax, 0x0031_0F00u32).unwrap(); // B8 00 0F 31 00
        a.mov(ecx, 0xF901_0F00u32).unwrap(); // B9 00 0F 01 F9
        a.rdtsc().unwrap();
        a.rdtscp().unwrap();
        a.ret().unwrap();
        let code = a.assemble(0x1000_0000).unwrap();
        let end = 0x1000_0000 + code.len() as u32;
        (code, end - 6, end - 4)
    }

    #[test]
    fn scan_skips_rdtsc_bytes_inside_an_instruction() {
        let (code, rdtsc, rdtscp) = code();
        assert_eq!(code.windows(2).filter(|w| *w == [0x0F, 0x31]).count(), 2, "one real, one not");
        assert_eq!(code.windows(3).filter(|w| *w == [0x0F, 0x01, 0xF9]).count(), 2, "one real, one not");
        assert_eq!(sites(&code, 0x1000_0000, Mnemonic::Rdtsc), [rdtsc]);
        assert_eq!(sites(&code, 0x1000_0000, Mnemonic::Rdtscp), [rdtscp]);
    }

    #[test]
    fn a_site_met_again_is_recorded_once() {
        record(0x7000_0000, 2);
        let n = SITE_COUNT.load(Ordering::Acquire);
        record(0x7000_0000, 3);
        assert_eq!(SITE_COUNT.load(Ordering::Acquire), n);
        let found: Vec<u64> = SITES[..n]
            .iter()
            .map(|s| s.load(Ordering::Relaxed))
            .filter(|&s| s as u32 == 0x7000_0000)
            .collect();
        assert_eq!(found, [3u64 << 32 | 0x7000_0000]);
    }
}
