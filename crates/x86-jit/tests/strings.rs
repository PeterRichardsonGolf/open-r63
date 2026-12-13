//! REP string instructions over many pages: results, final registers, overlapping copies
//! and faults must match element-by-element execution, whatever shortcuts the helper takes.

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, Machine};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;
const DATA_LEN: u32 = 0x1_0000;
const ECX: usize = 1;
const ESI: usize = 6;
const EDI: usize = 7;

fn run(
    init: &[(u32, &[u8])],
    build: impl FnOnce(&mut CodeAssembler) -> Result<(), IcedError>,
) -> (Machine, Result<u32, ExecError>) {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1000, Prot::RX).unwrap();
    mem.map(DATA, DATA_LEN, Prot::RW).unwrap();
    for (at, bytes) in init {
        mem.write_bytes(*at, bytes).unwrap();
    }
    let mut a = CodeAssembler::new(32).unwrap();
    build(&mut a).unwrap();
    let code = a.assemble(u64::from(CODE)).unwrap();
    mem.write_bytes(CODE, &code).unwrap();
    let mut m = Machine::new(mem).unwrap();
    // Registers exact at a fault: fast registers (stale non-stack registers there) off.
    m.set_fast_regs(false);
    let r = m.call(CODE, &[]);
    (m, r)
}

fn read(m: &Machine, at: u32, len: usize) -> Vec<u8> {
    let mut v = vec![0; len];
    m.mem().read_bytes(at, &mut v).unwrap();
    v
}

#[test]
fn rep_movsd_over_several_pages_copies_and_advances() {
    let src: Vec<u8> = (0..0x3010u32).map(|i| (i * 7 + 3) as u8).collect();
    let (m, r) = run(&[(DATA + 0x10, &src)], |a| {
        a.mov(esi, DATA + 0x10)?;
        a.mov(edi, DATA + 0x8004)?;
        a.mov(ecx, 0x3010 / 4)?;
        a.cld()?;
        a.rep().movsd()?;
        a.ret()
    });
    r.unwrap();
    assert_eq!(read(&m, DATA + 0x8004, src.len()), src);
    let g = m.cpu().gpr;
    assert_eq!((g[ECX], g[ESI], g[EDI]), (0, DATA + 0x10 + 0x3010, DATA + 0x8004 + 0x3010));
}

#[test]
fn rep_movsb_onto_the_next_byte_replicates_the_first() {
    let (m, r) = run(&[(DATA + 0xFF0, b"AB")], |a| {
        a.mov(esi, DATA + 0xFF0)?;
        a.mov(edi, DATA + 0xFF1)?;
        a.mov(ecx, 0x2000)?;
        a.cld()?;
        a.rep().movsb()?;
        a.ret()
    });
    r.unwrap();
    assert!(read(&m, DATA + 0xFF0, 0x2001).iter().all(|&b| b == b'A'));
}

#[test]
fn rep_movsd_onto_an_earlier_overlapping_range_shifts_down() {
    let src: Vec<u8> = (0..0x2000u32).map(|i| (i ^ (i >> 8)) as u8).collect();
    let (m, r) = run(&[(DATA + 0x100, &src)], |a| {
        a.mov(esi, DATA + 0x100)?;
        a.mov(edi, DATA + 0xF8)?;
        a.mov(ecx, 0x2000 / 4)?;
        a.cld()?;
        a.rep().movsd()?;
        a.ret()
    });
    r.unwrap();
    assert_eq!(read(&m, DATA + 0xF8, src.len()), src);
}

#[test]
fn rep_stos_fills_words_and_dwords_across_pages() {
    let (m, r) = run(&[], |a| {
        a.mov(edi, DATA + 0x0FFE)?;
        a.mov(ecx, 0x1801)?;
        a.mov(eax, 0xA1B2_C3D4u32)?;
        a.cld()?;
        a.rep().stosw()?;
        a.mov(edi, DATA + 0x6003)?;
        a.mov(ecx, 0x900)?;
        a.rep().stosd()?;
        a.ret()
    });
    r.unwrap();
    let w = read(&m, DATA + 0x0FFE, 0x1801 * 2);
    assert!(w.chunks(2).all(|c| c == [0xD4, 0xC3]));
    let d = read(&m, DATA + 0x6003, 0x900 * 4);
    assert!(d.chunks(4).all(|c| c == [0xD4, 0xC3, 0xB2, 0xA1]));
    assert_eq!(m.cpu().gpr[EDI], DATA + 0x6003 + 0x2400);
}

#[test]
fn rep_movsd_running_off_mapped_memory_faults_with_completed_iterations_kept() {
    let end = DATA + DATA_LEN;
    let (m, r) = run(&[], |a| {
        a.mov(esi, DATA)?;
        a.mov(edi, end - 0x1008)?;
        a.mov(ecx, 0x1000)?;
        a.cld()?;
        a.rep().movsd()?;
        a.ret()
    });
    match r {
        Err(ExecError::PageFault { addr, write, .. }) => assert_eq!((addr, write), (end, true)),
        r => panic!("expected a page fault, got {r:?}"),
    }
    let g = m.cpu().gpr;
    assert_eq!((g[ECX], g[ESI], g[EDI]), (0x1000 - 0x402, DATA + 0x1008, end));
}

#[test]
fn rep_movsd_backwards_copies_from_the_top() {
    let src: Vec<u8> = (0..0x1800u32).map(|i| (i * 13) as u8).collect();
    let (m, r) = run(&[(DATA + 0x100, &src)], |a| {
        a.mov(esi, DATA + 0x100 + 0x1800 - 4)?;
        a.mov(edi, DATA + 0x5000 + 0x1800 - 4)?;
        a.mov(ecx, 0x1800 / 4)?;
        a.std()?;
        a.rep().movsd()?;
        a.cld()?;
        a.ret()
    });
    r.unwrap();
    assert_eq!(read(&m, DATA + 0x5000, src.len()), src);
    assert_eq!(m.cpu().gpr[EDI], DATA + 0x5000 - 4);
}

#[test]
fn single_movs_stos_lods_step_by_size_both_ways() {
    let (m, r) = run(&[(DATA, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10])], |a| {
        a.cld()?;
        a.mov(esi, DATA)?;
        a.mov(edi, DATA + 0x100)?;
        a.movsd()?;
        a.movsw()?;
        a.movsb()?;
        a.mov(eax, 0x1122_3344u32)?;
        a.stosw()?;
        a.std()?;
        a.lodsb()?; // al <- [DATA+7] = 8, esi down to DATA+6
        a.mov(ebx, eax)?;
        a.mov(edi, DATA + 0x200)?;
        a.stosd()?; // edi down to DATA+0x1FC
        a.lodsw()?; // ax <- [DATA+6..8] = 7, 8; esi down to DATA+4
        a.cld()?;
        a.ret()
    });
    r.unwrap();
    assert_eq!(read(&m, DATA + 0x100, 9), [1, 2, 3, 4, 5, 6, 7, 0x44, 0x33]);
    let g = m.cpu().gpr;
    assert_eq!(g[3], 0x1122_3308, "lodsb keeps the upper bytes of eax");
    assert_eq!(g[0], 0x1122_0807);
    assert_eq!((g[ESI], g[EDI]), (DATA + 4, DATA + 0x1FC));
    assert_eq!(read(&m, DATA + 0x200, 4), [0x08, 0x33, 0x22, 0x11]);
}

#[test]
fn a_single_movsd_onto_an_unmapped_page_faults_before_moving_esi_or_edi() {
    let end = DATA + DATA_LEN;
    let (m, r) = run(&[], |a| {
        a.cld()?;
        a.mov(esi, DATA)?;
        a.mov(edi, end)?;
        a.movsd()?;
        a.ret()
    });
    assert!(matches!(r, Err(ExecError::PageFault { write: true, addr, .. }) if addr == end));
    let g = m.cpu().gpr;
    assert_eq!((g[ESI], g[EDI]), (DATA, end));
}

/// The arithmetic flags of `cmp a, b` at `bits` (CF PF AF ZF SF OF).
fn cmp_flags(a: u32, b: u32, bits: u32) -> u32 {
    let m = if bits == 32 { u32::MAX } else { (1 << bits) - 1 };
    let sign = 1 << (bits - 1);
    let r = a.wrapping_sub(b) & m;
    let mut f = 0;
    f |= (a & m < b & m) as u32; // CF
    f |= u32::from((r as u8).count_ones().is_multiple_of(2)) << 2; // PF
    f |= ((a ^ b ^ r) & 0x10) & 0x10; // AF
    f |= u32::from(r == 0) << 6; // ZF
    f |= u32::from(r & sign != 0) << 7; // SF
    f |= u32::from((a ^ b) & (a ^ r) & sign != 0) << 11; // OF
    f
}

const ARITH: u32 = 0x8D5;

/// `repe cmps` (`scas` false) or `repne scas` at element size `n`, forward, run element by
/// element: the final ECX, ESI, EDI and arithmetic flags.
#[allow(clippy::too_many_arguments)]
fn model(
    mem: &[u8],
    base: u32,
    src: u32,
    dst: u32,
    count: u32,
    n: u32,
    scas: bool,
    acc: u32,
) -> (u32, u32, u32, u32) {
    let rd = |at: u32| -> u32 {
        let o = (at - base) as usize;
        let mut v = 0u32;
        for k in 0..n as usize {
            v |= u32::from(mem[o + k]) << (8 * k);
        }
        v
    };
    let (mut c, mut s, mut d, mut f) = (count, src, dst, 0x202u32 & ARITH);
    while c != 0 {
        let (a, b) = if scas { (acc, rd(d)) } else { (rd(s), rd(d)) };
        if !scas {
            s += n;
        }
        d += n;
        c -= 1;
        f = cmp_flags(a, b, 8 * n);
        let zf = f & 0x40 != 0;
        if zf == scas {
            break;
        }
    }
    (c, s, d, f)
}

#[test]
fn repe_cmps_over_pages_stops_at_the_first_difference_with_its_flags() {
    let len = 0x2100usize;
    let a: Vec<u8> = (0..len).map(|i| (i * 13 + 5) as u8).collect();
    for n in [1u32, 2, 4] {
        for diff in [None, Some(0usize), Some(1), Some(0xF2B), Some(0x1000), Some(0x20FC)] {
            let mut b = a.clone();
            if let Some(k) = diff {
                b[k] = b[k].wrapping_add(0x81);
            }
            let (sa, sb) = (DATA + 0x0D5, DATA + 0x8003);
            let count = len as u32 / n;
            let mut img = vec![0u8; DATA_LEN as usize];
            img[0x0D5..0x0D5 + len].copy_from_slice(&a);
            img[0x8003..0x8003 + len].copy_from_slice(&b);
            let want = model(&img, DATA, sa, sb, count, n, false, 0);
            let (m, r) = run(&[(sa, &a), (sb, &b)], |x| {
                x.mov(esi, sa)?;
                x.mov(edi, sb)?;
                x.mov(ecx, count)?;
                x.cld()?;
                match n {
                    1 => x.repe().cmpsb()?,
                    2 => x.repe().cmpsw()?,
                    _ => x.repe().cmpsd()?,
                }
                x.ret()
            });
            r.unwrap();
            let c = m.cpu();
            assert_eq!(
                (c.gpr[ECX], c.gpr[ESI], c.gpr[EDI], c.flags & ARITH),
                want,
                "n {n} diff {diff:?}"
            );
        }
    }
}

#[test]
fn repne_scas_over_pages_stops_at_the_first_match_with_its_flags() {
    let len = 0x2100usize;
    for n in [1u32, 4] {
        for hit in [None, Some(0usize), Some(0xF2C), Some(0x1004), Some(0x20F8)] {
            let mut b: Vec<u8> = (0..len).map(|i| (i % 250 + 1) as u8).collect();
            if let Some(k) = hit {
                b[k..k + n as usize].fill(0);
            }
            let at = DATA + 0x2FFC;
            let count = len as u32 / n;
            let mut img = vec![0u8; DATA_LEN as usize];
            img[0x2FFC..0x2FFC + len].copy_from_slice(&b);
            let want = model(&img, DATA, 0, at, count, n, true, 0);
            let (m, r) = run(&[(at, &b)], |x| {
                x.mov(edi, at)?;
                x.xor(eax, eax)?;
                x.mov(ecx, count)?;
                x.cld()?;
                if n == 1 {
                    x.repne().scasb()?;
                } else {
                    x.repne().scasd()?;
                }
                x.ret()
            });
            r.unwrap();
            let c = m.cpu();
            assert_eq!((c.gpr[ECX], c.gpr[EDI], c.flags & ARITH), (want.0, want.2, want.3), "n {n} hit {hit:?}");
        }
    }
}

#[test]
fn repe_cmpsb_running_off_mapped_memory_faults_with_completed_iterations_kept() {
    // Equal bytes up to the end of the mapping: the compare that reads past it faults, with
    // every earlier iteration done.
    let at = DATA + DATA_LEN - 0x1800;
    let ones = vec![1u8; 0x1800];
    let (m, r) = run(&[(at, &ones)], |x| {
        x.mov(esi, at)?;
        x.mov(edi, at)?;
        x.mov(ecx, 0x2000)?;
        x.cld()?;
        x.repe().cmpsb()?;
        x.ret()
    });
    assert!(r.is_err(), "{r:?}");
    let g = m.cpu().gpr;
    assert_eq!((g[ECX], g[ESI], g[EDI]), (0x2000 - 0x1800, DATA + DATA_LEN, DATA + DATA_LEN));
}

#[test]
fn rep_with_ecx_zero_touches_nothing_even_with_unmapped_pointers() {
    // ESI/EDI point at unmapped memory: with ECX = 0 no element is accessed, so no fault,
    // and registers and flags are as before (CF and ZF set by the cmp).
    let (m, r) = run(&[], |a| {
        a.mov(eax, 5u32)?;
        a.mov(esi, 0x1000_0000u32)?;
        a.mov(edi, 0x2000_0000u32)?;
        a.xor(ecx, ecx)?;
        a.mov(edx, 1u32)?;
        a.cmp(ecx, edx)?; // 0 - 1: CF set, ZF clear
        a.rep().movsd()?;
        a.rep().stosb()?;
        a.repe().cmpsb()?;
        a.repne().scasd()?;
        a.setb(bl)?;
        a.add(eax, 1)?;
        a.ret()
    });
    r.unwrap();
    let g = m.cpu().gpr;
    assert_eq!((g[0], g[ECX], g[ESI], g[EDI]), (6, 0, 0x1000_0000, 0x2000_0000));
    assert_eq!(g[3] & 0xFF, 1, "CF survives the empty rep ops");
}

#[test]
fn one_rep_movsb_run_with_zero_then_nonzero_counts_keeps_registers_exact() {
    // The same translated rep movsb runs with ECX 0, 3, 0, 2: the skip and the copy paths
    // must both leave ESI/EDI/ECX and the loop's own registers right.
    let src = b"abcdefgh";
    let (m, r) = run(&[(DATA, src)], |a| {
        let mut top = a.create_label();
        a.mov(esi, DATA)?;
        a.mov(edi, DATA + 0x100)?;
        a.mov(ebx, 0x0200_0300u32)?; // counts 0, 3, 0, 2 as bytes from the low end
        a.mov(edx, 4u32)?;
        a.cld()?;
        a.set_label(&mut top)?;
        a.movzx(ecx, bl)?;
        a.rep().movsb()?;
        a.shr(ebx, 8)?;
        a.dec(edx)?;
        a.jnz(top)?;
        a.ret()
    });
    r.unwrap();
    assert_eq!(read(&m, DATA + 0x100, 5), b"abcde");
    let g = m.cpu().gpr;
    assert_eq!((g[ECX], g[ESI], g[EDI], g[2]), (0, DATA + 5, DATA + 0x105, 0));
}
