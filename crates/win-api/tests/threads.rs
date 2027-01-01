//! Cooperative guest threads: switches at Sleep and blocking waits.

mod common;

use win_api::testing::{guest_str, scratch, stdcall};
use x86_jit::Machine;

fn k32(m: &mut Machine, name: &str, args: &[u32]) -> u32 {
    stdcall(m, "kernel32.dll", name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// `DWORD WINAPI routine(int* counter)`: ++*counter; Sleep(0); ++*counter; return 7.
fn routine(m: &mut Machine) -> u32 {
    let sleep = m.thunk_for("kernel32.dll", "Sleep");
    let mut code = vec![0x8B, 0x44, 0x24, 0x04, 0xFF, 0x00, 0x6A, 0x00, 0xB8];
    code.extend(sleep.to_le_bytes());
    code.extend([0xFF, 0xD0, 0x8B, 0x44, 0x24, 0x04, 0xFF, 0x00]);
    code.extend([0xB8, 7, 0, 0, 0, 0xC2, 0x04, 0x00]);
    scratch(m, &code)
}

#[test]
fn threads_run_when_the_creator_blocks() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let start = routine(&mut m);
    let counter = scratch(&mut m, &[0u8; 4]);
    let tid = scratch(&mut m, &[0u8; 4]);
    let main_tid = k32(&mut m, "GetCurrentThreadId", &[]);
    let th = k32(&mut m, "CreateThread", &[0, 0, start, counter, 0, tid]);
    assert_ne!(th, 0);
    assert_ne!(m.mem().read_u32(tid).unwrap(), main_tid);
    assert_eq!(m.mem().read_u32(counter).unwrap(), 0, "not started yet");

    k32(&mut m, "Sleep", &[0]);
    assert_eq!(
        m.mem().read_u32(counter).unwrap(),
        1,
        "ran until its own Sleep"
    );
    let code = scratch(&mut m, &[0u8; 4]);
    k32(&mut m, "GetExitCodeThread", &[th, code]);
    assert_eq!(m.mem().read_u32(code).unwrap(), 259, "STILL_ACTIVE");
    assert_eq!(
        k32(&mut m, "WaitForSingleObject", &[th, 0]),
        0x102,
        "WAIT_TIMEOUT"
    );

    assert_eq!(k32(&mut m, "WaitForSingleObject", &[th, 0xFFFF_FFFF]), 0);
    assert_eq!(m.mem().read_u32(counter).unwrap(), 2, "finished");
    k32(&mut m, "GetExitCodeThread", &[th, code]);
    assert_eq!(m.mem().read_u32(code).unwrap(), 7);
    assert_eq!(
        k32(&mut m, "GetCurrentThreadId", &[]),
        main_tid,
        "back on the main thread"
    );
    assert_eq!(k32(&mut m, "CloseHandle", &[th]), 1);
}

#[test]
fn suspended_threads_wait_for_resume() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let start = routine(&mut m);
    let counter = scratch(&mut m, &[0u8; 4]);
    let th = k32(&mut m, "CreateThread", &[0, 0, start, counter, 4, 0]);
    k32(&mut m, "Sleep", &[0]);
    assert_eq!(m.mem().read_u32(counter).unwrap(), 0, "CREATE_SUSPENDED");
    assert_eq!(k32(&mut m, "ResumeThread", &[th]), 1);
    assert_eq!(k32(&mut m, "WaitForSingleObject", &[th, 0xFFFF_FFFF]), 0);
    assert_eq!(m.mem().read_u32(counter).unwrap(), 2);
}

/// `DWORD WINAPI routine(int* counter)`: ++*counter; `FreeLibraryAndExitThread(module, 7)`; ++*counter.
fn exiting_routine(m: &mut Machine, module: u32) -> u32 {
    let exit = m.thunk_for("kernel32.dll", "FreeLibraryAndExitThread");
    let bump = [0x8B, 0x44, 0x24, 0x04, 0xFF, 0x00]; // mov eax, [esp+4]; inc dword [eax]
    let mut code = bump.to_vec();
    code.extend([0x6A, 0x07, 0x68]); // push 7; push module
    code.extend(module.to_le_bytes());
    code.push(0xB8);
    code.extend(exit.to_le_bytes()); // mov eax, exit
    code.extend([0xFF, 0xD0]); // call eax
    code.extend(bump);
    code.extend([0xC2, 0x04, 0x00]); // ret 4
    scratch(m, &code)
}

/// A mod DLL that opens a sound device on a thread of its own ends it with this call, and waits for the thread later,
/// also a second time.
#[test]
fn free_library_and_exit_thread_ends_the_thread_and_keeps_the_module() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let dll = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../x86-jit/tests/fixtures/link/b.dll");
    std::fs::create_dir_all(d.overlay.join("system")).unwrap();
    std::fs::copy(dll, d.overlay.join("system/b.dll")).unwrap();
    let name = guest_str(&mut m, "b.dll");
    let module = k32(&mut m, "LoadLibraryA", &[name]);
    assert_ne!(module, 0);
    let start = exiting_routine(&mut m, module);
    let counter = scratch(&mut m, &[0u8; 4]);
    let th = k32(&mut m, "CreateThread", &[0, 0, start, counter, 0, 0]);
    assert_ne!(th, 0);
    for _ in 0..2 {
        assert_eq!(k32(&mut m, "WaitForSingleObject", &[th, 0xFFFF_FFFF]), 0);
    }
    assert_eq!(m.mem().read_u32(counter).unwrap(), 1, "nothing runs after the call");
    let code = scratch(&mut m, &[0u8; 4]);
    k32(&mut m, "GetExitCodeThread", &[th, code]);
    assert_eq!(m.mem().read_u32(code).unwrap(), 7);
    assert_eq!(k32(&mut m, "GetModuleHandleA", &[name]), module, "the module stays loaded");
    assert_eq!(k32(&mut m, "CloseHandle", &[th]), 1);
}

/// `DWORD WINAPI routine(int* counter)`: Enter(cs); ++*counter; Leave(cs); return 0.
fn locking_routine(m: &mut Machine, cs: u32) -> u32 {
    let enter = m.thunk_for("kernel32.dll", "EnterCriticalSection");
    let leave = m.thunk_for("kernel32.dll", "LeaveCriticalSection");
    let mut code = vec![0x68];
    code.extend(cs.to_le_bytes()); // push cs
    code.push(0xB8);
    code.extend(enter.to_le_bytes()); // mov eax, enter
    code.extend([0xFF, 0xD0, 0x8B, 0x44, 0x24, 0x04, 0xFF, 0x00]); // call eax; ++*counter
    code.push(0x68);
    code.extend(cs.to_le_bytes());
    code.push(0xB8);
    code.extend(leave.to_le_bytes());
    code.extend([0xFF, 0xD0, 0x31, 0xC0, 0xC2, 0x04, 0x00]); // call eax; xor eax,eax; ret 4
    scratch(m, &code)
}

#[test]
fn critical_sections_exclude_other_threads() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let cs = scratch(&mut m, &[0u8; 24]);
    let counter = scratch(&mut m, &[0u8; 4]);
    k32(&mut m, "InitializeCriticalSection", &[cs]);
    k32(&mut m, "EnterCriticalSection", &[cs]);
    let start = locking_routine(&mut m, cs);
    let th = k32(&mut m, "CreateThread", &[0, 0, start, counter, 0, 0]);
    k32(&mut m, "Sleep", &[0]);
    assert_eq!(
        m.mem().read_u32(counter).unwrap(),
        0,
        "the thread waits for the lock"
    );
    let tid = k32(&mut m, "GetCurrentThreadId", &[]);
    assert_eq!(
        m.mem().read_u32(cs + 12).unwrap(),
        tid,
        "OwningThread is the holder"
    );
    k32(&mut m, "LeaveCriticalSection", &[cs]);
    assert_eq!(k32(&mut m, "WaitForSingleObject", &[th, 0xFFFF_FFFF]), 0);
    assert_eq!(m.mem().read_u32(counter).unwrap(), 1);
    assert_eq!(m.mem().read_u32(cs + 8).unwrap(), 0, "released");
}

#[test]
fn try_enter_fails_while_another_thread_holds_the_lock() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let cs = scratch(&mut m, &[0u8; 24]);
    k32(&mut m, "InitializeCriticalSection", &[cs]);
    // Pretend another thread owns it.
    m.mem_mut().write_u32(cs + 8, 1).unwrap();
    m.mem_mut().write_u32(cs + 12, 0x4321).unwrap();
    assert_eq!(k32(&mut m, "TryEnterCriticalSection", &[cs]), 0);
    m.mem_mut().write_u32(cs + 8, 0).unwrap();
    m.mem_mut().write_u32(cs + 12, 0).unwrap();
    assert_eq!(k32(&mut m, "TryEnterCriticalSection", &[cs]), 1);
}

/// `DWORD WINAPI pump(void*)`: `while (GetMessageA(&msg, 0, 0, 0)) {}` then return 7.
fn message_loop(m: &mut Machine) -> u32 {
    let get = m.thunk_for("user32.dll", "GetMessageA");
    let mut code = vec![0x83, 0xEC, 0x1C]; // sub esp, 28
    code.extend([
        0x6A, 0x00, 0x6A, 0x00, 0x6A, 0x00, 0x8D, 0x44, 0x24, 0x0C, 0x50, 0xB8,
    ]);
    code.extend(get.to_le_bytes());
    code.extend([0xFF, 0xD0, 0x85, 0xC0, 0x75, 0xEA]); // call eax; test eax,eax; jnz loop
    code.extend([0x83, 0xC4, 0x1C, 0xB8, 7, 0, 0, 0, 0xC2, 0x04, 0x00]);
    scratch(m, &code)
}

#[test]
fn a_thread_message_loop_ends_on_a_posted_quit() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    win_api::install_window(
        &mut m,
        Box::new(win_api::window::HeadlessBackend::new(640, 480)),
    );
    let start = message_loop(&mut m);
    let tidp = scratch(&mut m, &[0u8; 4]);
    let th = k32(&mut m, "CreateThread", &[0, 0, start, 0, 0, tidp]);
    let tid = m.mem().read_u32(tidp).unwrap();
    k32(&mut m, "Sleep", &[0]); // it starts and waits in GetMessage
    let post = |m: &mut Machine, msg| {
        stdcall(m, "user32.dll", "PostThreadMessageA", &[tid, msg, 0, 0]).unwrap()
    };
    assert_eq!(post(&mut m, 0x400), 1, "WM_USER");
    assert_eq!(post(&mut m, 0x12), 1, "WM_QUIT");
    assert_eq!(
        k32(&mut m, "WaitForSingleObject", &[th, 0xFFFF_FFFF]),
        0,
        "the loop ended"
    );
    let code = scratch(&mut m, &[0u8; 4]);
    k32(&mut m, "GetExitCodeThread", &[th, code]);
    assert_eq!(m.mem().read_u32(code).unwrap(), 7);
}

/// `DWORD WINAPI f(u32* data)`: stmxcsr [data+4]; ldmxcsr [data]; Sleep(0); return 7.
fn mxcsr_routine(m: &mut Machine) -> u32 {
    let sleep = m.thunk_for("kernel32.dll", "Sleep");
    let mut code = vec![0x8B, 0x44, 0x24, 0x04]; // mov eax, [esp+4]
    code.extend([0x0F, 0xAE, 0x58, 0x04]); // stmxcsr [eax+4]
    code.extend([0x0F, 0xAE, 0x10]); // ldmxcsr [eax]
    code.extend([0x6A, 0x00, 0xB8]);
    code.extend(sleep.to_le_bytes());
    code.extend([0xFF, 0xD0, 0xB8, 7, 0, 0, 0, 0xC2, 0x04, 0x00]);
    scratch(m, &code)
}

#[test]
fn mxcsr_is_per_thread() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    m.cpu_mut().mxcsr = 0x3F80; // the creator rounds down
    let start = mxcsr_routine(&mut m);
    let data = scratch(&mut m, &[0x80, 0x7F, 0, 0, 0, 0, 0, 0]); // the thread sets 0x7F80
    let th = k32(&mut m, "CreateThread", &[0, 0, start, data, 0, 0]);
    k32(&mut m, "Sleep", &[0]); // it runs to its own Sleep
    assert_eq!(
        m.mem().read_u32(data + 4).unwrap(),
        0x1F80,
        "a new thread starts at the default"
    );
    assert_eq!(
        m.cpu().mxcsr,
        0x3F80,
        "the other thread's ldmxcsr did not leak"
    );
    k32(&mut m, "WaitForSingleObject", &[th, 0xFFFF_FFFF]);
    assert_eq!(m.cpu().mxcsr, 0x3F80);
}
