//! Native execution: host functions that call back into guest code, nested several levels.
#![cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]

use std::sync::Mutex;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, HostRet, Machine};

const A: u32 = 0x0040_0000;
const B: u32 = 0x0040_1000;
const C: u32 = 0x0040_2000;
const IAT: u32 = 0x0041_0000; // IAT[0] = H1, IAT[1] = H2

static LOCK: Mutex<()> = Mutex::new(());

fn asm_at(at: u32, f: impl FnOnce(&mut CodeAssembler)) -> Vec<u8> {
    let mut a = CodeAssembler::new(32).unwrap();
    f(&mut a);
    a.assemble(u64::from(at)).unwrap()
}

/// `push arg; call [slot]; add esp, 4`, then `extra` on EAX, then `ret`.
fn calls_host(at: u32, slot: u32, arg: u32, extra: impl FnOnce(&mut CodeAssembler)) -> Vec<u8> {
    asm_at(at, |a| {
        a.push(arg).unwrap();
        a.call(dword_ptr(slot)).unwrap();
        a.add(esp, 4).unwrap();
        extra(a);
        a.ret().unwrap();
    })
}

fn machine() -> Machine {
    let mut mem = GuestMemory::new_identity().unwrap();
    mem.map(A, 0x1_0000, Prot::RX).unwrap();
    mem.map(IAT, 0x1000, Prot::RW).unwrap();
    let mut m = Machine::new_native(mem).unwrap();
    let h1 = m.register_host("test.dll", "h1", h1);
    let h2 = m.register_host("test.dll", "h2", h2);
    m.mem_mut().write_u32(IAT, h1).unwrap();
    m.mem_mut().write_u32(IAT + 4, h2).unwrap();
    m
}

/// H1(x): returns B(x) + 1.
fn h1(m: &mut Machine) -> Result<HostRet, ExecError> {
    let x = m.arg(0)?;
    let r = m.call(B, &[x])?;
    m.set_eax(r + 1);
    Ok(HostRet::Ret)
}

/// H2(x): returns C(x) * 3.
fn h2(m: &mut Machine) -> Result<HostRet, ExecError> {
    let x = m.arg(0)?;
    let r = m.call(C, &[x])?;
    m.set_eax(r * 3);
    Ok(HostRet::Ret)
}

#[test]
fn host_fn_calls_back_into_guest() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine();
    let a = calls_host(A, IAT, 5, |_| {});
    // B(x) = 2x.
    let b = asm_at(B, |a| {
        a.mov(eax, dword_ptr(esp + 4)).unwrap();
        a.add(eax, eax).unwrap();
        a.ret().unwrap();
    });
    m.mem_mut().write_bytes(A, &a).unwrap();
    m.mem_mut().write_bytes(B, &b).unwrap();
    assert_eq!(m.call(A, &[]).unwrap(), 11);
    assert_eq!(m.crossings(), 1);
}

#[test]
fn three_levels_deep() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine();
    // A -> H1(4) -> B(x) = H2(x + 10) -> C(x) = x - 1.  H2: (14 - 1) * 3 = 39; H1: 39 + 1 = 40.
    let a = calls_host(A, IAT, 4, |_| {});
    let b = asm_at(B, |a| {
        a.mov(eax, dword_ptr(esp + 4)).unwrap();
        a.add(eax, 10).unwrap();
        a.push(eax).unwrap();
        a.call(dword_ptr(IAT + 4)).unwrap();
        a.add(esp, 4).unwrap();
        a.ret().unwrap();
    });
    let c = asm_at(C, |a| {
        a.mov(eax, dword_ptr(esp + 4)).unwrap();
        a.dec(eax).unwrap();
        a.ret().unwrap();
    });
    m.mem_mut().write_bytes(A, &a).unwrap();
    m.mem_mut().write_bytes(B, &b).unwrap();
    m.mem_mut().write_bytes(C, &c).unwrap();
    assert_eq!(m.call(A, &[]).unwrap(), 40);
    assert_eq!(m.crossings(), 2);
}

#[test]
fn esp_balanced_after_nested_calls() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine();
    let a = calls_host(A, IAT, 1, |_| {});
    let b = asm_at(B, |a| {
        a.mov(eax, dword_ptr(esp + 4)).unwrap();
        a.ret().unwrap();
    });
    m.mem_mut().write_bytes(A, &a).unwrap();
    m.mem_mut().write_bytes(B, &b).unwrap();
    let before = m.cpu().gpr[4];
    for _ in 0..1000 {
        m.call(A, &[]).unwrap();
    }
    assert_eq!(m.cpu().gpr[4], before);
}

#[test]
fn a_missing_function_called_at_any_depth_is_named() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine();
    // A -> H1 -> B -> a function nothing implements: the same error as with the translator.
    let ghost = m.thunk_for("host.dll", "ghost");
    m.mem_mut().write_u32(IAT + 8, ghost).unwrap();
    m.mem_mut().write_bytes(A, &calls_host(A, IAT, 1, |_| {})).unwrap();
    m.mem_mut().write_bytes(B, &calls_host(B, IAT + 8, 2, |_| {})).unwrap();
    assert_eq!(
        m.call(A, &[]),
        Err(ExecError::UnimplementedImport {
            dll: "host.dll".into(),
            name: "ghost".into()
        })
    );
}
