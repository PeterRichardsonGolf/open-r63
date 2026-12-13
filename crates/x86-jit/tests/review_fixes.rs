//! Regression tests for the R1 final review. x87 results are checked against the host CPU's own
//! x87 unit (inline asm) on x86-64 hosts.

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, Machine, crt};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;

fn machine() -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    Machine::new(mem).unwrap()
}

fn load(m: &mut Machine, build: impl FnOnce(&mut CodeAssembler) -> Result<(), IcedError>) {
    let mut a = CodeAssembler::new(32).unwrap();
    build(&mut a).unwrap();
    let bytes = a.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &bytes).unwrap();
}

fn raw(m: &mut Machine, bytes: &[u8]) -> Result<u32, ExecError> {
    m.mem_mut().write_bytes(CODE, bytes).unwrap();
    m.call(CODE, &[])
}

/// Small deterministic PRNG for test vectors.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0
    }
    fn f(&mut self, scale: f64) -> f64 {
        let u = (self.next() >> 11) as f64 / (1u64 << 53) as f64;
        (u * 2.0 - 1.0) * scale
    }
}

#[cfg(target_arch = "x86_64")]
mod hw {
    use std::arch::asm;

    /// Runs `op` on the host x87 with control word `cw`: ST0 = a, ST1 = b (binary ops).
    pub fn binop(op: &str, a: f64, b: f64, cw: u16) -> u64 {
        let mut out = 0f64;
        let mut saved = 0u16;
        // SAFETY: plain x87 instructions on locals; the control word is restored.
        unsafe {
            match op {
                "fadd" => {
                    asm!("fnstcw [{s}]", "fldcw [{c}]", "fld qword ptr [{b}]", "fld qword ptr [{a}]", "faddp st(1), st", "fstp qword ptr [{o}]", "fldcw [{s}]", s = in(reg) &mut saved, c = in(reg) &cw, a = in(reg) &a, b = in(reg) &b, o = in(reg) &mut out)
                }
                "fsub" => {
                    asm!("fnstcw [{s}]", "fldcw [{c}]", "fld qword ptr [{a}]", "fsub qword ptr [{b}]", "fstp qword ptr [{o}]", "fldcw [{s}]", s = in(reg) &mut saved, c = in(reg) &cw, a = in(reg) &a, b = in(reg) &b, o = in(reg) &mut out)
                }
                "fmul" => {
                    asm!("fnstcw [{s}]", "fldcw [{c}]", "fld qword ptr [{a}]", "fmul qword ptr [{b}]", "fstp qword ptr [{o}]", "fldcw [{s}]", s = in(reg) &mut saved, c = in(reg) &cw, a = in(reg) &a, b = in(reg) &b, o = in(reg) &mut out)
                }
                "fdiv" => {
                    asm!("fnstcw [{s}]", "fldcw [{c}]", "fld qword ptr [{a}]", "fdiv qword ptr [{b}]", "fstp qword ptr [{o}]", "fldcw [{s}]", s = in(reg) &mut saved, c = in(reg) &cw, a = in(reg) &a, b = in(reg) &b, o = in(reg) &mut out)
                }
                "fsqrt" => {
                    asm!("fnstcw [{s}]", "fldcw [{c}]", "fld qword ptr [{a}]", "fsqrt", "fstp qword ptr [{o}]", "fldcw [{s}]", s = in(reg) &mut saved, c = in(reg) &cw, a = in(reg) &a, o = in(reg) &mut out)
                }
                "fprem" => {
                    asm!("fnstcw [{s}]", "fldcw [{c}]", "fld qword ptr [{b}]", "fld qword ptr [{a}]", "2:", "fprem", "fnstsw ax", "test ah, 4", "jnz 2b", "fstp qword ptr [{o}]", "fstp st(0)", "fldcw [{s}]", s = in(reg) &mut saved, c = in(reg) &cw, a = in(reg) &a, b = in(reg) &b, o = in(reg) &mut out, out("ax") _)
                }
                "fprem1" => {
                    asm!("fnstcw [{s}]", "fldcw [{c}]", "fld qword ptr [{b}]", "fld qword ptr [{a}]", "2:", "fprem1", "fnstsw ax", "test ah, 4", "jnz 2b", "fstp qword ptr [{o}]", "fstp st(0)", "fldcw [{s}]", s = in(reg) &mut saved, c = in(reg) &cw, a = in(reg) &a, b = in(reg) &b, o = in(reg) &mut out, out("ax") _)
                }
                _ => unreachable!(),
            }
        }
        out.to_bits()
    }

    /// `fld qword a; fstp dword` under `cw`.
    pub fn to_f32(a: f64, cw: u16) -> u32 {
        let mut out = 0f32;
        let mut saved = 0u16;
        // SAFETY: as above.
        unsafe {
            asm!("fnstcw [{s}]", "fldcw [{c}]", "fld qword ptr [{a}]", "fstp dword ptr [{o}]", "fldcw [{s}]", s = in(reg) &mut saved, c = in(reg) &cw, a = in(reg) &a, o = in(reg) &mut out);
        }
        out.to_bits()
    }
}

/// Same operation through the translator.
fn jit_binop(m: &mut Machine, op: &str, a: f64, b: f64, cw: u16) -> u64 {
    m.mem_mut().write_u16(DATA, cw).unwrap();
    m.mem_mut().write_f64(DATA + 8, a).unwrap();
    m.mem_mut().write_f64(DATA + 16, b).unwrap();
    m.call(CODE + jit_entry(op), &[]).unwrap();
    m.mem().read_u64(DATA + 24).unwrap()
}

const OPS: [&str; 7] = ["fadd", "fsub", "fmul", "fdiv", "fsqrt", "fprem", "fprem1"];

fn jit_entry(op: &str) -> u32 {
    0x100 * OPS.iter().position(|&o| o == op).unwrap() as u32
}

fn jit_machine() -> Machine {
    let mut m = machine();
    for (k, op) in OPS.iter().enumerate() {
        let mut a = CodeAssembler::new(32).unwrap();
        a.fldcw(word_ptr(DATA)).unwrap();
        match *op {
            "fadd" => {
                a.fld(qword_ptr(DATA + 16)).unwrap();
                a.fld(qword_ptr(DATA + 8)).unwrap();
                a.faddp(st1, st0).unwrap();
            }
            "fsub" => {
                a.fld(qword_ptr(DATA + 8)).unwrap();
                a.fsub(qword_ptr(DATA + 16)).unwrap();
            }
            "fmul" => {
                a.fld(qword_ptr(DATA + 8)).unwrap();
                a.fmul(qword_ptr(DATA + 16)).unwrap();
            }
            "fdiv" => {
                a.fld(qword_ptr(DATA + 8)).unwrap();
                a.fdiv(qword_ptr(DATA + 16)).unwrap();
            }
            "fsqrt" => {
                a.fld(qword_ptr(DATA + 8)).unwrap();
                a.fsqrt().unwrap();
            }
            _ => {
                let mut again = a.create_label();
                a.fld(qword_ptr(DATA + 16)).unwrap();
                a.fld(qword_ptr(DATA + 8)).unwrap();
                a.set_label(&mut again).unwrap();
                if *op == "fprem" {
                    a.fprem().unwrap()
                } else {
                    a.fprem1().unwrap()
                }
                a.fnstsw(ax).unwrap();
                a.test(ah, 4).unwrap();
                a.jnz(again).unwrap();
            }
        }
        a.fstp(qword_ptr(DATA + 24)).unwrap();
        if op.starts_with("fprem") {
            a.fstp(st0).unwrap();
        }
        a.ret().unwrap();
        let bytes = a.assemble(u64::from(CODE + 0x100 * k as u32)).unwrap();
        m.mem_mut()
            .write_bytes(CODE + 0x100 * k as u32, &bytes)
            .unwrap();
    }
    m
}

#[cfg(target_arch = "x86_64")]
fn compare_with_hardware(ops: &[&str], cws: &[u16], scale_a: f64, scale_b: f64, n: usize) {
    let mut m = jit_machine();
    let mut rng = Lcg(0x5EED);
    let mut bad = Vec::new();
    for &op in ops {
        for &cw in cws {
            for _ in 0..n {
                let (mut a, b) = (rng.f(scale_a), rng.f(scale_b));
                if op == "fsqrt" {
                    a = a.abs();
                }
                if b == 0.0 {
                    continue;
                }
                let want = hw::binop(op, a, b, cw);
                let got = jit_binop(&mut m, op, a, b, cw);
                if want != got && bad.len() < 10 {
                    bad.push(format!(
                        "{op} cw={cw:#06x} a={a:e} b={b:e}: hw={:e} jit={:e}",
                        f64::from_bits(want),
                        f64::from_bits(got)
                    ));
                }
            }
        }
    }
    assert!(
        bad.is_empty(),
        "mismatches vs hardware x87:\n{}",
        bad.join("\n")
    );
}

#[cfg(target_arch = "x86_64")]
#[test]
fn fprem_matches_hardware() {
    compare_with_hardware(&["fprem", "fprem1"], &[0x027F], 720.0, 360.0, 3000);
    compare_with_hardware(
        &["fprem", "fprem1"],
        &[0x027F],
        1e4,
        std::f64::consts::TAU,
        1000,
    );
}

#[cfg(target_arch = "x86_64")]
#[test]
fn rounding_control_matches_hardware() {
    // nearest, down, up, chop at 53-bit precision; chop and nearest at 24-bit precision
    let cws = [0x027F, 0x067F, 0x0A7F, 0x0E7F, 0x007F, 0x0C7F];
    compare_with_hardware(
        &["fadd", "fsub", "fmul", "fdiv", "fsqrt"],
        &cws,
        1e3,
        1e3,
        1500,
    );
}

#[cfg(target_arch = "x86_64")]
#[test]
fn fst_m32_honours_rounding_control() {
    let mut m = machine();
    load(&mut m, |a| {
        a.fldcw(word_ptr(DATA))?;
        a.fld(qword_ptr(DATA + 8))?;
        a.fstp(dword_ptr(DATA + 16))?;
        a.ret()
    });
    let mut rng = Lcg(42);
    for cw in [0x027F, 0x067F, 0x0A7F, 0x0E7F] {
        for _ in 0..2000 {
            let v = rng.f(1e6);
            m.mem_mut().write_u16(DATA, cw).unwrap();
            m.mem_mut().write_f64(DATA + 8, v).unwrap();
            m.call(CODE, &[]).unwrap();
            assert_eq!(
                m.mem().read_u32(DATA + 16).unwrap(),
                hw::to_f32(v, cw),
                "v={v:e} cw={cw:#x}"
            );
        }
    }
}

#[test]
fn push16_is_unsupported() {
    let mut m = machine();
    let r = raw(&mut m, &[0x66, 0x6A, 0x05, 0xC3]); // push word 5
    assert!(matches!(r, Err(ExecError::Unsupported { .. })), "{r:?}");
}

#[test]
fn addr16_is_unsupported() {
    let mut m = machine();
    let r = raw(&mut m, &[0x67, 0x8B, 0x07, 0xC3]); // mov eax, [bx]
    assert!(matches!(r, Err(ExecError::Unsupported { .. })), "{r:?}");
}

#[test]
fn string_segment_override_is_unsupported() {
    let mut m = machine();
    let r = raw(&mut m, &[0x64, 0xA4, 0xC3]); // movsb with fs: on the source
    assert!(matches!(r, Err(ExecError::Unsupported { .. })), "{r:?}");
}

#[test]
fn faddp_st0_st0_pops() {
    let mut m = machine();
    // fld1; fld1; faddp st0, st0 (DE C0); fstp qword [DATA]; ret
    let mut code = vec![0xD9, 0xE8, 0xD9, 0xE8, 0xDE, 0xC0, 0xDD, 0x1D];
    code.extend_from_slice(&DATA.to_le_bytes());
    code.push(0xC3);
    raw(&mut m, &code).unwrap();
    // After fld1, fld1 top=6; faddp st0,st0 → st0 = 2, pop → top=7; fstp pops → top=0.
    assert_eq!(m.cpu().fpu.top, 0);
    assert_eq!(m.mem().read_f64(DATA).unwrap(), 1.0); // the remaining st0 (the second 1.0)
}

#[test]
fn realloc_of_bogus_pointer_is_error_not_panic() {
    let mut m = machine();
    crt::install_fallback_shims(&mut m);
    let thunk = m.thunk_for("msvcr71.dll", "realloc");
    m.mem_mut().write_u32(DATA, thunk).unwrap();
    load(&mut m, |a| {
        a.push(16)?;
        a.push(8)?; // old pointer 8: below the 16-byte header
        a.call(dword_ptr(DATA))?;
        a.add(esp, 8)?;
        a.ret()
    });
    let r = m.call(CODE, &[]);
    assert!(r.is_err(), "{r:?}");
}
