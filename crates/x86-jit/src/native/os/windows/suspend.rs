//! The only place that suspends a thread: to read where the game's thread is (the sampler), and to take
//! a runaway guest out of its code (the watchdog).
//!
//! **While the thread is suspended it may hold any lock of the process, the heap's too.** Until it is
//! resumed nothing here may allocate, lock, print or panic: only the system calls below, on buffers made
//! before.
//!
//! **A 32-bit context is never written back.** Windows resumes a thread in 64-bit code only, so a guest
//! that is only looked at is resumed as it is, and one that is stopped goes on in the 64-bit landing.

use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, DuplicateHandle, FILETIME, HANDLE};
use windows_sys::Win32::System::Diagnostics::Debug::{
    CONTEXT, CONTEXT_CONTROL_AMD64, CONTEXT_EXCEPTION_ACTIVE_AMD64,
    CONTEXT_EXCEPTION_REPORTING_AMD64, CONTEXT_EXCEPTION_REQUEST_AMD64,
    CONTEXT_FLOATING_POINT_AMD64, CONTEXT_INTEGER_AMD64, CONTEXT_SERVICE_ACTIVE_AMD64,
    GetThreadContext, ReadProcessMemory, SetThreadContext,
};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, GetCurrentThreadId, GetThreadTimes, ResumeThread, SuspendThread,
    THREAD_GET_CONTEXT, THREAD_QUERY_INFORMATION, THREAD_SET_CONTEXT, THREAD_SUSPEND_RESUME,
};
use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;

use super::faults;
use crate::native::run::STUB_PAGE;
use crate::native::stubs::USER32_CS;

/// A thread of this process, for another one to look at.
#[derive(Debug)]
pub struct ThreadHandle {
    handle: usize,
    id: u32,
}

impl ThreadHandle {
    /// The calling thread.
    pub fn current() -> std::io::Result<Self> {
        let mut own: HANDLE = std::ptr::null_mut();
        let rights = THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_SET_CONTEXT | THREAD_QUERY_INFORMATION;
        // SAFETY: turns the pseudo handles of this process and thread into a real one.
        let ok = unsafe {
            DuplicateHandle(GetCurrentProcess(), GetCurrentThread(), GetCurrentProcess(), &raw mut own, rights, 0, 0)
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: only asks.
        Ok(Self { handle: own as usize, id: unsafe { GetCurrentThreadId() } })
    }

    fn raw(&self) -> HANDLE {
        self.handle as HANDLE
    }

    /// The CPU time the thread has used, in steps of up to 16 ms.
    pub(super) fn cpu_time(&self) -> Option<Duration> {
        let mut t = [FILETIME::default(); 4];
        let [made, ended, kernel, user] = &mut t;
        // SAFETY: the handle is ours and may be asked; the four places are ours.
        if unsafe { GetThreadTimes(self.raw(), made, ended, kernel, user) } == 0 {
            return None;
        }
        let ticks = |f: FILETIME| u64::from(f.dwHighDateTime) << 32 | u64::from(f.dwLowDateTime);
        Some(Duration::from_nanos((ticks(t[2]) + ticks(t[3])).saturating_mul(100)))
    }

    /// The CPU cycles the thread has used.
    pub fn cycles(&self) -> Option<u64> {
        let mut n = 0;
        // SAFETY: as for `cpu_time`.
        (unsafe { QueryThreadCycleTime(self.raw(), &raw mut n) } != 0).then_some(n)
    }
}

impl Drop for ThreadHandle {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and nobody else has it.
        unsafe { CloseHandle(self.raw()) };
    }
}

/// Where a thread was. In 32-bit guest code (`cs` 0x23) the guest's registers are the lower halves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Regs {
    pub cs: u16,
    pub rip: u64,
    /// EAX, ECX, EDX, EBX, ESP, EBP, ESI, EDI.
    pub gpr: [u32; 8],
    pub eflags: u32,
    pub rsp: u64,
    pub rbp: u64,
    /// What the stack pointer points at: the caller, in a function that has pushed nothing.
    pub at_rsp: Option<u64>,
}

impl Regs {
    pub fn in_guest_code(&self) -> bool {
        u32::from(self.cs) == USER32_CS
    }
}

/// Windows wants it aligned so.
#[repr(C, align(16))]
struct Context(CONTEXT);

impl Context {
    fn new() -> Self {
        // SAFETY: plain numbers.
        let mut c: CONTEXT = unsafe { std::mem::zeroed() };
        c.ContextFlags = CONTEXT_CONTROL_AMD64
            | CONTEXT_INTEGER_AMD64
            | CONTEXT_FLOATING_POINT_AMD64
            | CONTEXT_EXCEPTION_REQUEST_AMD64;
        Self(c)
    }

    /// Whether the thread was in its own code, and not on the way into or out of the system. A context
    /// set there may be lost, or meet an exception that is just being delivered.
    fn settled(&self) -> bool {
        let f = self.0.ContextFlags;
        f & CONTEXT_EXCEPTION_REPORTING_AMD64 != 0
            && f & (CONTEXT_EXCEPTION_ACTIVE_AMD64 | CONTEXT_SERVICE_ACTIVE_AMD64) == 0
    }
}

/// Runs `f` with the thread suspended and its context read into `c`; `None` when the system refuses.
/// So it does when the thread is the calling one, which could never resume itself.
/// `f` is bound by the rules at the top of this file.
fn suspended<R>(thread: &ThreadHandle, c: &mut Context, f: impl FnOnce(&mut Context) -> R) -> Option<R> {
    // SAFETY: only asks.
    if thread.id == unsafe { GetCurrentThreadId() } {
        return None;
    }
    // SAFETY: the handle has these rights, and the thread is another one than this. It is resumed on every path: `f` does not panic. Reading the context waits
    // until the thread really stands still.
    unsafe {
        if SuspendThread(thread.raw()) == u32::MAX {
            return None;
        }
        // What `f` holds is dropped after the thread goes on, also when `f` never runs.
        let mut f = Some(f);
        let r = if GetThreadContext(thread.raw(), &raw mut c.0) != 0 { f.take().map(|f| f(c)) } else { None };
        ResumeThread(thread.raw());
        r
    }
}

/// The word at `at`, if it can be read without a trace. A thread may have moved its stack pointer into the
/// guard page of its stack and not have touched it yet: any read there, also one by the system, takes the
/// guard away, and the thread then dies where its stack should have grown.
fn word_at(at: u64) -> Option<u64> {
    let (at, len) = (at as usize, size_of::<u64>());
    // SAFETY: plain numbers.
    let mut about: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: asks about an address, whatever it is, into `about`.
    let said = unsafe { VirtualQuery(at as *const _, &raw mut about, size_of_val(&about)) };
    let end = (about.BaseAddress as usize).wrapping_add(about.RegionSize);
    if said == 0
        || about.State != MEM_COMMIT
        || about.Protect & (PAGE_GUARD | PAGE_NOACCESS) != 0
        || end.wrapping_sub(at) < len
    {
        return None;
    }
    let (mut word, mut got) = (0u64, 0usize);
    // SAFETY: reads 8 bytes of this process into `word`; the system says no where a plain read would fault.
    let ok = unsafe {
        ReadProcessMemory(GetCurrentProcess(), at as *const _, (&raw mut word).cast(), len, &raw mut got)
    };
    (ok != 0 && got == len).then_some(word)
}

/// Where the thread is. Nothing of it is changed. `None` for the calling thread.
pub fn read(thread: &ThreadHandle) -> Option<Regs> {
    // SAFETY: nothing is done meanwhile.
    unsafe { read_with(thread, || ()) }.map(|(r, ())| r)
}

/// [`read`], and what `during` gives while the thread stands still.
///
/// # Safety
/// The thread may hold any lock of the process, the heap's too: `during` must not allocate, free, lock, print or
/// panic.
pub unsafe fn read_with<T>(thread: &ThreadHandle, during: impl FnOnce() -> T) -> Option<(Regs, T)> {
    let mut c = Context::new();
    let (at_rsp, extra) = suspended(thread, &mut c, |c| (word_at(c.0.Rsp), during()))?;
    let c = &c.0;
    let regs = Regs {
        cs: c.SegCs,
        rip: c.Rip,
        gpr: [c.Rax, c.Rcx, c.Rdx, c.Rbx, c.Rsp, c.Rbp, c.Rsi, c.Rdi].map(|r| r as u32),
        eflags: c.EFlags,
        rsp: c.Rsp,
        rbp: c.Rbp,
        at_rsp,
    };
    Some((regs, extra))
}

/// While the thread stands still: when `still` says yes, takes it out of the guest's code to the landing, as
/// a fault does. False when it was not in guest code (or in the stubs, where either stack may be loaded).
/// `still` is bound by the rules at the top of this file.
pub(super) fn redirect_to_landing(thread: &ThreadHandle, still: impl FnOnce() -> bool) -> bool {
    let mut c = Context::new();
    suspended(thread, &mut c, |c| {
        if !still()
            || !c.settled()
            || u32::from(c.0.SegCs) != USER32_CS
            || (u64::from(STUB_PAGE)..1 << 32).contains(&c.0.Rip)
        {
            return false;
        }
        // The context block belongs to the thread that runs the guest, and that one stands still outside the
        // stubs. If the context cannot be set, what was written there means nothing.
        faults::stop(&mut c.0);
        c.0.ContextFlags = CONTEXT_CONTROL_AMD64 | CONTEXT_FLOATING_POINT_AMD64;
        // SAFETY: a 64-bit context: the landing on the host's stack.
        unsafe { SetThreadContext(thread.raw(), &raw const c.0) != 0 }
    }) == Some(true)
}
