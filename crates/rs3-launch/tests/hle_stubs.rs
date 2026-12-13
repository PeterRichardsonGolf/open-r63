//! The guest-code replacements (block copy, array constructor) against what the originals do.

use guest_mem::{GuestMemory, Prot};
use rs3_launch::hle::{BLOCK_COPY_STUB, vector_ctor_stub};
use x86_jit::Machine;

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0050_0000;

fn machine() -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    Machine::new(mem).unwrap()
}

#[test]
fn the_block_copy_copies_forward_byte_by_byte_where_it_overlaps_from_above() {
    let mut m = machine();
    m.mem_mut().write_bytes(CODE, &BLOCK_COPY_STUB).unwrap();
    let pattern: Vec<u8> = (0..0x400u32).map(|i| (i * 7 + 3) as u8).collect();
    // (dst, src) offsets in DATA: apart, overlapping either way, the same, page-crossing.
    let pairs = [
        (0x000, 0x200),
        (0x200, 0x000),
        (0x101, 0x100),
        (0x103, 0x100),
        (0x105, 0x100),
        (0x100, 0x103),
        (0x100, 0x100),
        (0xFFD, 0x2000),
    ];
    for (d, s) in pairs {
        for n in (0..70).chain([255, 256, 257, 1000]) {
            m.mem_mut().write_bytes(DATA, &pattern).unwrap();
            m.mem_mut().write_bytes(DATA + 0x2000, &pattern).unwrap();
            let mut want = vec![0u8; 0x4000];
            m.mem().read_bytes(DATA, &mut want).unwrap();
            for k in 0..n {
                want[d + k] = want[s + k];
            }
            m.cpu_mut().gpr[3] = 0xB0B0; // ebx
            m.cpu_mut().gpr[5] = 0xB5B5; // ebp
            m.cpu_mut().gpr[6] = 0x5151; // esi
            m.cpu_mut().gpr[7] = 0xD1D1; // edi
            let (dst, src) = (DATA + d as u32, DATA + s as u32);
            m.call(CODE, &[dst, src, n as u32]).unwrap();
            let mut got = vec![0u8; 0x4000];
            m.mem().read_bytes(DATA, &mut got).unwrap();
            assert!(got == want, "dst +{d:#x} src +{s:#x} n {n}");
            let g = m.cpu().gpr;
            assert_eq!((g[3], g[5], g[6], g[7]), (0xB0B0, 0xB5B5, 0x5151, 0xD1D1), "kept");
            assert_eq!(m.cpu().fpu.tag, 0xFF, "emms");
        }
    }
}

#[test]
fn the_array_constructor_skips_the_trivial_constructor_and_runs_the_original_otherwise() {
    let mut m = machine();
    let (stub, original, trivial, other) = (CODE, CODE + 0x100, CODE + 0x200, CODE + 0x300);
    m.mem_mut().write_bytes(stub, &vector_ctor_stub(stub, original)).unwrap();
    // A stand-in original: mov eax, 0x1234; ret 0x10.
    m.mem_mut().write_bytes(original, &[0xB8, 0x34, 0x12, 0, 0, 0xC2, 0x10, 0]).unwrap();
    m.mem_mut().write_bytes(trivial, &[0x8B, 0xC1, 0xC3]).unwrap();
    m.mem_mut().write_bytes(other, &[0x8B, 0xC1, 0x90, 0xC3]).unwrap();
    for (count, size) in [(1u32, 12u32), (5, 12), (3, 0x30), (100, 4)] {
        m.cpu_mut().gpr[1] = 0xCCCC;
        let eax = m.call(stub, &[DATA, size, count, trivial]).unwrap();
        let last = DATA + size * (count - 1);
        assert_eq!((eax, m.cpu().gpr[1]), (last, last), "count {count} size {size}");
    }
    for count in [0u32, 0xFFFF_FFFF, 0x8000_0000] {
        m.cpu_mut().gpr[1] = 0xCCCC;
        let eax = m.call(stub, &[DATA, 12, count, trivial]).unwrap();
        assert_eq!(eax, count.wrapping_sub(1), "count {count:#x}");
        assert_eq!(m.cpu().gpr[1], 0xCCCC, "ECX untouched without elements");
    }
    assert_eq!(m.call(stub, &[DATA, 12, 5, other]).unwrap(), 0x1234, "the original");
    // nop; nop; ret: ends like the trivial one but does not start like it.
    m.mem_mut().write_bytes(other, &[0x90, 0x90, 0xC3]).unwrap();
    assert_eq!(m.call(stub, &[DATA, 12, 5, other]).unwrap(), 0x1234, "the original");
}
