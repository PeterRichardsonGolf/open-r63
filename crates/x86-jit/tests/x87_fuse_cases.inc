// Shared by x87_fuse.rs (regions, the default) and x87_fuse_blocks.rs (`RS3_REGIONS=0`: the jcc
// falls through inside one block). `REGIONS` is "1" or "0".
//
// Every `fcom*` + `fnstsw ax` + (`test ah,imm` | `sahf`) + `jcc` the game DLLs use, for every
// outcome, translated with `RS3_X87_FUSE` off, on and in check mode: the branch, the registers
// (AX included), EFLAGS and the whole x87 state must be the same.

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{Machine, X87Fuse};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0060_0000;
const STEP: u32 = 0x80;

/// DATA layout: +0 cw (u16), +4 a (f32), +8 b (f32), +16 b (f64), +32 AX at the join,
/// +34 AX right after the jcc (fall-through), +36 AX at the taken target.
const CW: u16 = 0x027F;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cmp {
    Fcom,
    Fcomp,
    Fcompp,
    Fucom,
    Fucomp,
    Fucompp,
    Ftst,
    FcomM32,
    FcompM64,
    /// `fcomp st(1)` then `fstsw ax` (the waiting form).
    FcompFstsw,
}

const CMPS: [Cmp; 10] = [
    Cmp::Fcom,
    Cmp::Fcomp,
    Cmp::Fcompp,
    Cmp::Fucom,
    Cmp::Fucomp,
    Cmp::Fucompp,
    Cmp::Ftst,
    Cmp::FcomM32,
    Cmp::FcompM64,
    Cmp::FcompFstsw,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tail {
    Test(u8),
    Sahf,
}

const TAILS: [Tail; 8] = [
    Tail::Test(0x01),
    Tail::Test(0x04),
    Tail::Test(0x05),
    Tail::Test(0x40),
    Tail::Test(0x41),
    Tail::Test(0x44),
    Tail::Test(0x45),
    Tail::Sahf,
];

/// The jccs that follow the pattern in the DLLs (and the setcc order of the hardware check).
const JCCS: [&str; 8] = ["e", "ne", "p", "np", "b", "ae", "be", "a"];

/// (name, a, b): ST0 = a against b (`ftst`: a against 0).
fn outcomes(c: Cmp) -> Vec<(&'static str, f32, f32)> {
    let nan = f32::NAN;
    if c == Cmp::Ftst {
        return vec![
            ("less", -1.0, 2.0),
            ("equal", 0.0, 2.0),
            ("equal -0", -0.0, 2.0),
            ("greater", 1.0, 2.0),
            ("unordered", nan, 2.0),
        ];
    }
    vec![
        ("less", 1.0, 2.0),
        ("equal", 2.0, 2.0),
        ("equal -0/+0", -0.0, 0.0),
        ("greater", 3.0, 2.0),
        ("unordered a", nan, 2.0),
        ("unordered b", 2.0, nan),
    ]
}

fn jcc(a: &mut CodeAssembler, cc: &str, t: CodeLabel) -> Result<(), IcedError> {
    match cc {
        "e" => a.je(t),
        "ne" => a.jne(t),
        "p" => a.jp(t),
        "np" => a.jnp(t),
        "b" => a.jb(t),
        "ae" => a.jae(t),
        "be" => a.jbe(t),
        _ => a.ja(t),
    }
}

/// The tail's flags read again after the first jcc ([`emit`]'s `live`): four `setcc` and a
/// second jcc on both ways.
fn reread(a: &mut CodeAssembler, second: CodeLabel) -> Result<(), IcedError> {
    a.sete(dl)?;
    a.setp(dh)?;
    a.setb(bl)?;
    a.seta(bh)?;
    a.jbe(second)
}

/// Loads b then a (ST0 = a, ST1 = b), compares, `fnstsw ax`, the tail, the jcc. ECX = 1 when
/// taken; AX is stored right after the jcc, at the taken target and at the join. With `live`
/// the tail's flags are read again after the jcc ([`reread`]: DL, DH, BL, BH, and ECX = 2 or 3
/// when the second jcc is taken), so EFLAGS are not dead after the fused one.
fn emit(a: &mut CodeAssembler, c: Cmp, t: Tail, cc: &str, live: bool) -> Result<(), IcedError> {
    let mut taken = a.create_label();
    let mut done = a.create_label();
    let mut second_fall = a.create_label();
    let mut second_taken = a.create_label();
    a.fldcw(word_ptr(DATA))?;
    a.fld(dword_ptr(DATA + 8))?;
    a.fld(dword_ptr(DATA + 4))?;
    match c {
        Cmp::Fcom => a.fcom_2(st0, st1)?,
        Cmp::Fcomp | Cmp::FcompFstsw => a.fcomp_2(st0, st1)?,
        Cmp::Fcompp => a.fcompp()?,
        Cmp::Fucom => a.fucom(st0, st1)?,
        Cmp::Fucomp => a.fucomp(st0, st1)?,
        Cmp::Fucompp => a.fucompp()?,
        Cmp::Ftst => a.ftst()?,
        Cmp::FcomM32 => a.fcom(dword_ptr(DATA + 8))?,
        Cmp::FcompM64 => a.fcomp(qword_ptr(DATA + 16))?,
    }
    if c == Cmp::FcompFstsw {
        a.fstsw(ax)?;
    } else {
        a.fnstsw(ax)?;
    }
    match t {
        Tail::Test(imm) => a.test(ah, u32::from(imm))?,
        Tail::Sahf => a.sahf()?,
    }
    jcc(a, cc, taken)?;
    a.mov(word_ptr(DATA + 34), ax)?;
    if live {
        reread(a, second_fall)?;
    }
    a.mov(ecx, 0)?;
    a.jmp(done)?;
    a.set_label(&mut taken)?;
    a.mov(word_ptr(DATA + 36), ax)?;
    if live {
        reread(a, second_taken)?;
    }
    a.mov(ecx, 1)?;
    a.jmp(done)?;
    a.set_label(&mut second_fall)?;
    a.mov(ecx, 2)?;
    a.jmp(done)?;
    a.set_label(&mut second_taken)?;
    a.mov(ecx, 3)?;
    a.set_label(&mut done)?;
    a.mov(word_ptr(DATA + 32), ax)?;
    a.ret()
}

/// The snippets: variant 0 as the DLLs have it, variant 1 with the flags read again.
const VARIANTS: [bool; 2] = [false, true];

fn at(v: usize, ci: usize, ti: usize, ji: usize) -> u32 {
    CODE + ((((v * CMPS.len() + ci) * TAILS.len() + ti) * JCCS.len() + ji) as u32) * STEP
}

fn machine(mode: X87Fuse) -> Machine {
    // SAFETY: every test in this binary sets the same value.
    unsafe { std::env::set_var("RS3_REGIONS", REGIONS) };
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x8_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    m.set_x87_fuse(mode);
    for (v, &live) in VARIANTS.iter().enumerate() {
        for (ci, &c) in CMPS.iter().enumerate() {
            for (ti, &t) in TAILS.iter().enumerate() {
                for (ji, cc) in JCCS.iter().enumerate() {
                    let mut a = CodeAssembler::new(32).unwrap();
                    emit(&mut a, c, t, cc, live).unwrap();
                    let p = at(v, ci, ti, ji);
                    let code = a.assemble(u64::from(p)).unwrap();
                    assert!(code.len() <= STEP as usize, "{} bytes", code.len());
                    m.mem_mut().write_bytes(p, &code).unwrap();
                }
            }
        }
    }
    m
}

/// Everything a run leaves that the guest could see.
#[derive(Debug, PartialEq, Eq)]
struct State {
    gpr: [u32; 8],
    flags: u32,
    st: [u64; 8],
    top: u8,
    tag: u8,
    sw: u16,
    cw: u16,
    ax_join: u16,
    ax_fall: u16,
    ax_taken: u16,
}

fn run(m: &mut Machine, at: u32, a: f32, b: f32) -> Result<State, x86_jit::ExecError> {
    let w = |m: &mut Machine, o: u32, v: &[u8]| m.mem_mut().write_bytes(DATA + o, v).unwrap();
    w(m, 0, &CW.to_le_bytes());
    w(m, 4, &a.to_le_bytes());
    w(m, 8, &b.to_le_bytes());
    w(m, 16, &f64::from(b).to_le_bytes());
    w(m, 32, &[0xEE; 6]);
    {
        let c = m.cpu_mut();
        c.fpu = x86_jit::X87State::default();
        // Bits above AX, and an AL, that the fnstsw must keep or replace exactly.
        c.gpr[0] = 0xA5A5_5A5A;
        c.gpr[1] = 0x1111_1111;
        c.gpr[2] = 0x2222_2222;
        c.gpr[3] = 0x3333_3333;
        c.flags = 0x202 | 0x8D5;
    }
    m.call(at, &[])?;
    let mut o = [0u8; 6];
    m.mem().read_bytes(DATA + 32, &mut o).unwrap();
    let c = m.cpu();
    Ok(State {
        gpr: c.gpr,
        flags: c.flags,
        st: c.fpu.st.map(f64::to_bits),
        top: c.fpu.top,
        tag: c.fpu.tag,
        sw: c.fpu.sw,
        cw: c.fpu.cw,
        ax_join: u16::from_le_bytes([o[0], o[1]]),
        ax_fall: u16::from_le_bytes([o[2], o[3]]),
        ax_taken: u16::from_le_bytes([o[4], o[5]]),
    })
}

/// Runs every case in `m` and in an unfused machine; asserts identical state, and that each
/// case's translation fused exactly its one site (none when off).
fn same_as_unfused(mode: X87Fuse) {
    let mut off = machine(X87Fuse::Off);
    let mut on = machine(mode);
    // ECX: 0/1 first jcc not taken/taken, 2/3 the same with the second jcc taken.
    let mut ways = [0u32; 4];
    for (v, &live) in VARIANTS.iter().enumerate() {
        for (ci, &c) in CMPS.iter().enumerate() {
            for (ti, &t) in TAILS.iter().enumerate() {
                for (ji, cc) in JCCS.iter().enumerate() {
                    let fused_before = on.stats().code.x87_fused;
                    for (name, a, b) in outcomes(c) {
                        let ctx = format!("{mode:?} live={live} {c:?} {t:?} j{cc} {name}");
                        let p = at(v, ci, ti, ji);
                        let want = run(&mut off, p, a, b).unwrap();
                        let got = run(&mut on, p, a, b).unwrap_or_else(|e| panic!("{ctx}: {e}"));
                        assert_eq!(got, want, "{ctx}");
                        ways[want.gpr[1] as usize & 3] += 1;
                    }
                    assert_eq!(
                        on.stats().code.x87_fused - fused_before,
                        1,
                        "{mode:?} live={live} {c:?} {t:?} j{cc}: one site fused"
                    );
                }
            }
        }
    }
    // Every way is exercised, the second jcc's too.
    assert!(ways.iter().all(|&n| n > 0), "{ways:?}");
    assert_eq!(off.stats().code.x87_fused, 0, "nothing fused when off");
}

#[test]
fn fuse_table_matches_unfused_for_all_outcomes() {
    same_as_unfused(X87Fuse::On);
}

#[test]
fn fuse_check_mode_matches_unfused_for_all_outcomes() {
    same_as_unfused(X87Fuse::Check);
}

#[test]
fn fuse_keeps_ax_when_read_later() {
    let mut off = machine(X87Fuse::Off);
    let mut on = machine(X87Fuse::On);
    for (ci, &c) in CMPS.iter().enumerate() {
        for (ti, &t) in TAILS.iter().enumerate() {
            for (ji, cc) in JCCS.iter().enumerate() {
                for (name, a, b) in outcomes(c) {
                    let p = at(0, ci, ti, ji);
                    let want = run(&mut off, p, a, b).unwrap();
                    let got = run(&mut on, p, a, b).unwrap();
                    let ctx = format!("{c:?} {t:?} j{cc} {name}");
                    // AX read after the jcc, on whichever way it went, is the fnstsw value.
                    let seen = if got.gpr[1] == 1 { got.ax_taken } else { got.ax_fall };
                    assert_eq!(seen, want.gpr[0] as u16, "{ctx}");
                    assert_eq!(seen, got.ax_join, "{ctx}");
                    assert_eq!(got.gpr[0] >> 16, 0xA5A5, "{ctx}: EAX's high half kept");
                    // And it holds the compare's condition bits.
                    let cond = seen & 0x4500;
                    let expect = match name {
                        "less" => 0x0100,
                        "greater" => 0,
                        n if n.starts_with("equal") => 0x4000,
                        _ => 0x4500,
                    };
                    assert_eq!(cond, expect, "{ctx}");
                }
            }
        }
    }
}

#[test]
fn fuse_check_mode_traps_on_planted_mismatch() {
    let mut m = machine(X87Fuse::Check);
    m.set_x87_fuse_plant(true);
    let ci = CMPS.iter().position(|&c| c == Cmp::Fcom).unwrap();
    let ti = TAILS.iter().position(|&t| t == Tail::Test(0x01)).unwrap();
    let ji = JCCS.iter().position(|&j| j == "e").unwrap();
    let before = x86_jit::x87_fuse_mismatches();
    // Greater: no condition bit, so the planted mapping agrees; no trap.
    run(&mut m, at(0, ci, ti, ji), 3.0, 2.0).expect("an agreeing outcome runs");
    // Less sets C0, which the planted mapping drops: the fused branch differs, check traps.
    let e = run(&mut m, at(0, ci, ti, ji), 1.0, 2.0).expect_err("check mode traps");
    assert!(e.to_string().contains("x87 fuse mismatch"), "{e}");
    assert!(x86_jit::x87_fuse_mismatches() > before);
    // On without check: the planted mapping takes the other branch (the hook really flips one).
    let mut on = machine(X87Fuse::On);
    on.set_x87_fuse_plant(true);
    let mut off = machine(X87Fuse::Off);
    let got = run(&mut on, at(0, ci, ti, ji), 1.0, 2.0).unwrap();
    let want = run(&mut off, at(0, ci, ti, ji), 1.0, 2.0).unwrap();
    assert_ne!(got.gpr[1], want.gpr[1]);
}
