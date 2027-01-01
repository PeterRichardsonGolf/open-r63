//! kernel32 process, module, synchronisation and console functions.

mod common;

use std::collections::HashMap;

use win_api::testing::{guest_str, guest_wstr, scratch, stdcall};
use win_api::{ProcessConfig, last_error};
use x86_jit::{ExecError, Machine};

fn k32(m: &mut Machine, name: &str, args: &[u32]) -> u32 {
    stdcall(m, "kernel32.dll", name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn cstr_at(m: &Machine, at: u32) -> String {
    let mut s = String::new();
    for i in 0.. {
        match m.mem().read_u8(at + i).unwrap() {
            0 => break,
            b => s.push(char::from(b)),
        }
    }
    s
}

fn machine_with(d: &common::Dirs, args: &[&str], env: &[(&str, &str)]) -> Machine {
    let mut m = Machine::new(guest_mem::GuestMemory::new().unwrap()).unwrap();
    let mut cfg = ProcessConfig::new(&d.game, &d.overlay);
    cfg.args = args.iter().map(|s| s.to_string()).collect();
    cfg.env = env
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    win_api::install(&mut m, cfg);
    m
}

#[test]
fn version_is_windows_xp_sp2() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    assert_eq!(k32(&mut m, "GetVersion", &[]), 0x0A28_0105);
    let mut info = vec![0u8; 156];
    info[..4].copy_from_slice(&156u32.to_le_bytes());
    let p = scratch(&mut m, &info);
    assert_eq!(k32(&mut m, "GetVersionExA", &[p]), 1);
    let r = |o| m.mem().read_u32(p + o).unwrap();
    assert_eq!((r(4), r(8), r(12), r(16)), (5, 1, 2600, 2));
    assert_eq!(cstr_at(&m, p + 20), "Service Pack 2");
    assert_eq!(m.mem().read_u16(p + 148).unwrap(), 2, "wServicePackMajor");

    let mut w = vec![0u8; 276];
    w[..4].copy_from_slice(&276u32.to_le_bytes());
    let p = scratch(&mut m, &w);
    assert_eq!(k32(&mut m, "GetVersionExW", &[p]), 1);
    assert_eq!(m.mem().read_u16(p + 20).unwrap(), u16::from(b'S'));
    let bad = scratch(&mut m, &[10, 0, 0, 0]);
    assert_eq!(k32(&mut m, "GetVersionExA", &[bad]), 0);
}

#[test]
fn command_line_and_environment() {
    let d = common::dirs();
    let mut m = machine_with(
        &d,
        &["help", "two words"],
        &[("RS3", "1"), ("PATH", r"C:\x")],
    );
    let a = k32(&mut m, "GetCommandLineA", &[]);
    assert_eq!(cstr_at(&m, a), r#"C:\RS3\System\UCC.exe help "two words""#);
    assert_eq!(
        k32(&mut m, "GetCommandLineA", &[]),
        a,
        "same buffer every call"
    );
    let w = k32(&mut m, "GetCommandLineW", &[]);
    assert_eq!(m.mem().read_u16(w).unwrap(), u16::from(b'C'));

    let env = k32(&mut m, "GetEnvironmentStrings", &[]);
    let mut b = vec![0u8; 17];
    m.mem().read_bytes(env, &mut b).unwrap();
    assert_eq!(&b, b"RS3=1\0PATH=C:\\x\0\0");
    assert_eq!(k32(&mut m, "FreeEnvironmentStringsA", &[env]), 1);
    let envw = k32(&mut m, "GetEnvironmentStringsW", &[]);
    assert_eq!(m.mem().read_u16(envw).unwrap(), u16::from(b'R'));
    assert_eq!(k32(&mut m, "FreeEnvironmentStringsW", &[envw]), 1);

    let name = guest_str(&mut m, "PATH");
    let buf = scratch(&mut m, &[0u8; 16]);
    assert_eq!(k32(&mut m, "GetEnvironmentVariableA", &[name, buf, 16]), 4);
    assert_eq!(cstr_at(&m, buf), r"C:\x");
    assert_eq!(
        k32(&mut m, "GetEnvironmentVariableA", &[name, buf, 2]),
        5,
        "size needed"
    );
    let missing = guest_str(&mut m, "NOPE");
    assert_eq!(
        k32(&mut m, "GetEnvironmentVariableA", &[missing, buf, 16]),
        0
    );
    assert_eq!(last_error(&m), 203);
    let val = guest_str(&mut m, "v");
    assert_eq!(k32(&mut m, "SetEnvironmentVariableA", &[missing, val]), 1);
    assert_eq!(
        k32(&mut m, "GetEnvironmentVariableA", &[missing, buf, 16]),
        1
    );
}

#[test]
fn startup_info_system_info_and_ids() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let si = scratch(&mut m, &[0xEEu8; 68]);
    k32(&mut m, "GetStartupInfoA", &[si]);
    assert_eq!(m.mem().read_u32(si).unwrap(), 68);
    assert_eq!(m.mem().read_u32(si + 44).unwrap(), 0, "dwFlags");
    assert_eq!(m.mem().read_u32(si + 52).unwrap(), 0, "lpReserved2");

    let sys = scratch(&mut m, &[0u8; 36]);
    k32(&mut m, "GetSystemInfo", &[sys]);
    assert_eq!(m.mem().read_u32(sys + 4).unwrap(), 4096);
    assert_eq!(m.mem().read_u32(sys + 20).unwrap(), 1, "one processor");
    assert_eq!(m.mem().read_u32(sys + 28).unwrap(), 65536);

    assert_eq!(k32(&mut m, "GetCurrentProcess", &[]), 0xFFFF_FFFF);
    assert_eq!(k32(&mut m, "GetCurrentThread", &[]), 0xFFFF_FFFE);
    assert_ne!(k32(&mut m, "GetCurrentProcessId", &[]), 0);
    assert_ne!(k32(&mut m, "GetCurrentThreadId", &[]), 0);
    assert_eq!(k32(&mut m, "SetUnhandledExceptionFilter", &[0x1234]), 0);
    assert_eq!(
        k32(&mut m, "SetUnhandledExceptionFilter", &[0x5678]),
        0x1234
    );
    assert_eq!(k32(&mut m, "SetErrorMode", &[1]), 0);
    assert_eq!(k32(&mut m, "SetErrorMode", &[0]), 1);
    assert_eq!(k32(&mut m, "IsProcessorFeaturePresent", &[6]), 1, "SSE");
    assert_eq!(
        k32(&mut m, "IsProcessorFeaturePresent", &[10]),
        0,
        "no SSE2"
    );
    // Threads themselves are covered in tests/threads.rs.
    let th = k32(&mut m, "CreateThread", &[0, 0, 0x1000, 0, 4, 0]);
    assert_eq!(k32(&mut m, "SetThreadPriority", &[th, 1]), 1);
    assert_eq!(k32(&mut m, "CloseHandle", &[th]), 1);
}

#[test]
fn exit_process_ends_the_run() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    assert_eq!(
        stdcall(&mut m, "kernel32.dll", "ExitProcess", &[3]),
        Err(ExecError::Exit(3))
    );
}

fn fixture(name: &str) -> Vec<u8> {
    let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../x86-jit/tests/fixtures/link")
        .join(name);
    std::fs::read(p).unwrap()
}

#[test]
fn modules_translated_and_hosted() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let mut src: HashMap<String, Vec<u8>> = HashMap::new();
    src.insert("a.dll".into(), fixture("a.dll"));
    src.insert("b.dll".into(), fixture("b.dll"));
    m.set_module_source(Box::new(src));
    m.register_host("host.dll", "hostfn", |m| {
        m.set_eax(0);
        Ok(x86_jit::HostRet::Ret)
    });

    let name = guest_str(&mut m, r"C:\RS3\System\A.DLL");
    let a = k32(&mut m, "LoadLibraryA", &[name]);
    assert_eq!(Some(a), m.module_handle(Some("a.dll")));
    let wname = guest_wstr(&mut m, "b");
    assert_eq!(
        k32(&mut m, "GetModuleHandleW", &[wname]),
        m.module_handle(Some("b.dll")).unwrap()
    );
    let f = guest_str(&mut m, "add_mul");
    assert_eq!(
        k32(&mut m, "GetProcAddress", &[a, f]),
        m.get_proc_address(a, "add_mul").unwrap()
    );
    let buf = scratch(&mut m, &[0u8; 260]);
    assert_eq!(k32(&mut m, "GetModuleFileNameA", &[a, buf, 260]), 19);
    assert_eq!(cstr_at(&m, buf), r"C:\RS3\System\a.dll");
    assert_eq!(k32(&mut m, "FreeLibrary", &[a]), 1);

    let k = guest_str(&mut m, "KERNEL32");
    let kh = k32(&mut m, "GetModuleHandleA", &[k]);
    assert_eq!(kh, 0x7C80_0000);
    let gv = guest_str(&mut m, "GetVersion");
    assert_eq!(
        k32(&mut m, "GetProcAddress", &[kh, gv]),
        m.host_thunk("kernel32.dll", "GetVersion").unwrap()
    );
    // TEB-only functions are guest code, and GetProcAddress hands out that code.
    let tg = guest_str(&mut m, "TlsGetValue");
    let stub = m.guest_stub("kernel32.dll", "TlsGetValue").expect("a guest stub");
    assert_eq!(k32(&mut m, "GetProcAddress", &[kh, tg]), stub);
    let nope = guest_str(&mut m, "NoSuchFunction");
    assert_eq!(k32(&mut m, "GetProcAddress", &[kh, nope]), 0);
    assert_eq!(last_error(&m), 127);
    let user = guest_str(&mut m, "user32.dll");
    assert_ne!(
        k32(&mut m, "LoadLibraryA", &[user]),
        0,
        "hosted DLLs load as pseudo-modules"
    );
    let missing = guest_str(&mut m, "missing.dll");
    assert_eq!(k32(&mut m, "LoadLibraryA", &[missing]), 0);
    assert_eq!(last_error(&m), 126);
}

#[test]
fn tls_and_critical_sections() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let i = k32(&mut m, "TlsAlloc", &[]);
    let j = k32(&mut m, "TlsAlloc", &[]);
    assert_ne!(i, j);
    assert_eq!(k32(&mut m, "TlsSetValue", &[j, 42]), 1);
    k32(&mut m, "SetLastError", &[5]);
    assert_eq!(k32(&mut m, "TlsGetValue", &[j]), 42);
    assert_eq!(last_error(&m), 0, "TlsGetValue clears the last error");
    assert_eq!(k32(&mut m, "TlsGetValue", &[64]), 0, "out of range");
    assert_eq!(last_error(&m), 87, "ERROR_INVALID_PARAMETER");
    k32(&mut m, "SetLastError", &[1234]);
    assert_eq!(k32(&mut m, "GetLastError", &[]), 1234);
    assert_eq!(k32(&mut m, "TlsFree", &[j]), 1);
    assert_eq!(k32(&mut m, "TlsAlloc", &[]), j, "freed index is reused");

    let cs = scratch(&mut m, &[0xEEu8; 24]);
    k32(&mut m, "InitializeCriticalSection", &[cs]);
    assert_eq!(m.mem().read_u32(cs + 4).unwrap(), 0xFFFF_FFFF, "LockCount");
    k32(&mut m, "EnterCriticalSection", &[cs]);
    k32(&mut m, "EnterCriticalSection", &[cs]);
    assert_eq!(m.mem().read_u32(cs + 8).unwrap(), 2, "RecursionCount");
    k32(&mut m, "LeaveCriticalSection", &[cs]);
    k32(&mut m, "LeaveCriticalSection", &[cs]);
    assert_eq!(m.mem().read_u32(cs + 8).unwrap(), 0);
    assert_eq!(k32(&mut m, "TryEnterCriticalSection", &[cs]), 1);
    k32(&mut m, "LeaveCriticalSection", &[cs]);
    assert_eq!(
        k32(&mut m, "InitializeCriticalSectionAndSpinCount", &[cs, 4000]),
        1
    );
    k32(&mut m, "DeleteCriticalSection", &[cs]);

    let v = scratch(&mut m, &5u32.to_le_bytes());
    assert_eq!(k32(&mut m, "InterlockedExchange", &[v, 9]), 5);
    assert_eq!(k32(&mut m, "InterlockedIncrement", &[v]), 10);
    assert_eq!(k32(&mut m, "InterlockedDecrement", &[v]), 9);
    assert_eq!(k32(&mut m, "InterlockedCompareExchange", &[v, 1, 9]), 9);
    assert_eq!(m.mem().read_u32(v).unwrap(), 1);
}

#[test]
fn console_output_is_captured() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let out = k32(&mut m, "GetStdHandle", &[(-11i32) as u32]);
    assert_eq!(k32(&mut m, "GetFileType", &[out]), 2, "FILE_TYPE_CHAR");
    let text = guest_str(&mut m, "hello");
    let n = scratch(&mut m, &[0u8; 4]);
    assert_eq!(k32(&mut m, "WriteFile", &[out, text, 5, n, 0]), 1);
    assert_eq!(m.mem().read_u32(n).unwrap(), 5);
    let wide = guest_wstr(&mut m, " hé");
    assert_eq!(k32(&mut m, "WriteConsoleW", &[out, wide, 3, n, 0]), 1);
    let err = k32(&mut m, "GetStdHandle", &[(-12i32) as u32]);
    let e = guest_str(&mut m, "oops");
    assert_eq!(k32(&mut m, "WriteConsoleA", &[err, e, 4, n, 0]), 1);
    assert_eq!(win_api::stdout(&m), "hello hé".as_bytes());
    assert_eq!(win_api::stderr(&m), b"oops");
    assert_eq!(k32(&mut m, "SetHandleCount", &[20]), 20);
    let mode = scratch(&mut m, &[0u8; 4]);
    assert_eq!(k32(&mut m, "GetConsoleMode", &[out, mode]), 1);
    assert_eq!(k32(&mut m, "GetConsoleOutputCP", &[]), 437);
}

#[test]
fn global_atoms() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let a = guest_wstr(&mut m, "WindowsViewport");
    let b = guest_wstr(&mut m, "windowsviewport");
    let atom = k32(&mut m, "GlobalAddAtomW", &[a]);
    assert!(atom >= 0xC000);
    assert_eq!(
        k32(&mut m, "GlobalAddAtomW", &[b]),
        atom,
        "case-insensitive"
    );
    assert_eq!(k32(&mut m, "GlobalFindAtomW", &[b]), atom);
    let buf = scratch(&mut m, &[0u8; 64]);
    assert_eq!(k32(&mut m, "GlobalGetAtomNameW", &[atom, buf, 32]), 15);
    assert_eq!(k32(&mut m, "GlobalDeleteAtom", &[atom]), 0);
}

#[test]
fn named_mutexes_and_events() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let name = scratch(&mut m, b"RavenShieldMutex\0");
    let a = k32(&mut m, "CreateMutexA", &[0, 1, name]);
    assert_ne!(a, 0);
    assert_eq!(win_api::last_error(&m), 0, "new mutex");
    let b = k32(&mut m, "CreateMutexA", &[0, 1, name]);
    assert_ne!(b, 0);
    assert_eq!(win_api::last_error(&m), 183, "ERROR_ALREADY_EXISTS");
    assert_eq!(k32(&mut m, "WaitForSingleObject", &[a, 0]), 0);
    assert_eq!(k32(&mut m, "ReleaseMutex", &[a]), 1);
    assert_eq!(k32(&mut m, "CloseHandle", &[a]), 1);
    assert_eq!(k32(&mut m, "CloseHandle", &[b]), 1);
    let c = k32(&mut m, "CreateMutexA", &[0, 0, name]);
    assert_eq!(
        win_api::last_error(&m),
        0,
        "the name died with its last handle"
    );
    let ev = k32(&mut m, "CreateEventW", &[0, 1, 0, 0]);
    assert_ne!(ev, 0);
    assert_eq!(k32(&mut m, "SetEvent", &[ev]), 1);
    assert_eq!(k32(&mut m, "ResetEvent", &[ev]), 1);
    assert_eq!(k32(&mut m, "CloseHandle", &[c]), 1);
}

#[test]
fn lstr_family() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let w = win_api::testing::guest_wstr(&mut m, "Raven");
    let a = win_api::testing::guest_str(&mut m, "Shield");
    assert_eq!(k32(&mut m, "lstrlenW", &[w]), 5);
    assert_eq!(k32(&mut m, "lstrlenA", &[a]), 6);
    assert_eq!(k32(&mut m, "lstrlenW", &[0]), 0, "NULL is length 0");
    let buf = scratch(&mut m, &[0u8; 64]);
    assert_eq!(k32(&mut m, "lstrcpyW", &[buf, w]), buf);
    assert_eq!(win_api::read_wstr(&m, buf).unwrap(), "Raven");
    let tail = win_api::testing::guest_wstr(&mut m, " Shield");
    k32(&mut m, "lstrcatW", &[buf, tail]);
    assert_eq!(win_api::read_wstr(&m, buf).unwrap(), "Raven Shield");
    k32(&mut m, "lstrcpynW", &[buf, w, 3]);
    assert_eq!(win_api::read_wstr(&m, buf).unwrap(), "Ra");
    let upper = win_api::testing::guest_wstr(&mut m, "RAVEN");
    assert_eq!(k32(&mut m, "lstrcmpiW", &[w, upper]), 0);
    assert_eq!(
        k32(&mut m, "lstrcmpW", &[w, upper]) as i32,
        1,
        "lowercase sorts after"
    );
    let abuf = scratch(&mut m, &[0u8; 64]);
    k32(&mut m, "lstrcpyA", &[abuf, a]);
    assert_eq!(win_api::read_cstr(&m, abuf).unwrap(), "Shield");
    let other = win_api::testing::guest_str(&mut m, "shield");
    assert_eq!(k32(&mut m, "lstrcmpiA", &[abuf, other]), 0);
}

#[test]
fn load_library_by_path_reads_mod_and_overlay_dirs() {
    let d = common::dirs();
    // The DLL exists only under a mod folder in the overlay, and (b) in the overlay's system/.
    let mod_dir = d.overlay.join("Mods/X/System");
    std::fs::create_dir_all(&mod_dir).unwrap();
    std::fs::write(mod_dir.join("a.dll"), fixture("a.dll")).unwrap();
    std::fs::create_dir_all(d.overlay.join("system")).unwrap();
    std::fs::write(d.overlay.join("system/b.dll"), fixture("b.dll")).unwrap();
    let mut m = common::machine(&d);

    // A bare name that is nowhere still fails.
    let nope = guest_str(&mut m, "zzz.dll");
    assert_eq!(k32(&mut m, "LoadLibraryA", &[nope]), 0);
    // A bare name found only in the overlay's system/ loads.
    let bare = guest_str(&mut m, "b.dll");
    let b = k32(&mut m, "LoadLibraryA", &[bare]);
    assert_ne!(b, 0);
    assert_eq!(Some(b), m.module_handle(Some("b.dll")));
    // Absolute and relative guest paths into a mod folder, any case.
    let full = guest_str(&mut m, r"C:\RS3\MODS\X\SYSTEM\A.dll");
    let a = k32(&mut m, "LoadLibraryA", &[full]);
    assert_ne!(a, 0);
    assert_eq!(Some(a), m.module_handle(Some("a.dll")));
    // Same base name again is the same module, whatever the path.
    let rel = guest_str(&mut m, r"..\Mods\X\System\a.dll");
    assert_eq!(k32(&mut m, "LoadLibraryA", &[rel]), a);
    // A path that does not exist fails.
    let bad = guest_str(&mut m, r"C:\RS3\Mods\Y\System\c.dll");
    assert_eq!(k32(&mut m, "LoadLibraryA", &[bad]), 0);
}

/// The game polls `LoadLibrary` for PunkBuster's DLLs every frame. A failed load is answered
/// from memory until the guest changes the file system (which may have provided the DLL).
#[test]
fn a_failed_load_is_not_retried_until_the_guest_changes_files() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    m.set_module_source(Box::new(HashMap::<String, Vec<u8>>::new()));
    let name = guest_str(&mut m, "b.dll");
    assert_eq!(k32(&mut m, "LoadLibraryA", &[name]), 0);
    let mut src: HashMap<String, Vec<u8>> = HashMap::new();
    src.insert("b.dll".into(), fixture("b.dll"));
    m.set_module_source(Box::new(src));
    assert_eq!(k32(&mut m, "LoadLibraryA", &[name]), 0, "the failure is remembered");
    assert_eq!(last_error(&m), 126);
    let f = guest_str(&mut m, r"C:\RS3\System\new.txt");
    let h = k32(&mut m, "CreateFileA", &[f, 0x4000_0000, 0, 0, 2, 0x80, 0]);
    assert_ne!(h, u32::MAX);
    k32(&mut m, "CloseHandle", &[h]);
    assert_ne!(k32(&mut m, "LoadLibraryA", &[name]), 0, "a guest write invalidates it");
}

#[test]
fn a_dll_in_a_layer_loads_by_its_mod_path() {
    let d = common::dirs();
    let layer = d.root.join("layer");
    let mod_dir = layer.join("Mods/X/System");
    std::fs::create_dir_all(&mod_dir).unwrap();
    std::fs::write(mod_dir.join("a.dll"), fixture("a.dll")).unwrap();
    // a.dll imports b.dll, so b.dll (the layer's system/ provides it) loads first.
    std::fs::create_dir_all(layer.join("system")).unwrap();
    std::fs::write(layer.join("system/b.dll"), fixture("b.dll")).unwrap();
    let mut m = common::machine_with_layers(&d, vec![layer]);
    let bare = guest_str(&mut m, "b.dll");
    assert_ne!(k32(&mut m, "LoadLibraryA", &[bare]), 0);

    let full = guest_str(&mut m, r"C:\RS3\MODS\X\SYSTEM\A.dll");
    let a = k32(&mut m, "LoadLibraryA", &[full]);
    assert_ne!(a, 0);
    assert_eq!(Some(a), m.module_handle(Some("a.dll")));
}

#[test]
fn a_dll_only_a_layers_system_dir_provides_loads_by_bare_name() {
    let d = common::dirs();
    let layer = d.root.join("layer");
    std::fs::create_dir_all(layer.join("system")).unwrap();
    std::fs::write(layer.join("system/b.dll"), fixture("b.dll")).unwrap();
    let mut m = common::machine_with_layers(&d, vec![layer]);

    let bare = guest_str(&mut m, "b.dll");
    let b = k32(&mut m, "LoadLibraryA", &[bare]);
    assert_ne!(b, 0);
    assert_eq!(Some(b), m.module_handle(Some("b.dll")));
}

/// The game's "look for update" button starts Ubisoft's old update program and reads the error.
#[test]
fn starting_another_program_fails_as_if_it_were_not_there() {
    let d = common::dirs();
    for wide in [false, true] {
        let mut m = common::machine(&d);
        let (name, program) = if wide {
            ("CreateProcessW", guest_wstr(&mut m, "./UpgradeLauncher.exe"))
        } else {
            ("CreateProcessA", guest_str(&mut m, "./UpgradeLauncher.exe"))
        };
        let startup = scratch(&mut m, &[0u8; 68]);
        let info = scratch(&mut m, &[0xAAu8; 16]);
        for (program, line) in [(program, 0), (0, program)] {
            assert_eq!(k32(&mut m, name, &[program, line, 0, 0, 0, 0, 0, 0, startup, info]), 0, "{name}");
            assert_eq!(last_error(&m), 2, "{name}: ERROR_FILE_NOT_FOUND");
        }
        assert_eq!(m.mem().read_u32(info).unwrap(), 0xAAAA_AAAA, "no handles are given out");
    }
}
