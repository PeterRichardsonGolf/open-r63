//! A length from the guest is checked against its memory before the host makes a buffer that long.
//! Its own test binary: it watches every allocation of the process.

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use win_api::testing::{cdecl, scratch, stdcall};

struct Watch;

static LARGEST: AtomicUsize = AtomicUsize::new(0);

// SAFETY: hands every call to the system allocator unchanged.
unsafe impl GlobalAlloc for Watch {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        LARGEST.fetch_max(l.size(), Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        LARGEST.fetch_max(l.size(), Relaxed);
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        LARGEST.fetch_max(size, Relaxed);
        unsafe { System.realloc(p, l, size) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static WATCH: Watch = Watch;

const ADV: &str = "advapi32.dll";
const PRIV: &str = "api-ms-win-crt-private-l1-1-0.dll";
const STR: &str = "api-ms-win-crt-string-l1-1-0.dll";
/// Longer than the mapped memory at any address used here.
const LONG: u32 = 0x0200_0000;

#[test]
fn a_length_past_mapped_memory_makes_no_buffer() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let p = scratch(&mut m, &[7u8; 16]);
    let out = scratch(&mut m, &[0u8; 4]);
    let make = |m: &mut x86_jit::Machine, name, args: &[u32]| {
        assert_eq!(stdcall(m, ADV, name, args).unwrap(), 1, "{name}");
        m.mem().read_u32(out).unwrap()
    };
    let prov = make(&mut m, "CryptAcquireContextW", &[out, 0, 0, 24, 0]);
    let hash = make(&mut m, "CryptCreateHash", &[prov, 0x800C, 0, 0, out]);

    LARGEST.store(0, Relaxed);
    let results = [
        ("memset", cdecl(&mut m, STR, "memset", &[p, 1, LONG])),
        ("memcmp", cdecl(&mut m, PRIV, "memcmp", &[p, p, LONG])),
        ("CryptGenRandom", stdcall(&mut m, ADV, "CryptGenRandom", &[prov, LONG, p])),
        ("CryptHashData", stdcall(&mut m, ADV, "CryptHashData", &[hash, p, LONG, 0])),
    ];
    let largest = LARGEST.load(Relaxed);
    for (name, r) in results {
        assert!(r.is_err(), "{name} faults");
    }
    assert!(largest < LONG as usize / 4, "a host buffer of {largest} bytes");
    assert_eq!(m.mem().read_u8(p).unwrap(), 7, "nothing was written");
}
