//! Short `rep movs` / `rep stos` runs are lowered to an inline element loop. Whatever the
//! lowering does, results must equal the helper's (`set_string_inline(false)`): memory,
//! registers, and the fault (address, direction, completed iterations).

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, Machine};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;
const DATA_LEN: u32 = 0x3000;
/// A read-execute page right after `DATA` (a code page: stores to it are plain stores).
const CODE2: u32 = DATA + DATA_LEN;
const END: u32 = CODE2 + 0x1000;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }
}

#[derive(Clone, Copy, Debug)]
struct Case {
    movs: bool,
    bits: u32,
    df: bool,
    src: u32,
    dst: u32,
    cnt: u32,
    val: u32,
}

#[derive(Debug, PartialEq)]
struct Outcome {
    result: String,
    gpr: [u32; 8],
    data: Vec<u8>,
    code2: Vec<u8>,
}

fn run(case: Case, inline: bool) -> Outcome {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1000, Prot::RX).unwrap();
    mem.map(DATA, DATA_LEN, Prot::RW).unwrap();
    mem.map(CODE2, 0x1000, Prot::RX).unwrap();
    let fill: Vec<u8> = (0..(END - DATA)).map(|i| (i.wrapping_mul(2654435761) >> 11) as u8).collect();
    mem.write_bytes(DATA, &fill).unwrap();
    let mut a = CodeAssembler::new(32).unwrap();
    a.mov(esi, case.src).unwrap();
    a.mov(edi, case.dst).unwrap();
    a.mov(ecx, case.cnt).unwrap();
    a.mov(eax, case.val).unwrap();
    a.mov(ebx, 0xB0B0_B0B0u32).unwrap();
    a.mov(edx, 0xD0D0_D0D0u32).unwrap();
    if case.df { a.std().unwrap() } else { a.cld().unwrap() }
    match (case.movs, case.bits) {
        (true, 8) => a.rep().movsb(),
        (true, 16) => a.rep().movsw(),
        (true, _) => a.rep().movsd(),
        (false, 8) => a.rep().stosb(),
        (false, 16) => a.rep().stosw(),
        (false, _) => a.rep().stosd(),
    }
    .unwrap();
    a.cld().unwrap();
    a.ret().unwrap();
    let code = a.assemble(u64::from(CODE)).unwrap();
    mem.write_bytes(CODE, &code).unwrap();
    let mut m = Machine::new(mem).unwrap();
    m.set_string_inline(inline);
    // The two paths are compared by their registers at a fault: fast registers off.
    m.set_fast_regs(false);
    let r = m.call(CODE, &[]);
    let mut data = vec![0; DATA_LEN as usize];
    m.mem().read_bytes(DATA, &mut data).unwrap();
    let mut code2 = vec![0; 0x1000];
    m.mem().read_bytes(CODE2, &mut code2).unwrap();
    let mut gpr = [0; 8];
    gpr.copy_from_slice(&m.cpu().gpr[..8]);
    // A faulting element that straddles into an unmapped page: the helper reports the
    // element's address, the host MMU (as real hardware) the first unmapped byte. Both are in
    // the element, which starts at EDI (a write) or ESI (a read).
    let result = match r {
        Err(ExecError::PageFault { eip, addr, write }) => {
            let n = case.bits / 8;
            let start = if write { gpr[7] } else { gpr[6] };
            assert!(addr.wrapping_sub(start) < n, "fault address {addr:#x} outside the element at {start:#x}");
            format!("PageFault eip {eip:#x} element {start:#x} write {write}")
        }
        r => format!("{r:?}"),
    };
    Outcome { result, gpr, data, code2 }
}

fn check(case: Case) {
    let (a, b) = (run(case, true), run(case, false));
    assert_eq!((&a.result, a.gpr), (&b.result, b.gpr), "inline vs helper: {case:?}");
    let first = |x: &[u8], y: &[u8]| x.iter().zip(y).position(|(p, q)| p != q);
    assert_eq!(first(&a.data, &b.data), None, "data differs: {case:?}");
    assert_eq!(first(&a.code2, &b.code2), None, "code page differs: {case:?}");
}

#[test]
fn short_rep_runs_match_the_helper_over_random_cases() {
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..1500 {
        let bits = [8, 16, 32][(r.next() % 3) as usize];
        let cnt = match r.next() % 8 {
            0 => 0,
            1 => 1,
            2..=5 => r.next() % 20,
            6 => 16 + r.next() % 3,
            _ => r.next() % 90,
        };
        // Pointers anywhere from just below DATA to just past the code page, so some runs
        // start or end unmapped, cross a page, or write the code page.
        let pick = |r: &mut Rng| match r.next() % 4 {
            0 => DATA - 0x40 + r.next() % 0x80,
            1 => CODE2 - 0x40 + r.next() % 0x80,
            2 => END - 0x60 + r.next() % 0x80,
            _ => DATA - 0x20 + r.next() % (END - DATA + 0x40),
        };
        let src = pick(&mut r);
        // Overlap: half the time the destination sits a few bytes off the source.
        let dst = if r.next().is_multiple_of(2) { src.wrapping_add(r.next() % 41).wrapping_sub(20) } else { pick(&mut r) };
        check(Case { movs: r.next().is_multiple_of(2), bits, df: r.next().is_multiple_of(5), src, dst, cnt, val: r.next() });
    }
}

#[test]
fn overlapping_forward_byte_copy_smears_the_first_bytes() {
    for gap in 1..8 {
        for cnt in [1, 2, 3, 7, 15, 16, 17, 40] {
            check(Case { movs: true, bits: 8, df: false, src: DATA + 0x100, dst: DATA + 0x100 + gap, cnt, val: 0 });
            check(Case { movs: true, bits: 32, df: false, src: DATA + 0x100, dst: DATA + 0x100 + gap, cnt, val: 0 });
        }
    }
}

#[test]
fn edges_page_end_unmapped_tail_and_code_page() {
    for bits in [8, 16, 32] {
        for cnt in 0..=18 {
            let n = bits / 8;
            for back in 0..=20u32 {
                // Ends `back` bytes before / after the end of the mapped region.
                let dst = (END + 4).wrapping_sub(back).wrapping_sub(cnt * n);
                check(Case { movs: false, bits, df: false, src: DATA, dst, cnt, val: 0x1234_5678 });
                check(Case { movs: true, bits, df: false, src: DATA + 8, dst, cnt, val: 0 });
                check(Case { movs: true, bits, df: false, src: dst.wrapping_add(0x1000), dst: DATA + 4, cnt, val: 0 });
            }
            // The code page's first bytes, and the seam between the RW and RX pages.
            check(Case { movs: false, bits, df: false, src: 0, dst: CODE2 - 5, cnt, val: 0xA5A5_A5A5 });
            check(Case { movs: true, bits, df: true, src: DATA + 0x2000, dst: CODE2 + 3, cnt, val: 0 });
        }
    }
}

#[test]
fn ecx_zero_is_a_no_op_even_with_unmapped_pointers() {
    for movs in [true, false] {
        check(Case { movs, bits: 32, df: false, src: 0x1000_0000, dst: 0x2000_0000, cnt: 0, val: 7 });
    }
}
