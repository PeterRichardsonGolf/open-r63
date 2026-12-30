//! Host functions that return a float in ST(0) (the CRT fallbacks `floor`, `ceil`, `sqrt`, the
//! UCRT `atof`): natively the value reaches the CPU's x87 stack before the guest resumes.
#![cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]

use std::sync::Mutex;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, HostRet, Machine};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;

static LOCK: Mutex<()> = Mutex::new(());

fn machine() -> Machine {
    let mut mem = GuestMemory::new_identity().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    Machine::new_native(mem).unwrap()
}

/// Guest: push the double at DATA (as two dwords), call `f`, pop the argument, `fstp` ST(0) to
/// DATA + 8.
fn call_with_double(m: &mut Machine, f: u32, arg: f64) -> f64 {
    m.mem_mut().write_bytes(DATA, &arg.to_le_bytes()).unwrap();
    let mut a = CodeAssembler::new(32).unwrap();
    a.push(dword_ptr(DATA + 4)).unwrap();
    a.push(dword_ptr(DATA)).unwrap();
    a.mov(eax, f).unwrap();
    a.call(eax).unwrap();
    a.add(esp, 8).unwrap();
    a.fstp(qword_ptr(DATA + 8)).unwrap();
    a.ret().unwrap();
    m.mem_mut().write_bytes(CODE, &a.assemble(u64::from(CODE)).unwrap()).unwrap();
    m.call(CODE, &[]).unwrap();
    let mut b = [0u8; 8];
    m.mem().read_bytes(DATA + 8, &mut b).unwrap();
    f64::from_le_bytes(b)
}

#[test]
fn floor_ceil_sqrt_return_in_st0() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine();
    x86_jit::crt::install_fallback_shims(&mut m);
    let floor = m.thunk_for("msvcr71.dll", "floor");
    let ceil = m.thunk_for("msvcr71.dll", "ceil");
    let sqrt = m.thunk_for("msvcr71.dll", "sqrt");
    assert_eq!(call_with_double(&mut m, floor, 2.75), 2.0);
    assert_eq!(call_with_double(&mut m, ceil, 2.25), 3.0);
    assert_eq!(call_with_double(&mut m, sqrt, 2.25), 1.5);
    // Nothing left behind on the CPU's x87 stack or the emulated one.
    assert_eq!(m.cpu().fpu.top, 0);
}

#[test]
fn atof_returns_in_st0() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine();
    let dir = std::env::temp_dir().join(format!("rs3-native-atof-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    win_api::install(&mut m, win_api::ProcessConfig::new(&dir, dir.join("overlay")));
    let atof = m.thunk_for("api-ms-win-crt-convert-l1-1-0.dll", "atof");
    m.mem_mut().write_bytes(DATA + 0x100, b"  -12.5e1xyz\0").unwrap();
    let mut a = CodeAssembler::new(32).unwrap();
    a.push(DATA + 0x100).unwrap();
    a.mov(eax, atof).unwrap();
    a.call(eax).unwrap();
    a.add(esp, 4).unwrap();
    a.fstp(qword_ptr(DATA + 8)).unwrap();
    a.ret().unwrap();
    m.mem_mut().write_bytes(CODE, &a.assemble(u64::from(CODE)).unwrap()).unwrap();
    m.call(CODE, &[]).unwrap();
    let mut b = [0u8; 8];
    m.mem().read_bytes(DATA + 8, &mut b).unwrap();
    assert_eq!(f64::from_le_bytes(b), -125.0);
    let _ = std::fs::remove_dir_all(&dir);
}

const INNER: u32 = CODE + 0x800;

/// Calls guest INNER (which doubles its argument through `floor`) before returning its own float.
fn nested_then_float(m: &mut Machine) -> Result<HostRet, ExecError> {
    let inner = m.call(INNER, &[21])?;
    m.fpu_push(f64::from(inner) + 0.5);
    Ok(HostRet::Ret)
}

#[test]
fn float_return_survives_a_nested_call() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine();
    x86_jit::crt::install_fallback_shims(&mut m);
    let floor = m.thunk_for("msvcr71.dll", "floor");
    let host = m.register_host("test.dll", "nested_then_float", nested_then_float);
    // INNER(n): floor(n + 0.75) stored, then returns 2n in EAX. The inner float return is its own.
    let mut a = CodeAssembler::new(32).unwrap();
    a.fild(dword_ptr(esp + 4)).unwrap();
    a.fadd(qword_ptr(DATA + 0x40)).unwrap();
    a.sub(esp, 8).unwrap();
    a.fstp(qword_ptr(esp)).unwrap();
    a.mov(eax, floor).unwrap();
    a.call(eax).unwrap();
    a.add(esp, 8).unwrap();
    a.fstp(qword_ptr(DATA + 0x48)).unwrap();
    a.mov(eax, dword_ptr(esp + 4)).unwrap();
    a.add(eax, eax).unwrap();
    a.ret().unwrap();
    m.mem_mut().write_bytes(INNER, &a.assemble(u64::from(INNER)).unwrap()).unwrap();
    m.mem_mut().write_bytes(DATA + 0x40, &0.75f64.to_le_bytes()).unwrap();
    // Outer: call the host fn (which runs INNER), then store its float return.
    let mut a = CodeAssembler::new(32).unwrap();
    a.mov(eax, host).unwrap();
    a.call(eax).unwrap();
    a.fstp(qword_ptr(DATA + 8)).unwrap();
    a.ret().unwrap();
    m.mem_mut().write_bytes(CODE, &a.assemble(u64::from(CODE)).unwrap()).unwrap();
    m.call(CODE, &[]).unwrap();
    let rd = |m: &Machine, at| {
        let mut b = [0u8; 8];
        m.mem().read_bytes(at, &mut b).unwrap();
        f64::from_le_bytes(b)
    };
    assert_eq!(rd(&m, DATA + 0x48), 21.0, "the inner float return");
    assert_eq!(rd(&m, DATA + 8), 42.5, "the outer float return");
}

fn nothing(_: &mut Machine) -> Result<HostRet, ExecError> {
    Ok(HostRet::Ret)
}

#[test]
fn x87_stack_at_a_call_is_counted() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine();
    let host = m.register_host("test.dll", "nothing", nothing);
    let mut a = CodeAssembler::new(32).unwrap();
    a.fld1().unwrap();
    a.mov(eax, host).unwrap();
    a.call(eax).unwrap();
    a.fstp(qword_ptr(DATA + 8)).unwrap();
    a.mov(eax, host).unwrap();
    a.call(eax).unwrap();
    a.ret().unwrap();
    m.mem_mut().write_bytes(CODE, &a.assemble(u64::from(CODE)).unwrap()).unwrap();
    m.call(CODE, &[]).unwrap();
    let mut b = [0u8; 8];
    m.mem().read_bytes(DATA + 8, &mut b).unwrap();
    assert_eq!(f64::from_le_bytes(b), 1.0, "the guest's ST(0) survived the crossing");
    assert_eq!(m.native_x87_top_nonzero(), 1, "only the call made with a value on the stack");
}
