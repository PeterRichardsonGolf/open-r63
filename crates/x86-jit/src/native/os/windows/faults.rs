//! Exceptions in native mode on Windows.
//!
//! **Guest faults.** A fault in 32-bit guest code (CS `0x23`) reaches our vectored exception handler
//! as 64-bit code on the guest's own stack. The handler copies the guest state and the fault into
//! the context block and changes the thread's context so that Windows resumes it in the 64-bit
//! `landing` stub, on the host's stack. The run loop then hands the fault to the guest's SEH as
//! ordinary code. A fault anywhere else is not ours: the next handler gets it.
//!
//! **The FS base.** Windows sets it to 0 at every context switch, so the guest's next `fs:[x]` reads
//! the first 64 KiB, where nothing is ever mapped. The handler puts the base back and runs the
//! instruction again. It looks at the base first: a null access of the guest with the base in
//! place is the guest's, and one with the base lost faults a second time and is the guest's then.
//!
//! **Back into 32-bit code.** Windows resumes a thread in 64-bit code only, whatever CS its context
//! has, so the way back is the `back_to_32` stub.
//!
//! **Rules for the handler.** It interrupts guest code at any instruction, on a stack that may be
//! nearly full: no allocation, no lock, no formatting, no panic, less than 4 KiB of its own frames.
//! Thread-locals without a destructor are fine, unlike on Linux: 64-bit Windows code finds them
//! through GS.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use windows_sys::Win32::Foundation::{
    EXCEPTION_ACCESS_VIOLATION, EXCEPTION_BREAKPOINT, EXCEPTION_GUARD_PAGE,
    EXCEPTION_ILLEGAL_INSTRUCTION,
    EXCEPTION_INT_DIVIDE_BY_ZERO, EXCEPTION_INT_OVERFLOW, EXCEPTION_PRIV_INSTRUCTION,
    EXCEPTION_SINGLE_STEP, STATUS_WX86_BREAKPOINT, STATUS_WX86_SINGLE_STEP,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, CONTEXT, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH,
    EXCEPTION_POINTERS, EXCEPTION_RECORD,
};

use super::stack_guard;
use crate::native::CpuidMode;
use crate::native::clock::CLOCK_CELLS;
use crate::native::cpuid::{is_patched_cpuid, mode};
use crate::native::tsc::{count_read, patched_len};
use crate::native::fault::{self, FAULT_EXIT};
use crate::native::run::CTX_PAGE;
use crate::native::stubs::{Ctx, Stubs, USER_CS, USER32_CS};

/// The user stack segment.
const USER_DS: u64 = 0x2B;
/// Nothing is ever mapped below this address, neither by Windows nor by guest memory.
const NULL_AREA: usize = 0x1_0000;
/// The frame `back_to_32` returns through, in the context block's page.
const FRAME: u32 = CTX_PAGE + 0xC00;
const _: () = assert!(
    CLOCK_CELLS as usize + std::mem::size_of::<crate::x87::VirtualClockCells>() <= FRAME as usize
);

/// The CPU's trap numbers, as Linux reports them with a signal.
const TRAP_DE: u32 = 0;
const TRAP_UD: u32 = 6;
const TRAP_GP: u32 = 13;
const TRAP_PF: u32 = 14;

static LANDING: AtomicU32 = AtomicU32::new(0);
static BACK_TO_32: AtomicU32 = AtomicU32::new(0);
static FS_REPAIRS: AtomicU64 = AtomicU64::new(0);

/// How often the guest found its FS base lost and got it back, since the process started.
pub fn fs_repairs() -> u64 {
    FS_REPAIRS.load(Ordering::Relaxed)
}

/// Installs the handler once per process, before those already there.
pub(crate) fn install(stubs: &Stubs) -> Result<(), crate::ExecError> {
    LANDING.store(stubs.landing, Ordering::Release);
    BACK_TO_32.store(stubs.back_to_32, Ordering::Release);
    static INSTALLED: OnceLock<bool> = OnceLock::new();
    // SAFETY: the handler is valid for the life of the process and takes only faults of 32-bit code,
    // which only a native machine runs.
    let ok = *INSTALLED
        .get_or_init(|| unsafe { !AddVectoredExceptionHandler(1, Some(handler)).is_null() });
    if ok {
        Ok(())
    } else {
        Err(crate::ExecError::Host(
            "native: Windows refused the exception handler".into(),
        ))
    }
}

fn rdfsbase() -> u64 {
    let v: u64;
    // SAFETY: allowed here (checked before native mode starts).
    unsafe { std::arch::asm!("rdfsbase {}", out(reg) v, options(nomem, nostack, preserves_flags)) };
    v
}

/// What a fault is in the numbers the run loop knows.
struct Kind {
    sig: i32,
    trap: u32,
    err: u32,
    addr: u32,
}

fn kind(r: &EXCEPTION_RECORD) -> Kind {
    let plain = |sig, trap| Kind {
        sig,
        trap,
        err: 0,
        addr: 0,
    };
    match r.ExceptionCode {
        EXCEPTION_ACCESS_VIOLATION => {
            let [how, addr, ..] = r.ExceptionInformation;
            // General protection (a bad selector, say) has no address: Windows gives -1.
            if r.NumberParameters < 2 || addr == usize::MAX {
                return plain(fault::ACCESS, TRAP_GP);
            }
            Kind {
                sig: fault::ACCESS,
                trap: TRAP_PF,
                // The page fault's "write" bit; 0 is a read and 8 a jump.
                err: if how == 1 { 2 } else { 0 },
                addr: addr as u32,
            }
        }
        // The CPU has one trap for both, and Linux one signal.
        EXCEPTION_INT_DIVIDE_BY_ZERO | EXCEPTION_INT_OVERFLOW => plain(fault::ARITHMETIC, TRAP_DE),
        EXCEPTION_ILLEGAL_INSTRUCTION | EXCEPTION_PRIV_INSTRUCTION => {
            plain(fault::ILLEGAL, TRAP_UD)
        }
        // For 32-bit code Windows has numbers of its own here; the program is to see the usual ones.
        STATUS_WX86_BREAKPOINT => plain(fault::TRAP, EXCEPTION_BREAKPOINT as u32),
        STATUS_WX86_SINGLE_STEP => plain(fault::TRAP, EXCEPTION_SINGLE_STEP as u32),
        other => plain(fault::TRAP, other as u32),
    }
}

unsafe extern "system" fn handler(e: *mut EXCEPTION_POINTERS) -> i32 {
    // SAFETY: Windows hands over valid pointers that nothing else uses meanwhile.
    let (r, c) = unsafe { (&*(*e).ExceptionRecord, &mut *(*e).ContextRecord) };
    let guard = r.ExceptionCode == EXCEPTION_GUARD_PAGE
        && r.NumberParameters >= 2
        && stack_guard::hit(r.ExceptionInformation[1]);
    if u32::from(c.SegCs) != USER32_CS {
        if guard {
            // A host function writes on the guest's stack. The guard is off now, so it can finish; the run loop
            // ends the call after it.
            return EXCEPTION_CONTINUE_EXECUTION;
        }
        return EXCEPTION_CONTINUE_SEARCH;
    }
    // SAFETY: only a native machine runs 32-bit code, and it keeps the context block mapped.
    let x = unsafe { &mut *(CTX_PAGE as usize as *mut Ctx) };
    let eip = c.Rip as u32;
    if guard || stack_guard::late(c.Rsp as u32) {
        leave(kind(r), c, x, eip);
        return EXCEPTION_CONTINUE_EXECUTION;
    }
    if r.ExceptionCode == EXCEPTION_ACCESS_VIOLATION
        && r.NumberParameters >= 2
        && r.ExceptionInformation[1] < NULL_AREA
        && rdfsbase() != x.guest_fsbase
    {
        FS_REPAIRS.fetch_add(1, Ordering::Relaxed);
        resume_at(c, x, eip);
        return EXCEPTION_CONTINUE_EXECUTION;
    }
    if r.ExceptionCode == EXCEPTION_ILLEGAL_INSTRUCTION
        && mode() == Some(CpuidMode::Patched)
        // SAFETY: the CPU has just reported the instruction at EIP as illegal.
        && unsafe { is_patched_cpuid(eip) }
    {
        let [a, b, cx, d] = crate::cpuid_table(c.Rax as u32);
        c.Rax = u64::from(a);
        c.Rbx = u64::from(b);
        c.Rcx = u64::from(cx);
        c.Rdx = u64::from(d);
        resume_at(c, x, eip.wrapping_add(2));
        return EXCEPTION_CONTINUE_EXECUTION;
    }
    if r.ExceptionCode == EXCEPTION_ILLEGAL_INSTRUCTION
        // SAFETY: as above.
        && let Some(len) = unsafe { patched_len(eip) }
    {
        count_read();
        // Atomics alone, or the host's clock, which `tsc_setup` has measured already.
        let t = crate::x87::guest_ns();
        c.Rax = t & 0xFFFF_FFFF;
        c.Rdx = t >> 32;
        if len == 3 {
            // `rdtscp` also names the processor: always the first, as on Linux.
            c.Rcx = 0;
        }
        resume_at(c, x, eip.wrapping_add(len));
        return EXCEPTION_CONTINUE_EXECUTION;
    }
    leave(kind(r), c, x, eip);
    EXCEPTION_CONTINUE_EXECUTION
}

/// Lets the guest go on at `eip`, with its FS base in place and all else as `c` has it.
fn resume_at(c: &mut CONTEXT, x: &Ctx, eip: u32) {
    let frame = [
        u64::from(eip),
        u64::from(USER32_CS),
        u64::from(c.EFlags),
        u64::from(c.Rsp as u32),
        USER_DS,
    ];
    // SAFETY: the frame's place in the context block's page belongs to this handler, and one
    // thread at a time runs guest code.
    unsafe { (FRAME as usize as *mut [u64; 5]).write(frame) };
    c.R8 = x.guest_fsbase;
    to_stub(c, &BACK_TO_32, u64::from(FRAME));
}

/// Turns the context of a thread that stands still in guest code into one that ends the call: not a fault
/// of the guest, the watchdog stops it. Bound by the rules of `suspend.rs`.
pub(super) fn stop(c: &mut CONTEXT) {
    // SAFETY: as in `handler`; the thread that uses the block stands still.
    let x = unsafe { &mut *(CTX_PAGE as usize as *mut Ctx) };
    let k = Kind { sig: fault::WATCHDOG, trap: 0, err: 0, addr: 0 };
    let eip = c.Rip as u32;
    leave(k, c, x, eip);
}

/// Records the guest's state and what stopped it, and takes the thread to the landing.
fn leave(k: Kind, c: &mut CONTEXT, x: &mut Ctx, eip: u32) {
    x.gpr = [
        c.Rax as u32,
        c.Rcx as u32,
        c.Rdx as u32,
        c.Rbx as u32,
        c.Rsp as u32,
        c.Rbp as u32,
        c.Rsi as u32,
        c.Rdi as u32,
    ];
    x.eflags = c.EFlags;
    x.eip = eip;
    x.fault_sig = k.sig as u32;
    x.fault_trap = k.trap;
    x.fault_err = k.err;
    x.fault_addr = k.addr;
    x.exit_eip = FAULT_EXIT;
    // SAFETY: both forms of this part of the context are plain numbers.
    let fp = unsafe { &mut c.Anonymous.FltSave };
    x.guest_cw = fp.ControlWord;
    x.guest_mxcsr = c.MxCsr;
    fp.ControlWord = x.host_cw;
    fp.MxCsr = x.host_mxcsr;
    c.MxCsr = x.host_mxcsr;
    to_stub(c, &LANDING, x.host_rsp);
}

/// Resumes the thread in a 64-bit stub, with clean flags: the guest may have DF, AC or TF set.
fn to_stub(c: &mut CONTEXT, stub: &AtomicU32, rsp: u64) {
    c.SegCs = USER_CS as u16;
    c.Rip = u64::from(stub.load(Ordering::Acquire));
    c.Rsp = rsp;
    c.EFlags = 0x202;
}
