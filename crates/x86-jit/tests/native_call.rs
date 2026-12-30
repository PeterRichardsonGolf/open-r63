//! Native execution core: guest code entered in 32-bit compatibility mode, crossing out to host
//! functions through the thunk stubs and back. Guest code is assembled here (no game bytes).
#![cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]

use std::sync::Mutex;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, ExecMode, HostRet, Machine};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;

/// One identity reservation per process: the tests take turns.
static LOCK: Mutex<()> = Mutex::new(());

fn machine(code: &[u8]) -> Machine {
    let mut mem = GuestMemory::new_identity().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    mem.write_bytes(CODE, code).unwrap();
    let m = Machine::new_native(mem).unwrap();
    assert_eq!(m.exec_mode(), ExecMode::Native);
    m
}

fn asm(f: impl FnOnce(&mut CodeAssembler)) -> Vec<u8> {
    let mut a = CodeAssembler::new(32).unwrap();
    f(&mut a);
    a.assemble(u64::from(CODE)).unwrap()
}

fn times_six(m: &mut Machine) -> Result<HostRet, ExecError> {
    let v = m.arg(0)?;
    m.set_eax(v * 6);
    Ok(HostRet::Ret)
}

fn times_six_stdcall(m: &mut Machine) -> Result<HostRet, ExecError> {
    let v = m.arg(0)?;
    m.set_eax(v * 6);
    Ok(HostRet::RetN(4))
}

#[test]
fn guest_function_returns_value() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let code = asm(|a| {
        a.mov(eax, dword_ptr(esp + 4)).unwrap();
        a.add(eax, dword_ptr(esp + 8)).unwrap();
        a.ret().unwrap();
    });
    let mut m = machine(&code);
    assert_eq!(m.call(CODE, &[2, 40]).unwrap(), 42);
    assert_eq!(m.crossings(), 0);
}

#[test]
fn guest_calls_cdecl_host_fn() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine(&[]);
    let host = m.register_host("test.dll", "times_six", times_six);
    let code = asm(|a| {
        a.push(7).unwrap();
        a.mov(eax, host).unwrap();
        a.call(eax).unwrap();
        a.add(esp, 4).unwrap();
        a.ret().unwrap();
    });
    m.mem_mut().write_bytes(CODE, &code).unwrap();
    let esp_before = m.cpu().gpr[4];
    assert_eq!(m.call(CODE, &[]).unwrap(), 42);
    assert_eq!(m.crossings(), 1);
    assert_eq!(m.cpu().gpr[4], esp_before, "ESP restored after the call");
}

#[test]
fn guest_calls_stdcall_host_fn() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine(&[]);
    let host = m.register_host("test.dll", "times_six_stdcall", times_six_stdcall);
    let code = asm(|a| {
        a.mov(esi, esp).unwrap();
        a.push(7).unwrap();
        a.mov(eax, host).unwrap();
        a.call(eax).unwrap();
        // The host popped its argument: ESP is back where it was before the push.
        a.sub(esi, esp).unwrap();
        a.add(eax, esi).unwrap();
        a.ret().unwrap();
    });
    m.mem_mut().write_bytes(CODE, &code).unwrap();
    assert_eq!(m.call(CODE, &[]).unwrap(), 42);
}

#[test]
fn callee_saved_registers_survive_a_crossing() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine(&[]);
    let host = m.register_host("test.dll", "times_six", times_six);
    let code = asm(|a| {
        a.push(ebx).unwrap();
        a.push(esi).unwrap();
        a.push(edi).unwrap();
        a.push(ebp).unwrap();
        a.mov(ebx, 0x1111_1111u32).unwrap();
        a.mov(esi, 0x2222_2222u32).unwrap();
        a.mov(edi, 0x3333_3333u32).unwrap();
        a.mov(ebp, 0x4444_4444u32).unwrap();
        a.push(1).unwrap();
        a.mov(eax, host).unwrap();
        a.call(eax).unwrap();
        a.add(esp, 4).unwrap();
        a.mov(dword_ptr(DATA), ebx).unwrap();
        a.mov(dword_ptr(DATA + 4), esi).unwrap();
        a.mov(dword_ptr(DATA + 8), edi).unwrap();
        a.mov(dword_ptr(DATA + 12), ebp).unwrap();
        a.pop(ebp).unwrap();
        a.pop(edi).unwrap();
        a.pop(esi).unwrap();
        a.pop(ebx).unwrap();
        a.ret().unwrap();
    });
    m.mem_mut().write_bytes(CODE, &code).unwrap();
    m.call(CODE, &[]).unwrap();
    let r = |o| m.mem().read_u32(DATA + o).unwrap();
    assert_eq!(
        [r(0), r(4), r(8), r(12)],
        [0x1111_1111, 0x2222_2222, 0x3333_3333, 0x4444_4444]
    );
}

/// The x87 control word and MXCSR of the host code running now.
fn fp_state() -> (u32, u32) {
    let mut cw: u16 = 0;
    let mut mxcsr: u32 = 0;
    // SAFETY: stores the x87 control word and MXCSR to locals.
    unsafe {
        std::arch::asm!("fnstcw [{0}]", "stmxcsr [{1}]", in(reg) &mut cw, in(reg) &mut mxcsr);
    }
    (u32::from(cw), mxcsr)
}

fn host_fp_state(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (cw, mxcsr) = fp_state();
    m.mem_mut().write_u32(DATA + 0x20, cw)?;
    m.mem_mut().write_u32(DATA + 0x24, mxcsr)?;
    Ok(HostRet::Ret)
}

#[test]
fn host_fn_sees_host_fp_state() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // Which control word a program starts with is the system's choice.
    let (own_cw, own_mxcsr) = fp_state();
    assert_ne!(own_cw, 0x007F, "the guest's word must differ, or this test says nothing");
    let mut m = machine(&[]);
    let host = m.register_host("test.dll", "host_fp_state", host_fp_state);
    let code = asm(|a| {
        a.mov(word_ptr(DATA + 0x30), 0x007F).unwrap();
        a.fldcw(word_ptr(DATA + 0x30)).unwrap();
        a.mov(eax, host).unwrap();
        a.call(eax).unwrap();
        a.fnstcw(word_ptr(DATA + 0x34)).unwrap();
        a.ret().unwrap();
    });
    m.mem_mut().write_bytes(CODE, &code).unwrap();
    m.call(CODE, &[]).unwrap();
    let r = |o| m.mem().read_u32(DATA + o).unwrap();
    assert_eq!(r(0x20), own_cw, "the host sees its own x87 control word");
    assert_eq!(r(0x24), own_mxcsr, "the host sees its own MXCSR");
    assert_eq!(
        r(0x34) & 0xFFFF,
        0x007F,
        "the guest gets its control word back"
    );
}

#[test]
fn thiscall_member_returns() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let code = asm(|a| {
        a.mov(eax, ecx).unwrap();
        a.add(eax, dword_ptr(esp + 4)).unwrap();
        a.ret_1(4).unwrap();
    });
    let mut m = machine(&code);
    assert_eq!(m.call_this(CODE, 0x1234, &[1]).unwrap(), 0x1235);
}

/// The game's exe is not marked NX-compatible, so Windows (DEP opt-in) runs code from any
/// readable page: heap and `VirtualAlloc` memory mapped read/write included.
#[test]
fn code_in_a_read_write_page_runs() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine(&[]);
    let code = {
        let mut a = CodeAssembler::new(32).unwrap();
        a.mov(eax, 42).unwrap();
        a.ret().unwrap();
        a.assemble(u64::from(DATA)).unwrap()
    };
    m.mem_mut().write_bytes(DATA, &code).unwrap();
    assert_eq!(m.call(DATA, &[]), Ok(42));
}

/// RFLAGS of the host code running now.
fn host_rflags() -> u64 {
    let f: u64;
    // SAFETY: reads RFLAGS through the stack.
    unsafe { std::arch::asm!("pushfq", "pop {}", out(reg) f) };
    f
}

fn host_flags(m: &mut Machine) -> Result<HostRet, ExecError> {
    m.mem_mut().write_u32(DATA + 0x40, host_rflags() as u32)?;
    Ok(HostRet::Ret)
}

/// The guest's direction flag (and any other non-arithmetic flag) never reaches host code: Rust
/// assumes DF clear for every `rep movs` it emits.
#[test]
fn host_fn_runs_with_clear_direction_flag() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine(&[]);
    let host = m.register_host("test.dll", "host_flags", host_flags);
    let code = asm(|a| {
        a.std().unwrap();
        a.mov(eax, host).unwrap();
        a.call(eax).unwrap();
        a.cld().unwrap();
        a.ret().unwrap();
    });
    m.mem_mut().write_bytes(CODE, &code).unwrap();
    m.call(CODE, &[]).unwrap();
    let f = m.mem().read_u32(DATA + 0x40).unwrap();
    assert_eq!(f & 0x400, 0, "DF clear in the host fn: {f:#x}");
}
