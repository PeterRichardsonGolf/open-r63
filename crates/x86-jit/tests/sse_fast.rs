//! The guard-light SSE lowering (`RS3_SSE_FAST`) keeps the common arithmetic inline: operands
//! the default lowering sends to the pure-value helper (denormals, infinities, tiny and
//! overflowing results) stay inline when MXCSR is at its running state. One test in this file:
//! the counts it reads are process-wide.

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{Machine, SseFast};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;

fn kernel(fast: SseFast) -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1000, Prot::RX).unwrap();
    mem.map(DATA, 0x1000, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    m.set_exit_stats(true);
    m.set_sse_fast(fast);
    let mut c = CodeAssembler::new(32).unwrap();
    c.ldmxcsr(dword_ptr(DATA + 64)).unwrap();
    c.movaps(xmm0, xmmword_ptr(DATA)).unwrap();
    c.movaps(xmm1, xmmword_ptr(DATA + 16)).unwrap();
    c.movaps(xmm2, xmm0).unwrap();
    c.mulps(xmm2, xmm1).unwrap();
    c.movaps(xmm3, xmm0).unwrap();
    c.addps(xmm3, xmm1).unwrap();
    c.movaps(xmm4, xmm0).unwrap();
    c.subps(xmm4, xmm1).unwrap();
    c.movaps(xmm5, xmm0).unwrap();
    c.divps(xmm5, xmm1).unwrap();
    c.movaps(xmm6, xmm1).unwrap();
    c.sqrtps(xmm6, xmm6).unwrap();
    c.movaps(xmm7, xmm0).unwrap();
    c.minps(xmm7, xmm1).unwrap();
    c.maxps(xmm7, xmm0).unwrap();
    for (k, r) in [xmm2, xmm3, xmm4, xmm5, xmm6, xmm7].into_iter().enumerate() {
        c.movaps(xmmword_ptr(DATA + 128 + 16 * k as u32), r).unwrap();
    }
    c.ret().unwrap();
    let bytes = c.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &bytes).unwrap();
    // Lanes: a denormal times a normal; an infinity; a result near overflow; a zero divisor.
    let a = [0x0000_0400u32, 0x7F80_0000, 0x7F00_0000, 0x3F80_0000];
    let b = [0x3F00_0000u32, 0x4000_0000, 0x4000_0000, 0x0000_0000];
    for k in 0..4 {
        m.mem_mut().write_u32(DATA + 4 * k, a[k as usize]).unwrap();
        m.mem_mut().write_u32(DATA + 16 + 4 * k, b[k as usize]).unwrap();
    }
    m.mem_mut().write_u32(DATA + 64, 0x1FA0).unwrap();
    m
}

fn slow_forms() -> u64 {
    x86_jit::sse_counts().into_iter().filter(|(k, _)| k.ends_with("_slow")).map(|e| e.1).sum()
}

fn results(m: &Machine) -> Vec<u32> {
    (0..24).map(|k| m.mem().read_u32(DATA + 128 + 4 * k).unwrap()).collect()
}

#[test]
fn fast_mode_keeps_the_arithmetic_inline_and_gives_the_same_results() {
    let mut fast = kernel(SseFast::On);
    fast.call(CODE, &[]).unwrap();
    assert_eq!(slow_forms(), 0, "{:?}", x86_jit::sse_counts());
    let mut default = kernel(SseFast::Off);
    default.call(CODE, &[]).unwrap();
    assert!(slow_forms() > 0, "the default lowering sends these operands to the helper");
    assert_eq!(results(&fast), results(&default));
}
