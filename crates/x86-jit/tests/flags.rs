//! Arithmetic flags against this host's hardware, for instruction sequences where some flags
//! are overwritten before they are read (the translator may skip computing those) and where
//! they are not. Each sequence runs translated and natively; EAX and the arithmetic flags
//! (OF SF ZF AF PF CF) must agree.
#![cfg(target_arch = "x86_64")]

use std::arch::asm;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::Machine;

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;
const ARITH: u32 = 0x8D5;

/// Translated: eax=a, esi=b, ecx=c, edi=d; runs `op`; then `pushfd; pop edx`. Returns
/// (eax, flags).
fn guest(
    regs: [u32; 4],
    op: impl FnOnce(&mut CodeAssembler) -> Result<(), IcedError>,
) -> (u32, u32) {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    let mut c = CodeAssembler::new(32).unwrap();
    c.push(esi).unwrap();
    c.push(edi).unwrap();
    c.mov(eax, regs[0]).unwrap();
    c.mov(esi, regs[1]).unwrap();
    c.mov(ecx, regs[2]).unwrap();
    c.mov(edi, regs[3]).unwrap();
    op(&mut c).unwrap();
    c.pushfd().unwrap();
    c.pop(edx).unwrap();
    c.mov(dword_ptr(DATA), edx).unwrap();
    c.pop(edi).unwrap();
    c.pop(esi).unwrap();
    c.ret().unwrap();
    let bytes = c.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &bytes).unwrap();
    let ret = m.call(CODE, &[]).unwrap_or_else(|e| panic!("{e}"));
    (ret, m.mem().read_u32(DATA).unwrap() & ARITH)
}

macro_rules! native {
    ($ins:literal, $r:expr) => {{
        let r: [u32; 4] = $r;
        let (mut a, f): (u32, u64);
        unsafe {
            asm!(
                "mov eax, {a:e}", "mov esi, {b:e}", "mov ecx, {c:e}", "mov edi, {d:e}",
                $ins,
                "pushfq", "pop rdx",
                a = in(reg) r[0], b = in(reg) r[1], c = in(reg) r[2], d = in(reg) r[3],
                out("eax") a, out("rdx") f, out("esi") _, out("ecx") _, out("edi") _,
            );
        }
        let _ = &mut a;
        (a, f as u32 & ARITH)
    }};
}

fn inputs() -> Vec<[u32; 4]> {
    let v = [0u32, 1, 0x7F, 0x80, 0xFF, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF, 0x1234_5678, 31, 32, 33];
    let mut out = Vec::new();
    for &a in &v {
        for &b in &v {
            out.push([a, b, b.wrapping_mul(7) & 0x3F, a ^ 0x55]);
        }
    }
    out
}

macro_rules! check {
    ($($ins:literal => $f:expr;)*) => {
        for r in inputs() {
            $(
                assert_eq!(guest(r, $f), native!($ins, r), "{} regs={r:x?}", $ins);
            )*
        }
    };
}

#[test]
fn dead_flags_keep_results_and_the_later_flags_exact() {
    check! {
        "add eax, esi; cmp ecx, edi" => |c| { c.add(eax, esi)?; c.cmp(ecx, edi) };
        "sub eax, esi; test ecx, edi" => |c| { c.sub(eax, esi)?; c.test(ecx, edi) };
        "and eax, esi; cmp edi, ecx" => |c| { c.and(eax, esi)?; c.cmp(edi, ecx) };
        "or eax, esi; cmp eax, edi" => |c| { c.or(eax, esi)?; c.cmp(eax, edi) };
        "xor eax, esi; sub ecx, edi" => |c| { c.xor(eax, esi)?; c.sub(ecx, edi) };
        "neg eax; cmp esi, edi" => |c| { c.neg(eax)?; c.cmp(esi, edi) };
        "shl eax, 3; cmp esi, edi" => |c| { c.shl(eax, 3)?; c.cmp(esi, edi) };
        "sar eax, 5; add esi, edi" => |c| { c.sar(eax, 5)?; c.add(esi, edi) };
        "shr eax, cl; cmp esi, edi" => |c| { c.shr(eax, cl)?; c.cmp(esi, edi) };
        "sar eax, cl; cmp esi, edi" => |c| { c.sar(eax, cl)?; c.cmp(esi, edi) };
        "add al, 0x90; cmp esi, edi" => |c| { c.add(al, 0x90)?; c.cmp(esi, edi) };
        "sub ax, si; cmp esi, edi" => |c| { c.sub(ax, si)?; c.cmp(esi, edi) };
        "shl al, cl; cmp esi, edi" => |c| { c.shl(al, cl)?; c.cmp(esi, edi) };
        "sar ax, cl; cmp esi, edi" => |c| { c.sar(ax, cl)?; c.cmp(esi, edi) };
        "shr al, 7; cmp esi, edi" => |c| { c.shr(al, 7)?; c.cmp(esi, edi) };
    }
}

#[test]
fn inc_and_dec_keep_the_carry_of_the_op_before() {
    check! {
        // CF comes from the add; inc/dec write every other arithmetic flag.
        "add eax, esi; inc eax" => |c| { c.add(eax, esi)?; c.inc(eax) };
        "sub eax, esi; dec eax" => |c| { c.sub(eax, esi)?; c.dec(eax) };
        "cmp ecx, edi; inc eax; dec esi" => |c| { c.cmp(ecx, edi)?; c.inc(eax)?; c.dec(esi) };
    }
}

#[test]
fn a_shift_by_a_zero_count_passes_the_earlier_flags_through() {
    // OF and AF are undefined after a shift by more than one (hardware and the translator
    // may differ there); everything else must match, and a zero count changes nothing.
    let defined = |(a, f): (u32, u32)| (a, f & !0x810);
    for r in inputs() {
        // cl is often 0 here (c = b*7 & 0x3F): the cmp's flags must survive the shift.
        assert_eq!(
            defined(guest(r, |c| { c.cmp(esi, edi)?; c.shl(eax, cl) })),
            defined(native!("cmp esi, edi; shl eax, cl", r)),
            "shl {r:x?}"
        );
        assert_eq!(
            defined(guest(r, |c| { c.cmp(esi, edi)?; c.sar(eax, cl) })),
            defined(native!("cmp esi, edi; sar eax, cl", r)),
            "sar {r:x?}"
        );
        assert_eq!(
            guest(r, |c| { c.sub(esi, edi)?; c.shr(eax, 0x20) }),
            native!("sub esi, edi; shr eax, 0x20", r),
            "a count of 0x20 masks to 0: {r:x?}"
        );
    }
}

#[test]
fn flags_read_inside_the_block_are_computed() {
    check! {
        "add eax, esi; adc eax, edi" => |c| { c.add(eax, esi)?; c.adc(eax, edi) };
        "sub eax, esi; sbb ecx, edi; mov eax, ecx" => |c| { c.sub(eax, esi)?; c.sbb(ecx, edi)?; c.mov(eax, ecx) };
        "cmp eax, esi; setb al" => |c| { c.cmp(eax, esi)?; c.setb(al) };
        "add eax, esi; cmovo eax, edi" => |c| { c.add(eax, esi)?; c.cmovo(eax, edi) };
    }
}

#[test]
fn every_condition_code_matches_after_cmp_add_and_test() {
    check! {
        "cmp esi, edi; seto al" => |c| { c.cmp(esi, edi)?; c.seto(al) };
        "cmp esi, edi; setno al" => |c| { c.cmp(esi, edi)?; c.setno(al) };
        "cmp esi, edi; setb al" => |c| { c.cmp(esi, edi)?; c.setb(al) };
        "cmp esi, edi; setae al" => |c| { c.cmp(esi, edi)?; c.setae(al) };
        "cmp esi, edi; sete al" => |c| { c.cmp(esi, edi)?; c.sete(al) };
        "cmp esi, edi; setne al" => |c| { c.cmp(esi, edi)?; c.setne(al) };
        "cmp esi, edi; setbe al" => |c| { c.cmp(esi, edi)?; c.setbe(al) };
        "cmp esi, edi; seta al" => |c| { c.cmp(esi, edi)?; c.seta(al) };
        "cmp esi, edi; sets al" => |c| { c.cmp(esi, edi)?; c.sets(al) };
        "cmp esi, edi; setns al" => |c| { c.cmp(esi, edi)?; c.setns(al) };
        "cmp esi, edi; setp al" => |c| { c.cmp(esi, edi)?; c.setp(al) };
        "cmp esi, edi; setnp al" => |c| { c.cmp(esi, edi)?; c.setnp(al) };
        "cmp esi, edi; setl al" => |c| { c.cmp(esi, edi)?; c.setl(al) };
        "cmp esi, edi; setge al" => |c| { c.cmp(esi, edi)?; c.setge(al) };
        "cmp esi, edi; setle al" => |c| { c.cmp(esi, edi)?; c.setle(al) };
        "cmp esi, edi; setg al" => |c| { c.cmp(esi, edi)?; c.setg(al) };
        "add esi, edi; seto al" => |c| { c.add(esi, edi)?; c.seto(al) };
        "add esi, edi; setno al" => |c| { c.add(esi, edi)?; c.setno(al) };
        "add esi, edi; setb al" => |c| { c.add(esi, edi)?; c.setb(al) };
        "add esi, edi; setae al" => |c| { c.add(esi, edi)?; c.setae(al) };
        "add esi, edi; sete al" => |c| { c.add(esi, edi)?; c.sete(al) };
        "add esi, edi; setne al" => |c| { c.add(esi, edi)?; c.setne(al) };
        "add esi, edi; setbe al" => |c| { c.add(esi, edi)?; c.setbe(al) };
        "add esi, edi; seta al" => |c| { c.add(esi, edi)?; c.seta(al) };
        "add esi, edi; sets al" => |c| { c.add(esi, edi)?; c.sets(al) };
        "add esi, edi; setns al" => |c| { c.add(esi, edi)?; c.setns(al) };
        "add esi, edi; setp al" => |c| { c.add(esi, edi)?; c.setp(al) };
        "add esi, edi; setnp al" => |c| { c.add(esi, edi)?; c.setnp(al) };
        "add esi, edi; setl al" => |c| { c.add(esi, edi)?; c.setl(al) };
        "add esi, edi; setge al" => |c| { c.add(esi, edi)?; c.setge(al) };
        "add esi, edi; setle al" => |c| { c.add(esi, edi)?; c.setle(al) };
        "add esi, edi; setg al" => |c| { c.add(esi, edi)?; c.setg(al) };
        "test esi, edi; seto al" => |c| { c.test(esi, edi)?; c.seto(al) };
        "test esi, edi; setno al" => |c| { c.test(esi, edi)?; c.setno(al) };
        "test esi, edi; setb al" => |c| { c.test(esi, edi)?; c.setb(al) };
        "test esi, edi; setae al" => |c| { c.test(esi, edi)?; c.setae(al) };
        "test esi, edi; sete al" => |c| { c.test(esi, edi)?; c.sete(al) };
        "test esi, edi; setne al" => |c| { c.test(esi, edi)?; c.setne(al) };
        "test esi, edi; setbe al" => |c| { c.test(esi, edi)?; c.setbe(al) };
        "test esi, edi; seta al" => |c| { c.test(esi, edi)?; c.seta(al) };
        "test esi, edi; sets al" => |c| { c.test(esi, edi)?; c.sets(al) };
        "test esi, edi; setns al" => |c| { c.test(esi, edi)?; c.setns(al) };
        "test esi, edi; setp al" => |c| { c.test(esi, edi)?; c.setp(al) };
        "test esi, edi; setnp al" => |c| { c.test(esi, edi)?; c.setnp(al) };
        "test esi, edi; setl al" => |c| { c.test(esi, edi)?; c.setl(al) };
        "test esi, edi; setge al" => |c| { c.test(esi, edi)?; c.setge(al) };
        "test esi, edi; setle al" => |c| { c.test(esi, edi)?; c.setle(al) };
        "test esi, edi; setg al" => |c| { c.test(esi, edi)?; c.setg(al) };
        "cmp si, di; seto al" => |c| { c.cmp(si, di)?; c.seto(al) };
        "cmp si, di; setno al" => |c| { c.cmp(si, di)?; c.setno(al) };
        "cmp si, di; setb al" => |c| { c.cmp(si, di)?; c.setb(al) };
        "cmp si, di; setae al" => |c| { c.cmp(si, di)?; c.setae(al) };
        "cmp si, di; sete al" => |c| { c.cmp(si, di)?; c.sete(al) };
        "cmp si, di; setne al" => |c| { c.cmp(si, di)?; c.setne(al) };
        "cmp si, di; setbe al" => |c| { c.cmp(si, di)?; c.setbe(al) };
        "cmp si, di; seta al" => |c| { c.cmp(si, di)?; c.seta(al) };
        "cmp si, di; sets al" => |c| { c.cmp(si, di)?; c.sets(al) };
        "cmp si, di; setns al" => |c| { c.cmp(si, di)?; c.setns(al) };
        "cmp si, di; setp al" => |c| { c.cmp(si, di)?; c.setp(al) };
        "cmp si, di; setnp al" => |c| { c.cmp(si, di)?; c.setnp(al) };
        "cmp si, di; setl al" => |c| { c.cmp(si, di)?; c.setl(al) };
        "cmp si, di; setge al" => |c| { c.cmp(si, di)?; c.setge(al) };
        "cmp si, di; setle al" => |c| { c.cmp(si, di)?; c.setle(al) };
        "cmp si, di; setg al" => |c| { c.cmp(si, di)?; c.setg(al) };
        "sub cl, 0x80; seto al" => |c| { c.sub(cl, 0x80)?; c.seto(al) };
        "sub cl, 0x80; setno al" => |c| { c.sub(cl, 0x80)?; c.setno(al) };
        "sub cl, 0x80; setb al" => |c| { c.sub(cl, 0x80)?; c.setb(al) };
        "sub cl, 0x80; setae al" => |c| { c.sub(cl, 0x80)?; c.setae(al) };
        "sub cl, 0x80; sete al" => |c| { c.sub(cl, 0x80)?; c.sete(al) };
        "sub cl, 0x80; setne al" => |c| { c.sub(cl, 0x80)?; c.setne(al) };
        "sub cl, 0x80; setbe al" => |c| { c.sub(cl, 0x80)?; c.setbe(al) };
        "sub cl, 0x80; seta al" => |c| { c.sub(cl, 0x80)?; c.seta(al) };
        "sub cl, 0x80; sets al" => |c| { c.sub(cl, 0x80)?; c.sets(al) };
        "sub cl, 0x80; setns al" => |c| { c.sub(cl, 0x80)?; c.setns(al) };
        "sub cl, 0x80; setp al" => |c| { c.sub(cl, 0x80)?; c.setp(al) };
        "sub cl, 0x80; setnp al" => |c| { c.sub(cl, 0x80)?; c.setnp(al) };
        "sub cl, 0x80; setl al" => |c| { c.sub(cl, 0x80)?; c.setl(al) };
        "sub cl, 0x80; setge al" => |c| { c.sub(cl, 0x80)?; c.setge(al) };
        "sub cl, 0x80; setle al" => |c| { c.sub(cl, 0x80)?; c.setle(al) };
        "sub cl, 0x80; setg al" => |c| { c.sub(cl, 0x80)?; c.setg(al) };
    }
}

#[test]
fn flags_left_live_by_each_op_match() {
    check! {
        "add eax, esi" => |c| c.add(eax, esi);
        "sub eax, esi" => |c| c.sub(eax, esi);
        "cmp eax, esi" => |c| c.cmp(eax, esi);
        "and eax, esi" => |c| c.and(eax, esi);
        "or eax, esi" => |c| c.or(eax, esi);
        "xor eax, esi" => |c| c.xor(eax, esi);
        "test eax, esi" => |c| c.test(eax, esi);
        "neg eax" => |c| c.neg(eax);
        "cmp esi, edi; inc eax" => |c| { c.cmp(esi, edi)?; c.inc(eax) };
        "cmp esi, edi; dec eax" => |c| { c.cmp(esi, edi)?; c.dec(eax) };
        "add al, 0x90" => |c| c.add(al, 0x90);
        "sub ax, si" => |c| c.sub(ax, si);
        "cmp al, 0xFF" => |c| c.cmp(al, 0xFF);
        "and ax, 0x8001" => |c| c.and(ax, 0x8001);
        "neg al" => |c| c.neg(al);
        "inc ax" => |c| c.inc(ax);
        "dec al" => |c| c.dec(al);
        "add eax, -1" => |c| c.add(eax, -1);
        "sub al, -1" => |c| c.sub(al, -1);
    }
}


#[test]
fn cmpxchg_and_xadd_match_the_hardware() {
    check! {
        "cmpxchg ecx, edi" => |c| c.cmpxchg(ecx, edi);
        "cmpxchg esi, edi" => |c| c.cmpxchg(esi, edi);
        "cmpxchg cx, di" => |c| c.cmpxchg(cx, di);
        "xadd ecx, edi" => |c| c.xadd(ecx, edi);
        "xadd si, di" => |c| c.xadd(si, di);
    }
}

/// `lock cmpxchg [mem], reg` as MinGW's CRT startup lock uses it: a store when EAX matches,
/// otherwise EAX takes the memory value; ZF tells which.
#[test]
fn lock_cmpxchg_on_memory() {
    let run = |mem0: u32, acc: u32| {
        guest([acc, 0xAAAA, 0, 0], |c| {
            c.mov(dword_ptr(DATA + 8), mem0)?;
            c.mov(edi, DATA + 8)?;
            c.lock().cmpxchg(dword_ptr(edi), esi)
        })
    };
    // Equal: ZF = 1 and EAX stays.
    let (a, f) = run(5, 5);
    assert_eq!((a, f & 0x40), (5, 0x40));
    // Different: EAX takes the memory value, ZF = 0.
    let (a, f) = run(7, 5);
    assert_eq!((a, f & 0x40), (7, 0));
}

#[test]
fn shifts_by_an_immediate_leave_the_hardware_flags() {
    // Flags live at the block's end. OF is undefined past a count of 1 and AF always: compare
    // the rest, and OF too for counts of 1.
    let defined = |(a, f): (u32, u32)| (a, f & !0x810);
    let one = |(a, f): (u32, u32)| (a, f & !0x10);
    for r in inputs() {
        assert_eq!(one(guest(r, |c| c.shl(eax, 1))), one(native!("shl eax, 1", r)), "shl 1 {r:x?}");
        assert_eq!(one(guest(r, |c| c.shr(eax, 1))), one(native!("shr eax, 1", r)), "shr 1 {r:x?}");
        assert_eq!(one(guest(r, |c| c.sar(eax, 1))), one(native!("sar eax, 1", r)), "sar 1 {r:x?}");
        assert_eq!(defined(guest(r, |c| c.shl(eax, 7))), defined(native!("shl eax, 7", r)), "shl 7 {r:x?}");
        assert_eq!(defined(guest(r, |c| c.shr(eax, 31))), defined(native!("shr eax, 31", r)), "shr 31 {r:x?}");
        assert_eq!(defined(guest(r, |c| c.sar(eax, 13))), defined(native!("sar eax, 13", r)), "sar 13 {r:x?}");
        assert_eq!(defined(guest(r, |c| c.shl(eax, 31))), defined(native!("shl eax, 31", r)), "shl 31 {r:x?}");
    }
}
