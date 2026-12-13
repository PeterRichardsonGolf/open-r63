//! Module linker tests on our own MinGW-built fixtures (`tests/fixtures/link/build.sh`).
//!
//! `a.dll` imports code and data from `b.dll` and `hostfn` from `host.dll` (never provided as
//! bytes, so it binds to a host function or a trap). Both DLLs prefer base `0x1000_0000`, so the
//! second one loaded is relocated.

use std::collections::HashMap;
use std::path::PathBuf;

use guest_mem::GuestMemory;
use x86_jit::{ExecError, HostRet, Machine};

fn fixture(name: &str) -> Vec<u8> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/link")
        .join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn machine(b_file: &str) -> Machine {
    let mut m = Machine::new(GuestMemory::new().unwrap()).unwrap();
    let mut src: HashMap<String, Vec<u8>> = HashMap::new();
    src.insert("a.dll".into(), fixture("a.dll"));
    src.insert("b.dll".into(), fixture(b_file));
    m.set_module_source(Box::new(src));
    m
}

fn proc(m: &Machine, dll: &str, name: &str) -> u32 {
    let base = m
        .module_handle(Some(dll))
        .unwrap_or_else(|| panic!("{dll} not loaded"));
    m.get_proc_address(base, name)
        .unwrap_or_else(|| panic!("{dll}!{name} not exported"))
}

fn hostfn_double(m: &mut Machine) -> Result<HostRet, ExecError> {
    let x = m.arg(0)?;
    m.set_eax(x * 2);
    Ok(HostRet::Ret)
}

#[test]
fn link_resolves_code_and_data_across_modules() {
    let mut m = machine("b.dll");
    m.load_library("a.dll").unwrap();
    let add_mul = proc(&m, "a.dll", "add_mul");
    assert_eq!(m.call(add_mul, &[2, 3]).unwrap(), 11);
    // `counter` is a data import: 7, plus one from b's DllMain.
    let read_counter = proc(&m, "a.dll", "read_counter");
    assert_eq!(m.call(read_counter, &[]).unwrap(), 8);
}

#[test]
fn dllmain_runs_dependencies_first() {
    let mut m = machine("b.dll");
    m.load_library("a.dll").unwrap();
    let log = proc(&m, "b.dll", "order_log");
    let n = proc(&m, "b.dll", "order_n");
    assert_eq!(m.mem().read_u32(n).unwrap(), 2);
    let mut got = [0u8; 2];
    m.mem().read_bytes(log, &mut got).unwrap();
    assert_eq!(&got, b"BA");
}

#[test]
fn second_load_is_cached_and_dllmain_runs_once() {
    let mut m = machine("b.dll");
    let a = m.load_library("a.dll").unwrap();
    assert_eq!(m.load_library("A.DLL").unwrap(), a);
    assert_eq!(
        m.load_library("a").unwrap(),
        a,
        "a bare name gets .dll appended"
    );
    let n = proc(&m, "b.dll", "order_n");
    assert_eq!(m.mem().read_u32(n).unwrap(), 2);
}

#[test]
fn both_images_load_and_one_is_relocated() {
    let mut m = machine("b.dll");
    let a = m.load_library("a.dll").unwrap();
    let b = m.module_handle(Some("B.dll")).unwrap();
    assert_ne!(a, b);
    assert!(a != 0x1000_0000 || b != 0x1000_0000);
}

#[test]
fn missing_export_is_a_named_trap() {
    let mut m = machine("b_v1.dll");
    m.load_library("a.dll").unwrap();
    let call_ghost = proc(&m, "a.dll", "call_ghost");
    assert_eq!(
        m.call(call_ghost, &[]),
        Err(ExecError::UnimplementedImport {
            dll: "b.dll".into(),
            name: "ghost".into()
        })
    );
}

#[test]
fn unprovided_dll_binds_to_host_function() {
    let mut m = machine("b.dll");
    m.register_host("host.dll", "hostfn", hostfn_double);
    m.load_library("a.dll").unwrap();
    let call_host = proc(&m, "a.dll", "call_host");
    assert_eq!(m.call(call_host, &[20]).unwrap(), 41);
}

#[test]
fn unprovided_unregistered_import_traps_by_name() {
    let mut m = machine("b.dll");
    m.load_library("a.dll").unwrap();
    let call_host = proc(&m, "a.dll", "call_host");
    assert_eq!(
        m.call(call_host, &[20]),
        Err(ExecError::UnimplementedImport {
            dll: "host.dll".into(),
            name: "hostfn".into()
        })
    );
}

#[test]
fn lookups_are_case_insensitive_and_miss_cleanly() {
    let mut m = machine("b.dll");
    m.load_library("a.dll").unwrap();
    let b = m.module_handle(Some("B.DLL")).unwrap();
    assert_eq!(m.module_handle(Some("b")), Some(b));
    assert_eq!(m.get_proc_address(b, "nope"), None);
    assert_eq!(m.get_proc_address(0x1234_0000, "mul"), None);
    assert_eq!(m.module_handle(Some("zzz.dll")), None);
    assert!(m.load_library("zzz.dll").is_err());
}

#[test]
fn unresolved_imports_are_logged_at_load_and_named_when_called() {
    let mut m = machine("b_v1.dll");
    m.load_library("a.dll").unwrap();
    // a.dll's `ghost` (gone from b_v1.dll) and `hostfn` (host.dll, never provided).
    let got: Vec<(String, String, String)> = m
        .unresolved_imports()
        .iter()
        .map(|u| (u.module.clone(), u.dll.clone(), u.name.clone()))
        .collect();
    let ghost = (
        "a.dll".to_string(),
        "b.dll".to_string(),
        "ghost".to_string(),
    );
    let hostfn = (
        "a.dll".to_string(),
        "host.dll".to_string(),
        "hostfn".to_string(),
    );
    assert!(got.contains(&ghost), "{got:?}");
    assert!(got.contains(&hostfn), "{got:?}");
    let call_ghost = proc(&m, "a.dll", "call_ghost");
    let e = m.call(call_ghost, &[]).unwrap_err();
    assert_eq!(e.to_string(), "b.dll!ghost not implemented");

    // A registered host function is not listed.
    let mut m = machine("b.dll");
    m.register_host("host.dll", "hostfn", hostfn_double);
    m.load_library("a.dll").unwrap();
    assert!(
        m.unresolved_imports().is_empty(),
        "{:?}",
        m.unresolved_imports()
    );
}

fn forwarding_machine() -> Machine {
    let mut m = machine("b.dll");
    let mut src: HashMap<String, Vec<u8>> = HashMap::new();
    for f in ["a.dll", "b.dll", "c.dll", "fwd.dll"] {
        src.insert(f.into(), fixture(f));
    }
    m.set_module_source(Box::new(src));
    m
}

#[test]
fn an_import_through_a_forwarder_reaches_the_target_module() {
    // c.dll imports `mul_fwd` from fwd.dll, whose export forwards to `b.mul`; b.dll is not an
    // import of either, so the forwarder alone must load it.
    let mut m = forwarding_machine();
    m.load_library("c.dll").unwrap();
    let call_fwd = proc(&m, "c.dll", "call_fwd");
    assert_eq!(m.call(call_fwd, &[3, 4]).unwrap(), 12);
    assert!(m.module_handle(Some("b.dll")).is_some(), "the forward target is loaded");
}

#[test]
fn get_proc_address_follows_a_forwarder() {
    let mut m = forwarding_machine();
    m.load_library("fwd.dll").unwrap();
    assert_eq!(proc(&m, "fwd.dll", "mul_fwd"), proc(&m, "b.dll", "mul"));
}
