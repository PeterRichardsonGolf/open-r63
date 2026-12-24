//! What native execution must get right on Windows and has no counterpart on Linux: the FS base that
//! every context switch drops, the way back into 32-bit code, whose faults are whose, and the
//! registers Windows wants kept. Guest code is assembled here (no game bytes).
#![cfg(all(windows, target_arch = "x86_64"))]

mod deadline;

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::time::{Duration, Instant};

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use windows_sys::Win32::Foundation::EXCEPTION_ACCESS_VIOLATION;
use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH,
    EXCEPTION_POINTERS, RemoveVectoredExceptionHandler,
};
use x86_jit::native::{CpuidMode, fs_repairs, patch_cpuid_range};
use x86_jit::{ExecError, HostRet, Machine, cpuid_table, seh};

const CODE: u32 = 0x0040_0000;
const HANDLER: u32 = 0x0040_1000;
const DATA: u32 = 0x0041_0000;
const SEEN_CODE: u32 = DATA + 0x10;
const SEEN_P0: u32 = DATA + 0x14;
const SEEN_P1: u32 = DATA + 0x18;
const SEEN_COUNT: u32 = DATA + 0x1C;
/// Offset of EAX in the guest's exception context.
const CTX_EAX: i32 = 0xB0;

static LOCK: Mutex<()> = Mutex::new(());

/// One test at a time, and none of them for ever: a wrong repair repeats itself without end.
fn lock() -> (deadline::Deadline, std::sync::MutexGuard<'static, ()>) {
    let turn = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    (deadline::Deadline::new(), turn)
}

fn machine() -> Machine {
    let mut mem = GuestMemory::new_identity().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let m = Machine::new_native(mem).unwrap();
    let teb = m.cpu().fs_base;
    assert_eq!(m.mem().read_u32(teb + 0x18), Ok(teb), "a TEB names itself");
    m
}

fn place(
    m: &mut Machine,
    at: u32,
    f: impl FnOnce(&mut CodeAssembler) -> Result<(), iced_x86::IcedError>,
) {
    let mut a = CodeAssembler::new(32).unwrap();
    f(&mut a).unwrap();
    let code = a.assemble(u64::from(at)).unwrap();
    m.mem_mut().write_bytes(at, &code).unwrap();
}

/// Loads FS with the flat data selector, whose base is 0: the base is lost, as after a context
/// switch.
fn lose_fs(a: &mut CodeAssembler) -> Result<(), iced_x86::IcedError> {
    a.mov(ecx, 0x2B)?;
    a.mov(fs, cx)
}

#[test]
fn a_lost_fs_base_is_put_back() {
    let _g = lock();
    let mut m = machine();
    // The flags, the registers and the stack must survive the way through the handler.
    place(&mut m, CODE, |a| {
        a.push(ebx)?;
        a.push(esi)?;
        a.push(edi)?;
        a.mov(ebx, 0x1111)?;
        a.mov(edx, 0x2222)?;
        a.mov(esi, esp)?;
        lose_fs(a)?;
        a.std()?;
        a.stc()?;
        a.mov(eax, dword_ptr(0x18).fs())?;
        // ECX: 0x2B - 0x2A - carry = 0, then a string step down with the direction flag set.
        a.sbb(ecx, 0x2A)?;
        a.mov(edi, DATA + 8)?;
        a.scasd()?;
        a.cld()?;
        a.sub(edi, DATA + 4)?;
        a.or(ecx, edi)?;
        a.sub(esi, esp)?;
        a.or(ecx, esi)?;
        a.sub(ebx, 0x1111)?;
        a.or(ecx, ebx)?;
        a.sub(edx, 0x2222)?;
        a.or(ecx, edx)?;
        // EAX is the TEB, or something else when anything above changed.
        a.add(eax, ecx)?;
        a.pop(edi)?;
        a.pop(esi)?;
        a.pop(ebx)?;
        a.ret()
    });
    let teb = m.cpu().fs_base;
    let before = fs_repairs();
    const CALLS: u64 = 200;
    for _ in 0..CALLS {
        assert_eq!(m.call(CODE, &[]), Ok(teb));
    }
    let n = fs_repairs() - before;
    // One each. A real context switch between the repair and the read costs another.
    assert!(
        (CALLS..CALLS + 20).contains(&n),
        "{n} repairs for {CALLS} lost bases"
    );
    assert_eq!(
        m.native_last_context(),
        None,
        "none of them was the guest's fault"
    );
}

/// Reads address 0 under an SEH frame. The handler notes the fault and lets EAX point at `DATA`.
fn null_read(m: &mut Machine, lose: bool) {
    place(m, HANDLER, |a| {
        a.mov(edx, dword_ptr(esp + 4))?;
        a.mov(ecx, dword_ptr(edx))?;
        a.mov(dword_ptr(SEEN_CODE), ecx)?;
        a.mov(ecx, dword_ptr(edx + 0x14))?;
        a.mov(dword_ptr(SEEN_P0), ecx)?;
        a.mov(ecx, dword_ptr(edx + 0x18))?;
        a.mov(dword_ptr(SEEN_P1), ecx)?;
        a.add(dword_ptr(SEEN_COUNT), 1)?;
        a.mov(edx, dword_ptr(esp + 12))?;
        a.mov(dword_ptr(edx + CTX_EAX), DATA)?;
        a.xor(eax, eax)?;
        a.ret()
    });
    place(m, CODE, |a| {
        a.push(HANDLER)?;
        a.push(dword_ptr(0).fs())?;
        a.mov(dword_ptr(0).fs(), esp)?;
        a.xor(eax, eax)?;
        if lose {
            lose_fs(a)?;
        }
        a.mov(eax, dword_ptr(eax))?;
        a.mov(ecx, dword_ptr(esp))?;
        a.mov(dword_ptr(0).fs(), ecx)?;
        a.add(esp, 8)?;
        a.ret()
    });
    m.mem_mut().write_u32(DATA, 0x1234).unwrap();
    for at in [SEEN_CODE, SEEN_P0, SEEN_P1] {
        m.mem_mut().write_u32(at, 0xFFFF_FFFF).unwrap();
    }
    m.mem_mut().write_u32(SEEN_COUNT, 0).unwrap();
}

#[test]
fn a_null_access_with_a_lost_base_is_the_guests() {
    let _g = lock();
    let mut m = machine();
    for lose in [true, false] {
        null_read(&mut m, lose);
        let before = fs_repairs();
        assert_eq!(m.call(CODE, &[]), Ok(0x1234), "lost: {lose}");
        let n = fs_repairs() - before;
        let r = |at| m.mem().read_u32(at).unwrap();
        assert_eq!(r(SEEN_CODE), seh::EXCEPTION_ACCESS_VIOLATION);
        assert_eq!((r(SEEN_P0), r(SEEN_P1)), (0, 0), "a read, at address 0");
        assert_eq!(r(SEEN_COUNT), 1, "the guest sees one fault");
        // A context switch at the wrong moment adds one.
        let want = u64::from(lose);
        assert!((want..want + 3).contains(&n), "{n} repairs, lost: {lose}");
    }
}

/// `Sleep(1)`, and EAX: whether to go on.
fn sleep_a_little(m: &mut Machine) -> Result<HostRet, ExecError> {
    std::thread::sleep(Duration::from_millis(1));
    let end = *m.ext::<Instant>().expect("the end");
    m.set_eax(u32::from(Instant::now() < end));
    Ok(HostRet::Ret)
}

#[test]
fn a_guest_that_sleeps_and_spins_keeps_its_fs() {
    let _g = lock();
    let mut m = machine();
    let sleep = m.register_host("test.dll", "sleep_a_little", sleep_a_little);
    m.set_ext(Instant::now() + Duration::from_secs(2));
    let teb = m.cpu().fs_base;
    // EAX: how many of the reads were wrong.
    place(&mut m, CODE, |a| {
        let mut round = a.create_label();
        let mut spin = a.create_label();
        let mut right = a.create_label();
        a.push(ebx)?;
        a.push(esi)?;
        a.push(edi)?;
        a.xor(esi, esi)?;
        a.set_label(&mut round)?;
        a.mov(edi, 2_000_000)?;
        a.set_label(&mut spin)?;
        a.mov(ebx, dword_ptr(0x18).fs())?;
        a.cmp(ebx, teb)?;
        a.je(right)?;
        a.inc(esi)?;
        a.set_label(&mut right)?;
        a.dec(edi)?;
        a.jnz(spin)?;
        a.mov(eax, sleep)?;
        a.call(eax)?;
        a.test(eax, eax)?;
        a.jnz(round)?;
        a.mov(eax, esi)?;
        a.pop(edi)?;
        a.pop(esi)?;
        a.pop(ebx)?;
        a.ret()
    });
    let before = fs_repairs();
    assert_eq!(m.call(CODE, &[]), Ok(0), "wrong reads of fs:[18h]");
    assert!(m.crossings() > 20, "only {} rounds", m.crossings());
    println!(
        "{} crossings, {} repairs",
        m.crossings(),
        fs_repairs() - before
    );
}

/// Whether the handler below took its fault.
static SEEN: AtomicBool = AtomicBool::new(false);

/// Stands for whatever else in the process handles exceptions: takes the one host fault below.
unsafe extern "system" fn second_handler(e: *mut EXCEPTION_POINTERS) -> i32 {
    // SAFETY: Windows hands over valid pointers.
    let (r, c) = unsafe { (&*(*e).ExceptionRecord, &mut *(*e).ContextRecord) };
    let ours = r.ExceptionCode == EXCEPTION_ACCESS_VIOLATION
        && c.SegCs == 0x33
        && r.ExceptionInformation[..2] == [1, 8]
        && c.Rcx == 8;
    if !ours {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    SEEN.store(true, SeqCst);
    c.Rip += 2;
    EXCEPTION_CONTINUE_EXECUTION
}

#[test]
fn a_host_fault_is_not_ours() {
    let _g = lock();
    let mut m = machine();
    null_read(&mut m, false);
    // SAFETY: the handler steps over the one write below, whose encoding is fixed here
    // (`mov [rcx], eax`), and takes nothing else.
    unsafe {
        let h = AddVectoredExceptionHandler(0, Some(second_handler));
        assert!(!h.is_null());
        // The guest's own fault never gets that far.
        assert_eq!(m.call(CODE, &[]), Ok(0x1234));
        assert!(!SEEN.load(SeqCst));
        let (context, repairs) = (m.native_last_context(), fs_repairs());
        std::arch::asm!(".byte 0x89, 0x01", in("rcx") 8usize, in("eax") 7);
        assert!(SEEN.load(SeqCst), "the second handler sees a 64-bit fault");
        assert_eq!((m.native_last_context(), fs_repairs()), (context, repairs));
        RemoveVectoredExceptionHandler(h);
    }
    assert_eq!(
        m.mem().read_u32(SEEN_COUNT),
        Ok(1),
        "the guest's handler saw its own only"
    );
}

extern "system" fn call_guest(m: *mut Machine) -> u32 {
    // SAFETY: the test's machine, which nothing else uses meanwhile.
    unsafe { (*m).call(CODE, &[]) }.unwrap_or(0xDEAD)
}

/// Calls the guest with a pattern in each register a Windows function must keep, and returns those
/// registers: XMM6 to XMM15, RSI, RDI.
fn registers_around(m: &mut Machine) -> (u32, [[u32; 4]; 10], [u64; 2]) {
    let mut v: [[u32; 4]; 10] = std::array::from_fn(|i| [0x600 + i as u32; 4]);
    let mut g = [0x5151_5151_5151u64, 0xD1D1_D1D1_D1D1];
    let result: u32;
    // SAFETY: a plain call with 32 bytes of shadow space on an aligned stack; every register it may
    // change is named.
    unsafe {
        std::arch::asm!(
            "movups xmm6, [r12]",
            "movups xmm7, [r12 + 0x10]",
            "movups xmm8, [r12 + 0x20]",
            "movups xmm9, [r12 + 0x30]",
            "movups xmm10, [r12 + 0x40]",
            "movups xmm11, [r12 + 0x50]",
            "movups xmm12, [r12 + 0x60]",
            "movups xmm13, [r12 + 0x70]",
            "movups xmm14, [r12 + 0x80]",
            "movups xmm15, [r12 + 0x90]",
            "mov r14, rsp",
            "and rsp, -16",
            "sub rsp, 0x20",
            "call {call}",
            "mov rsp, r14",
            "movups [r12], xmm6",
            "movups [r12 + 0x10], xmm7",
            "movups [r12 + 0x20], xmm8",
            "movups [r12 + 0x30], xmm9",
            "movups [r12 + 0x40], xmm10",
            "movups [r12 + 0x50], xmm11",
            "movups [r12 + 0x60], xmm12",
            "movups [r12 + 0x70], xmm13",
            "movups [r12 + 0x80], xmm14",
            "movups [r12 + 0x90], xmm15",
            call = sym call_guest,
            in("r12") v.as_mut_ptr(),
            in("rcx") m,
            out("r14") _,
            inout("rsi") g[0],
            inout("rdi") g[1],
            lateout("rax") result,
            out("xmm6") _, out("xmm7") _, out("xmm8") _, out("xmm9") _, out("xmm10") _,
            out("xmm11") _, out("xmm12") _, out("xmm13") _, out("xmm14") _, out("xmm15") _,
            clobber_abi("system"),
        );
    }
    (result, v, g)
}

#[test]
fn callee_saved_vector_registers_survive() {
    let _g = lock();
    let mut m = machine();
    let kept = (
        std::array::from_fn(|i| [0x600 + i as u32; 4]),
        [0x5151_5151_5151u64, 0xD1D1_D1D1_D1D1],
    );
    // The guest changes all it can reach, then returns; then the same, ended by a fault.
    for fault in [false, true] {
        place(&mut m, CODE, |a| {
            for r in [xmm0, xmm1, xmm2, xmm3, xmm4, xmm5, xmm6, xmm7] {
                a.xorps(r, r)?;
            }
            a.mov(esi, 1)?;
            a.mov(edi, 2)?;
            a.mov(eax, 42)?;
            if fault {
                a.mov(eax, dword_ptr(4))?;
            }
            a.ret()
        });
        let (result, v, g) = registers_around(&mut m);
        assert_eq!(result, if fault { 0xDEAD } else { 42 });
        assert_eq!((v, g), kept, "ended by a fault: {fault}");
    }
}

/// A fault that has no number of its own is reported by Windows' number for it.
#[test]
fn a_breakpoint_is_reported_by_its_code() {
    let _g = lock();
    let mut m = machine();
    m.mem_mut().write_bytes(CODE, &[0xCC, 0xC3]).unwrap();
    let e = m.call(CODE, &[]).unwrap_err().to_string();
    assert!(
        e.contains("exception 0x80000003 in guest code at 0x00400000"),
        "{e}"
    );
    // The machine still works.
    m.mem_mut()
        .write_bytes(CODE, &[0xB8, 42, 0, 0, 0, 0xC3])
        .unwrap();
    assert_eq!(m.call(CODE, &[]), Ok(42));
}

/// The trap flag is the guest's to set, and must not follow it into the host.
#[test]
fn a_single_step_is_reported_by_its_code() {
    let _g = lock();
    let mut m = machine();
    place(&mut m, CODE, |a| {
        a.pushfd()?;
        a.or(dword_ptr(esp), 0x100)?;
        a.popfd()?;
        a.nop()?;
        a.ret()
    });
    let e = m.call(CODE, &[]).unwrap_err().to_string();
    assert!(
        e.contains("exception 0x80000004 in guest code at 0x0040000a"),
        "{e}"
    );
    m.mem_mut()
        .write_bytes(CODE, &[0xB8, 42, 0, 0, 0, 0xC3])
        .unwrap();
    assert_eq!(m.call(CODE, &[]), Ok(42));
}

/// A patched `cpuid` answers from the table; other illegal code at the same place is the guest's.
#[test]
fn only_a_patched_cpuid_is_answered() {
    let _g = lock();
    let mut m = machine();
    assert_eq!(m.native_cpuid_mode(), Some(CpuidMode::Patched));
    // mov eax, 1; cpuid; ret, with an instruction no CPU knows in the second round.
    m.mem_mut()
        .write_bytes(CODE, &[0xB8, 1, 0, 0, 0, 0x0F, 0xA2, 0xC3])
        .unwrap();
    assert_eq!(patch_cpuid_range(&mut m, CODE, 8), Ok(1));
    assert_eq!(m.call(CODE, &[]), Ok(cpuid_table(1)[0]));
    m.mem_mut().write_bytes(CODE + 5, &[0x0F, 0xFF]).unwrap();
    let e = m.call(CODE, &[]);
    assert!(
        matches!(e, Err(ExecError::Unsupported { eip, .. }) if eip == CODE + 5),
        "{e:?}"
    );
}

/// What Windows cannot do yet is refused, not ignored.
#[test]
fn the_missing_parts_are_refused() {
    let _g = lock();
    let opts = x86_jit::native::NativeOptions {
        virtual_tsc: true,
        ..Default::default()
    };
    let e = Machine::new_native_with(GuestMemory::new_identity().unwrap(), opts)
        .err()
        .expect("no virtual counter yet");
    assert!(e.to_string().contains("time stamp"), "{e}");
}

/// Another thread reads the registers up to a thousand times a second, for two seconds at least: the guest's sum
/// comes out as without it, and every look finds the thread.
#[test]
fn reading_registers_a_thousand_times_a_second_changes_nothing() {
    use x86_jit::native::{ThreadHandle, read_registers};
    let _g = lock();
    let mut m = machine();
    // sum = sum * 33 + [fs:18] + counter, with the sum on the stack and the x87 stack in use.
    place(&mut m, CODE, |a| {
        let mut top = a.create_label();
        a.push(ebx)?;
        a.mov(ecx, 2_000_000)?;
        a.mov(eax, 5381)?;
        a.fld1()?;
        a.set_label(&mut top)?;
        a.push(eax)?;
        a.shl(eax, 5)?;
        a.pop(edx)?;
        a.add(eax, edx)?;
        a.add(eax, dword_ptr(0x18).fs())?;
        a.add(eax, ecx)?;
        a.fld1()?;
        a.faddp(st1, st0)?;
        a.dec(ecx)?;
        a.jnz(top)?;
        a.fistp(dword_ptr(DATA))?;
        a.xor(eax, dword_ptr(DATA))?;
        a.pop(ebx)?;
        a.ret()
    });
    let want = m.call(CODE, &[]).unwrap();
    assert_eq!(m.mem().read_u32(DATA), Ok(2_000_001));
    let (thread, done) = (ThreadHandle::current().unwrap(), AtomicBool::new(false));
    assert_eq!(read_registers(&thread), None, "a thread cannot look at itself");
    let count = AtomicU32::new(0);
    let (looks, inside) = std::thread::scope(|s| {
        let looker = s.spawn(|| {
            let (mut looks, mut inside) = (0u32, 0u32);
            while !done.load(SeqCst) {
                let r = read_registers(&thread).expect("the thread is there");
                looks += 1;
                count.store(looks, SeqCst);
                if r.in_guest_code() && (u64::from(CODE)..u64::from(CODE) + 0x100).contains(&r.rip) {
                    inside += 1;
                    assert!(r.at_rsp.is_some(), "{r:x?}");
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            (looks, inside)
        });
        let t = Instant::now();
        let mut wrong = None;
        // On a busy PC it takes longer; the deadline ends it.
        while (t.elapsed() < Duration::from_secs(2) || count.load(SeqCst) < 1000) && wrong.is_none() {
            wrong = Some(m.call(CODE, &[])).filter(|got| *got != Ok(want));
        }
        done.store(true, SeqCst);
        let seen = looker.join().unwrap();
        assert_eq!(wrong, None, "want {want:#x}");
        seen
    });
    assert!(inside * 2 > looks, "{inside} of {looks} looks in the guest's code");
}

/// The main guest stack's limit.
const LIMIT: u32 = 0x0010_0000;

fn overflow(m: &mut Machine, at: u32) {
    let e = m.call(at, &[]).unwrap_err().to_string();
    assert!(e.contains("stack overflow") && e.contains(&format!("0x{:04x}", at >> 16)), "{e}");
}

/// Reported with the place in the game's code, and the process lives: it makes another machine.
#[test]
fn a_runaway_recursion_is_reported_as_a_stack_overflow() {
    let _g = lock();
    for _ in 0..2 {
        let mut m = machine();
        // Nothing of the machine before it is left: a call through the host works.
        let host = m.register_host("test.dll", "nothing", |_| Ok(HostRet::Ret));
        place(&mut m, CODE, |a| {
            a.mov(eax, host)?;
            a.call(eax)?;
            a.mov(eax, 7)?;
            a.ret()
        });
        assert_eq!(m.call(CODE, &[]), Ok(7));
        place(&mut m, CODE, |a| {
            let mut top = a.create_label();
            a.set_label(&mut top)?;
            a.push(eax)?;
            a.call(top)
        });
        overflow(&mut m, CODE);
        let ctx = m.native_last_context().expect("for the crash bundle");
        assert!((CODE..CODE + 0x10).contains(&ctx.eip), "{ctx:x?}");
        assert!((LIMIT - 0x9000..LIMIT).contains(&ctx.gpr[4]), "{ctx:x?}");
    }
}

/// The guest calls the host, which calls the guest again, as a window procedure does.
#[test]
fn a_recursion_through_the_host_is_reported_as_a_stack_overflow() {
    let _g = lock();
    let mut m = machine();
    let host = m.register_host("test.dll", "again", |m| {
        m.call(CODE, &[])?;
        Ok(HostRet::Ret)
    });
    // A frame of 16 KiB whose pages are touched in order.
    place(&mut m, CODE, |a| {
        for _ in 0..4 {
            a.sub(esp, 0xFFC)?;
            a.push(eax)?;
        }
        a.mov(eax, host)?;
        a.call(eax)?;
        a.add(esp, 0x4000)?;
        a.ret()
    });
    overflow(&mut m, CODE);
    // Whoever goes on after the error hears of the same place again.
    let again = m.call(CODE, &[]).unwrap_err().to_string();
    assert_eq!(m.call(HANDLER, &[]).unwrap_err().to_string(), again);
}

/// A guest thread's stack, as `win-api` makes one.
#[test]
fn a_guest_thread_has_the_same_guard() {
    let _g = lock();
    let mut m = machine();
    let spare = m.stack_spare();
    let (base, size) = (0x0500_0000, 0x1_0000);
    m.mem_mut().map(base, spare + size, Prot::RW).unwrap();
    m.guard_guest_stack(base + spare).unwrap();
    place(&mut m, CODE, |a| {
        let mut top = a.create_label();
        a.mov(esp, base + spare + size)?;
        a.set_label(&mut top)?;
        a.push(eax)?;
        a.jmp(top)
    });
    overflow(&mut m, CODE);
}

#[test]
fn the_limit_the_guest_sees_is_unchanged() {
    let _g = lock();
    let mut m = machine();
    let teb = m.cpu().fs_base;
    assert_eq!(m.mem().read_u32(teb + 8), Ok(LIMIT));
    // The whole stack down to the limit is the guest's.
    place(&mut m, CODE, |a| {
        a.mov(ecx, esp)?;
        a.mov(esp, LIMIT + 4)?;
        a.push(7)?;
        a.pop(eax)?;
        a.mov(esp, ecx)?;
        a.ret()
    });
    assert_eq!(m.call(CODE, &[]), Ok(7));
}

/// The FS base is lost with the stack pointer near the limit, on both sides of it: Windows then writes its
/// record of the fault into the spare.
#[test]
fn an_fs_repair_near_the_limit_works() {
    let _g = lock();
    let mut m = machine();
    let teb = m.cpu().fs_base;
    for at in (LIMIT - 0x4000..=LIMIT + 0x2000).step_by(0x100) {
        place(&mut m, CODE, |a| {
            a.mov(ecx, esp)?;
            a.mov(esp, at)?;
            a.mov(eax, 0x2B)?;
            a.mov(fs, ax)?; // a selector whose base is 0
            a.mov(eax, dword_ptr(0x18).fs())?;
            a.mov(esp, ecx)?;
            a.ret()
        });
        let before = fs_repairs();
        assert_eq!(m.call(CODE, &[]), Ok(teb), "esp {at:#x}");
        assert!(fs_repairs() > before, "esp {at:#x}: the base was not lost");
    }
}
