//! Guest memory checks by the host MMU (Linux x86-64; `RS3_HWCHECK=0` turns them off).
//!
//! Translated code accesses guest memory without the page-bitmap test. Unmapped guest pages
//! are inaccessible host pages (the reservation is `PROT_NONE` until mapped), so a bad access
//! faults in hardware. The `SIGSEGV` handler accepts only faults whose instruction lies in the
//! JIT arena and whose address lies in the guest reservation. It records them and resumes at
//! [`rs3_jit_recover`], which unwinds to [`rs3_jit_enter`] (only translated frames lie between
//! them) and returns [`crate::lift::EXIT_HWFAULT`]. The dispatcher then maps the host
//! instruction to its guest instruction (the translator's trap table) and raises the fault as
//! the software check would. Any other fault goes to the handler installed before ours.

use std::cell::Cell;
use std::ptr::null_mut;
use std::sync::Once;

use crate::cpu::Cpu;
use crate::lift::{EXIT_HWFAULT, EnterFn};

/// One entry into translated code: where to unwind to, what counts as ours, what faulted.
#[repr(C)]
pub(crate) struct JmpBuf {
    /// Host stack pointer inside [`rs3_jit_enter`] (set by it; read by [`rs3_jit_recover`]).
    rsp: usize,
    mem_lo: usize,
    mem_hi: usize,
    code_lo: usize,
    code_hi: usize,
    /// Set by the handler: the faulting host instruction, host address, and whether a write.
    pub pc: usize,
    pub addr: usize,
    pub write: bool,
}

impl JmpBuf {
    pub(crate) fn new(mem: (usize, usize), code: (usize, usize)) -> Self {
        Self {
            rsp: 0,
            mem_lo: mem.0,
            mem_hi: mem.1,
            code_lo: code.0,
            code_hi: code.1,
            pc: 0,
            addr: 0,
            write: false,
        }
    }
}

thread_local! {
    /// The innermost active entry on this thread (entries nest when a hosted call runs guest
    /// code). Const-initialised without a destructor, so the handler may read it.
    static CURRENT: Cell<*mut JmpBuf> = const { Cell::new(null_mut()) };
}

std::arch::global_asm!(
    ".text",
    ".globl rs3_jit_enter",
    ".p2align 4",
    // rs3_jit_enter(jb: rdi, enter: rsi, cpu: rdx, code: rcx) -> eax
    "rs3_jit_enter:",
    "push rbp",
    "push rbx",
    "push r12",
    "push r13",
    "push r14",
    "push r15",
    "sub rsp, 8",
    "mov [rdi], rsp",
    "mov rax, rsi",
    "mov rdi, rdx",
    "mov rsi, rcx",
    "call rax",
    "2:",
    "add rsp, 8",
    "pop r15",
    "pop r14",
    "pop r13",
    "pop r12",
    "pop rbx",
    "pop rbp",
    "ret",
    ".globl rs3_jit_recover",
    ".p2align 4",
    // rs3_jit_recover(jb: rdi): back to rs3_jit_enter's frame, returning EXIT_HWFAULT.
    "rs3_jit_recover:",
    "mov rsp, [rdi]",
    "mov eax, {code}",
    "jmp 2b",
    code = const EXIT_HWFAULT,
);

unsafe extern "C" {
    fn rs3_jit_enter(jb: *mut JmpBuf, enter: EnterFn, cpu: *mut Cpu, code: usize) -> u32;
    fn rs3_jit_recover();
}

/// Runs translated code through `enter` with hardware fault recovery.
///
/// # Safety
/// As calling `enter(cpu, code)` directly; `jb` must stay valid for the call.
pub(crate) unsafe fn run(jb: *mut JmpBuf, enter: EnterFn, cpu: *mut Cpu, code: usize) -> u32 {
    install();
    let prev = CURRENT.replace(jb);
    // SAFETY: caller contract; the handler only redirects faults inside this call.
    let r = unsafe { rs3_jit_enter(jb, enter, cpu, code) };
    CURRENT.set(prev);
    r
}

static mut PREVIOUS: Option<libc::sigaction> = None;

fn install() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: plain sigaction setup; PREVIOUS is written once, before the handler can run.
        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = handler as *const () as usize;
            sa.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
            libc::sigemptyset(&mut sa.sa_mask);
            let mut old: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(libc::SIGSEGV, &sa, &mut old) == 0 {
                PREVIOUS = Some(old);
            }
        }
    });
}

unsafe extern "C" fn handler(sig: libc::c_int, info: *mut libc::siginfo_t, ctx: *mut libc::c_void) {
    // A native guest fault: the FS base is the guest's, so Rust thread-locals are out of reach.
    // It is never ours; hand it on before touching any.
    // SAFETY: the kernel hands a valid ucontext.
    if unsafe { crate::native::in_guest_code(ctx) } {
        // SAFETY: as below.
        unsafe { chain(sig, info, ctx) };
        return;
    }
    let jb = CURRENT.try_with(Cell::get).unwrap_or(null_mut());
    // SAFETY: the kernel hands a valid siginfo and ucontext; `jb` is live while CURRENT names it.
    unsafe {
        if !jb.is_null() {
            let uc = ctx.cast::<libc::ucontext_t>();
            let g = &mut (*uc).uc_mcontext.gregs;
            let pc = g[libc::REG_RIP as usize] as usize;
            let addr = (*info).si_addr() as usize;
            let j = &mut *jb;
            if (j.code_lo..j.code_hi).contains(&pc) && (j.mem_lo..j.mem_hi).contains(&addr) {
                j.pc = pc;
                j.addr = addr;
                j.write = g[libc::REG_ERR as usize] & 2 != 0;
                g[libc::REG_RIP as usize] = rs3_jit_recover as *const () as i64;
                g[libc::REG_RDI as usize] = jb as i64;
                return;
            }
        }
        chain(sig, info, ctx);
    }
}

/// Hands a fault that isn't ours to whatever handled `SIGSEGV` before.
unsafe fn chain(sig: libc::c_int, info: *mut libc::siginfo_t, ctx: *mut libc::c_void) {
    // SAFETY: PREVIOUS was set before our handler was installed and never changes.
    unsafe {
        let Some(prev) = (&raw const PREVIOUS).as_ref().and_then(Option::as_ref) else {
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
            f(sig, info, ctx);
        } else {
            let f: unsafe extern "C" fn(libc::c_int) = std::mem::transmute(h);
            f(sig);
        }
    }
}
