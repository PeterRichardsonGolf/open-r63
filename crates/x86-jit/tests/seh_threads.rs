//! Guest SEH with cooperative threads: each thread's exception dispatches are its own.

use iced_x86::code_asm::*;
use win_api::testing::stdcall;
use x86_jit::Machine;

const CODE: u32 = 0x0040_0000;
const H_MAIN: u32 = 0x0040_1000;
const T_ROUTINE: u32 = 0x0040_2000;
const H_T: u32 = 0x0040_3000;
const DATA: u32 = 0x0041_0000;
const VALUE: u32 = DATA;
const T_HANDLED: u32 = DATA + 0x10;
const CTX_EAX: i32 = 0xB0;

fn place(
    m: &mut Machine,
    at: u32,
    build: impl FnOnce(&mut CodeAssembler) -> Result<(), IcedError>,
) {
    let mut a = CodeAssembler::new(32).unwrap();
    build(&mut a).unwrap();
    let bytes = a.assemble(u64::from(at)).unwrap();
    m.mem_mut().write_bytes(at, &bytes).unwrap();
}

fn push_frame(a: &mut CodeAssembler, handler: u32) -> Result<(), IcedError> {
    a.push(handler)?;
    a.push(dword_ptr(0).fs())?;
    a.mov(dword_ptr(0).fs(), esp)
}

fn pop_frame(a: &mut CodeAssembler) -> Result<(), IcedError> {
    a.mov(eax, dword_ptr(esp))?;
    a.mov(dword_ptr(0).fs(), eax)?;
    a.add(esp, 8)
}

/// Faults with EAX = 0 under one frame; the handler repairs EAX. Returns ECX.
fn faulting_body(a: &mut CodeAssembler, handler: u32) -> Result<(), IcedError> {
    push_frame(a, handler)?;
    a.xor(eax, eax)?;
    a.mov(ecx, dword_ptr(eax))?;
    pop_frame(a)
}

#[test]
fn a_thread_switch_inside_a_handler_keeps_each_threads_dispatch() {
    let root = std::env::temp_dir().join(format!("rs3-seh-threads-{}", std::process::id()));
    let (game, overlay) = (root.join("game"), root.join("overlay"));
    std::fs::create_dir_all(game.join("System")).unwrap();
    std::fs::create_dir_all(&overlay).unwrap();
    let mut mem = guest_mem::GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, guest_mem::Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, guest_mem::Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    win_api::install(&mut m, win_api::ProcessConfig::new(&game, &overlay));
    m.mem_mut().write_u32(VALUE, 0x1234).unwrap();
    let sleep = m.thunk_for("kernel32.dll", "Sleep");

    // Main's handler yields to the other thread before answering its own fault.
    place(&mut m, H_MAIN, |a| {
        a.push(0)?;
        a.mov(eax, sleep)?;
        a.call(eax)?;
        a.mov(edx, dword_ptr(esp + 12))?;
        a.mov(dword_ptr(edx + CTX_EAX), VALUE)?;
        a.xor(eax, eax)?;
        a.ret()
    });
    // The other thread faults and handles its own exception, then finishes.
    place(&mut m, H_T, |a| {
        a.inc(dword_ptr(T_HANDLED))?;
        a.mov(edx, dword_ptr(esp + 12))?;
        a.mov(dword_ptr(edx + CTX_EAX), VALUE)?;
        a.xor(eax, eax)?;
        a.ret()
    });
    place(&mut m, T_ROUTINE, |a| {
        faulting_body(a, H_T)?;
        a.xor(eax, eax)?;
        a.ret_1(4)
    });
    place(&mut m, CODE, |a| {
        faulting_body(a, H_MAIN)?;
        a.mov(eax, ecx)?;
        a.ret()
    });

    let th = stdcall(
        &mut m,
        "kernel32.dll",
        "CreateThread",
        &[0, 0, T_ROUTINE, 0, 0, 0],
    )
    .unwrap();
    assert_eq!(m.call(CODE, &[]), Ok(0x1234));
    assert_eq!(m.mem().read_u32(T_HANDLED).unwrap(), 1);
    assert_eq!(
        stdcall(&mut m, "kernel32.dll", "WaitForSingleObject", &[th, 0]).unwrap(),
        0,
        "the thread finished"
    );
    assert_eq!(m.seh_pending(), 0);
    let _ = std::fs::remove_dir_all(&root);
}
