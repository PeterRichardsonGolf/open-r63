//! What a mod's DLL meets when it is loaded: functions nobody implements, functions newer than the
//! Windows version it is told about, and static thread-local storage.

mod common;

use common::{PE_CODE, PE_IAT, PE_TLS_INDEX};
use win_api::testing::{guest_str, stdcall};
use x86_jit::Machine;

fn k32(m: &mut Machine, name: &str, args: &[u32]) -> u32 {
    stdcall(m, "kernel32.dll", name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// `call [PE_IAT]; ret`
fn call_import() -> Vec<u8> {
    let mut code = vec![0xFF, 0x15];
    code.extend(PE_IAT.to_le_bytes());
    code.push(0xC3);
    code
}

/// A pack update that imports a function we lack still loads and runs; only the call stops, with the
/// function's name.
#[test]
fn a_missing_function_loads_and_is_named_when_called() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    // The first function is `mov eax, 42; ret`, the second one calls the import.
    let mut code = vec![0xB8, 42, 0, 0, 0, 0xC3];
    code.extend(call_import());
    let dll = common::tiny_dll(&code, ("KERNEL32.dll", "BrandNewFunction"), None);
    assert_ne!(common::load_dll(&mut m, &d, &dll), 0, "it loads");
    assert!(
        m.unresolved_imports()
            .iter()
            .any(|u| u.name == "BrandNewFunction")
    );
    assert_eq!(m.call(PE_CODE, &[]).unwrap(), 42, "its other code runs");
    let e = m.call(PE_CODE + 6, &[]).unwrap_err().to_string();
    assert!(e.contains("kernel32.dll!BrandNewFunction"), "{e}");
}

/// The guest is told it runs on Windows XP. The game's C runtime looks some later functions up by
/// name and changes its ways when it finds them, so only an import reaches those.
#[test]
fn functions_newer_than_xp_are_import_only() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let dll = common::tiny_dll(&call_import(), ("KERNEL32.dll", "FlsAlloc"), None);
    assert_ne!(common::load_dll(&mut m, &d, &dll), 0);
    assert!(m.unresolved_imports().is_empty(), "the import is bound");
    let name = guest_str(&mut m, "kernel32.dll");
    let kernel = k32(&mut m, "GetModuleHandleA", &[name]);
    for (name, found) in [
        ("FlsAlloc", false),
        ("AcquireSRWLockExclusive", false),
        ("TlsAlloc", true),
    ] {
        let at = guest_str(&mut m, name);
        assert_eq!(
            k32(&mut m, "GetProcAddress", &[kernel, at]) != 0,
            found,
            "{name}"
        );
    }
}

/// `++` of the module's first thread-local dword, returned: the way a compiler reads one.
fn bump_tls(pops: u8) -> Vec<u8> {
    let mut code = vec![0x64, 0xA1, 0x2C, 0, 0, 0, 0x8B, 0x0D]; // mov eax, fs:[2Ch]; mov ecx, [index]
    code.extend(PE_TLS_INDEX.to_le_bytes());
    // mov eax, [eax+ecx*4]; mov ecx, [eax+4]; inc [eax]; mov eax, [eax]; add eax, ecx; ret pops
    code.extend([
        0x8B, 0x04, 0x88, 0x8B, 0x48, 0x04, 0xFF, 0x00, 0x8B, 0x00, 0x01, 0xC8, 0xC2, pops, 0,
    ]);
    code
}

#[test]
fn every_thread_has_its_copy_of_static_tls() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let mut code = bump_tls(0);
    let thread_code = PE_CODE + code.len() as u32;
    code.extend(bump_tls(4));
    // This thread exists before the module is loaded.
    let early = k32(&mut m, "CreateThread", &[0, 0, thread_code, 0, 4, 0]);
    let dll = common::tiny_dll(
        &code,
        ("KERNEL32.dll", "Sleep"),
        Some(&100u32.to_le_bytes()),
    );
    assert_ne!(common::load_dll(&mut m, &d, &dll), 0);
    assert_ne!(
        m.mem().read_u32(PE_TLS_INDEX).unwrap(),
        0xDEAD_BEEF,
        "the index is set"
    );
    assert_eq!(
        m.call(PE_CODE, &[]).unwrap(),
        101,
        "the template's value, plus zeros after it"
    );
    assert_eq!(m.call(PE_CODE, &[]).unwrap(), 102);
    let late = k32(&mut m, "CreateThread", &[0, 0, thread_code, 0, 0, 0]);
    k32(&mut m, "ResumeThread", &[early]);
    let exit = win_api::testing::scratch(&mut m, &[0u8; 4]);
    for h in [early, late] {
        assert_eq!(k32(&mut m, "WaitForSingleObject", &[h, 0xFFFF_FFFF]), 0);
        k32(&mut m, "GetExitCodeThread", &[h, exit]);
        assert_eq!(m.mem().read_u32(exit).unwrap(), 101, "a fresh copy");
    }
    assert_eq!(
        m.call(PE_CODE, &[]).unwrap(),
        103,
        "the threads did not touch the main thread's"
    );
}

/// A thread that has ended needs no copy. It has no context either, and must not be taken for the
/// running thread, which would get a second copy in place of its first.
#[test]
fn an_ended_thread_gets_no_static_tls() {
    let block_after_table = |ended: bool| {
        let d = common::dirs();
        let mut m = common::machine(&d);
        let start = common::routine(&mut m, &[], 0, 4);
        let suspended = if ended { 0 } else { 4 };
        let h = k32(&mut m, "CreateThread", &[0, 0, start, 0, suspended, 0]);
        if ended {
            assert_eq!(k32(&mut m, "WaitForSingleObject", &[h, 0xFFFF_FFFF]), 0);
        }
        let dll = common::tiny_dll(&bump_tls(0), ("KERNEL32.dll", "Sleep"), Some(&[1; 4]));
        assert_ne!(common::load_dll(&mut m, &d, &dll), 0);
        let table = m.mem().read_u32(m.cpu().fs_base + 0x2C).unwrap();
        let index = m.mem().read_u32(PE_TLS_INDEX).unwrap();
        m.mem().read_u32(table + 4 * index).unwrap() - table
    };
    assert_eq!(
        block_after_table(true),
        block_after_table(false),
        "the running thread's first copy is the one made right after its table"
    );
}
