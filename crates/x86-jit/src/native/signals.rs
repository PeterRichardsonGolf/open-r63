//! Signals in native mode.
//!
//! **Guest faults.** A fault in 32-bit guest code (CS `0x23`) arrives as SIGSEGV, SIGBUS,
//! SIGFPE, SIGILL or SIGTRAP on our 64-bit handler, with the guest FS still loaded. The handler
//! puts the host FS base back, copies the guest state and fault details into the context block,
//! and rewrites the signal frame so that `sigreturn` lands in the 64-bit `landing` stub (CS
//! `0x33`, the host RSP saved by `enter`, the host FP modes). `enter` then returns normally and
//! the run loop dispatches the fault to guest SEH as ordinary code, never inside the handler.
//! Faults anywhere else go to whatever handled the signal before.
//!
//! **Host signal handlers** that may interrupt guest code (a profiler's timer, for instance)
//! must run their body through [`with_host_fs`], which restores the host FS base (Rust TLS) for
//! the body and gives the guest its own back afterwards.

use std::ptr::null_mut;
use std::sync::Once;
use std::sync::atomic::{AtomicU32, Ordering};

use super::run::{CTX_PAGE, STUB_PAGE};
use super::stubs::{Ctx, USER_CS, USER32_CS};

/// `exit_eip` after a guest fault.
pub(crate) const FAULT_EXIT: u32 = 0xFFFF_FFFC;
/// `__USER_DS`, also the user stack segment.
const USER_DS: u64 = 0x2B;

const SIGNALS: [libc::c_int; 6] = [
    libc::SIGSEGV,
    libc::SIGBUS,
    libc::SIGFPE,
    libc::SIGILL,
    libc::SIGTRAP,
    // The hang watchdog's timer (see `watchdog.rs`); only an armed native call raises it.
    libc::SIGXCPU,
];

static mut PREVIOUS: [Option<libc::sigaction>; 6] = [None; 6];
static LANDING: AtomicU32 = AtomicU32::new(0);

/// Installs the fault handler once per process. `landing` is the 64-bit landing stub.
pub(crate) fn install(landing: u32) {
    LANDING.store(landing, Ordering::Release);
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: plain sigaction setup; PREVIOUS is written before the handler can run.
        unsafe {
            for (i, &sig) in SIGNALS.iter().enumerate() {
                let mut sa: libc::sigaction = std::mem::zeroed();
                sa.sa_sigaction = handler as *const () as usize;
                // No SA_NODEFER: a fault inside the handler must kill the process at once, not
                // recurse until the alternate stack is gone.
                sa.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
                libc::sigemptyset(&mut sa.sa_mask);
                // A profiler's SIGPROF waits until the handler returns: inside it the host code
                // may run with the guest's FS base (a trapped `rdtsc` or `cpuid` is answered
                // there), which a host-side sampler cannot tell from host code, and both would
                // share one signal stack (a nested sampler overflowed it in debug builds).
                libc::sigaddset(&mut sa.sa_mask, libc::SIGPROF);
                let mut old: libc::sigaction = std::mem::zeroed();
                if libc::sigaction(sig, &sa, &mut old) == 0 {
                    PREVIOUS[i] = Some(old);
                }
            }
        }
    });
}

/// The interrupted code segment and instruction pointer.
///
/// # Safety
/// `uc` is the kernel's `ucontext_t`.
unsafe fn cs_and_rip(uc: *const libc::ucontext_t) -> (u64, u64) {
    // SAFETY: caller contract.
    let g = unsafe { &(*uc).uc_mcontext.gregs };
    (
        g[libc::REG_CSGSFS as usize] as u64 & 0xFFFF,
        g[libc::REG_RIP as usize] as u64,
    )
}

/// Trap numbers of the exceptions a trapped `cpuid` or `rdtsc` (general protection) and a
/// patched `cpuid` site (invalid opcode) raise.
const TRAP_UD: i64 = 6;
const TRAP_GP: i64 = 13;

/// The second byte of the `0F xx` instruction that raised this signal, or `None` when the signal
/// is not one an instruction the handlers answer can raise.
///
/// Nothing is read unless the CPU fetched it. A page fault (which includes a jump to an unmapped
/// address, where RIP itself cannot be read) never gets as far as the read, and the second byte
/// is read only after a first byte that needs one: a one-byte instruction may end its page.
///
/// # Safety
/// `uc` is the kernel's `ucontext_t` for the signal `sig`.
pub(super) unsafe fn trapped_0f(sig: libc::c_int, uc: *const libc::ucontext_t) -> Option<u8> {
    // SAFETY: caller contract.
    let g = unsafe { &(*uc).uc_mcontext.gregs };
    let trap = match sig {
        libc::SIGSEGV => TRAP_GP,
        libc::SIGILL => TRAP_UD,
        _ => return None,
    };
    let rip = g[libc::REG_RIP as usize] as u64;
    // Some CPUs report a jump to a non-canonical address at the target, as general protection.
    if g[libc::REG_TRAPNO as usize] != trap || rip >> 47 != 0 {
        return None;
    }
    // SAFETY: the instruction at RIP was fetched and decoded before it raised a general
    // protection or invalid opcode exception, so its bytes are mapped; `0F` is never a whole
    // instruction.
    unsafe {
        let p = rip as *const u8;
        (p.read() == 0x0F).then(|| p.add(1).read())
    }
}

/// Whether the interrupted code may run with the guest's FS base: 32-bit guest code, or the
/// first instructions of the 64-bit `landing` stub before it restores the host base.
fn guest_fs_possible(cs: u64, rip: u64) -> bool {
    cs == u64::from(USER32_CS) || (u64::from(STUB_PAGE)..1 << 32).contains(&rip)
}

fn rdfsbase() -> u64 {
    let v: u64;
    // SAFETY: FSGSBASE is enabled (checked by the probe before native mode starts).
    unsafe { std::arch::asm!("rdfsbase {}", out(reg) v, options(nomem, nostack)) };
    v
}

fn wrfsbase(v: u64) {
    // SAFETY: as above; the value is a base this process used before.
    unsafe { std::arch::asm!("wrfsbase {}", in(reg) v, options(nomem, nostack)) };
}

/// Runs `f` with the host FS base when the signal interrupted guest code, so `f` may use Rust
/// thread-locals; the guest's base is back on return. Outside guest code it just runs `f`.
///
/// # Safety
/// `uc` is the `ucontext_t` the kernel passed to the calling signal handler.
pub unsafe fn with_host_fs<R>(uc: *mut libc::c_void, f: impl FnOnce() -> R) -> R {
    // SAFETY: caller contract.
    let (cs, rip) = unsafe { cs_and_rip(uc.cast()) };
    if !guest_fs_possible(cs, rip) {
        return f();
    }
    let saved = rdfsbase();
    // SAFETY: the context block is mapped while native mode exists, and native mode is the only
    // way guest code runs in this process.
    let host = unsafe { (*(CTX_PAGE as usize as *const Ctx)).host_fsbase };
    wrfsbase(host);
    let r = f();
    wrfsbase(saved);
    r
}

/// Whether a signal interrupted the guest side of native execution: 32-bit guest code (CS
/// `0x23`) or the stubs, where the FS base or the stack pointer may be the guest's. A handler
/// there must not touch Rust thread-locals (see [`with_host_fs`]) or trust RSP.
///
/// # Safety
/// `uc` is the `ucontext_t` the kernel passed to the calling signal handler.
pub unsafe fn in_guest_code(uc: *const libc::c_void) -> bool {
    // SAFETY: caller contract.
    let (cs, rip) = unsafe { cs_and_rip(uc.cast()) };
    guest_fs_possible(cs, rip)
}

/// The guest's ESP when a signal interrupted guest code with the guest's stack loaded (guest
/// code and the thunk slots), so the words there may be read. `None` in the stubs, whose first
/// instructions run on the other side's stack pointer, and outside the guest side.
///
/// # Safety
/// `uc` is the `ucontext_t` the kernel passed to the calling signal handler.
pub unsafe fn guest_esp(uc: *const libc::c_void) -> Option<u32> {
    // SAFETY: caller contract.
    let (cs, rip) = unsafe { cs_and_rip(uc.cast()) };
    if cs != u64::from(USER32_CS) || rip >= u64::from(STUB_PAGE) && rip < 1 << 32 {
        return None;
    }
    // SAFETY: caller contract.
    Some(unsafe { (*uc.cast::<libc::ucontext_t>()).uc_mcontext.gregs[libc::REG_RSP as usize] } as u32)
}

unsafe extern "C" fn handler(sig: libc::c_int, info: *mut libc::siginfo_t, ucv: *mut libc::c_void) {
    let uc = ucv.cast::<libc::ucontext_t>();
    // SAFETY: the kernel hands a valid siginfo and ucontext.
    unsafe {
        // A trapped `cpuid` (or a patched site) is answered in place, guest or host.
        if (sig == libc::SIGSEGV || sig == libc::SIGILL) && super::cpuid::emulate(sig, uc) {
            return;
        }
        // A trapped `rdtsc` (virtual TSC): the guest clock for the guest, the real TSC for us.
        if sig == libc::SIGSEGV && super::tsc::emulate(uc) {
            return;
        }
        let (cs, rip) = cs_and_rip(uc);
        if sig == libc::SIGXCPU {
            // The watchdog: the run loop ends the call at its next crossing. A guest spinning in
            // its own code is taken to the landing now; in the stubs (either stack may be loaded)
            // the next tick decides.
            super::watchdog::FIRED.store(true, Ordering::Release);
            if cs != u64::from(USER32_CS) || (u64::from(STUB_PAGE)..1 << 32).contains(&rip) {
                return;
            }
        } else if cs != u64::from(USER32_CS) {
            chain(sig, info, ucv);
            return;
        }
        let c = &mut *(CTX_PAGE as usize as *mut Ctx);
        wrfsbase(c.host_fsbase);
        let g = &mut (*uc).uc_mcontext.gregs;
        let r = |i: libc::c_int| g[i as usize] as u32;
        c.gpr = [
            r(libc::REG_RAX),
            r(libc::REG_RCX),
            r(libc::REG_RDX),
            r(libc::REG_RBX),
            r(libc::REG_RSP),
            r(libc::REG_RBP),
            r(libc::REG_RSI),
            r(libc::REG_RDI),
        ];
        c.eflags = r(libc::REG_EFL);
        c.eip = r(libc::REG_RIP);
        c.fault_sig = sig as u32;
        c.fault_trap = r(libc::REG_TRAPNO);
        c.fault_err = r(libc::REG_ERR);
        c.fault_addr = (*info).si_addr() as usize as u32;
        c.exit_eip = FAULT_EXIT;
        let fp = (*uc).uc_mcontext.fpregs;
        if !fp.is_null() {
            c.guest_cw = (*fp).cwd;
            c.guest_mxcsr = (*fp).mxcsr;
            (*fp).cwd = c.host_cw;
            (*fp).mxcsr = c.host_mxcsr;
        }
        // Return into the 64-bit landing on the host stack.
        // The landing runs with clean flags: no guest TF (a trap at the landing), DF or AC.
        g[libc::REG_EFL as usize] = 0x202;
        g[libc::REG_RIP as usize] = i64::from(LANDING.load(Ordering::Acquire));
        g[libc::REG_RSP as usize] = c.host_rsp as i64;
        let csgsfs = g[libc::REG_CSGSFS as usize] as u64;
        let csgsfs = (csgsfs & 0x0000_FFFF_FFFF_0000) | u64::from(USER_CS) | (USER_DS << 48);
        g[libc::REG_CSGSFS as usize] = csgsfs as i64;
    }
}

/// Hands a signal that isn't a guest fault to whatever handled it before.
unsafe fn chain(sig: libc::c_int, info: *mut libc::siginfo_t, uc: *mut libc::c_void) {
    let Some(i) = SIGNALS.iter().position(|&s| s == sig) else {
        return;
    };
    // SAFETY: PREVIOUS was set before our handler was installed and never changes.
    unsafe {
        let Some(prev) = (&raw const PREVIOUS[i]).as_ref().and_then(Option::as_ref) else {
            libc::signal(sig, libc::SIG_DFL);
            return;
        };
        let h = prev.sa_sigaction;
        if h == libc::SIG_DFL || h == libc::SIG_IGN {
            // Back to the default action; the faulting instruction runs again and dies.
            libc::sigaction(sig, prev, null_mut());
        } else if prev.sa_flags & libc::SA_SIGINFO != 0 {
            let f: unsafe extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void) =
                std::mem::transmute(h);
            f(sig, info, uc);
        } else {
            let f: unsafe extern "C" fn(libc::c_int) = std::mem::transmute(h);
            f(sig);
        }
    }
}

/// An LDT entry for a 32-bit data segment at `base` (4 KiB, byte granular), as FS for a guest
/// thread's TEB. Returns its selector (`(entry << 3) | 7`: LDT, ring 3).
pub(crate) fn ldt_set(entry: u32, base: u32) -> Result<u16, crate::ExecError> {
    #[repr(C)]
    struct UserDesc {
        entry_number: u32,
        base_addr: u32,
        limit: u32,
        flags: u32,
    }
    // seg_32bit (bit 0) | useable (bit 6); contents 0 (data), writable, present, byte limit.
    let d = UserDesc {
        entry_number: entry,
        base_addr: base,
        limit: 0xFFF,
        flags: 1 | (1 << 6),
    };
    // SAFETY: modify_ldt(1, desc, sizeof desc) writes one LDT entry from our struct.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_modify_ldt,
            1,
            &raw const d,
            std::mem::size_of::<UserDesc>(),
        )
    };
    if rc == 0 {
        Ok(((entry << 3) | 7) as u16)
    } else {
        Err(crate::ExecError::Host(format!(
            "modify_ldt for a TEB at 0x{base:08x}: {}",
            std::io::Error::last_os_error()
        )))
    }
}
