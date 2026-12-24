//! A CPU sampler for the game thread that needs no perf permissions (`RS3_SAMPLE=<frame>`).
//!
//! A per-thread CPU-time timer interrupts the thread that started it every interval. The
//! handler records the interrupted instruction address. At the end the session gets
//! `samples.txt` (address, the word at the stack pointer, count; most first) and `maps.txt`
//! (this process's memory map).
//! `tools/samples-report.py` names them: host functions, translated blocks and the guest DLLs
//! they came from.
//!
//! Each of the first `STACK_CAP` samples also walks the frame-pointer chain (`stacks.txt`:
//! address, then return addresses, innermost first). The chain is complete only in a build with
//! `-C force-frame-pointers=yes`; it stops at the first frame without one.
//!
//! On Windows a helper thread looks at the game's thread instead, whenever that one has used the CPU since
//! the last look. There it gives `samples.txt` only, no call stacks.
//!
//! When the launcher hands over the guest CPU ([`set_guest`]) the same samples also walk the
//! guest's own EBP chain (`guest-stacks.txt`: count, guest eip, then guest return addresses,
//! innermost first). Nothing walks a guest stack unless sampling is on and the guest is set.

/// Walks a frame-pointer chain: at each frame, `[fp]` is the caller's frame pointer and
/// `[fp + 8]` the return address. Stops when a frame leaves `[lo, hi)`, is misaligned or does
/// not move up the stack, or when `out` is full. Returns the number of return addresses written.
pub fn walk_frames(
    mut fp: usize,
    lo: usize,
    hi: usize,
    read: impl Fn(usize) -> usize,
    out: &mut [usize],
) -> usize {
    let mut n = 0;
    while n < out.len() && fp >= lo && fp.is_multiple_of(8) && fp.checked_add(16).is_some_and(|e| e <= hi) {
        let ret = read(fp + 8);
        if ret == 0 {
            break;
        }
        out[n] = ret;
        n += 1;
        let next = read(fp);
        if next <= fp {
            break;
        }
        fp = next;
    }
    n
}

/// Guest frames kept per sample: the depth limit of [`walk_guest`].
pub const GUEST_DEPTH: usize = 16;

/// A saved EBP further than this above the stack pointer is not a frame of this stack.
const GUEST_SPAN: u32 = 0x10_0000;

/// Walks the guest's EBP chain: at each frame `[ebp]` is the caller's EBP and `[ebp + 4]` the
/// return address. `read` gives a guest dword, or None where guest memory is not mapped. Stops
/// at an unreadable frame, an EBP below `esp`, more than 1 MiB above it or not 4-aligned, a
/// saved EBP that does not move up, or after [`GUEST_DEPTH`] frames. Returns the number of return
/// addresses written to `out`.
pub fn walk_guest(esp: u32, mut ebp: u32, read: impl Fn(u32) -> Option<u32>, out: &mut [u32]) -> usize {
    let mut n = 0;
    while n < out.len().min(GUEST_DEPTH) && ebp >= esp && ebp - esp < GUEST_SPAN && ebp.is_multiple_of(4) {
        let (Some(next), Some(ret)) = (read(ebp), ebp.checked_add(4).and_then(&read)) else { break };
        out[n] = ret;
        n += 1;
        if next <= ebp {
            break;
        }
        ebp = next;
    }
    n
}

/// `guest-stacks.txt`: one `count eip ret ret ...` line each, most first.
pub fn format_guest_stacks(stacks: &[(u32, Vec<u32>, u64)]) -> String {
    let mut out = String::new();
    for (eip, rets, n) in stacks {
        out.push_str(&format!("{n} {eip:x}"));
        for r in rets {
            out.push_str(&format!(" {r:x}"));
        }
        out.push('\n');
    }
    out
}

/// The innermost script function at each sample, for the script profiler
/// (`devenv::script_prof`): the profiler's call-outs keep [`script::set_current`] up to date,
/// and the signal handler tallies samples by it. Atomics only, so the handler stays
/// async-signal-safe.
pub mod script {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

    /// Distinct functions tallied between two takes; more are counted as dropped.
    pub const SLOTS: usize = 4096;
    static CURRENT: AtomicU32 = AtomicU32::new(0);
    static TALLY: Tally = Tally::new();

    /// The innermost script function now (a `UFunction` pointer, 0 outside script).
    pub fn set_current(func: u32) {
        CURRENT.store(func, Relaxed);
    }

    pub fn current() -> u32 {
        CURRENT.load(Relaxed)
    }

    /// One sample of the current function (the signal handler).
    #[cfg(target_os = "linux")]
    pub fn record() {
        record_in(current());
    }

    /// One sample of `func`.
    pub fn record_in(func: u32) {
        TALLY.record(func);
    }

    /// Takes the samples since the last take, with the sampler's signal held off meanwhile.
    pub fn take() -> Taken {
        super::without_sigprof(|| TALLY.take())
    }

    /// Samples by function: an open-addressed table of (function, count).
    pub struct Tally {
        keys: [AtomicU32; SLOTS],
        counts: [AtomicU32; SLOTS],
        outside: AtomicU32,
        dropped: AtomicU32,
    }

    impl Default for Tally {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Tally {
        pub const fn new() -> Tally {
            Tally {
                keys: [const { AtomicU32::new(0) }; SLOTS],
                counts: [const { AtomicU32::new(0) }; SLOTS],
                outside: AtomicU32::new(0),
                dropped: AtomicU32::new(0),
            }
        }

        /// One sample of `func` (0: outside script).
        pub fn record(&self, func: u32) {
            if func == 0 {
                self.outside.fetch_add(1, Relaxed);
                return;
            }
            let mut i = (u64::from(func).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 52) as usize % SLOTS;
            for _ in 0..SLOTS {
                let mine = match self.keys[i].load(Relaxed) {
                    k if k == func => true,
                    0 => match self.keys[i].compare_exchange(0, func, Relaxed, Relaxed) {
                        Ok(_) => true,
                        Err(k) => k == func,
                    },
                    _ => false,
                };
                if mine {
                    self.counts[i].fetch_add(1, Relaxed);
                    return;
                }
                i = (i + 1) % SLOTS;
            }
            self.dropped.fetch_add(1, Relaxed);
        }

        /// The samples so far, and empties the table.
        pub fn take(&self) -> Taken {
            let mut by_fn = Vec::new();
            for (k, c) in self.keys.iter().zip(&self.counts) {
                let (f, n) = (k.swap(0, Relaxed), c.swap(0, Relaxed));
                if f != 0 && n != 0 {
                    by_fn.push((f, n));
                }
            }
            Taken { by_fn, outside: self.outside.swap(0, Relaxed), dropped: self.dropped.swap(0, Relaxed) }
        }
    }

    /// Samples since the last take.
    #[derive(Debug, Default, Clone, PartialEq, Eq)]
    pub struct Taken {
        /// (function, samples) in no order.
        pub by_fn: Vec<(u32, u32)>,
        /// Samples taken outside any script function.
        pub outside: u32,
        /// Samples of functions past [`SLOTS`].
        pub dropped: u32,
    }

    impl Taken {
        /// Samples inside script.
        pub fn script(&self) -> u64 {
            self.by_fn.iter().map(|&(_, n)| u64::from(n)).sum::<u64>() + u64::from(self.dropped)
        }
    }
}

/// Runs `f` while the sampler counts nothing: on Linux with this thread's `SIGPROF` blocked (the handler
/// then waits), on Windows with the helper thread locked out.
fn without_sigprof<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: plain signal-mask calls on the calling thread, restored afterwards.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            let mut old: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGPROF);
            libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut old);
            let r = f();
            libc::pthread_sigmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());
            r
        }
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        let _one = imp::TALLY.lock().unwrap_or_else(|p| p.into_inner());
        f()
    }
    #[cfg(not(any(target_os = "linux", all(windows, target_arch = "x86_64"))))]
    f()
}

#[cfg(target_os = "linux")]
mod imp {
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

    const CAP: usize = 1 << 20;
    static SAMPLES: [AtomicUsize; CAP] = [const { AtomicUsize::new(0) }; CAP];
    /// The word at the stack pointer for each sample: the caller while a leaf function (like
    /// libc's memcpy) runs, noise otherwise.
    static RETS: [AtomicUsize; CAP] = [const { AtomicUsize::new(0) }; CAP];
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    static ACTIVE: AtomicBool = AtomicBool::new(false);
    static TIMER: AtomicUsize = AtomicUsize::new(0);
    /// Samples that keep a call stack, and the return addresses kept per sample.
    pub const STACK_CAP: usize = 1 << 16;
    pub const DEPTH: usize = 32;
    static STACKS: [AtomicUsize; STACK_CAP * DEPTH] =
        [const { AtomicUsize::new(0) }; STACK_CAP * DEPTH];
    static STACK_HI: AtomicUsize = AtomicUsize::new(0);
    /// The guest CPU the handler walks (0: none): `Cpu::gpr`, `Cpu::eip`, the guest memory base and
    /// its page map (one bit per 4 KiB page).
    static HAD_GUEST: AtomicBool = AtomicBool::new(false);
    static GPR: AtomicUsize = AtomicUsize::new(0);
    static GEIP: AtomicUsize = AtomicUsize::new(0);
    static GBASE: AtomicUsize = AtomicUsize::new(0);
    static GMAP: AtomicUsize = AtomicUsize::new(0);
    static GUEST_EIP: [AtomicU32; STACK_CAP] = [const { AtomicU32::new(0) }; STACK_CAP];
    static GUEST_STACKS: [AtomicU32; STACK_CAP * super::GUEST_DEPTH] =
        [const { AtomicU32::new(0) }; STACK_CAP * super::GUEST_DEPTH];

    pub fn set_guest(gpr: usize, eip: usize, base: usize, map: usize) {
        GPR.store(0, Ordering::SeqCst);
        GEIP.store(eip, Ordering::SeqCst);
        GBASE.store(base, Ordering::SeqCst);
        GMAP.store(map, Ordering::SeqCst);
        GPR.store(gpr, Ordering::SeqCst);
    }

    /// Lets go of the guest CPU. GPR is the handler's flag, so it goes first: a handler that has
    /// read it non-zero is already on this thread (the timer signal is thread-directed) and has
    /// finished before this code runs, so nothing reads the pointers after this returns.
    pub fn clear_guest() {
        GPR.store(0, Ordering::SeqCst);
        GEIP.store(0, Ordering::SeqCst);
        GBASE.store(0, Ordering::SeqCst);
        GMAP.store(0, Ordering::SeqCst);
    }

    #[cfg(test)]
    pub fn guest_ptr() -> usize {
        GPR.load(Ordering::SeqCst)
    }

    /// A guest dword, or None when either end of it is on an unmapped page. A base of 0 is
    /// identity memory (native execution): the guest's addresses are the host's.
    fn guest_u32(addr: u32) -> Option<u32> {
        let (base, map) = (GBASE.load(Ordering::Relaxed), GMAP.load(Ordering::Relaxed));
        if map == 0 || addr > u32::MAX - 3 {
            return None;
        }
        for a in [addr, addr + 3] {
            let page = (a >> 12) as usize;
            // SAFETY: the page map has one bit per guest page (1 << 20 bits).
            let byte = unsafe { ((map + page / 8) as *const u8).read_volatile() };
            if byte & (1 << (page % 8)) == 0 {
                return None;
            }
        }
        // SAFETY: both ends are on mapped pages of the guest reservation.
        Some(unsafe { ((base + addr as usize) as *const u32).read_unaligned() })
    }

    extern "C" fn on_prof(_: libc::c_int, _: *mut libc::siginfo_t, ctx: *mut libc::c_void) {
        // Native execution: the signal may land in 32-bit guest code, with the guest's FS base
        // (Rust thread-locals unusable) and a guest stack. Record the guest PC and the word at
        // its stack pointer only, with the host FS base restored for the bookkeeping.
        #[cfg(target_arch = "x86_64")]
        // SAFETY: the kernel passes a valid ucontext to an SA_SIGINFO handler.
        if unsafe { x86_jit::native::in_guest_code(ctx) } {
            // SAFETY: as above; the guest's ESP points into its mapped stack.
            unsafe { x86_jit::native::with_host_fs(ctx, || record_guest_sample(ctx)) };
            return;
        }
        // SAFETY: the kernel passes a valid ucontext to an SA_SIGINFO handler; the interrupted
        // thread's stack pointer points into its mapped stack.
        let (pc, ret, sp, fp) = unsafe {
            let g = &(*ctx.cast::<libc::ucontext_t>()).uc_mcontext.gregs;
            let sp = g[libc::REG_RSP as usize] as *const usize;
            (
                g[libc::REG_RIP as usize] as usize,
                sp.read_volatile(),
                sp as usize,
                g[libc::REG_RBP as usize] as usize,
            )
        };
        super::script::record();
        let k = COUNT.fetch_add(1, Ordering::Relaxed);
        if k < CAP {
            SAMPLES[k].store(pc, Ordering::Relaxed);
            RETS[k].store(ret, Ordering::Relaxed);
        }
        if k < STACK_CAP {
            let mut buf = [0usize; DEPTH];
            // Every address from the interrupted stack pointer up to the stack's top is mapped.
            // SAFETY: walk_frames reads only inside [sp, top).
            let n = super::walk_frames(
                fp,
                sp,
                STACK_HI.load(Ordering::Relaxed),
                |a| unsafe { (a as *const usize).read_volatile() },
                &mut buf,
            );
            for (i, r) in buf.iter().enumerate() {
                STACKS[k * DEPTH + i].store(if i < n { *r } else { 0 }, Ordering::Relaxed);
            }
            let gpr = GPR.load(Ordering::Relaxed);
            if gpr != 0 {
                // SAFETY: set_guest's pointers name the running machine's Cpu (gpr: 8 u32, esp at
                // index 4, ebp at 5; eip), which outlives sampling (stop clears them).
                let (esp, ebp, eip) = unsafe {
                    (
                        ((gpr + 16) as *const u32).read_volatile(),
                        ((gpr + 20) as *const u32).read_volatile(),
                        (GEIP.load(Ordering::Relaxed) as *const u32).read_volatile(),
                    )
                };
                let mut g = [0u32; super::GUEST_DEPTH];
                let n = super::walk_guest(esp, ebp, guest_u32, &mut g);
                GUEST_EIP[k].store(eip, Ordering::Relaxed);
                for (i, r) in g.iter().enumerate() {
                    GUEST_STACKS[k * super::GUEST_DEPTH + i].store(if i < n { *r } else { 0 }, Ordering::Relaxed);
                }
            }
        }
    }

    /// One sample taken on the guest side of native execution: the PC and, where ESP is the
    /// guest's (not in the stubs), the return-address candidate at ESP.
    #[cfg(target_arch = "x86_64")]
    fn record_guest_sample(ctx: *mut libc::c_void) {
        // SAFETY: the kernel's ucontext; a guest ESP points into the guest's stack, which is
        // mapped at its real address in native mode.
        let (pc, ret) = unsafe {
            let pc = (*ctx.cast::<libc::ucontext_t>()).uc_mcontext.gregs[libc::REG_RIP as usize] as u32 as usize;
            let ret = x86_jit::native::guest_esp(ctx).map_or(0, |esp| (esp as usize as *const u32).read_volatile() as usize);
            (pc, ret)
        };
        super::script::record();
        let k = COUNT.fetch_add(1, Ordering::Relaxed);
        if k < CAP {
            SAMPLES[k].store(pc, Ordering::Relaxed);
            RETS[k].store(ret, Ordering::Relaxed);
        }
    }

    pub fn start(interval_us: u64) -> bool {
        if ACTIVE.swap(true, Ordering::SeqCst) {
            return false;
        }
        COUNT.store(0, Ordering::SeqCst);
        // Guest stacks of an earlier run never show in this one's output.
        HAD_GUEST.store(GPR.load(Ordering::SeqCst) != 0, Ordering::SeqCst);
        for e in &GUEST_EIP {
            e.store(0, Ordering::Relaxed);
        }
        for w in &GUEST_STACKS {
            w.store(0, Ordering::Relaxed);
        }
        STACK_HI.store(stack_top(), Ordering::SeqCst);
        // SAFETY: plain signal and POSIX timer setup for the calling thread.
        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = on_prof as *const () as usize;
            // SA_ONSTACK: a sample in native guest code arrives on a guest stack.
            sa.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART | libc::SA_ONSTACK;
            libc::sigemptyset(&mut sa.sa_mask);
            if libc::sigaction(libc::SIGPROF, &sa, std::ptr::null_mut()) != 0 {
                ACTIVE.store(false, Ordering::SeqCst);
                return false;
            }
            let mut ev: libc::sigevent = std::mem::zeroed();
            ev.sigev_notify = libc::SIGEV_THREAD_ID;
            ev.sigev_signo = libc::SIGPROF;
            ev.sigev_notify_thread_id = libc::gettid();
            let mut timer: libc::timer_t = std::mem::zeroed();
            if libc::timer_create(libc::CLOCK_THREAD_CPUTIME_ID, &mut ev, &mut timer) != 0 {
                ACTIVE.store(false, Ordering::SeqCst);
                return false;
            }
            let t = libc::timespec {
                tv_sec: (interval_us / 1_000_000) as libc::time_t,
                tv_nsec: ((interval_us % 1_000_000) * 1000) as libc::c_long,
            };
            let spec = libc::itimerspec {
                it_interval: t,
                it_value: t,
            };
            libc::timer_settime(timer, 0, &spec, std::ptr::null_mut());
            TIMER.store(timer as usize, Ordering::SeqCst);
        }
        true
    }

    /// The calling thread's stack top (its highest address), 0 when unknown.
    fn stack_top() -> usize {
        // SAFETY: querying the calling thread's own attributes.
        unsafe {
            let mut attr: libc::pthread_attr_t = std::mem::zeroed();
            if libc::pthread_getattr_np(libc::pthread_self(), &mut attr) != 0 {
                return 0;
            }
            let mut addr = std::ptr::null_mut();
            let mut size = 0;
            let ok = libc::pthread_attr_getstack(&attr, &mut addr, &mut size) == 0;
            libc::pthread_attr_destroy(&mut attr);
            if ok { addr as usize + size } else { 0 }
        }
    }

    pub fn active() -> bool {
        ACTIVE.load(Ordering::SeqCst)
    }

    /// The call stacks of the last run (after `stop`): (address, return addresses, count), most
    /// first.
    pub fn stacks() -> Vec<(usize, Vec<usize>, u64)> {
        let n = COUNT.load(Ordering::SeqCst).min(STACK_CAP);
        let mut counts = std::collections::HashMap::<(usize, Vec<usize>), u64>::new();
        for k in 0..n {
            let rets: Vec<usize> = (0..DEPTH)
                .map(|i| STACKS[k * DEPTH + i].load(Ordering::Relaxed))
                .take_while(|&r| r != 0)
                .collect();
            *counts
                .entry((SAMPLES[k].load(Ordering::Relaxed), rets))
                .or_default() += 1;
        }
        let mut v: Vec<_> = counts.into_iter().map(|((p, r), n)| (p, r, n)).collect();
        v.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
        v
    }

    /// The guest call stacks of the last run (after `stop`): (guest eip, return addresses, count),
    /// most first. Empty unless `set_guest` was called before `start`.
    pub fn guest_stacks() -> Vec<(u32, Vec<u32>, u64)> {
        let n = COUNT.load(Ordering::SeqCst).min(STACK_CAP);
        let mut counts = std::collections::HashMap::<(u32, Vec<u32>), u64>::new();
        if !HAD_GUEST.load(Ordering::SeqCst) {
            return Vec::new();
        }
        for k in 0..n {
            let rets: Vec<u32> = (0..super::GUEST_DEPTH)
                .map(|i| GUEST_STACKS[k * super::GUEST_DEPTH + i].load(Ordering::Relaxed))
                .take_while(|&r| r != 0)
                .collect();
            *counts.entry((GUEST_EIP[k].load(Ordering::Relaxed), rets)).or_default() += 1;
        }
        let mut v: Vec<_> = counts.into_iter().map(|((p, r), n)| (p, r, n)).collect();
        v.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
        v
    }

    pub fn stop() -> Vec<(usize, usize, u64)> {
        if !ACTIVE.swap(false, Ordering::SeqCst) {
            return Vec::new();
        }
        clear_guest();
        // SAFETY: deleting the timer `start` created.
        unsafe { libc::timer_delete(TIMER.load(Ordering::SeqCst) as libc::timer_t) };
        let n = COUNT.load(Ordering::SeqCst).min(CAP);
        let mut counts = std::collections::HashMap::<(usize, usize), u64>::new();
        for (s, r) in SAMPLES[..n].iter().zip(&RETS[..n]) {
            *counts
                .entry((s.load(Ordering::Relaxed), r.load(Ordering::Relaxed)))
                .or_default() += 1;
        }
        let mut v: Vec<_> = counts.into_iter().map(|((p, r), n)| (p, r, n)).collect();
        v.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
        v
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod imp {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{Sender, TryRecvError, channel};
    use std::thread::JoinHandle;
    use std::time::Duration;

    use x86_jit::native::{ThreadHandle, read_registers_with};

    const CAP: usize = 1 << 20;
    /// Fewer cycles than this between two looks (3% of a millisecond) and the thread was waiting.
    const BUSY: u64 = 100_000;

    /// Held while the script samples are counted or taken. The helper never holds it, nor waits for it,
    /// while the game's thread is suspended.
    pub(super) static TALLY: Mutex<()> = Mutex::new(());
    /// Samples since the start.
    static TAKEN: AtomicUsize = AtomicUsize::new(0);

    #[cfg(test)]
    pub fn taken() -> usize {
        TAKEN.load(Ordering::Relaxed)
    }

    /// Dropping the sender ends the helper, which then gives its samples.
    type Helper = (Sender<()>, JoinHandle<Vec<(usize, usize)>>);
    static HELPER: Mutex<Option<Helper>> = Mutex::new(None);

    fn helper() -> std::sync::MutexGuard<'static, Option<Helper>> {
        HELPER.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn start(interval_us: u64) -> bool {
        let mut slot = helper();
        if slot.is_some() {
            return false;
        }
        let Ok(thread) = ThreadHandle::current() else { return false };
        TAKEN.store(0, Ordering::Relaxed);
        let (alive, ended) = channel();
        let interval = Duration::from_micros(interval_us);
        let run = move || {
            let (mut samples, mut before) = (Vec::new(), thread.cycles().unwrap_or(0));
            while ended.try_recv() != Err(TryRecvError::Disconnected) {
                // More exact than a wait with a time limit.
                std::thread::sleep(interval);
                let now = thread.cycles().unwrap_or(before);
                if now.saturating_sub(before) < BUSY {
                    before = now;
                    continue;
                }
                before = now;
                // SAFETY: one atomic load.
                let seen = unsafe { read_registers_with(&thread, super::script::current) };
                let Some((r, func)) = seen else { continue };
                {
                    let _one = TALLY.lock().unwrap_or_else(|p| p.into_inner());
                    super::script::record_in(func);
                }
                TAKEN.fetch_add(1, Ordering::Relaxed);
                if samples.len() < CAP {
                    // A guest's stack holds words of 32 bits.
                    let word = r.at_rsp.unwrap_or(0) as usize;
                    samples.push((r.rip as usize, if r.in_guest_code() { word & 0xFFFF_FFFF } else { word }));
                }
            }
            samples
        };
        match std::thread::Builder::new().name("sampler".into()).spawn(run) {
            Ok(h) => *slot = Some((alive, h)),
            Err(_) => return false,
        }
        true
    }

    pub fn active() -> bool {
        helper().is_some()
    }

    pub fn stop() -> Vec<(usize, usize, u64)> {
        let Some((alive, h)) = helper().take() else { return Vec::new() };
        drop(alive);
        let mut counts = std::collections::HashMap::<(usize, usize), u64>::new();
        for s in h.join().unwrap_or_default() {
            *counts.entry(s).or_default() += 1;
        }
        let mut v: Vec<_> = counts.into_iter().map(|((p, r), n)| (p, r, n)).collect();
        v.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
        v
    }

    pub fn stacks() -> Vec<(usize, Vec<usize>, u64)> {
        Vec::new()
    }
    pub fn guest_stacks() -> Vec<(u32, Vec<u32>, u64)> {
        Vec::new()
    }
    pub fn set_guest(_: usize, _: usize, _: usize, _: usize) {}
    pub fn clear_guest() {}
}

#[cfg(not(any(target_os = "linux", all(windows, target_arch = "x86_64"))))]
mod imp {
    pub fn start(_: u64) -> bool {
        false
    }
    pub fn active() -> bool {
        false
    }
    pub fn stop() -> Vec<(usize, usize, u64)> {
        Vec::new()
    }
    pub fn stacks() -> Vec<(usize, Vec<usize>, u64)> {
        Vec::new()
    }
    pub fn guest_stacks() -> Vec<(u32, Vec<u32>, u64)> {
        Vec::new()
    }
    pub fn set_guest(_: usize, _: usize, _: usize, _: usize) {}
    pub fn clear_guest() {}
}

/// Starts sampling the calling thread's CPU time every `interval_us`. False when unsupported
/// or already running.
pub fn start(interval_us: u64) -> bool {
    imp::start(interval_us)
}

pub fn active() -> bool {
    imp::active()
}

/// Stops sampling: (instruction address, word at the stack pointer, count), most first.
pub fn stop() -> Vec<(usize, usize, u64)> {
    imp::stop()
}

/// Call stacks of the last run (after `stop`): (address, return addresses, count), most first.
pub fn stacks() -> Vec<(usize, Vec<usize>, u64)> {
    imp::stacks()
}

/// Hands the sampler the guest CPU to walk (call before `start`; `stop` lets go of it): the
/// addresses of `Cpu::gpr` and `Cpu::eip`, the guest memory base and its page map. The guest
/// registers are those the last block exit stored, so a sample inside a block sees the
/// state at that block's entry.
///
/// The pointers must stay valid until the returned guard drops: the guard clears them (GPR, the
/// handler's flag, first), so keep it in a local of the function that borrows the machine and it
/// drops, on every return path, before the machine can.
#[must_use = "the guard clears the pointers; dropping it at once unhooks the guest walk"]
pub fn set_guest(gpr: usize, eip: usize, base: usize, map: usize) -> GuestGuard {
    imp::set_guest(gpr, eip, base, map);
    GuestGuard(())
}

/// Clears the sampler's guest pointers on drop (see [`set_guest`]).
pub struct GuestGuard(());

impl Drop for GuestGuard {
    fn drop(&mut self) {
        imp::clear_guest();
    }
}

/// Guest call stacks of the last run (after `stop`): (eip, return addresses, count), most first.
pub fn guest_stacks() -> Vec<(u32, Vec<u32>, u64)> {
    imp::guest_stacks()
}

/// `stacks.txt`: one `count address ret ret ...` line each, most first.
pub fn format_stacks(stacks: &[(usize, Vec<usize>, u64)]) -> String {
    let mut out = String::new();
    for (pc, rets, n) in stacks {
        out.push_str(&format!("{n} {pc:x}"));
        for r in rets {
            out.push_str(&format!(" {r:x}"));
        }
        out.push('\n');
    }
    out
}

/// `samples.txt`: one `address stack-word count` line each, most first.
pub fn format(samples: &[(usize, usize, u64)]) -> String {
    samples
        .iter()
        .map(|(pc, ret, n)| format!("{pc:x} {ret:x} {n}\n"))
        .collect()
}

#[cfg(test)]
mod walk_tests {
    use super::walk_frames;

    /// A fake stack: word index i is at address 0x1000 + 8 * i.
    fn reader(words: &[usize]) -> impl Fn(usize) -> usize + '_ {
        move |a| words[(a - 0x1000) / 8]
    }

    #[test]
    fn follows_the_chain_innermost_first_and_stops_at_the_stack_top() {
        // frame at 0x1000 -> caller frame 0x1010 -> 0x1020 (whose saved fp leaves the stack)
        let words = [0x1010, 0xaaa, 0x1020, 0xbbb, 0x9999_0000, 0xccc];
        let mut out = [0; 8];
        let n = walk_frames(
            0x1000,
            0x1000,
            0x1000 + 8 * words.len(),
            reader(&words),
            &mut out,
        );
        assert_eq!(&out[..n], &[0xaaa, 0xbbb, 0xccc]);
    }

    #[test]
    fn stops_at_a_frame_that_does_not_move_up_or_is_outside_the_stack() {
        let words = [0x1000, 0xaaa, 0, 0];
        let mut out = [0; 8];
        let n = walk_frames(0x1000, 0x1000, 0x1020, reader(&words), &mut out);
        assert_eq!(
            &out[..n],
            &[0xaaa],
            "a frame pointing at itself ends the walk"
        );
        assert_eq!(
            walk_frames(0x0ff8, 0x1000, 0x1020, reader(&words), &mut out),
            0
        );
        assert_eq!(
            walk_frames(0x1004, 0x1000, 0x1020, reader(&words), &mut out),
            0,
            "misaligned"
        );
    }

    #[test]
    fn keeps_at_most_the_buffer_length() {
        let words = [0x1010, 1, 0x1020, 2, 0x1030, 3, 0x1040, 4, 0, 5];
        let mut out = [0; 2];
        assert_eq!(
            walk_frames(0x1000, 0x1000, 0x1050, reader(&words), &mut out),
            2
        );
        assert_eq!(out, [1, 2]);
    }

    #[test]
    fn script_samples_tally_by_function() {
        let t = Box::new(super::script::Tally::new());
        for (f, n) in [(0x1000, 3), (0, 2), (0x2000, 1), (0x1000, 1)] {
            for _ in 0..n {
                t.record(f);
            }
        }
        let mut got = t.take();
        got.by_fn.sort();
        assert_eq!(got.by_fn, [(0x1000, 4), (0x2000, 1)]);
        assert_eq!((got.outside, got.dropped, got.script()), (2, 0, 5));
        assert_eq!(t.take(), super::script::Taken::default(), "emptied");
    }

    #[test]
    fn stack_lines_put_the_count_first() {
        let s = super::format_stacks(&[(0x10, vec![0x20, 0x30], 7)]);
        assert_eq!(s, "7 10 20 30\n");
    }
}

#[cfg(test)]
mod guest_walk_tests {
    use super::{GUEST_DEPTH, walk_guest};

    /// A fake guest stack: dword i is at 0x1000 + 4 * i; everything else is unmapped.
    fn reader(words: &[u32]) -> impl Fn(u32) -> Option<u32> + '_ {
        move |a| a.checked_sub(0x1000).filter(|o| o % 4 == 0).and_then(|o| words.get((o / 4) as usize).copied())
    }

    #[test]
    fn guest_ebp_walk_stops_at_bad_frame() {
        let mut out = [0; GUEST_DEPTH];
        // frame 0x1000 -> 0x1008 -> a saved ebp outside guest memory: two return addresses, no fault
        let words = [0x1008, 0xaaa, 0xdead_0000, 0xbbb];
        assert_eq!(walk_guest(0x1000, 0x1000, reader(&words), &mut out), 2);
        assert_eq!(&out[..2], &[0xaaa, 0xbbb]);
        // a frame pointer that is itself outside guest memory
        assert_eq!(walk_guest(0x1000, 0xdead_0000, reader(&words), &mut out), 0);
        // below the stack pointer, and misaligned
        assert_eq!(walk_guest(0x1008, 0x1000, reader(&words), &mut out), 0);
        assert_eq!(walk_guest(0x1000, 0x1002, reader(&words), &mut out), 0);
        // a frame whose saved ebp points at itself, or back down: stops after its own return address
        let looped = [0x1000, 0xccc];
        assert_eq!(walk_guest(0x1000, 0x1000, reader(&looped), &mut out), 1);
        // the top of the address space does not wrap
        assert_eq!(walk_guest(0, 0xffff_fffc, reader(&looped), &mut out), 0);
    }

    #[test]
    fn guest_walk_stops_at_the_depth_limit() {
        // a chain longer than the limit: every frame at 0x1000 + 8 * i points at the next
        let words: Vec<u32> = (0..2 * (GUEST_DEPTH as u32 + 4))
            .map(|i| if i % 2 == 0 { 0x1000 + 4 * (i + 2) } else { 0x100 + i })
            .collect();
        let mut out = [0; GUEST_DEPTH + 8];
        assert_eq!(walk_guest(0x1000, 0x1000, reader(&words), &mut out), GUEST_DEPTH);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_guest_guard_clears_the_pointers_on_drop() {
        // real memory, in case a sampler test on another thread reads the globals meanwhile
        let (gpr, eip) = ([0u32; 8], 0u32);
        let g = super::set_guest(gpr.as_ptr() as usize, &raw const eip as usize, 0, 0);
        assert_ne!(super::imp::guest_ptr(), 0);
        drop(g);
        assert_eq!(super::imp::guest_ptr(), 0);
    }

    #[test]
    fn guest_stack_lines_put_the_count_first() {
        assert_eq!(super::format_guest_stacks(&[(0x10, vec![0x20, 0x30], 7)]), "7 10 20 30\n");
    }
}

#[cfg(all(test, any(target_os = "linux", all(windows, target_arch = "x86_64"))))]
mod tests {
    use std::sync::{Mutex, MutexGuard};

    /// The process has one sampler: these tests take turns.
    static LOCK: Mutex<()> = Mutex::new(());

    fn lock() -> MutexGuard<'static, ()> {
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn a_busy_thread_collects_samples_at_its_cpu_rate() {
        let _g = lock();
        let _alive = deadline("a_busy_thread_collects_samples_at_its_cpu_rate");
        assert!(super::start(1000));
        let t = thread_cpu();
        let mut x = 0u64;
        while !long_enough(t) {
            x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(1));
        }
        let s = super::stop();
        let n: u64 = s.iter().map(|p| p.2).sum();
        assert!(n >= 100, "{n} samples in 300 ms of CPU at 1 kHz");
        assert!(!super::active());
        assert!(super::format(&s).lines().count() == s.len());
    }

    /// Whether the sampler has had its time: 300 ms of this thread's CPU.
    #[cfg(target_os = "linux")]
    fn long_enough(since: std::time::Duration) -> bool {
        thread_cpu() - since >= std::time::Duration::from_millis(300)
    }

    /// Its helper has no fixed rate on a busy PC, so there the samples count; the deadline ends a test that
    /// gets none.
    #[cfg(windows)]
    fn long_enough(_: std::time::Duration) -> bool {
        super::imp::taken() >= 200
    }

    #[cfg(windows)]
    fn thread_cpu() -> std::time::Duration {
        std::time::Duration::ZERO
    }

    /// CPU time the calling thread has used.
    #[cfg(target_os = "linux")]
    fn thread_cpu() -> std::time::Duration {
        // SAFETY: an all-zero timespec is a valid value, and clock_gettime only writes it.
        let t = unsafe {
            let mut t: libc::timespec = std::mem::zeroed();
            assert_eq!(libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t), 0);
            t
        };
        std::time::Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
    }

    /// Ends the test process as failed unless the returned value is dropped within 30 s: a guest call
    /// that never returns would keep the suite waiting for ever.
    fn deadline(test: &'static str) -> std::sync::mpsc::Sender<()> {
        use std::io::Write;
        let limit = std::time::Duration::from_secs(30);
        let (alive, dropped) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            if dropped.recv_timeout(limit) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                // Written directly: the test harness would keep a printed line to itself.
                let _ = writeln!(std::io::stderr(), "{test} hangs: no end after {limit:?}");
                // SAFETY: ends the process at once, whatever the other threads hold.
                unsafe { libc::_exit(101) };
            }
        });
        alive
    }

    #[test]
    fn a_native_guest_is_sampled_in_its_own_code() {
        const CODE: u32 = 0x0040_0000;
        let _g = lock();
        let _alive = deadline("a_native_guest_is_sampled_in_its_own_code");
        if let Err(e) = x86_jit::native::probe() {
            eprintln!("skipped: {e}");
            return;
        }
        let mut mem = guest_mem::GuestMemory::new_identity().unwrap();
        mem.map(CODE, 0x1000, guest_mem::Prot::RX).unwrap();
        // mov ecx, 20000000; top: dec ecx; jnz top; ret
        mem.write_bytes(CODE, &[0xB9, 0x00, 0x2D, 0x31, 0x01, 0x49, 0x75, 0xFD, 0xC3]).unwrap();
        let guest_loop = CODE as usize + 5..CODE as usize + 8;
        let mut m = x86_jit::Machine::new_native(mem).unwrap();
        assert!(super::start(1000));
        let t = thread_cpu();
        while !long_enough(t) {
            m.call(CODE, &[]).unwrap();
        }
        let s = super::stop();
        let all: u64 = s.iter().map(|p| p.2).sum();
        let inside: u64 = s.iter().filter(|p| guest_loop.contains(&p.0)).map(|p| p.2).sum();
        assert!(all >= 100, "{all} samples in 300 ms of CPU at 1 kHz");
        assert!(inside * 10 >= all * 9, "{inside} of {all} samples inside the guest's loop");
    }
}
