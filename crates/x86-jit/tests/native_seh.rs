//! Native execution: guest faults in 32-bit mode reach guest SEH handlers (`fs:[0]` frames), and
//! host timer signals that land in guest code are harmless. Guest code is assembled here.
#![cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]

mod deadline;

#[cfg(target_os = "linux")]
use std::cell::Cell;
use std::sync::Mutex;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use iced_x86::{BlockEncoderOptions, IcedError};
#[cfg(target_os = "linux")]
use x86_jit::native;
use x86_jit::{ExecError, HostRet, Machine, seh};

const CODE: u32 = 0x0040_0000;
const HANDLER: u32 = 0x0040_1000;
const HANDLER2: u32 = 0x0040_2000;
const INNER: u32 = 0x0040_3000;
const DATA: u32 = 0x0041_0000;

const VALUE: u32 = DATA; // 0x1234
const SEEN_CODE: u32 = DATA + 0x10;
const SEEN_ADDR: u32 = DATA + 0x14;
const SEEN_P0: u32 = DATA + 0x1C;
const SEEN_P1: u32 = DATA + 0x20;
const SEEN2_CODE: u32 = DATA + 0x30;
const IAT: u32 = DATA + 0x100;

const CTX_EAX: i32 = 0xB0;
const CTX_EIP: i32 = 0xB8;
const CTX_ESP: i32 = 0xC4;

static LOCK: Mutex<()> = Mutex::new(());

/// One test at a time, and none of them for ever.
fn lock() -> (deadline::Deadline, std::sync::MutexGuard<'static, ()>) {
    let turn = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    (deadline::Deadline::new(), turn)
}

fn setup(mut mem: GuestMemory, native: bool) -> Machine {
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut m = if native {
        Machine::new_native(mem)
    } else {
        Machine::new(mem)
    }
    .unwrap();
    m.mem_mut().write_u32(VALUE, 0x1234).unwrap();
    m.register_host("kernel32.dll", "RaiseException", seh::raise_exception);
    m.register_host("kernel32.dll", "RtlUnwind", seh::rtl_unwind);
    m
}

fn machine() -> Machine {
    setup(GuestMemory::new_identity().unwrap(), true)
}

fn place(
    m: &mut Machine,
    at: u32,
    build: impl FnOnce(&mut CodeAssembler) -> Result<Vec<CodeLabel>, IcedError>,
) -> Vec<u32> {
    let mut a = CodeAssembler::new(32).unwrap();
    let labels = build(&mut a).unwrap();
    let r = a
        .assemble_options(
            u64::from(at),
            BlockEncoderOptions::RETURN_NEW_INSTRUCTION_OFFSETS,
        )
        .unwrap();
    m.mem_mut()
        .write_bytes(at, r.inner.code_buffer.as_slice())
        .unwrap();
    labels
        .iter()
        .map(|l| r.label_ip(l).unwrap() as u32)
        .collect()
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

/// Records code, address and two parameters; repairs EAX to VALUE; continues execution.
fn repairing_handler(a: &mut CodeAssembler) -> Result<Vec<CodeLabel>, IcedError> {
    a.mov(edx, dword_ptr(esp + 4))?;
    a.mov(ecx, dword_ptr(edx))?;
    a.mov(dword_ptr(SEEN_CODE), ecx)?;
    a.mov(ecx, dword_ptr(edx + 0xC))?;
    a.mov(dword_ptr(SEEN_ADDR), ecx)?;
    a.mov(ecx, dword_ptr(edx + 0x14))?;
    a.mov(dword_ptr(SEEN_P0), ecx)?;
    a.mov(ecx, dword_ptr(edx + 0x18))?;
    a.mov(dword_ptr(SEEN_P1), ecx)?;
    a.mov(edx, dword_ptr(esp + 12))?;
    a.mov(dword_ptr(edx + CTX_EAX), VALUE)?;
    a.xor(eax, eax)?;
    a.ret()?;
    Ok(vec![])
}

/// One frame; `mov ecx, [eax]` with EAX = 0 faults; returns ECX. Labels: [fault].
fn faulting_main(a: &mut CodeAssembler) -> Result<Vec<CodeLabel>, IcedError> {
    let mut fault = a.create_label();
    push_frame(a, HANDLER)?;
    a.xor(eax, eax)?;
    a.set_label(&mut fault)?;
    a.mov(ecx, dword_ptr(eax))?;
    pop_frame(a)?;
    a.mov(eax, ecx)?;
    a.ret()?;
    Ok(vec![fault])
}

#[test]
fn access_violation_reaches_guest_handler() {
    let _g = lock();
    let mut m = machine();
    place(&mut m, HANDLER, repairing_handler);
    let fault = place(&mut m, CODE, faulting_main)[0];
    assert_eq!(m.call(CODE, &[]), Ok(0x1234));
    let r = |a| m.mem().read_u32(a).unwrap();
    assert_eq!(r(SEEN_CODE), seh::EXCEPTION_ACCESS_VIOLATION);
    assert_eq!(r(SEEN_ADDR), fault, "ExceptionAddress = the faulting EIP");
    assert_eq!(r(SEEN_P0), 0, "a read");
    assert_eq!(r(SEEN_P1), 0, "at address 0");
    assert_eq!(r(m.cpu().fs_base), seh::CHAIN_END, "chain restored");
}

/// Records code and address; returns from the call that faulted (the context's EIP from its
/// stack); continues.
fn returning_handler(a: &mut CodeAssembler) -> Result<Vec<CodeLabel>, IcedError> {
    a.mov(edx, dword_ptr(esp + 4))?;
    a.mov(ecx, dword_ptr(edx))?;
    a.mov(dword_ptr(SEEN_CODE), ecx)?;
    a.mov(ecx, dword_ptr(edx + 0xC))?;
    a.mov(dword_ptr(SEEN_ADDR), ecx)?;
    a.mov(edx, dword_ptr(esp + 12))?;
    a.mov(ecx, dword_ptr(edx + CTX_ESP))?;
    a.mov(ecx, dword_ptr(ecx))?;
    a.mov(dword_ptr(edx + CTX_EIP), ecx)?;
    a.add(dword_ptr(edx + CTX_ESP), 4)?;
    a.xor(eax, eax)?;
    a.ret()?;
    Ok(vec![])
}

#[test]
fn a_call_to_an_unmapped_address_reaches_guest_handler() {
    const UNMAPPED: u32 = 0x0069_0074;
    let _g = lock();
    let mut m = machine();
    place(&mut m, HANDLER, returning_handler);
    place(&mut m, CODE, |a| {
        push_frame(a, HANDLER)?;
        a.mov(eax, UNMAPPED)?;
        a.call(eax)?;
        pop_frame(a)?;
        a.mov(eax, 77)?;
        a.ret()?;
        Ok(vec![])
    });
    assert_eq!(m.call(CODE, &[]), Ok(77));
    let r = |a| m.mem().read_u32(a).unwrap();
    assert_eq!((r(SEEN_CODE), r(SEEN_ADDR)), (seh::EXCEPTION_ACCESS_VIOLATION, UNMAPPED));
}

/// Records the code; skips the 2-byte `div ecx` by moving the context's EIP; continues.
fn skipping_handler(a: &mut CodeAssembler) -> Result<Vec<CodeLabel>, IcedError> {
    a.mov(edx, dword_ptr(esp + 4))?;
    a.mov(ecx, dword_ptr(edx))?;
    a.mov(dword_ptr(SEEN_CODE), ecx)?;
    a.mov(edx, dword_ptr(esp + 12))?;
    a.add(dword_ptr(edx + CTX_EIP), 2)?;
    a.xor(eax, eax)?;
    a.ret()?;
    Ok(vec![])
}

#[test]
fn divide_by_zero_reaches_guest_handler() {
    let _g = lock();
    let mut m = machine();
    place(&mut m, HANDLER, skipping_handler);
    place(&mut m, CODE, |a| {
        push_frame(a, HANDLER)?;
        a.mov(eax, 7)?;
        a.xor(edx, edx)?;
        a.xor(ecx, ecx)?;
        a.div(ecx)?;
        pop_frame(a)?;
        a.mov(eax, 99)?;
        a.ret()?;
        Ok(vec![])
    });
    assert_eq!(m.call(CODE, &[]), Ok(99));
    assert_eq!(
        m.mem().read_u32(SEEN_CODE).unwrap(),
        seh::EXCEPTION_INT_DIVIDE_BY_ZERO
    );
}

#[test]
fn illegal_instruction_reaches_guest_handler() {
    let _g = lock();
    let mut m = machine();
    place(&mut m, HANDLER, |a| {
        a.mov(edx, dword_ptr(esp + 4))?;
        a.mov(ecx, dword_ptr(edx + 0xC))?;
        a.mov(dword_ptr(SEEN_ADDR), ecx)?;
        skipping_handler(a)
    });
    let fault = place(&mut m, CODE, |a| {
        let mut fault = a.create_label();
        push_frame(a, HANDLER)?;
        a.set_label(&mut fault)?;
        a.ud2()?;
        pop_frame(a)?;
        a.mov(eax, 77)?;
        a.ret()?;
        Ok(vec![fault])
    })[0];
    assert_eq!(m.call(CODE, &[]), Ok(77));
    let r = |a| m.mem().read_u32(a).unwrap();
    assert_eq!((r(SEEN_CODE), r(SEEN_ADDR)), (seh::EXCEPTION_ILLEGAL_INSTRUCTION, fault));
}

/// H(x): calls INNER, which faults under its own frame.
fn calls_inner(m: &mut Machine) -> Result<HostRet, ExecError> {
    let r = m.call(INNER, &[])?;
    m.set_eax(r);
    Ok(HostRet::Ret)
}

#[test]
fn fault_inside_nested_callback_reaches_inner_handler() {
    let _g = lock();
    let mut m = machine();
    let h = m.register_host("test.dll", "calls_inner", calls_inner);
    m.mem_mut().write_u32(IAT, h).unwrap();
    // The outer frame's handler would record into SEEN2_CODE; it must not run.
    place(&mut m, HANDLER2, |a| {
        a.mov(edx, dword_ptr(esp + 4))?;
        a.mov(ecx, dword_ptr(edx))?;
        a.mov(dword_ptr(SEEN2_CODE), ecx)?;
        a.mov(eax, 1)?; // ExceptionContinueSearch
        a.ret()?;
        Ok(vec![])
    });
    place(&mut m, HANDLER, repairing_handler);
    place(&mut m, INNER, faulting_main);
    place(&mut m, CODE, |a| {
        push_frame(a, HANDLER2)?;
        a.call(dword_ptr(IAT))?;
        a.mov(ecx, eax)?;
        pop_frame(a)?;
        a.mov(eax, ecx)?;
        a.ret()?;
        Ok(vec![])
    });
    assert_eq!(m.call(CODE, &[]), Ok(0x1234));
    assert_eq!(
        m.mem().read_u32(SEEN_CODE).unwrap(),
        seh::EXCEPTION_ACCESS_VIOLATION
    );
    assert_eq!(
        m.mem().read_u32(SEEN2_CODE).unwrap(),
        0,
        "the outer handler never ran"
    );
}

fn unhandled_main(a: &mut CodeAssembler) -> Result<Vec<CodeLabel>, IcedError> {
    a.xor(eax, eax)?;
    a.mov(ecx, dword_ptr(eax))?;
    a.ret()?;
    Ok(vec![])
}

#[test]
fn unhandled_fault_returns_exec_error() {
    let _g = lock();
    let native_err = {
        let mut m = machine();
        place(&mut m, CODE, unhandled_main);
        m.call(CODE, &[]).unwrap_err()
    };
    let jit_err = {
        let mut m = setup(GuestMemory::new().unwrap(), false);
        place(&mut m, CODE, unhandled_main);
        m.call(CODE, &[]).unwrap_err()
    };
    assert_eq!(native_err, jit_err);
}

#[cfg(target_os = "linux")]
thread_local! {
    static TICKS: Cell<u64> = const { Cell::new(0) };
}

#[cfg(target_os = "linux")]
unsafe extern "C" fn on_prof(_: libc::c_int, _: *mut libc::siginfo_t, uc: *mut libc::c_void) {
    // SAFETY: the kernel's ucontext; the guard puts the host FS base back for the TLS access
    // and gives the guest its own on the way out.
    unsafe {
        native::with_host_fs(uc, || TICKS.with(|t| t.set(t.get() + 1)));
    }
}

#[cfg(target_os = "linux")]
fn set_timer(us: i64) {
    let t = libc::timeval {
        tv_sec: 0,
        tv_usec: us,
    };
    let it = libc::itimerval {
        it_interval: t,
        it_value: t,
    };
    // SAFETY: plain setitimer.
    unsafe { libc::setitimer(libc::ITIMER_PROF, &it, std::ptr::null_mut()) };
}

#[cfg(target_os = "linux")]
#[test]
fn sampler_signal_in_guest_code_is_harmless() {
    let _g = lock();
    // SAFETY: installs a SIGPROF handler for this test; it only bumps a thread-local counter.
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = on_prof as *const () as usize;
        sa.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK | libc::SA_RESTART;
        libc::sigemptyset(&mut sa.sa_mask);
        libc::sigaction(libc::SIGPROF, &sa, std::ptr::null_mut());
    }
    let mut m = machine();
    place(&mut m, CODE, |a| {
        let mut top = a.create_label();
        a.mov(ecx, 30_000_000)?;
        a.xor(eax, eax)?;
        a.set_label(&mut top)?;
        a.add(eax, 3)?;
        a.dec(ecx)?;
        a.jnz(top)?;
        a.ret()?;
        Ok(vec![])
    });
    set_timer(20);
    let r = m.call(CODE, &[]);
    set_timer(0);
    assert_eq!(r, Ok(90_000_000));
    assert!(
        TICKS.with(Cell::get) > 0,
        "the timer fired while the guest ran"
    );
}

#[test]
fn fault_with_direction_flag_set_leaves_host_flags_clean() {
    let _g = lock();
    let mut m = machine();
    place(&mut m, CODE, |a| {
        a.std()?;
        a.xor(eax, eax)?;
        a.mov(ecx, dword_ptr(eax))?;
        a.ret()?;
        Ok(vec![])
    });
    let r = m.call(CODE, &[]);
    let f: u64;
    // SAFETY: reads RFLAGS through the stack.
    unsafe { std::arch::asm!("pushfq", "pop {}", out(reg) f) };
    assert!(r.is_err());
    assert_eq!(f & 0x400, 0, "DF clear in the host after a guest fault: {f:#x}");
}

/// A `ucontext_t` as the kernel would hand a handler interrupted at `cs:rip` with `rsp`.
#[cfg(target_os = "linux")]
fn uc(seg: u64, pc: u64, stack: u64) -> Box<libc::ucontext_t> {
    // SAFETY: an all-zero ucontext_t is a valid value.
    let mut u: Box<libc::ucontext_t> = Box::new(unsafe { std::mem::zeroed() });
    u.uc_mcontext.gregs[libc::REG_CSGSFS as usize] = seg as i64;
    u.uc_mcontext.gregs[libc::REG_RIP as usize] = pc as i64;
    u.uc_mcontext.gregs[libc::REG_RSP as usize] = stack as i64;
    u
}

/// A sampler may read the word at the guest's ESP only where ESP is the guest's: in guest code
/// and thunk slots, never in the stubs (`resume` runs with CS 0x23 and the host's RSP until it
/// loads ESP; `landing` with CS 0x33 and the guest's ESP until it loads RSP).
#[cfg(target_os = "linux")]
#[test]
fn guest_esp_is_offered_only_where_it_is_the_guests() {
    // SAFETY: each `u` is a whole ucontext_t.
    let esp_of = |u: &libc::ucontext_t| unsafe { native::guest_esp((u as *const libc::ucontext_t).cast()) };
    // SAFETY: as above.
    let is_guest = |u: &libc::ucontext_t| unsafe { native::in_guest_code((u as *const libc::ucontext_t).cast()) };
    let code = uc(0x23, 0x0040_1000, 0x0012_FF00);
    assert!(is_guest(&code));
    assert_eq!(esp_of(&code), Some(0x0012_FF00));
    let slot = uc(0x23, 0xFFFF_0010, 0x0012_FF00);
    assert_eq!(esp_of(&slot), Some(0x0012_FF00));
    let resume = uc(0x23, 0xFFFF_F600, 0x7FFD_1234_5678);
    assert!(is_guest(&resume), "the stubs count as guest-side code");
    assert_eq!(esp_of(&resume), None);
    let landing = uc(0x33, 0xFFFF_F200, 0x0012_FF00);
    assert!(is_guest(&landing));
    assert_eq!(esp_of(&landing), None);
    let host = uc(0x33, 0x5555_0000_1000, 0x7FFD_0000_0000);
    assert!(!is_guest(&host));
    assert_eq!(esp_of(&host), None);
}
