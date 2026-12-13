//! The time-slice hook (`Machine::set_slice_hook`): run every `SLICE_EVERY` hosted calls from the
//! outermost guest call, in the translator and in native mode, and never from a nested one (a guest
//! callback a host function made). A hook that switches threads is win-api's; see its sync tests.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, HostRet, Machine, SLICE_EVERY};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;
const IAT: u32 = DATA + 0x100;
const NESTED: u32 = CODE + 0x800;

static LOCK: Mutex<()> = Mutex::new(());
static HOOKS: AtomicU32 = AtomicU32::new(0);
static NOOPS: AtomicU32 = AtomicU32::new(0);

fn hook(_: &mut Machine) -> bool {
    HOOKS.fetch_add(1, Ordering::SeqCst);
    false
}

fn noop(_: &mut Machine) -> Result<HostRet, ExecError> {
    NOOPS.fetch_add(1, Ordering::SeqCst);
    Ok(HostRet::Ret)
}

/// A hosted function that runs the guest routine at `NESTED` (a nested guest call).
fn callback(m: &mut Machine) -> Result<HostRet, ExecError> {
    m.call(NESTED, &[])?;
    Ok(HostRet::Ret)
}

fn machine(native: bool) -> Machine {
    let mut mem = GuestMemory::new_identity().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut m = if native { Machine::new_native(mem).unwrap() } else { Machine::new(mem).unwrap() };
    let t = m.register_host("test.dll", "noop", noop);
    m.mem_mut().write_u32(IAT, t).unwrap();
    let c = m.register_host("test.dll", "callback", callback);
    m.mem_mut().write_u32(IAT + 4, c).unwrap();
    // NESTED: 3000 noop calls
    let mut a = CodeAssembler::new(32).unwrap();
    let mut top = a.create_label();
    a.mov(esi, 3000).unwrap();
    a.set_label(&mut top).unwrap();
    a.call(dword_ptr(IAT)).unwrap();
    a.dec(esi).unwrap();
    a.jnz(top).unwrap();
    a.ret().unwrap();
    let code = a.assemble(u64::from(NESTED)).unwrap();
    m.mem_mut().write_bytes(NESTED, &code).unwrap();
    m
}

/// `calls` noop calls from a guest routine called from the host (the outermost call).
fn run_outer(m: &mut Machine, calls: u32) {
    let mut a = CodeAssembler::new(32).unwrap();
    let mut top = a.create_label();
    a.mov(esi, calls).unwrap();
    a.set_label(&mut top).unwrap();
    a.call(dword_ptr(IAT)).unwrap();
    a.dec(esi).unwrap();
    a.jnz(top).unwrap();
    a.ret().unwrap();
    let code = a.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &code).unwrap();
    m.call(CODE, &[]).unwrap();
}

fn modes() -> Vec<bool> {
    let mut v = vec![false];
    if cfg!(all(target_os = "linux", target_arch = "x86_64"))
        && GuestMemory::new_identity().ok().and_then(|mem| Machine::new_native(mem).ok()).is_some()
    {
        v.push(true);
    }
    v
}

#[test]
fn the_hook_runs_every_slice_of_hosted_calls_in_both_modes() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    eprintln!("execution modes tried (false = translator, true = native): {:?}", modes());
    for native in modes() {
        let mut m = machine(native);
        m.set_slice_hook(Some(hook));
        HOOKS.store(0, Ordering::SeqCst);
        NOOPS.store(0, Ordering::SeqCst);
        run_outer(&mut m, 3 * SLICE_EVERY + 5);
        assert_eq!(HOOKS.load(Ordering::SeqCst), 3, "native={native}");
        assert_eq!(NOOPS.load(Ordering::SeqCst), 3 * SLICE_EVERY + 5, "every call still ran (native={native})");
    }
}

#[test]
fn no_hook_set_means_no_call() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for native in modes() {
        let mut m = machine(native);
        HOOKS.store(0, Ordering::SeqCst);
        run_outer(&mut m, 2 * SLICE_EVERY);
        assert_eq!(HOOKS.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn a_nested_guest_call_is_never_sliced() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for native in modes() {
        let mut m = machine(native);
        m.set_slice_hook(Some(hook));
        HOOKS.store(0, Ordering::SeqCst);
        // The outer routine makes one hosted call that runs 3000 noops in a nested guest call.
        let mut a = CodeAssembler::new(32).unwrap();
        a.call(dword_ptr(IAT + 4)).unwrap();
        a.ret().unwrap();
        let code = a.assemble(u64::from(CODE)).unwrap();
        m.mem_mut().write_bytes(CODE, &code).unwrap();
        m.call(CODE, &[]).unwrap();
        assert_eq!(HOOKS.load(Ordering::SeqCst), 0, "native={native}");
    }
}
