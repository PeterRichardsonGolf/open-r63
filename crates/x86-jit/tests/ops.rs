//! Assembled-snippet tests: each builds 32-bit code with iced's CodeAssembler, runs it through
//! the translator, and checks registers, flags, memory or the error returned.

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, HostRet, Machine, flag};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;

fn machine() -> Machine {
    // These tests read the flags in `Cpu` after `ret`, which translations leave undefined
    // there by default (the calling conventions); keep them exact.
    // SAFETY: every test in this binary sets the same value before translating anything.
    unsafe { std::env::set_var("RS3_FLAGS_ABI", "0") };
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

fn run(
    build: impl FnOnce(&mut CodeAssembler) -> Result<(), IcedError>,
    args: &[u32],
) -> (Machine, Result<u32, ExecError>) {
    let mut m = machine();
    load(&mut m, build);
    let r = m.call(CODE, args);
    (m, r)
}

#[test]
fn add_sets_carry_and_zero() {
    let (m, r) = run(
        |a| {
            a.mov(eax, 0xFFFF_FFFFu32)?;
            a.add(eax, 1)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), 0);
    let f = m.cpu().flags;
    assert_eq!(
        (f & flag::CF != 0, f & flag::ZF != 0, f & flag::OF != 0),
        (true, true, false)
    );
}

#[test]
fn sub_signed_overflow() {
    let (m, r) = run(
        |a| {
            a.mov(eax, 0x8000_0000u32)?;
            a.sub(eax, 1)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), 0x7FFF_FFFF);
    let f = m.cpu().flags;
    assert_eq!((f & flag::OF != 0, f & flag::SF != 0), (true, false));
}

#[test]
fn imul_three_operand() {
    let (_, r) = run(
        |a| {
            a.mov(ecx, -7i32)?;
            a.imul_3(eax, ecx, 6)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap() as i32, -42);
}

#[test]
fn imul_whose_flags_are_overwritten_keeps_the_low_half_of_the_product() {
    // Each product is followed by a flag-writing `xor`, so its own flags are never read.
    let cases: [(u32, u32); 5] = [
        (0x1_0001, 0x1_0001),
        (0xFFFF_FFF9, 6),
        (0x8000_0000, 0xFFFF_FFFF),
        (0x1234_5678, 0x9ABC_DEF0),
        (0xFFFF, 0xFFFF),
    ];
    for (x, y) in cases {
        let (m, r) = run(
            |a| {
                a.mov(eax, dword_ptr(esp + 4))?;
                a.mov(ecx, dword_ptr(esp + 8))?;
                a.mov(ebx, eax)?;
                a.imul_2(eax, ecx)?; // 32-bit
                a.xor(esi, esi)?;
                a.imul_2(bx, cx)?; // 16-bit: the high half of EBX is kept
                a.xor(esi, esi)?;
                a.imul_3(edx, ecx, -3)?;
                a.xor(esi, esi)?;
                a.ret()
            },
            &[x, y],
        );
        assert_eq!(r.unwrap(), x.wrapping_mul(y), "{x:#x} * {y:#x}");
        let g = m.cpu().gpr;
        let low = (x as u16).wrapping_mul(y as u16);
        assert_eq!(g[3], (x & 0xFFFF_0000) | u32::from(low), "16-bit {x:#x} * {y:#x}");
        assert_eq!(g[2], y.wrapping_mul(-3i32 as u32), "imm {y:#x}");
    }
}

#[test]
fn div_by_zero() {
    let (_, r) = run(
        |a| {
            a.xor(edx, edx)?;
            a.mov(eax, 10)?;
            a.xor(ecx, ecx)?;
            a.div(ecx)?;
            a.ret()
        },
        &[],
    );
    match r {
        Err(ExecError::Host(msg)) => assert!(msg.starts_with("divide error at 0x"), "{msg}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn div_and_idiv() {
    let (m, r) = run(
        |a| {
            a.mov(edx, 1)?;
            a.mov(eax, 5)?;
            a.mov(ecx, 3)?;
            a.div(ecx)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), 0x1_0000_0005u64.div_euclid(3) as u32);
    assert_eq!(m.cpu().gpr[2], (0x1_0000_0005u64 % 3) as u32);
    let (m, r) = run(
        |a| {
            a.mov(eax, -7i32)?;
            a.cdq()?;
            a.mov(ecx, 2)?;
            a.idiv(ecx)?;
            a.ret()
        },
        &[],
    );
    assert_eq!((r.unwrap() as i32, m.cpu().gpr[2] as i32), (-3, -1));
}

#[test]
fn call_and_ret_nested() {
    let (_, r) = run(
        |a| {
            let mut inner = a.create_label();
            // outer(a, b, c) = inner(a, b) + c, inner(x, y) = x + y
            a.push(dword_ptr(esp + 8))?;
            a.push(dword_ptr(esp + 8))?;
            a.call(inner)?;
            a.add(esp, 8)?;
            a.add(eax, dword_ptr(esp + 12))?;
            a.ret()?;
            a.set_label(&mut inner)?;
            a.mov(eax, dword_ptr(esp + 4))?;
            a.add(eax, dword_ptr(esp + 8))?;
            a.ret()
        },
        &[10, 20, 30],
    );
    assert_eq!(r.unwrap(), 60);
}

#[test]
fn indirect_call_through_memory() {
    let mut m = machine();
    load(&mut m, |a| {
        let mut f = a.create_label();
        a.call(dword_ptr(DATA))?;
        a.ret()?;
        a.set_label(&mut f)?;
        a.mov(eax, 77)?;
        a.ret()
    });
    // The callee starts right after `call [DATA]` (6 bytes) + `ret` (1 byte).
    m.mem_mut().write_u32(DATA, CODE + 7).unwrap();
    assert_eq!(m.call(CODE, &[]).unwrap(), 77);
}

#[test]
fn rep_movsd_copies() {
    let mut m = machine();
    for i in 0..16u32 {
        m.mem_mut().write_u32(DATA + 4 * i, i * 3).unwrap();
    }
    load(&mut m, |a| {
        a.push(esi)?;
        a.push(edi)?;
        a.mov(esi, DATA)?;
        a.mov(edi, DATA + 0x100)?;
        a.mov(ecx, 16)?;
        a.cld()?;
        a.rep().movsd()?;
        a.mov(eax, ecx)?;
        a.pop(edi)?;
        a.pop(esi)?;
        a.ret()
    });
    assert_eq!(m.call(CODE, &[]).unwrap(), 0);
    for i in 0..16u32 {
        assert_eq!(m.mem().read_u32(DATA + 0x100 + 4 * i).unwrap(), i * 3);
    }
}

#[test]
fn rep_stosb_fills() {
    let mut m = machine();
    load(&mut m, |a| {
        a.push(edi)?;
        a.mov(edi, DATA)?;
        a.mov(ecx, 7)?;
        a.mov(al, 0xAB)?;
        a.rep().stosb()?;
        a.pop(edi)?;
        a.ret()
    });
    m.call(CODE, &[]).unwrap();
    let mut b = [0u8; 8];
    m.mem().read_bytes(DATA, &mut b).unwrap();
    assert_eq!(b, [0xAB, 0xAB, 0xAB, 0xAB, 0xAB, 0xAB, 0xAB, 0]);
}

#[test]
fn bsr_finds_highest_bit() {
    let (_, r) = run(
        |a| {
            a.mov(ecx, 0x100)?;
            a.bsr(eax, ecx)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), 8);
}

#[test]
fn setcc_and_cmov() {
    let (_, r) = run(
        |a| {
            a.xor(eax, eax)?;
            a.mov(ecx, 5)?;
            a.cmp(ecx, 7)?;
            a.setl(al)?; // 5 < 7 → al = 1
            a.mov(edx, 100)?;
            a.cmovb(eax, edx)?; // 5 < 7 unsigned → eax = 100
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), 100);
}

#[test]
fn byte_and_word_ops_preserve_upper_bits() {
    let (_, r) = run(
        |a| {
            a.mov(eax, 0xAABB_CCDDu32)?;
            a.mov(al, 0x12)?;
            a.mov(ah, 0x34)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), 0xAABB_3412);
    let (_, r) = run(
        |a| {
            a.mov(eax, 0xAABB_CCDDu32)?;
            a.mov(ax, 0x5678)?;
            a.add(ax, 1)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), 0xAABB_5679);
}

#[test]
fn shifts_and_rotates() {
    let (m, r) = run(
        |a| {
            a.mov(eax, 0x8000_0001u32)?;
            a.shl(eax, 1)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), 2);
    assert_ne!(m.cpu().flags & flag::CF, 0);
    let (_, r) = run(
        |a| {
            a.mov(eax, -16i32)?;
            a.sar(eax, 2)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap() as i32, -4);
    let (_, r) = run(
        |a| {
            a.mov(eax, 0x8000_0001u32)?;
            a.rol(eax, 4)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), 0x0000_0018);
    let (_, r) = run(
        |a| {
            a.mov(eax, 0xF0u32)?;
            a.mov(cl, 4)?;
            a.shr(eax, cl)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), 0xF);
}

#[test]
fn movzx_movsx_lea() {
    let (_, r) = run(
        |a| {
            a.mov(ecx, 0xFFu32)?;
            a.movsx(eax, cl)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), 0xFFFF_FFFF);
    let (_, r) = run(
        |a| {
            a.mov(ecx, 0xFFFF_FF80u32)?;
            a.movzx(eax, cl)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), 0x80);
    let (_, r) = run(
        |a| {
            a.mov(ecx, 10)?;
            a.mov(edx, 3)?;
            a.lea(eax, dword_ptr(ecx + edx * 4 + 5))?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), 27);
}

#[test]
fn loop_with_jcc_sums() {
    // sum 1..=10
    let (_, r) = run(
        |a| {
            let mut top = a.create_label();
            a.xor(eax, eax)?;
            a.mov(ecx, 10)?;
            a.set_label(&mut top)?;
            a.add(eax, ecx)?;
            a.dec(ecx)?;
            a.jnz(top)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), 55);
}

#[test]
fn fs_segment_reads_teb() {
    // fs:[0x18] is the TEB's self pointer.
    let (m, r) = run(
        |a| {
            a.mov(eax, dword_ptr(0x18).fs())?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), m.cpu().fs_base);
}

#[test]
fn unmapped_store_is_page_fault() {
    let (_, r) = run(
        |a| {
            a.mov(dword_ptr(0x3000_0000), eax)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(
        r,
        Err(ExecError::PageFault {
            eip: CODE,
            addr: 0x3000_0000,
            write: true
        })
    );
}

#[test]
fn unshimmed_import_is_named_error() {
    let mut m = machine();
    let thunk = m.thunk_for("msvcr71.dll", "puts");
    m.mem_mut().write_u32(DATA, thunk).unwrap();
    load(&mut m, |a| {
        a.call(dword_ptr(DATA))?;
        a.ret()
    });
    assert_eq!(
        m.call(CODE, &[]),
        Err(ExecError::UnimplementedImport {
            dll: "msvcr71.dll".into(),
            name: "puts".into()
        })
    );
}

fn add2(m: &mut Machine) -> Result<HostRet, ExecError> {
    let stack = m.cpu().gpr[4];
    let a = m.mem().read_u32(stack + 4).unwrap();
    let b = m.mem().read_u32(stack + 8).unwrap();
    m.cpu_mut().gpr[0] = a + b;
    Ok(HostRet::Ret)
}

#[test]
fn host_function_receives_args_and_returns() {
    let mut m = machine();
    let thunk = m.register_host("test.dll", "add2", add2);
    m.mem_mut().write_u32(DATA, thunk).unwrap();
    load(&mut m, |a| {
        a.push(7)?;
        a.push(5)?;
        a.call(dword_ptr(DATA))?;
        a.add(esp, 8)?;
        a.add(eax, 100)?;
        a.ret()
    });
    assert_eq!(m.call(CODE, &[]).unwrap(), 112);
    assert_eq!(
        m.import_calls(),
        vec![("test.dll".to_string(), "add2".to_string(), 1)]
    );
}

#[test]
fn stdcall_entry_restores_stack() {
    let mut m = machine();
    load(&mut m, |a| {
        a.mov(eax, dword_ptr(esp + 8))?;
        a.ret_1(12)
    });
    let stack = m.cpu().gpr[4];
    assert_eq!(m.call(CODE, &[1, 2, 3]).unwrap(), 2);
    assert_eq!(m.cpu().gpr[4], stack);
}

#[test]
fn unsupported_instruction_is_named() {
    let (_, r) = run(
        |a| {
            a.fxsave(ptr(eax))?;
            a.ret()
        },
        &[],
    );
    match r {
        Err(ExecError::Unsupported { eip, mnemonic }) => {
            assert_eq!((eip, mnemonic.as_str()), (CODE, "Fxsave"))
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn infinite_loop_hits_budget() {
    let mut m = machine();
    m.set_budget(10_000);
    load(&mut m, |a| {
        let mut l = a.create_label();
        a.set_label(&mut l)?;
        a.jmp(l)
    });
    assert_eq!(m.call(CODE, &[]), Err(ExecError::BudgetExceeded));
}

// ---------------------------------------------------------------- x87 

fn fpu_run(
    build: impl FnOnce(&mut CodeAssembler) -> Result<(), IcedError>,
    prep: impl FnOnce(&mut Machine),
) -> Machine {
    let mut m = machine();
    prep(&mut m);
    load(&mut m, build);
    m.call(CODE, &[]).unwrap();
    m
}

#[test]
fn fld_fadd_fstp_f64() {
    let m = fpu_run(
        |a| {
            a.fld(qword_ptr(DATA))?;
            a.fadd(qword_ptr(DATA + 8))?;
            a.fstp(qword_ptr(DATA + 16))?;
            a.ret()
        },
        |m| {
            m.mem_mut().write_f64(DATA, 1.5).unwrap();
            m.mem_mut().write_f64(DATA + 8, 2.25).unwrap();
        },
    );
    assert_eq!(m.mem().read_f64(DATA + 16).unwrap(), 3.75);
}

fn one_third(cw: u16) -> f64 {
    let m = fpu_run(
        |a| {
            a.fldcw(word_ptr(DATA))?;
            a.fld1()?;
            a.fdiv(qword_ptr(DATA + 8))?;
            a.fstp(qword_ptr(DATA + 16))?;
            a.ret()
        },
        |m| {
            m.mem_mut().write_u16(DATA, cw).unwrap();
            m.mem_mut().write_f64(DATA + 8, 3.0).unwrap();
        },
    );
    m.mem().read_f64(DATA + 16).unwrap()
}

#[test]
fn precision_control_24_rounds_to_f32() {
    assert_eq!(
        one_third(0x007F).to_bits(),
        f64::from(1.0f32 / 3.0f32).to_bits()
    );
}

#[test]
fn precision_control_53_keeps_f64() {
    assert_eq!(one_third(0x027F).to_bits(), (1.0f64 / 3.0).to_bits());
}

fn fistp(v: f64, rc: u16) -> i32 {
    let m = fpu_run(
        |a| {
            a.fldcw(word_ptr(DATA))?;
            a.fld(qword_ptr(DATA + 8))?;
            a.fistp(dword_ptr(DATA + 16))?;
            a.ret()
        },
        |m| {
            m.mem_mut().write_u16(DATA, 0x027F | (rc << 10)).unwrap();
            m.mem_mut().write_f64(DATA + 8, v).unwrap();
        },
    );
    m.mem().read_u32(DATA + 16).unwrap() as i32
}

#[test]
fn fistp_rounding_modes() {
    let vals = [2.5, -2.5, 3.7];
    let want = [[2, -2, 4], [2, -3, 3], [3, -2, 4], [2, -2, 3]];
    for (rc, w) in want.iter().enumerate() {
        let got: Vec<i32> = vals.iter().map(|&v| fistp(v, rc as u16)).collect();
        assert_eq!(&got, w, "rc={rc}");
    }
}

#[test]
fn fistp_out_of_range_is_indefinite() {
    assert_eq!(fistp(1e20, 0) as u32, 0x8000_0000);
    assert_eq!(fistp(f64::NAN, 0) as u32, 0x8000_0000);
}

fn compare(a_val: f64, b_val: f64) -> u32 {
    // returns 1 if a<b, 2 if a==b, 3 if unordered, 0 if a>b
    let mut m = machine();
    m.mem_mut().write_f64(DATA, b_val).unwrap();
    m.mem_mut().write_f64(DATA + 8, a_val).unwrap();
    load(&mut m, |a| {
        let mut unordered = a.create_label();
        let mut below = a.create_label();
        let mut equal = a.create_label();
        a.fld(qword_ptr(DATA))?; // st1 = b
        a.fld(qword_ptr(DATA + 8))?; // st0 = a
        a.fucompp()?;
        a.fnstsw(ax)?;
        a.sahf()?;
        a.jp(unordered)?;
        a.jb(below)?;
        a.je(equal)?;
        a.mov(eax, 0)?;
        a.ret()?;
        a.set_label(&mut unordered)?;
        a.mov(eax, 3)?;
        a.ret()?;
        a.set_label(&mut below)?;
        a.mov(eax, 1)?;
        a.ret()?;
        a.set_label(&mut equal)?;
        a.mov(eax, 2)?;
        a.ret()
    });
    m.call(CODE, &[]).unwrap()
}

#[test]
fn fucompp_fnstsw_sahf_branch() {
    assert_eq!(compare(1.0, 2.0), 1);
    assert_eq!(compare(2.0, 2.0), 2);
    assert_eq!(compare(3.0, 2.0), 0);
    assert_eq!(compare(f64::NAN, 2.0), 3);
}

#[test]
fn fsqrt_and_fchs() {
    let m = fpu_run(
        |a| {
            a.fld(qword_ptr(DATA))?;
            a.fsqrt()?;
            a.fchs()?;
            a.fstp(qword_ptr(DATA + 8))?;
            a.ret()
        },
        |m| m.mem_mut().write_f64(DATA, 2.25).unwrap(),
    );
    assert_eq!(m.mem().read_f64(DATA + 8).unwrap(), -1.5);
}

#[test]
fn float_return_in_st0_and_stack_ops() {
    // (a - b) with fsubr/fxch/faddp mix; result left in ST0 like a float-returning function.
    let m = fpu_run(
        |a| {
            a.fld(dword_ptr(DATA))?; // 10
            a.fld(dword_ptr(DATA + 4))?; // 4, 10
            a.fxch(st0, st1)?; // 10, 4
            a.fsub_2(st0, st1)?; // 6, 4
            a.faddp(st1, st0)?; // 10
            a.fild(dword_ptr(DATA + 8))?; // -3, 10
            a.fmulp(st1, st0)?; // -30
            a.fst(dword_ptr(DATA + 12))?;
            a.ret()
        },
        |m| {
            m.mem_mut().write_u32(DATA, 10.0f32.to_bits()).unwrap();
            m.mem_mut().write_u32(DATA + 4, 4.0f32.to_bits()).unwrap();
            m.mem_mut().write_u32(DATA + 8, (-3i32) as u32).unwrap();
        },
    );
    assert_eq!(f32::from_bits(m.mem().read_u32(DATA + 12).unwrap()), -30.0);
    assert_eq!(m.st0(), -30.0);
}

#[test]
fn cpuid_reports_pentium3_sse_no_sse2() {
    let (m, _) = run(
        |a| {
            a.mov(eax, 1)?;
            a.cpuid()?;
            a.ret()
        },
        &[],
    );
    let features = m.cpu().gpr[2];
    assert_ne!(features & (1 << 25), 0, "SSE");
    assert_eq!(features & (1 << 26), 0, "no SSE2");
    assert_ne!(features & (1 << 23), 0, "MMX");
    let (m, _) = run(
        |a| {
            a.xor(eax, eax)?;
            a.cpuid()?;
            a.ret()
        },
        &[],
    );
    let vendor: Vec<u8> = [m.cpu().gpr[3], m.cpu().gpr[2], m.cpu().gpr[1]]
        .iter()
        .flat_map(|r| r.to_le_bytes())
        .collect();
    assert_eq!(&vendor, b"GenuineIntel");
    let (m, _) = run(
        |a| {
            a.mov(eax, 0x8000_0000u32)?;
            a.cpuid()?;
            a.ret()
        },
        &[],
    );
    assert!(
        m.cpu().gpr[0] < 0x8000_0001,
        "no extended leaves (no 3DNow!)"
    );
}

#[test]
fn rdtsc_increases() {
    let (m, r) = run(
        |a| {
            a.rdtsc()?;
            a.mov(ecx, eax)?;
            a.rdtsc()?;
            a.sub(eax, ecx)?;
            a.ret()
        },
        &[],
    );
    r.unwrap();
    assert!(m.cpu().gpr[0] < 1_000_000_000);
}

#[test]
fn transcendentals_and_constants() {
    let m = fpu_run(
        |a| {
            a.fld(qword_ptr(DATA))?; // 0.5
            a.fsin()?;
            a.fstp(qword_ptr(DATA + 8))?;
            a.fld(qword_ptr(DATA))?;
            a.fcos()?;
            a.fstp(qword_ptr(DATA + 16))?;
            a.fld(qword_ptr(DATA))?; // y = 0.5
            a.fld1()?; // x = 1
            a.fpatan()?; // atan2(0.5, 1)
            a.fstp(qword_ptr(DATA + 24))?;
            a.fldpi()?;
            a.fstp(qword_ptr(DATA + 32))?;
            a.fld(qword_ptr(DATA))?; // 0.5
            a.fld1()?; // 1, 0.5
            a.fscale()?; // 1 * 2^trunc(0.5) = 1
            a.fstp(qword_ptr(DATA + 40))?;
            a.fstp(st0)?;
            a.ret()
        },
        |m| m.mem_mut().write_f64(DATA, 0.5).unwrap(),
    );
    let rd = |o| m.mem().read_f64(DATA + o).unwrap();
    assert_eq!(rd(8), 0.5f64.sin());
    assert_eq!(rd(16), 0.5f64.cos());
    assert_eq!(rd(24), 0.5f64.atan2(1.0));
    assert_eq!(rd(32), std::f64::consts::PI);
    assert_eq!(rd(40), 1.0);
}

#[test]
fn pushfd_popfd_toggle_id_flag_like_a_cpuid_capable_cpu() {
    // msvcr71's CPU check: flip EFLAGS.ID (bit 21) and see whether it sticks.
    let (_, r) = run(
        |a| {
            a.pushfd()?;
            a.pop(eax)?;
            a.mov(ecx, eax)?;
            a.xor(eax, 0x0020_0000)?;
            a.push(eax)?;
            a.popfd()?;
            a.pushfd()?;
            a.pop(eax)?;
            a.xor(eax, ecx)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), 0x0020_0000);
}

#[test]
fn popfd_restores_arithmetic_flags_and_pushfd_sets_fixed_bits() {
    let (m, r) = run(
        |a| {
            a.push(flag::CF | flag::ZF)?;
            a.popfd()?;
            a.pushfd()?;
            a.pop(eax)?;
            a.ret()
        },
        &[],
    );
    let v = r.unwrap();
    assert_eq!(v & (flag::CF | flag::ZF), flag::CF | flag::ZF);
    assert_eq!(v & 0x202, 0x202, "reserved bit 1 and IF always read as set");
    assert_eq!(m.cpu().flags & flag::ARITH, flag::CF | flag::ZF);
}

#[test]
fn mmx_memcpy_path_copies_and_emms_frees_the_stack() {
    // The shape of UE2's appMemcpy fast path: movq loads, movntq stores, emms, sfence.
    let mut m = machine();
    let src: Vec<u8> = (0..64u8).collect();
    m.mem_mut().write_bytes(DATA, &src).unwrap();
    load(&mut m, |a| {
        a.mov(esi, DATA)?;
        a.mov(edi, DATA + 0x100)?;
        a.prefetchnta(byte_ptr(esi + 0x40))?;
        a.movq(mm0, qword_ptr(esi))?;
        a.movq(mm7, qword_ptr(esi + 0x38))?;
        a.movq(mm1, mm0)?;
        a.movntq(qword_ptr(edi), mm1)?;
        a.movntq(qword_ptr(edi + 0x38), mm7)?;
        a.movd(eax, mm7)?;
        a.mov(ecx, 0x1234_5678)?;
        a.movd(mm2, ecx)?;
        a.movq(qword_ptr(edi + 8), mm2)?;
        a.sfence()?;
        a.ret()
    });
    let low = m.call(CODE, &[]).unwrap();
    assert_eq!(
        low,
        u32::from_le_bytes([56, 57, 58, 59]),
        "movd r32, mm (low half)"
    );
    let mut out = [0u8; 64];
    m.mem().read_bytes(DATA + 0x100, &mut out).unwrap();
    assert_eq!(&out[..8], &src[..8]);
    assert_eq!(
        &out[8..16],
        &[0x78, 0x56, 0x34, 0x12, 0, 0, 0, 0],
        "movd zero-extends"
    );
    assert_eq!(&out[56..], &src[56..]);
    assert_eq!(
        (m.cpu().fpu.top, m.cpu().fpu.tag),
        (0, 0),
        "MMX marks all registers valid"
    );

    // Translated blocks are cached by address, so the second snippet gets its own.
    m.mem_mut()
        .write_bytes(CODE + 0x800, &[0x0F, 0x77, 0xC3])
        .unwrap(); // emms; ret
    m.call(CODE + 0x800, &[]).unwrap();
    assert_eq!(m.cpu().fpu.tag, 0xFF, "emms empties the x87 stack");
}

/// 80-bit extended: 64-bit mantissa (explicit integer bit), then sign and 15-bit exponent.
fn f80(sign: bool, exp: u16, mant: u64) -> [u8; 10] {
    let mut b = [0u8; 10];
    b[..8].copy_from_slice(&mant.to_le_bytes());
    b[8..].copy_from_slice(&(u16::from(sign) << 15 | exp).to_le_bytes());
    b
}

#[test]
fn fld_fstp_m80_convert_through_the_f64_model() {
    let mut m = machine();
    m.mem_mut()
        .write_bytes(DATA, &f80(false, 0x3FFF, 1 << 63))
        .unwrap(); // 1.0
    m.mem_mut()
        .write_bytes(DATA + 16, &f80(true, 0x4000, 0xA000_0000_0000_0000))
        .unwrap(); // -2.5
    load(&mut m, |a| {
        a.fld(tword_ptr(DATA))?;
        a.fld(tword_ptr(DATA + 16))?;
        a.fmulp(st1, st0)?;
        a.fld(st0)?;
        a.fstp(tword_ptr(DATA + 32))?;
        a.fstp(qword_ptr(DATA + 48))?;
        a.fldz()?;
        a.fchs()?;
        a.fstp(tword_ptr(DATA + 64))?;
        a.fld(tword_ptr(DATA + 64))?;
        a.fstp(qword_ptr(DATA + 80))?;
        a.ret()
    });
    m.call(CODE, &[]).unwrap();
    let mut out = [0u8; 10];
    m.mem().read_bytes(DATA + 32, &mut out).unwrap();
    assert_eq!(
        out,
        f80(true, 0x4000, 0xA000_0000_0000_0000),
        "-2.5 stored as m80"
    );
    assert_eq!(m.mem().read_f64(DATA + 48).unwrap(), -2.5);
    m.mem().read_bytes(DATA + 64, &mut out).unwrap();
    assert_eq!(out, f80(true, 0, 0), "-0.0 keeps its sign");
    assert_eq!(m.mem().read_u64(DATA + 80).unwrap(), (-0.0f64).to_bits());
    assert_eq!(m.cpu().fpu.tag, 0xFF, "stack balanced");
}

#[test]
fn shld_shrd_double_precision_shifts() {
    let (m, r) = run(
        |a| {
            a.mov(eax, 0x1234_5678u32)?;
            a.mov(edx, 0x9ABC_DEF0u32)?;
            a.shld(eax, edx, 4)?;
            a.mov(dword_ptr(DATA), eax)?;
            a.mov(eax, 0x1234_5678u32)?;
            a.mov(ecx, 8)?;
            a.shrd(eax, edx, cl)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(m.mem().read_u32(DATA).unwrap(), 0x2345_6789);
    assert_eq!(r.unwrap(), 0xF012_3456);
    assert_eq!(
        m.cpu().flags & flag::CF,
        0,
        "last bit out of shrd: bit 7 of 0x78"
    );
    assert_ne!(m.cpu().flags & flag::SF, 0);

    let (m, r) = run(
        |a| {
            a.mov(dword_ptr(DATA), 0x8000_0001u32)?;
            a.mov(edx, 0)?;
            a.shld(dword_ptr(DATA), edx, 1)?;
            a.mov(eax, dword_ptr(DATA))?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), 2);
    let f = m.cpu().flags;
    assert_ne!(f & flag::CF, 0, "bit 31 shifted out");
    assert_ne!(f & flag::OF, 0, "sign changed on a 1-bit shift");
}

#[test]
fn fnsave_frstor_round_trip_the_x87_state() {
    let mut m = machine();
    load(&mut m, |a| {
        a.fld1()?;
        a.fldz()?; // ST0 = 0, ST1 = 1
        a.fnsave(ptr(DATA))?;
        a.fld1()?; // the FPU was reinitialised: this is the only value
        a.fstp(qword_ptr(DATA + 0x100))?;
        a.frstor(ptr(DATA))?;
        a.fstp(qword_ptr(DATA + 0x108))?;
        a.fstp(qword_ptr(DATA + 0x110))?;
        a.fnstenv(ptr(DATA + 0x200))?;
        a.ret()
    });
    m.call(CODE, &[]).unwrap();
    let r = |a| m.mem().read_u32(a).unwrap();
    assert_eq!(r(DATA) & 0xFFFF, 0x027F, "saved control word");
    assert_eq!((r(DATA + 4) >> 11) & 7, 6, "saved TOP after two pushes");
    // Tag word: physical 6 = zero (01), physical 7 = valid (00), the rest empty (11).
    assert_eq!(r(DATA + 8) & 0xFFFF, 0x1FFF);
    let mut st = [0u8; 20];
    m.mem().read_bytes(DATA + 28, &mut st).unwrap();
    assert_eq!(&st[..10], &[0u8; 10], "ST0 = +0.0");
    assert_eq!(
        &st[10..],
        &[0, 0, 0, 0, 0, 0, 0, 0x80, 0xFF, 0x3F],
        "ST1 = 1.0"
    );
    assert_eq!(m.mem().read_f64(DATA + 0x100).unwrap(), 1.0);
    assert_eq!(m.mem().read_f64(DATA + 0x108).unwrap(), 0.0, "restored ST0");
    assert_eq!(m.mem().read_f64(DATA + 0x110).unwrap(), 1.0, "restored ST1");
    assert_eq!(r(DATA + 0x208) & 0xFFFF, 0xFFFF, "fnstenv: all empty again");
    assert_eq!(
        m.cpu().fpu.cw,
        0x027F,
        "fnstenv masks exceptions (already masked)"
    );
}

#[test]
fn call_this_passes_ecx_for_thiscall() {
    // mov eax, [esp+4]; add eax, ecx; ret 4   (thiscall: callee pops its stack args)
    let mut m = machine();
    load(&mut m, |a| {
        a.mov(eax, dword_ptr(esp + 4))?;
        a.add(eax, ecx)?;
        a.ret_1(4)
    });
    let stack = m.cpu().gpr[4];
    assert_eq!(m.call_this(CODE, 0x1000, &[0x234]), Ok(0x1234));
    assert_eq!(m.cpu().gpr[4], stack, "stack restored");
}

#[test]
fn jecxz_and_loop_family() {
    // eax counts: loop 3 times (loop), then jecxz taken when ecx = 0.
    let (_, r) = run(
        |a| {
            let mut top = a.create_label();
            let mut zero = a.create_label();
            a.xor(eax, eax)?;
            a.mov(ecx, 3)?;
            a.set_label(&mut top)?;
            a.inc(eax)?;
            a.loop_(top)?;
            a.jecxz(zero)?;
            a.mov(eax, 0xBAD)?;
            a.set_label(&mut zero)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), 3);
}

#[test]
fn fxam_classifies_st0() {
    // Values: normal, -0.0, +inf, NaN, f64 subnormal (normal once widened to 80 bits).
    let vals = [1.5, -0.0, f64::INFINITY, f64::NAN, f64::from_bits(1)];
    let m = fpu_run(
        |a| {
            for k in 0..5u32 {
                a.fld(qword_ptr(DATA + 8 * k))?;
                a.fxam()?;
                a.fnstsw(ax)?;
                a.mov(word_ptr(DATA + 64 + 2 * k), ax)?;
                a.fstp(st0)?;
            }
            a.fxam()?; // empty stack
            a.fnstsw(ax)?;
            a.mov(word_ptr(DATA + 74), ax)?;
            a.ret()
        },
        |m| {
            for (k, v) in vals.iter().enumerate() {
                m.mem_mut().write_f64(DATA + 8 * k as u32, *v).unwrap();
            }
        },
    );
    let sw = |k: u32| m.mem().read_u16(DATA + 64 + 2 * k).unwrap() & 0x4700;
    assert_eq!(sw(0), 0x0400, "normal: C2");
    assert_eq!(sw(1), 0x4200, "zero: C3, negative: C1");
    assert_eq!(sw(2), 0x0500, "infinity: C2|C0");
    assert_eq!(sw(3), 0x0100, "NaN: C0");
    assert_eq!(sw(4), 0x0400, "f64 subnormal widens to a normal");
    assert_eq!(sw(5), 0x4100, "empty: C3|C0");
}

#[test]
fn xlatb_looks_up_al_in_the_ebx_table() {
    let (m, r) = run(
        |a| {
            a.mov(byte_ptr(DATA + 3), 0xD3)?;
            a.mov(ebx, DATA)?;
            a.mov(eax, 0x1234_5603)?;
            a.xlatb()?;
            a.ret()
        },
        &[],
    );
    let _ = m;
    assert_eq!(r.unwrap(), 0x1234_56D3, "AL = table[3], rest of EAX kept");
}

#[test]
fn pushad_and_popad_save_and_restore_every_register() {
    let (m, r) = run(
        |a| {
            a.mov(eax, 1u32)?;
            a.mov(ecx, 2u32)?;
            a.mov(edx, 3u32)?;
            a.mov(ebx, 4u32)?;
            a.mov(ebp, 6u32)?;
            a.mov(esi, 7u32)?;
            a.mov(edi, 8u32)?;
            a.mov(dword_ptr(DATA + 0x100), esp)?;
            a.pushad()?;
            // Pushed in order EAX, ECX, EDX, EBX, original ESP, EBP, ESI, EDI: from the new
            // ESP up, EDI +0, ESI +4, EBP +8, ESP +12, EBX +16, EDX +20, ECX +24, EAX +28.
            a.mov(eax, dword_ptr(esp + 8))?; // EBP
            a.mov(dword_ptr(DATA), eax)?;
            a.mov(eax, dword_ptr(esp + 12))?; // original ESP
            a.mov(dword_ptr(DATA + 4), eax)?;
            a.mov(eax, dword_ptr(esp + 28))?; // EAX slot
            a.mov(dword_ptr(DATA + 8), eax)?;
            a.mov(eax, 0xAAu32)?;
            a.mov(ecx, 0xBBu32)?;
            a.mov(edi, 0xCCu32)?;
            a.mov(dword_ptr(esp + 12), 0x1234u32)?; // popad skips the saved ESP
            a.popad()?;
            a.lea(eax, dword_ptr(eax + ecx * 1))?;
            a.add(eax, edi)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), 1 + 2 + 8, "EAX, ECX and EDI restored");
    let mem = m.mem();
    let esp0 = mem.read_u32(DATA + 0x100).unwrap();
    assert_eq!(mem.read_u32(DATA).unwrap(), 6, "EBP slot");
    assert_eq!(mem.read_u32(DATA + 4).unwrap(), esp0);
    assert_eq!(mem.read_u32(DATA + 8).unwrap(), 1);
    assert_eq!(m.cpu().gpr[4], esp0 + 4, "ESP balanced (ret popped)");
}

#[test]
fn translate_time_grows_with_new_blocks() {
    let mut m = machine();
    assert_eq!(m.translate_time(), std::time::Duration::ZERO);
    load(&mut m, |a| {
        a.mov(eax, 7u32)?;
        a.ret()
    });
    m.call(CODE, &[]).unwrap();
    let t = m.translate_time();
    assert!(t > std::time::Duration::ZERO);
    m.call(CODE, &[]).unwrap();
    assert_eq!(m.translate_time(), t, "a cached block is not translated again");
}

fn slow(_m: &mut Machine) -> Result<HostRet, ExecError> {
    std::thread::sleep(std::time::Duration::from_millis(2));
    Ok(HostRet::Ret)
}

#[test]
fn import_times_add_up_time_in_each_host_function() {
    let mut m = machine();
    m.set_call_timing(true);
    let thunk = m.register_host("test.dll", "slow", slow);
    m.mem_mut().write_u32(DATA, thunk).unwrap();
    load(&mut m, |a| {
        a.call(dword_ptr(DATA))?;
        a.call(dword_ptr(DATA))?;
        a.ret()
    });
    m.call(CODE, &[]).unwrap();
    let t = m.import_times();
    assert_eq!(t.len(), 1);
    let (dll, name, hits, time) = &t[0];
    assert_eq!((dll.as_str(), name.as_str(), *hits), ("test.dll", "slow", 2));
    assert!(*time >= std::time::Duration::from_millis(4), "{time:?}");
}

fn quick(_m: &mut Machine) -> Result<HostRet, ExecError> {
    Ok(HostRet::Ret)
}

/// Reading the clock twice per hosted call was over 3% of an in-mission frame (our Safe
/// House profile, 2026-11-30), so timing samples every 16th call of each function and scales up.
#[test]
fn call_timing_reads_the_clock_for_one_call_in_sixteen() {
    let mut m = machine();
    m.set_call_timing(true);
    let thunk = m.register_host("test.dll", "quick", quick);
    m.mem_mut().write_u32(DATA, thunk).unwrap();
    load(&mut m, |a| {
        a.mov(ecx, 64)?;
        let mut top = a.create_label();
        a.set_label(&mut top)?;
        a.push(ecx)?;
        a.call(dword_ptr(DATA))?;
        a.pop(ecx)?;
        a.dec(ecx)?;
        a.jnz(top)?;
        a.ret()
    });
    m.call(CODE, &[]).unwrap();
    let s = m.import_time_samples();
    assert_eq!(s, vec![("test.dll".to_owned(), "quick".to_owned(), 64, 4)]);
}

#[test]
fn blocks_sharing_a_fast_lookup_slot_each_run_their_own_code() {
    // 0x0040_0000 and 0x0041_0001 land in the same slot of the dispatcher's direct-mapped
    // block table (eip ^ eip >> 16, low 16 bits); each must still run its own block.
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x2_0000, Prot::RX).unwrap();
    let mut m = Machine::new(mem).unwrap();
    let asm = |at: u32, v: u32| {
        let mut a = CodeAssembler::new(32).unwrap();
        a.mov(eax, v).unwrap();
        a.ret().unwrap();
        a.assemble(u64::from(at)).unwrap()
    };
    let (a, b) = (CODE, CODE + 0x1_0001);
    m.mem_mut().write_bytes(a, &asm(a, 1)).unwrap();
    m.mem_mut().write_bytes(b, &asm(b, 2)).unwrap();
    for _ in 0..3 {
        assert_eq!(m.call(a, &[]).unwrap(), 1);
        assert_eq!(m.call(b, &[]).unwrap(), 2);
    }
}

#[test]
fn a_long_loop_across_blocks_counts_every_block() {
    // ecx = 1000; loop: add eax, 2; dec ecx; jnz loop. Per-block translation: the entry code
    // runs into the first iteration, then one block per iteration. Region translation: one
    // dispatch, then each of the 999 back edges spends (and counts) a hop.
    let mut m = machine();
    load(&mut m, |a| {
        let mut top = a.create_label();
        a.mov(ecx, 1000u32)?;
        a.xor(eax, eax)?;
        a.set_label(&mut top)?;
        a.add(eax, 2)?;
        a.dec(ecx)?;
        a.jnz(top)?;
        a.ret()
    });
    let before = m.blocks_run;
    assert_eq!(m.call(CODE, &[]).unwrap(), 2000);
    assert!(
        m.blocks_run - before >= 999,
        "every block counted, chained or not: {}",
        m.blocks_run - before
    );
    // The same loop under a budget smaller than its block count stops.
    m.set_budget(500);
    assert_eq!(m.call(CODE, &[]), Err(ExecError::BudgetExceeded));
}

#[test]
fn conditional_branches_mid_block_exit_only_when_taken() {
    // ebx = 0; if eax == 1 -> 100; ebx += 1; if eax == 2 -> 200; ebx += 10; flags of the
    // last add decide a final jcc too.
    for (input, want) in [(0u32, 11u32), (1, 100), (2, 200), (3, 11)] {
        let mut m = machine();
        load(&mut m, |a| {
            let mut l1 = a.create_label();
            let mut l2 = a.create_label();
            let mut l3 = a.create_label();
            a.mov(eax, dword_ptr(esp + 4))?;
            a.xor(ebx, ebx)?;
            a.cmp(eax, 1)?;
            a.je(l1)?;
            a.add(ebx, 1)?;
            a.cmp(eax, 2)?;
            a.je(l2)?;
            a.add(ebx, 10)?;
            a.cmp(ebx, 11)?;
            a.jne(l3)?;
            a.mov(eax, ebx)?;
            a.ret()?;
            a.set_label(&mut l1)?;
            a.mov(eax, 100)?;
            a.ret()?;
            a.set_label(&mut l2)?;
            a.lea(eax, ebx + 199)?;
            a.ret()?;
            a.set_label(&mut l3)?;
            a.mov(eax, 0xDEAD)?;
            a.ret()
        });
        assert_eq!(m.call(CODE, &[input]).unwrap(), want, "eax={input}");
    }
}

#[test]
fn accesses_across_a_page_boundary_check_both_pages() {
    // DATA..DATA+0x1000 mapped; the next page unmapped.
    let end = DATA + 0x1_0000; // machine() maps 64 KiB at DATA
    for (at, fault) in [(end - 4, false), (end - 3, true), (end - 1, true), (end - 0x800, false)] {
        let mut m = machine();
        m.mem_mut().write_bytes(end - 8, &[1, 2, 3, 4, 5, 6, 7, 8]).ok();
        load(&mut m, |a| {
            a.mov(eax, dword_ptr(at))?;
            a.ret()
        });
        let r = m.call(CODE, &[]);
        if fault {
            assert!(
                matches!(r, Err(ExecError::PageFault { .. })),
                "a load at {at:#x} reaches the unmapped page: {r:?}"
            );
        } else {
            assert!(r.is_ok(), "a load at {at:#x} stays mapped: {r:?}");
        }
    }
    // Stores too.
    let mut m = machine();
    load(&mut m, |a| {
        a.mov(dword_ptr(end - 2), eax)?;
        a.ret()
    });
    assert!(matches!(m.call(CODE, &[]), Err(ExecError::PageFault { .. })));
}

#[test]
fn a_flag_read_only_by_a_successor_block_survives_the_branch() {
    // cmp sets CF (5 < 7 unsigned) and SF != OF; jl reads only SF/OF, and the taken block's adc
    // reads CF. The flags the branch block leaves must still hold CF.
    let (_, r) = run(
        |a| {
            let mut taken = a.create_label();
            let mut done = a.create_label();
            a.mov(eax, 5)?;
            a.mov(ebx, 7)?;
            a.cmp(eax, ebx)?;
            a.jl(taken)?;
            a.mov(eax, 100)?;
            a.jmp(done)?;
            a.set_label(&mut taken)?;
            a.mov(eax, 40)?;
            a.adc(eax, 1)?;
            a.set_label(&mut done)?;
            a.ret()
        },
        &[],
    );
    assert_eq!(r.unwrap(), 42);
}
