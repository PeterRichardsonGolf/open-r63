//! Translated blocks must not cost a host page each (own test binary: measures process RSS).

use guest_mem::{GuestMemory, Prot};
use x86_jit::Machine;

#[cfg(not(windows))]
fn rss_bytes() -> u64 {
    let statm = std::fs::read_to_string("/proc/self/statm").unwrap();
    let pages: u64 = statm.split_whitespace().nth(1).unwrap().parse().unwrap();
    pages * 4096
}

/// The private memory of this process: on Windows the committed bytes are what a page for each
/// block would cost, and they do not shrink when the system trims the working set.
#[cfg(windows)]
fn rss_bytes() -> u64 {
    /// `PROCESS_MEMORY_COUNTERS`.
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        size: u32,
        faults: u32,
        /// Peak and current working set, four pool counters, the page file use and its peak.
        sizes: [usize; 8],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, size: u32) -> i32;
    }
    let size = size_of::<Counters>() as u32;
    let mut c = Counters { size, ..Counters::default() };
    // SAFETY: `c` is a `PROCESS_MEMORY_COUNTERS` of the size given, and the handle is our own.
    assert_ne!(unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, size) }, 0);
    c.sizes[6] as u64
}

#[test]
fn jit_memory_stays_compact() {
    const BLOCKS: u32 = 20_000;
    const CODE: u32 = 0x0040_0000;
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, BLOCKS * 4 + 0x1000, Prot::RX).unwrap();
    // Each block: `inc eax` (40) + `jmp $+2` (EB 00) — 20,000 distinct blocks, then `ret`.
    let mut code = Vec::new();
    for _ in 0..BLOCKS {
        code.extend_from_slice(&[0x40, 0xEB, 0x00]);
    }
    code.push(0xC3);
    mem.write_bytes(CODE, &code).unwrap();
    let mut m = Machine::new(mem).unwrap();
    let before = rss_bytes();
    assert_eq!(m.call(CODE, &[]).unwrap(), BLOCKS);
    let grown = rss_bytes().saturating_sub(before);
    // (Direct jumps join blocks into region translations, so there may be fewer translations
    // than blocks; memory must stay compact either way.)
    assert!(
        grown < 40 << 20,
        "RSS grew {} MiB for {BLOCKS} blocks",
        grown >> 20
    );
}
