//! How Windows answers a `cpuid` of the guest: always at patched sites (see `native/cpuid.rs`). It
//! offers programs no way to make the instruction itself trap.

use crate::native::CpuidMode;
use crate::native::cpuid::set_mode;

/// Picks the CPUID path: patched sites, unless the real CPU is `wanted`.
pub(crate) fn setup(wanted: Option<CpuidMode>) -> CpuidMode {
    let m = match wanted {
        Some(CpuidMode::Real) => {
            eprintln!(
                "[native] CPUID: the real CPU answers the game (RS3_NATIVE_CPUID=real): the \
                 game sees another machine than under the JIT"
            );
            CpuidMode::Real
        }
        Some(CpuidMode::Faulting) => {
            eprintln!("[native] no CPUID faulting on Windows: patching the game's cpuid sites");
            CpuidMode::Patched
        }
        Some(CpuidMode::Patched) | None => CpuidMode::Patched,
    };
    set_mode(m);
    m
}

/// Nothing to do on another thread: the sites are patched in memory.
pub(crate) fn thread(_: CpuidMode) {}

pub(crate) fn teardown(_: CpuidMode) {}
