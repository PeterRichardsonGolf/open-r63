//! x87 compare-and-branch fusion (`RS3_X87_FUSE`), with regions: see x87_fuse_cases.inc. Also
//! checked against this host's own x87.
const REGIONS: &str = "1";
include!("x87_fuse_cases.inc");

/// The host's FPU: `fninit`, CW, push b then a, the compare, `fnstsw ax` (returned).
#[cfg(target_arch = "x86_64")]
fn hw_compare(c: Cmp, a: f32, b: f32) -> u16 {
    use std::arch::asm;
    #[repr(C)]
    struct In {
        cw: u16,
        _p: u16,
        a: f32,
        b: f32,
        _q: u32,
        b64: f64,
    }
    let x = In { cw: CW, _p: 0, a, b, _q: 0, b64: f64::from(b) };
    let p = &x as *const In;
    let sw: u16;
    macro_rules! hw {
        ($cmp:literal, $st:literal) => {
            // SAFETY: x87-only sequence on a local; the stack is emptied again by `fninit`.
            unsafe {
                asm!(
                    "fninit",
                    "fldcw word ptr [{p}]",
                    "fld dword ptr [{p}+8]",
                    "fld dword ptr [{p}+4]",
                    $cmp,
                    $st,
                    "fninit",
                    p = in(reg) p,
                    out("ax") sw,
                )
            }
        };
    }
    match c {
        Cmp::Fcom => hw!("fcom st(1)", "fnstsw ax"),
        Cmp::Fcomp => hw!("fcomp st(1)", "fnstsw ax"),
        Cmp::Fcompp => hw!("fcompp", "fnstsw ax"),
        Cmp::Fucom => hw!("fucom st(1)", "fnstsw ax"),
        Cmp::Fucomp => hw!("fucomp st(1)", "fnstsw ax"),
        Cmp::Fucompp => hw!("fucompp", "fnstsw ax"),
        Cmp::Ftst => hw!("ftst", "fnstsw ax"),
        Cmp::FcomM32 => hw!("fcom dword ptr [{p}+8]", "fnstsw ax"),
        Cmp::FcompM64 => hw!("fcomp qword ptr [{p}+16]", "fnstsw ax"),
        Cmp::FcompFstsw => hw!("fcomp st(1)", "fstsw ax"),
    }
    sw
}

/// The host's integer unit on that AX: the tail, then the `setcc` of each of [`JCCS`] (a jcc
/// and its setcc test the same condition).
#[cfg(target_arch = "x86_64")]
fn hw_tail(t: Tail, sw: u16) -> [u8; 8] {
    use std::arch::asm;
    let mut o = [0u8; 8];
    let q = o.as_mut_ptr();
    macro_rules! hw {
        ($tail:literal) => {
            // SAFETY: writes 8 bytes to `o`; AX is an input.
            unsafe {
                asm!(
                    $tail,
                    "sete byte ptr [{q}]",
                    "setne byte ptr [{q}+1]",
                    "setp byte ptr [{q}+2]",
                    "setnp byte ptr [{q}+3]",
                    "setb byte ptr [{q}+4]",
                    "setae byte ptr [{q}+5]",
                    "setbe byte ptr [{q}+6]",
                    "seta byte ptr [{q}+7]",
                    q = in(reg) q,
                    in("ax") sw,
                )
            }
        };
    }
    match t {
        Tail::Test(0x01) => hw!("test ah, 0x01"),
        Tail::Test(0x04) => hw!("test ah, 0x04"),
        Tail::Test(0x05) => hw!("test ah, 0x05"),
        Tail::Test(0x40) => hw!("test ah, 0x40"),
        Tail::Test(0x41) => hw!("test ah, 0x41"),
        Tail::Test(0x44) => hw!("test ah, 0x44"),
        Tail::Test(0x45) => hw!("test ah, 0x45"),
        Tail::Test(_) => unreachable!(),
        Tail::Sahf => hw!("sahf"),
    }
    o
}

#[cfg(target_arch = "x86_64")]
#[test]
fn fuse_matches_hardware() {
    let mut on = machine(X87Fuse::On);
    let mut c1_differs = 0;
    let mut cases = 0;
    for (ci, &c) in CMPS.iter().enumerate() {
        for (name, a, b) in outcomes(c) {
            let sw = hw_compare(c, a, b);
            for (ti, &t) in TAILS.iter().enumerate() {
                let want = hw_tail(t, sw);
                for (ji, cc) in JCCS.iter().enumerate() {
                    let got = run(&mut on, at(0, ci, ti, ji), a, b).unwrap();
                    let ctx = format!("{c:?} {t:?} j{cc} {name} (host sw {sw:#06x})");
                    assert_eq!(got.gpr[1], u32::from(want[ji]), "branch: {ctx}");
                    let got_ax = got.gpr[0] as u16;
                    assert_eq!(got_ax & 0x4500, sw & 0x4500, "C0/C2/C3: {ctx}");
                    cases += 1;
                    if got_ax & 0x0200 != sw & 0x0200 {
                        c1_differs += 1;
                    }
                }
            }
        }
    }
    // C1 is not part of the claim (the translator keeps the C1 it had; the FPU clears it on a
    // compare): recorded, from a clean state.
    eprintln!("C1 differed from the host's in {c1_differs} of {cases} cases");
}
