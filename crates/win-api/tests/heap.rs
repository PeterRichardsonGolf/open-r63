//! Guest heaps and virtual memory.

mod common;

use win_api::testing::stdcall;
use win_api::{Win32Error, heap, last_error};

const HEAP_ZERO_MEMORY: u32 = 8;
const MEM_COMMIT: u32 = 0x1000;
const MEM_RESERVE: u32 = 0x2000;
const MEM_RELEASE: u32 = 0x8000;
const PAGE_READWRITE: u32 = 4;

fn k32(m: &mut x86_jit::Machine, name: &str, args: &[u32]) -> u32 {
    stdcall(m, "kernel32.dll", name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

#[test]
fn heap_alloc_free_reuse() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let h = k32(&mut m, "HeapCreate", &[0, 0, 0]);
    assert_ne!(h, 0);
    let p = k32(&mut m, "HeapAlloc", &[h, 0, 100]);
    assert_ne!(p, 0);
    assert_eq!(p % 16, 0, "16-byte aligned");
    assert_eq!(k32(&mut m, "HeapSize", &[h, 0, p]), 100);
    assert_eq!(k32(&mut m, "HeapFree", &[h, 0, p]), 1);
    assert_eq!(
        k32(&mut m, "HeapAlloc", &[h, 0, 100]),
        p,
        "freed block reused"
    );
    assert_eq!(
        k32(&mut m, "HeapFree", &[h, 0, 0x1234_5670]),
        0,
        "bogus pointer"
    );
    assert_eq!(last_error(&m), Win32Error::INVALID_PARAMETER.0);
    assert_eq!(k32(&mut m, "HeapDestroy", &[h]), 1);
}

#[test]
fn heap_zero_memory_flag() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let h = k32(&mut m, "GetProcessHeap", &[]);
    assert_ne!(h, 0);
    let p = k32(&mut m, "HeapAlloc", &[h, 0, 64]);
    m.mem_mut().write_bytes(p, &[0xAA; 64]).unwrap();
    k32(&mut m, "HeapFree", &[h, 0, p]);
    let q = k32(&mut m, "HeapAlloc", &[h, HEAP_ZERO_MEMORY, 64]);
    assert_eq!(q, p);
    let mut b = [0xFFu8; 64];
    m.mem().read_bytes(q, &mut b).unwrap();
    assert_eq!(b, [0u8; 64]);
}

#[test]
fn heap_realloc_preserves_prefix() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let h = k32(&mut m, "GetProcessHeap", &[]);
    let p = k32(&mut m, "HeapAlloc", &[h, 0, 32]);
    let pat: Vec<u8> = (0..32).collect();
    m.mem_mut().write_bytes(p, &pat).unwrap();
    let _blocker = k32(&mut m, "HeapAlloc", &[h, 0, 32]);
    let q = k32(&mut m, "HeapReAlloc", &[h, HEAP_ZERO_MEMORY, p, 4096]);
    assert_ne!(q, 0);
    let mut b = vec![0u8; 4096];
    m.mem().read_bytes(q, &mut b).unwrap();
    assert_eq!(&b[..32], &pat[..]);
    assert!(
        b[32..].iter().all(|&x| x == 0),
        "HEAP_ZERO_MEMORY zeroes the grown tail"
    );
    assert_eq!(k32(&mut m, "HeapSize", &[h, 0, q]), 4096);
    let r = k32(&mut m, "HeapReAlloc", &[h, 0, q, 8]);
    assert_eq!(r, q, "shrinking stays in place");
    assert_eq!(k32(&mut m, "HeapSize", &[h, 0, r]), 8);
}

/// Deterministic xorshift, so the run is reproducible without a `rand` dependency.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[test]
fn heap_reuses_and_never_overlaps() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let h = heap::create(&mut m, 0, 0).unwrap();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    // Shadow model: pointer -> (size, fill byte).
    let mut live: Vec<(u32, u32, u8)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut reused = 0u32;
    let sizes = [1u32, 8, 16, 24, 100, 256, 1000, 4096, 10_000, 70_000];
    for op in 0..100_000u32 {
        let r = rng.below(10);
        if live.is_empty() || r < 4 {
            let size = sizes[rng.below(sizes.len() as u64) as usize] + rng.below(16) as u32;
            let p = heap::alloc(&mut m, h, size, false).unwrap();
            if !seen.insert(p) {
                reused += 1;
            }
            let fill = (op % 251) as u8;
            m.mem_mut()
                .write_bytes(p, &vec![fill; size as usize])
                .unwrap();
            live.push((p, size, fill));
        } else if r < 8 {
            let i = rng.below(live.len() as u64) as usize;
            let (p, size, fill) = live.swap_remove(i);
            let mut b = vec![0u8; size as usize];
            m.mem().read_bytes(p, &mut b).unwrap();
            assert!(
                b.iter().all(|&x| x == fill),
                "block {p:#x} corrupted (op {op})"
            );
            heap::free(&mut m, h, p).unwrap();
        } else {
            let i = rng.below(live.len() as u64) as usize;
            let (p, size, fill) = live[i];
            let new = sizes[rng.below(sizes.len() as u64) as usize];
            let q = heap::realloc(&mut m, h, p, new, false).unwrap();
            let keep = size.min(new) as usize;
            let mut b = vec![0u8; keep];
            m.mem().read_bytes(q, &mut b).unwrap();
            assert!(b.iter().all(|&x| x == fill), "realloc lost data (op {op})");
            m.mem_mut()
                .write_bytes(q, &vec![fill; new as usize])
                .unwrap();
            live[i] = (q, new, fill);
        }
        if op % 5000 == 0 || op == 99_999 {
            let segs = heap::segments(&m, h);
            let mut spans: Vec<(u32, u32)> = live.iter().map(|&(p, s, _)| (p, s)).collect();
            spans.sort();
            for w in spans.windows(2) {
                assert!(w[0].0 + w[0].1 <= w[1].0, "overlap {w:x?} at op {op}");
            }
            for &(p, s) in &spans {
                assert!(
                    segs.iter().any(|&(b, len)| p >= b
                        && u64::from(p) + u64::from(s) <= u64::from(b) + u64::from(len)),
                    "block {p:#x}+{s} outside the heap's segments"
                );
                assert_eq!(heap::size(&m, h, p).unwrap(), s);
            }
        }
    }
    let reserved: u64 = heap::segments(&m, h)
        .iter()
        .map(|&(_, l)| u64::from(l))
        .sum();
    assert!(reused > 10_000, "freed blocks are reused ({reused})");
    assert!(
        reserved < 64 << 20,
        "heap stays compact: {reserved} bytes reserved"
    );
}

#[test]
fn virtual_alloc_reserve_commit() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let base = k32(
        &mut m,
        "VirtualAlloc",
        &[0, 0x10_0000, MEM_RESERVE, PAGE_READWRITE],
    );
    assert_ne!(base, 0);
    assert_eq!(base % 0x1_0000, 0, "64 KiB allocation granularity");
    let page = k32(
        &mut m,
        "VirtualAlloc",
        &[base + 0x2345, 0x1000, MEM_COMMIT, PAGE_READWRITE],
    );
    assert_eq!(page, base + 0x2000, "commit rounds down to the page");
    m.mem_mut().write_u32(page, 7).unwrap();

    let mbi = win_api::testing::scratch(&mut m, &[0u8; 28]);
    assert_eq!(k32(&mut m, "VirtualQuery", &[page + 4, mbi, 28]), 28);
    let f = |m: &x86_jit::Machine, i: u32| m.mem().read_u32(mbi + 4 * i).unwrap();
    assert_eq!(f(&m, 0), page, "BaseAddress");
    assert_eq!(f(&m, 1), base, "AllocationBase");
    assert_eq!(f(&m, 4), MEM_COMMIT, "State");

    let old = win_api::testing::scratch(&mut m, &[0u8; 4]);
    assert_eq!(k32(&mut m, "VirtualProtect", &[page, 0x1000, 2, old]), 1);
    assert_eq!(m.mem().read_u32(old).unwrap(), PAGE_READWRITE);

    assert_eq!(k32(&mut m, "VirtualFree", &[base, 0, MEM_RELEASE]), 1);
    assert!(!m.mem().is_mapped(base, 1));
    let one = k32(
        &mut m,
        "VirtualAlloc",
        &[0, 0x3000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE],
    );
    assert_eq!(m.mem().read_u32(one).unwrap(), 0);
}

/// On Windows, native execution cannot have every page of the guest space.
#[test]
fn a_page_the_host_process_keeps_is_reserved_not_free() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let held = m.mem().find_free(0x10_0000, 0x1_0000, 0x5000_0000).unwrap() + 0x1_0000;
    m.mem_mut().mark_taken(held / 0x1000..held / 0x1000 + 2);
    let mbi = win_api::testing::scratch(&mut m, &[0u8; 28]);
    let mut query = |at: u32| {
        assert_eq!(k32(&mut m, "VirtualQuery", &[at, mbi, 28]), 28);
        let f = |i: u32| m.mem().read_u32(mbi + 4 * i).unwrap();
        (f(0), f(3), f(4))
    };
    assert_eq!(query(held - 0x1000), (held - 0x1000, 0x1000, 0x1_0000), "free up to it");
    assert_eq!(query(held + 4), (held, 0x2000, MEM_RESERVE));
    assert_eq!(k32(&mut m, "IsBadReadPtr", &[held, 4]), 1);
    let want = [held, 0x1000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE];
    assert_eq!(k32(&mut m, "VirtualAlloc", &want), 0);
}

#[test]
fn global_alloc_and_memory_status() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let p = k32(&mut m, "GlobalAlloc", &[0x40, 100]);
    assert_ne!(p, 0);
    assert_eq!(m.mem().read_u32(p + 96).unwrap(), 0);
    assert_eq!(k32(&mut m, "GlobalFree", &[p]), 0, "NULL on success");

    let ms = win_api::testing::scratch(&mut m, &[0u8; 32]);
    k32(&mut m, "GlobalMemoryStatus", &[ms]);
    assert_eq!(m.mem().read_u32(ms).unwrap(), 32);
    assert_eq!(m.mem().read_u32(ms + 8).unwrap(), 512 << 20, "dwTotalPhys");
    assert_eq!(
        m.mem().read_u32(ms + 24).unwrap(),
        0x7FFE_0000,
        "dwTotalVirtual"
    );

    assert_eq!(k32(&mut m, "IsBadReadPtr", &[ms, 32]), 0);
    assert_eq!(k32(&mut m, "IsBadWritePtr", &[0x10, 4]), 1);
    assert_eq!(
        k32(&mut m, "IsBadReadPtr", &[0x10, 0]),
        0,
        "zero length is never bad"
    );
    assert_eq!(k32(&mut m, "IsBadCodePtr", &[0]), 1);
}

/// UE2's FMallocWindows commits without reserving first: `VirtualAlloc(NULL, n, MEM_COMMIT)`.
#[test]
fn virtual_alloc_commit_with_null_address_reserves_too() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let p = k32(
        &mut m,
        "VirtualAlloc",
        &[0, 0x2_0000, MEM_COMMIT, PAGE_READWRITE],
    );
    assert_ne!(p, 0);
    assert!(m.mem().is_mapped(p, 0x2_0000));
    assert_eq!(k32(&mut m, "VirtualFree", &[p, 0, MEM_RELEASE]), 1);
}

/// A reservation at an address that is not 64 KiB aligned covers the whole requested range.
#[test]
fn virtual_alloc_unaligned_address_covers_the_range() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let want = 0x0700_F000;
    let p = k32(
        &mut m,
        "VirtualAlloc",
        &[want, 0x2000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE],
    );
    assert_eq!(p, 0x0700_0000, "rounded down to the allocation granularity");
    assert!(
        m.mem().is_mapped(want, 0x2000),
        "the requested tail is mapped"
    );
}

#[test]
fn a_freed_small_block_goes_to_the_next_allocation_of_its_size() {
    // Small blocks are kept on per-size lists (as Windows' low-fragmentation heap does):
    // the last one freed is handed out first, without coalescing with its neighbours.
    let d = common::dirs();
    let mut m = common::machine(&d);
    let h = heap::create(&mut m, 0, 0).unwrap();
    let a = heap::alloc(&mut m, h, 32, false).unwrap();
    let b = heap::alloc(&mut m, h, 32, false).unwrap();
    let _c = heap::alloc(&mut m, h, 32, false).unwrap();
    heap::free(&mut m, h, a).unwrap();
    heap::free(&mut m, h, b).unwrap();
    assert_eq!(heap::alloc(&mut m, h, 30, false).unwrap(), b);
    assert_eq!(heap::alloc(&mut m, h, 32, false).unwrap(), a);
    // A block of another size class doesn't come from them.
    let e = heap::alloc(&mut m, h, 20, false).unwrap();
    assert!(e != a && e != b);
}

#[test]
fn guest_memory_report_shows_heap_and_virtual_allocations() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let before = win_api::guest_memory(&m);
    let h = k32(&mut m, "HeapCreate", &[0, 0, 0]);
    let p = k32(&mut m, "HeapAlloc", &[h, 0, 3 << 20]);
    assert_ne!(p, 0);
    let v = k32(&mut m, "VirtualAlloc", &[0, 5 << 20, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE]);
    assert_ne!(v, 0);
    let after = win_api::guest_memory(&m);
    assert!(after.heap_bytes >= before.heap_bytes + (3 << 20), "{before:?} -> {after:?}");
    assert!(after.heap_high_water >= after.heap_bytes);
    assert!(after.virtual_bytes >= before.virtual_bytes + (5 << 20), "{before:?} -> {after:?}");
    assert_eq!(k32(&mut m, "HeapFree", &[h, 0, p]), 1);
    assert!(win_api::guest_memory(&m).heap_bytes < after.heap_bytes, "a freed block leaves the count");
}

/// A crash report says which heap block an address falls in: its base, capacity and requested
/// size, or that it is freed heap memory, or neither.
#[test]
fn an_address_is_placed_in_its_live_or_freed_block() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let h = k32(&mut m, "HeapCreate", &[0, 0, 0]);
    let a = k32(&mut m, "HeapAlloc", &[h, 0, 0x1c]);
    let b = k32(&mut m, "HeapAlloc", &[h, 0, 0x300]);
    let c = k32(&mut m, "HeapAlloc", &[h, 0, 0x40]);
    let live = |m: &x86_jit::Machine, at: u32| heap::block_at(m, at);
    assert_eq!(live(&m, a), Some(heap::BlockAt { heap: h, base: a, cap: 0x20, req: 0x1c, live: true }));
    assert_eq!(live(&m, a + 0x1c), Some(heap::BlockAt { heap: h, base: a, cap: 0x20, req: 0x1c, live: true }));
    assert_eq!(live(&m, b + 0x2ff).map(|x| (x.base, x.req)), Some((b, 0x300)));
    assert_eq!(k32(&mut m, "HeapFree", &[h, 0, b]), 1);
    let freed = live(&m, b + 0x10).expect("in a freed block");
    assert!(!freed.live && freed.heap == h && freed.base <= b + 0x10, "{freed:?}");
    assert_eq!(live(&m, c).map(|x| x.base), Some(c));
    assert_eq!(live(&m, 0x10), None, "not heap memory");
}

fn fill(m: &mut x86_jit::Machine, at: u32, len: u32, byte: u8) {
    m.mem_mut().write_bytes(at, &vec![byte; len as usize]).unwrap();
}

fn all_zero(m: &x86_jit::Machine, at: u32, len: u32) -> bool {
    let mut b = vec![0xAAu8; len as usize];
    m.mem().read_bytes(at, &mut b).unwrap();
    b.iter().all(|&x| x == 0)
}

/// A block handed out again reads as zero, as fresh Windows heap pages do: 1.60 reads past an
/// array's count in places (the static-mesh batcher's `m_Batches` loop) and only survives when
/// that memory is zero.
#[test]
fn a_reused_block_reads_as_zero() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let h = k32(&mut m, "HeapCreate", &[0, 0, 0]);
    let p = k32(&mut m, "HeapAlloc", &[h, 0, 0x39c]);
    fill(&mut m, p, 0x39c, 0x5A);
    assert_eq!(k32(&mut m, "HeapFree", &[h, 0, p]), 1);
    let q = k32(&mut m, "HeapAlloc", &[h, 0, 0x39c]);
    assert_eq!(q, p, "the freed block is reused");
    assert!(all_zero(&m, q, 0x39c));
    // A large block from the coalescing lists, too.
    let big = k32(&mut m, "HeapAlloc", &[h, 0, 0x8000]);
    let _guard = k32(&mut m, "HeapAlloc", &[h, 0, 0x10]);
    fill(&mut m, big, 0x8000, 0x77);
    assert_eq!(k32(&mut m, "HeapFree", &[h, 0, big]), 1);
    let again = k32(&mut m, "HeapAlloc", &[h, 0, 0x6000]);
    assert_eq!(again, big);
    assert!(all_zero(&m, again, 0x6000));
}

/// Growing a block keeps its bytes and the new tail reads as zero, moved or in place.
#[test]
fn a_grown_block_has_a_zero_tail() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let h = k32(&mut m, "HeapCreate", &[0, 0, 0]);
    // Garbage where the blocks will grow into.
    let junk = k32(&mut m, "HeapAlloc", &[h, 0, 0x2000]);
    fill(&mut m, junk, 0x2000, 0x33);
    assert_eq!(k32(&mut m, "HeapFree", &[h, 0, junk]), 1);
    let a = k32(&mut m, "HeapAlloc", &[h, 0, 0x40]);
    fill(&mut m, a, 0x40, 0x11);
    let a2 = k32(&mut m, "HeapReAlloc", &[h, 0, a, 0x1000]);
    let mut head = [0u8; 0x40];
    m.mem().read_bytes(a2, &mut head).unwrap();
    assert!(head.iter().all(|&x| x == 0x11), "kept");
    assert!(all_zero(&m, a2 + 0x40, 0x1000 - 0x40), "the tail");
}

/// `RS3_HEAP_ZERO=0` (here [`heap::set_zero_new`]) keeps the old bytes, for A/B runs.
#[test]
fn zeroing_can_be_turned_off() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    heap::set_zero_new(&mut m, false);
    let h = k32(&mut m, "HeapCreate", &[0, 0, 0]);
    let p = k32(&mut m, "HeapAlloc", &[h, 0, 0x40]);
    fill(&mut m, p, 0x40, 0x5A);
    assert_eq!(k32(&mut m, "HeapFree", &[h, 0, p]), 1);
    let q = k32(&mut m, "HeapAlloc", &[h, 0, 0x40]);
    assert_eq!(q, p);
    assert!(!all_zero(&m, q, 0x40));
}

/// Telemetry counts the bytes zeroed for the guest (the cost of [`a_reused_block_reads_as_zero`]).
#[test]
fn zeroed_bytes_are_counted() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let h = k32(&mut m, "HeapCreate", &[0, 0, 0]);
    let before = win_api::guest_memory(&m).heap_zeroed;
    let p = k32(&mut m, "HeapAlloc", &[h, 0, 0x100]);
    assert_eq!(win_api::guest_memory(&m).heap_zeroed - before, 0x100);
    k32(&mut m, "HeapReAlloc", &[h, 0, p, 0x180]);
    assert_eq!(win_api::guest_memory(&m).heap_zeroed - before, 0x180);
}
