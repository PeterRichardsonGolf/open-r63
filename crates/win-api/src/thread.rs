//! Cooperative guest threads on the single host thread.
//!
//! Each guest thread has its own stack, TEB (SEH chain, TLS slots, last error) and saved CPU
//! context. Threads switch only at blocking points: `Sleep`, `SwitchToThread`, waits on objects
//! that are not signalled, an empty `GetMessage`, and once per frame when the host calls
//! [`crate::run_other_threads`]. A blocked thread records what it waits for ([`Wait`]); the
//! scheduler skips it until that is ready or its deadline passes. A switch saves the running thread's context as it will resume (after the
//! call, or at the call again for a wait that must be retried), loads the next runnable
//! thread's, and continues there with [`HostRet::Jump`]; no Rust frame is held across a switch.
//! A thread routine's return lands on an exit thunk that marks it finished.

use crate::clock::Instant;

use guest_mem::Prot;
use x86_jit::{Cpu, ExecError, HostRet, Machine, SehStack, StaticTls, X87State};

use crate::kernel32::srw;
use crate::state_mut;

const STACK_SIZE: u32 = 0x10_0000;
/// Thread stacks and TEBs go above the heaps' floor.
const THREAD_FLOOR: u32 = 0x0400_0000;
const CREATE_SUSPENDED: u32 = 0x4;
const SEH_CHAIN_END: u32 = 0xFFFF_FFFF;
/// First thread id handed out; the main thread is `kernel32::proc::THREAD_ID`.
const FIRST_TID: u32 = 0x0000_0E00;

/// The CPU state a thread resumes with.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Context {
    gpr: [u32; 8],
    eip: u32,
    flags: u32,
    fs_base: u32,
    fpu: X87State,
    xmm: [[u32; 4]; 8],
    mxcsr: u32,
}

impl Context {
    fn capture(cpu: &Cpu) -> Self {
        Self {
            gpr: cpu.gpr,
            eip: cpu.eip,
            flags: cpu.flags,
            fs_base: cpu.fs_base,
            fpu: cpu.fpu,
            xmm: cpu.xmm,
            mxcsr: cpu.mxcsr,
        }
    }

    fn load(&self, cpu: &mut Cpu) {
        cpu.gpr = self.gpr;
        cpu.eip = self.eip;
        cpu.flags = self.flags;
        cpu.fs_base = self.fs_base;
        cpu.fpu = self.fpu;
        cpu.xmm = self.xmm;
        cpu.mxcsr = self.mxcsr;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunState {
    Runnable,
    Suspended,
    Finished(u32),
}

/// What a blocked thread waits for.
#[derive(Debug, Clone)]
pub(crate) enum Wait {
    /// `WaitFor*Objects`: any (or all) of these handles, until the deadline (none: forever).
    Objects {
        handles: Vec<u32>,
        all: bool,
        deadline: Option<Instant>,
    },
    /// `Sleep`: until the deadline.
    Sleep(Instant),
    /// `GetMessage` on an empty queue.
    Message,
    /// `EnterCriticalSection`: until this thread can have the section.
    CriticalSection(u32),
    /// `AcquireSRWLock*`: until the slim lock at `lock` can be taken.
    Srw { lock: u32, shared: bool },
    /// `SleepConditionVariableSRW`, not woken yet: until the deadline (none: forever). A wake
    /// turns it into [`Wait::Relock`]. The lowest `ticket` has waited longest.
    Condition {
        cv: u32,
        lock: u32,
        shared: bool,
        deadline: Option<Instant>,
        ticket: u64,
    },
    /// `SleepConditionVariableSRW`, woken or timed out: until it can have its lock back.
    Relock {
        lock: u32,
        shared: bool,
        timed_out: bool,
    },
    /// `InitOnceExecuteOnce` while another thread runs the function of this `INIT_ONCE`.
    InitOnce(u32),
}

impl Wait {
    fn deadline(&self) -> Option<Instant> {
        match self {
            Wait::Objects { deadline, .. } | Wait::Condition { deadline, .. } => *deadline,
            Wait::Sleep(d) => Some(*d),
            Wait::Message
            | Wait::CriticalSection(_)
            | Wait::Srw { .. }
            | Wait::Relock { .. }
            | Wait::InitOnce(_) => None,
        }
    }
}

#[derive(Debug)]
struct GuestThread {
    tid: u32,
    state: RunState,
    /// Saved context while not running.
    ctx: Option<Context>,
    /// Exception dispatches in flight on this thread, parked while it is not running.
    seh: SehStack,
    /// Telemetry: times this thread was switched to.
    runs: u64,
    /// Set while the thread is blocked in a wait.
    wait: Option<Wait>,
    /// Set once the thread is ending: its exit code, and the fiber-local storage index from which
    /// callbacks are still to run.
    ending: Option<(u32, u32)>,
}

/// All guest threads; index 0 is the main thread.
#[derive(Debug)]
pub struct Threads {
    threads: Vec<GuestThread>,
    current: usize,
    exit_thunk: u32,
    /// The last [`Wait::Condition`] ticket handed out.
    ticket: u64,
    /// Telemetry: thread switches.
    pub switches: u64,
}

impl Threads {
    pub(crate) fn new(main_tid: u32, exit_thunk: u32) -> Self {
        Self {
            threads: vec![GuestThread {
                tid: main_tid,
                state: RunState::Runnable,
                ctx: None,
                seh: SehStack::default(),
                runs: 0,
                wait: None,
                ending: None,
            }],
            current: 0,
            exit_thunk,
            ticket: 0,
            switches: 0,
        }
    }

    /// Telemetry: each thread as `tid state runs eip` (`*` marks the running one; a parked thread's
    /// eip is where it resumes).
    pub fn report(&self, running_eip: u32) -> Vec<String> {
        self.threads
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let eip = if i == self.current {
                    running_eip
                } else {
                    t.ctx.as_ref().map_or(0, |c| c.eip)
                };
                format!(
                    "{}{:#x} {:?} runs={} eip={eip:#010x}",
                    if i == self.current { "*" } else { " " },
                    t.tid,
                    t.state,
                    t.runs
                )
            })
            .collect()
    }

    /// The running thread's id.
    pub fn current_tid(&self) -> u32 {
        self.threads[self.current].tid
    }

    /// The main (first) thread's id: it owns every window.
    pub fn main_tid(&self) -> u32 {
        self.threads[0].tid
    }

    fn index_of(&self, tid: u32) -> Option<usize> {
        self.threads.iter().position(|t| t.tid == tid)
    }

    /// Exit code of thread `tid` once it has finished.
    pub fn finished(&self, tid: u32) -> Option<u32> {
        match self.threads.get(self.index_of(tid)?)?.state {
            RunState::Finished(code) => Some(code),
            _ => None,
        }
    }

    /// The running thread's wait, if it is blocked in one.
    pub(crate) fn wait(&self) -> Option<&Wait> {
        self.threads[self.current].wait.as_ref()
    }

    pub(crate) fn set_wait(&mut self, w: Option<Wait>) {
        let cur = self.current;
        self.threads[cur].wait = w;
    }

    pub(crate) fn next_ticket(&mut self) -> u64 {
        self.ticket += 1;
        self.ticket
    }

    /// Wakes the thread that has waited longest on the condition variable `cv`, or `all` of them.
    /// Nobody waiting: the wake is lost, as on Windows.
    pub(crate) fn wake_condition(&mut self, cv: u32, all: bool) {
        let mut waiting: Vec<_> = self
            .threads
            .iter_mut()
            .filter_map(|t| match t.wait {
                Some(Wait::Condition {
                    cv: c,
                    lock,
                    shared,
                    ticket,
                    ..
                }) if c == cv => Some((ticket, lock, shared, &mut t.wait)),
                _ => None,
            })
            .collect();
        waiting.sort_by_key(|w| w.0);
        let n = if all { waiting.len() } else { 1 };
        for (_, lock, shared, wait) in waiting.into_iter().take(n) {
            *wait = Some(Wait::Relock {
                lock,
                shared,
                timed_out: false,
            });
        }
    }

    /// Whether the running thread is the main thread.
    pub fn on_main(&self) -> bool {
        self.current == 0
    }

    /// The earliest deadline of any blocked, runnable thread.
    pub(crate) fn earliest_deadline(&self) -> Option<Instant> {
        self.threads
            .iter()
            .filter(|t| t.state == RunState::Runnable)
            .filter_map(|t| t.wait.as_ref()?.deadline())
            .min()
    }

    pub fn len(&self) -> usize {
        self.threads.len()
    }

    pub fn is_empty(&self) -> bool {
        self.threads.is_empty()
    }
}

fn threads(m: &mut Machine) -> &mut Threads {
    &mut state_mut(m).threads
}

/// Creates a guest thread that will run `start(param)` on its own stack and TEB; returns its
/// thread id.
pub(crate) fn spawn(m: &mut Machine, start: u32, param: u32, flags: u32) -> Result<u32, ExecError> {
    let spare = m.stack_spare();
    let base = m
        .mem()
        .find_free(spare + STACK_SIZE + 0x1000, 0x1_0000, THREAD_FLOOR)
        .ok_or_else(|| ExecError::Host("no room for a guest thread stack".into()))?;
    m.mem_mut().map(base, spare + STACK_SIZE + 0x1000, Prot::RW)?;
    let base = base + spare;
    m.guard_guest_stack(base)?;
    let (stack_lo, stack_hi, teb) = (base, base + STACK_SIZE, base + STACK_SIZE);
    let mem = m.mem_mut();
    mem.write_u32(teb, SEH_CHAIN_END)?;
    mem.write_u32(teb + 4, stack_hi)?;
    mem.write_u32(teb + 8, stack_lo)?;
    mem.write_u32(teb + 0x18, teb)?;
    // Initial stack: the routine's parameter and a return into the exit thunk.
    let exit_thunk = threads(m).exit_thunk;
    let sp = stack_hi - 16 - 8;
    m.mem_mut().write_u32(sp, exit_thunk)?;
    m.mem_mut().write_u32(sp + 4, param)?;
    let mut gpr = [0u32; 8];
    gpr[4] = sp;
    let t = threads(m);
    let tid = FIRST_TID + 4 * t.threads.len() as u32;
    t.threads.push(GuestThread {
        tid,
        state: if flags & CREATE_SUSPENDED != 0 {
            RunState::Suspended
        } else {
            RunState::Runnable
        },
        ctx: Some(Context {
            gpr,
            eip: start,
            flags: 0x202,
            fs_base: teb,
            fpu: X87State::default(),
            xmm: [[0; 4]; 8],
            mxcsr: 0x1F80,
        }),
        seh: SehStack::default(),
        runs: 0,
        wait: None,
        ending: None,
    });
    for index in 0..state_mut(m).static_tls.len() {
        add_static_tls(m, teb, index)?;
    }
    Ok(tid)
}

/// `TEB.ThreadLocalStoragePointer`: the thread's table of static TLS blocks, one per module.
const TEB_TLS_POINTER: u32 = 0x2C;
const MAX_TLS_MODULES: u32 = 64;

/// Gives a newly loaded module's static thread-local storage its index and every thread that
/// exists its own copy; threads made later get theirs in [`spawn`].
pub(crate) fn load_static_tls(m: &mut Machine, tls: &StaticTls) -> Result<(), ExecError> {
    let index = state_mut(m).static_tls.len();
    if index as u32 >= MAX_TLS_MODULES {
        return Err(ExecError::Host(
            "too many modules with static thread-local storage".into(),
        ));
    }
    if tls.callbacks != 0 && m.mem().read_u32(tls.callbacks)? != 0 {
        eprintln!(
            "[win-api] a module's TLS callbacks are not run (list at 0x{:08x})",
            tls.callbacks
        );
    }
    m.mem_mut().write_u32(tls.index_at, index as u32)?;
    state_mut(m).static_tls.push(*tls);
    let running = m.cpu().fs_base;
    let tebs: Vec<u32> = threads(m)
        .threads
        .iter()
        // An ended thread needs none, and has no context to find its TEB by.
        .filter(|t| !matches!(t.state, RunState::Finished(_)))
        .map(|t| t.ctx.as_ref().map_or(running, |c| c.fs_base))
        .collect();
    for teb in tebs {
        add_static_tls(m, teb, index)?;
    }
    Ok(())
}

/// The copy of module `index`'s static TLS for the thread with this TEB.
fn add_static_tls(m: &mut Machine, teb: u32, index: usize) -> Result<(), ExecError> {
    let tls = state_mut(m).static_tls[index];
    let table = match m.mem().read_u32(teb + TEB_TLS_POINTER)? {
        0 => {
            let t = crate::alloc_guest(m, &[0u8; 4 * MAX_TLS_MODULES as usize])?;
            m.mem_mut().write_u32(teb + TEB_TLS_POINTER, t)?;
            t
        }
        t => t,
    };
    let mut block = vec![0u8; tls.template_len as usize];
    m.mem().read_bytes(tls.template, &mut block)?;
    block.resize(block.len() + tls.zero_fill as usize, 0);
    let at = crate::alloc_guest(m, &block)?;
    m.mem_mut().write_u32(table + 4 * index as u32, at)?;
    Ok(())
}

/// Makes a suspended thread runnable; returns the previous suspend count.
pub(crate) fn resume(m: &mut Machine, tid: u32) -> u32 {
    let t = threads(m);
    match t.index_of(tid).map(|i| &mut t.threads[i]) {
        Some(th) if th.state == RunState::Suspended => {
            th.state = RunState::Runnable;
            1
        }
        _ => 0,
    }
}

/// Switches to the next runnable thread if there is one. The current thread resumes with
/// `resume` applied to its context (e.g. "after the call" or "retry the call"). Returns
/// whether a switch happened (the caller then returns [`HostRet::Jump`]).
pub(crate) fn switch(m: &mut Machine, resume: impl FnOnce(&mut Context)) -> bool {
    let Some(next) = next_ready(m) else {
        return false;
    };
    let mut ctx = Context::capture(m.cpu());
    resume(&mut ctx);
    let t = threads(m);
    let cur = t.current;
    t.threads[cur].ctx = Some(ctx);
    activate(m, cur, next);
    true
}

/// Makes thread `next` the running one: loads its context and swaps the SEH dispatch stacks
/// (the outgoing thread's is parked in slot `cur`).
fn activate(m: &mut Machine, cur: usize, next: usize) {
    let t = threads(m);
    let next_ctx = t.threads[next]
        .ctx
        .take()
        .expect("a waiting thread has a context");
    let incoming = std::mem::take(&mut t.threads[next].seh);
    t.current = next;
    t.switches += 1;
    t.threads[next].runs += 1;
    let outgoing = m.swap_seh_stack(incoming);
    threads(m).threads[cur].seh = outgoing;
    next_ctx.load(m.cpu_mut());
}

/// Context edit: resume after a stdcall host function with `args` arguments returning `eax`.
pub(crate) fn after_call(m: &Machine, args: u32, eax: u32) -> impl FnOnce(&mut Context) + use<> {
    let esp = m.cpu().gpr[4];
    let ret = m.mem().read_u32(esp).unwrap_or(0);
    move |c: &mut Context| {
        c.gpr[0] = eax;
        c.gpr[4] = esp + 4 + 4 * args;
        c.eip = ret;
    }
}

/// Context edit: resume by calling the same host function again (a wait that must retry).
pub(crate) fn retry_call(m: &Machine) -> impl FnOnce(&mut Context) + use<> {
    let eip = m.cpu().eip;
    move |c: &mut Context| c.eip = eip
}

/// Blocks the running thread on `wait` from a host function that is called again when it resumes.
/// True: another thread runs now (return [`HostRet::Jump`]). False: none could, the host slept to
/// the first deadline, and the caller checks its condition again. With no deadline either, the
/// guest is stuck for good: an error that names `what` it waits for.
pub(crate) fn block(m: &mut Machine, wait: Wait, what: &str) -> Result<bool, ExecError> {
    threads(m).set_wait(Some(wait));
    let resume = retry_call(m);
    if switch(m, resume) {
        return Ok(true);
    }
    let Some(d) = threads(m).earliest_deadline() else {
        threads(m).set_wait(None);
        return Err(ExecError::Host(format!(
            "deadlock: waiting forever for {what}, nothing else can run"
        )));
    };
    sleep_until(d);
    Ok(false)
}

/// The exit thunk: a thread routine returned with its exit code in EAX, or a fiber-local storage
/// callback of an ending thread did.
pub(crate) fn thread_exit(m: &mut Machine) -> Result<HostRet, ExecError> {
    let code = m.cpu().gpr[0];
    finish_current(m, code)
}

/// `void ExitThread(DWORD)`
pub(crate) fn exit_thread(m: &mut Machine) -> Result<HostRet, ExecError> {
    let code = m.arg(0)?;
    finish_current(m, code)
}

/// `void FreeLibraryAndExitThread(HMODULE, DWORD)`: modules stay loaded.
pub(crate) fn free_library_and_exit_thread(m: &mut Machine) -> Result<HostRet, ExecError> {
    let code = m.arg(1)?;
    finish_current(m, code)
}

fn finish_current(m: &mut Machine, code: u32) -> Result<HostRet, ExecError> {
    let t = threads(m);
    if t.current == 0 {
        // The main thread exiting ends the process.
        return Err(ExecError::Exit(code));
    }
    let cur = t.current;
    let (code, from) = t.threads[cur].ending.unwrap_or((code, 0));
    let (tid, exit_thunk) = (t.threads[cur].tid, t.exit_thunk);
    // Each fiber-local value with a callback is handed to it first. The callback is guest code
    // that returns to the exit thunk, so it may block.
    if let Some((index, callback, value)) = state_mut(m).fls.take_from(tid, from) {
        threads(m).threads[cur].ending = Some((code, index + 1));
        let sp = m.cpu().gpr[4] - 8;
        m.mem_mut().write_u32(sp, exit_thunk)?;
        m.mem_mut().write_u32(sp + 4, value)?;
        let cpu = m.cpu_mut();
        cpu.gpr[4] = sp;
        cpu.eip = callback;
        return Ok(HostRet::Jump);
    }
    let t = threads(m);
    t.threads[cur].state = RunState::Finished(code);
    t.threads[cur].wait = None;
    let next = loop {
        if let Some(next) = next_ready(m) {
            break next;
        }
        // Everyone left is blocked: wait for the first deadline, if there is one.
        let Some(d) = threads(m).earliest_deadline() else {
            return Err(ExecError::Host(format!(
                "every guest thread is finished or blocked: {}",
                blocked_threads(m)
            )));
        };
        sleep_until(d);
    };
    activate(m, cur, next);
    Ok(HostRet::Jump)
}

/// What each thread that has not ended waits for, for the error when none can run again.
fn blocked_threads(m: &Machine) -> String {
    let all = &crate::state(m).threads.threads;
    let word = |at: u32| m.mem().read_u32(at).unwrap_or(0);
    let said = all.iter().filter(|t| !matches!(t.state, RunState::Finished(_))).map(|t| {
        let what = match &t.wait {
            _ if t.state == RunState::Suspended => "is suspended".into(),
            None => "can run".into(),
            Some(Wait::Objects { handles, all, .. }) => {
                format!("waits for {} of the handles {handles:x?}", if *all { "all" } else { "one" })
            }
            Some(Wait::Sleep(_)) => "sleeps".into(),
            Some(Wait::Message) => "waits for a message".into(),
            Some(Wait::CriticalSection(cs)) => {
                let owner = word(*cs + 12);
                let ended = all.iter().any(|o| o.tid == owner && matches!(o.state, RunState::Finished(_)));
                format!(
                    "waits for critical section 0x{cs:08x}, held by thread 0x{owner:x}{}",
                    if ended { " (ended)" } else { "" }
                )
            }
            Some(Wait::Srw { lock, .. } | Wait::Relock { lock, .. }) => format!("waits for slim lock 0x{lock:08x}"),
            Some(Wait::Condition { cv, .. }) => format!("waits for condition variable 0x{cv:08x}"),
            Some(Wait::InitOnce(once)) => format!("waits for one-time initialization 0x{once:08x}"),
        };
        format!("thread 0x{:x} {what}", t.tid)
    });
    said.collect::<Vec<_>>().join("; ")
}

/// The next thread after the running one (round robin) that can run now: runnable, and not
/// blocked, or blocked on a wait that is ready or past its deadline.
fn next_ready(m: &Machine) -> Option<usize> {
    let st = crate::state(m);
    let t = &st.threads;
    let n = t.threads.len();
    let now = Instant::now();
    (1..n).map(|k| (t.current + k) % n).find(|&i| {
        let th = &t.threads[i];
        th.state == RunState::Runnable
            && match &th.wait {
                None => true,
                Some(Wait::Sleep(d)) => now >= *d,
                Some(Wait::Objects {
                    handles,
                    all,
                    deadline,
                }) => {
                    deadline.is_some_and(|d| now >= d)
                        || crate::kernel32::sync::ready(st, handles, *all, th.tid).is_some()
                }
                Some(Wait::Message) => st
                    .window
                    .thread_queues
                    .get(&th.tid)
                    .is_some_and(|q| !q.is_empty()),
                Some(Wait::Condition { deadline, .. }) => deadline.is_some_and(|d| now >= d),
                // An unreadable word faults in the retried call.
                Some(Wait::CriticalSection(cs)) => {
                    crate::kernel32::sync::section_free(m, *cs, th.tid).unwrap_or(true)
                }
                Some(Wait::Srw { lock, shared } | Wait::Relock { lock, shared, .. }) => m
                    .mem()
                    .read_u32(*lock)
                    .map_or(true, |w| srw::can_take(w, *shared)),
                Some(Wait::InitOnce(once)) => {
                    m.mem().read_u32(*once).map_or(true, srw::once_settled)
                }
            }
    })
}

/// Sleeps the host until `d` (at most a second at a time; the caller re-checks).
pub(crate) fn sleep_until(d: Instant) {
    crate::clock::sleep_until_host(d);
}
