//! A `cmp`/`test`/`sub`/logic op whose flags only the next `jcc` reads is fused with it: the
//! branch tests the operands directly. Every condition code, operand width and op is checked
//! against the flags x86 defines, on operands around every sign and carry boundary.

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::Machine;

const CODE: u32 = 0x0040_0000;
const STEP: u32 = 0x80;

#[derive(Clone, Copy, Debug)]
enum Op {
    Cmp,
    Test,
    Sub,
    Or,
}

const CCS: [&str; 16] = [
    "o", "no", "b", "ae", "e", "ne", "be", "a", "s", "ns", "p", "np", "l", "ge", "le", "g",
];

fn jcc(a: &mut CodeAssembler, cc: &str, t: CodeLabel) -> Result<(), IcedError> {
    match cc {
        "o" => a.jo(t),
        "no" => a.jno(t),
        "b" => a.jb(t),
        "ae" => a.jae(t),
        "e" => a.je(t),
        "ne" => a.jne(t),
        "be" => a.jbe(t),
        "a" => a.ja(t),
        "s" => a.js(t),
        "ns" => a.jns(t),
        "p" => a.jp(t),
        "np" => a.jnp(t),
        "l" => a.jl(t),
        "ge" => a.jge(t),
        "le" => a.jle(t),
        _ => a.jg(t),
    }
}

/// `f(x, y)`: 1 when `op x, y` (at `bits`) sets condition `cc`, else 0.
fn emit(a: &mut CodeAssembler, op: Op, bits: u32, cc: &str) -> Result<(), IcedError> {
    let mut taken = a.create_label();
    a.mov(ecx, dword_ptr(esp + 4))?;
    a.mov(edx, dword_ptr(esp + 8))?;
    match (op, bits) {
        (Op::Cmp, 8) => a.cmp(cl, dl)?,
        (Op::Cmp, 16) => a.cmp(cx, dx)?,
        (Op::Cmp, _) => a.cmp(ecx, edx)?,
        (Op::Test, 8) => a.test(cl, dl)?,
        (Op::Test, 16) => a.test(cx, dx)?,
        (Op::Test, _) => a.test(ecx, edx)?,
        (Op::Sub, 8) => a.sub(cl, dl)?,
        (Op::Sub, 16) => a.sub(cx, dx)?,
        (Op::Sub, _) => a.sub(ecx, edx)?,
        (Op::Or, 8) => a.or(cl, dl)?,
        (Op::Or, 16) => a.or(cx, dx)?,
        (Op::Or, _) => a.or(ecx, edx)?,
    }
    jcc(a, cc, taken)?;
    a.xor(eax, eax)?;
    a.ret()?;
    a.set_label(&mut taken)?;
    a.mov(eax, 1)?;
    a.ret()
}

/// The condition from the flags x86 defines for `op x, y` at `bits`.
fn model(op: Op, bits: u32, cc: &str, x: u32, y: u32) -> bool {
    let m = if bits == 32 { u32::MAX } else { (1 << bits) - 1 };
    let (x, y) = (x & m, y & m);
    let sign = 1u32 << (bits - 1);
    let (r, cf, of) = match op {
        Op::Cmp | Op::Sub => {
            let r = x.wrapping_sub(y) & m;
            (r, x < y, (x ^ y) & (x ^ r) & sign != 0)
        }
        Op::Test => (x & y, false, false),
        Op::Or => (x | y, false, false),
    };
    let zf = r == 0;
    let sf = r & sign != 0;
    let pf = (r & 0xFF).count_ones() % 2 == 0;
    match cc {
        "o" => of,
        "no" => !of,
        "b" => cf,
        "ae" => !cf,
        "e" => zf,
        "ne" => !zf,
        "be" => cf || zf,
        "a" => !cf && !zf,
        "s" => sf,
        "ns" => !sf,
        "p" => pf,
        "np" => !pf,
        "l" => sf != of,
        "ge" => sf == of,
        "le" => zf || sf != of,
        _ => !zf && sf == of,
    }
}

#[test]
fn a_fused_jcc_takes_the_branch_its_flags_define_for_every_condition_width_and_op() {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x4_0000, Prot::RX).unwrap();
    let mut m = Machine::new(mem).unwrap();
    let values = [
        0u32, 1, 3, 0x7F, 0x80, 0xFF, 0x100, 0x7FFF, 0x8000, 0xFFFF, 0x7FFF_FFFF, 0x8000_0000,
        0xFFFF_FFFF, 0x1234_5678, 0x8765_4321,
    ];
    let mut at = CODE;
    for op in [Op::Cmp, Op::Test, Op::Sub, Op::Or] {
        for bits in [8, 16, 32] {
            for cc in CCS {
                let mut a = CodeAssembler::new(32).unwrap();
                emit(&mut a, op, bits, cc).unwrap();
                let code = a.assemble(u64::from(at)).unwrap();
                assert!(code.len() <= STEP as usize);
                m.mem_mut().write_bytes(at, &code).unwrap();
                for &x in &values {
                    for &y in &values {
                        let got = m.call(at, &[x, y]).unwrap();
                        let want = model(op, bits, cc, x, y);
                        assert_eq!(got, u32::from(want), "{op:?} {bits}-bit j{cc} x={x:#x} y={y:#x}");
                    }
                }
                at += STEP;
            }
        }
    }
}
