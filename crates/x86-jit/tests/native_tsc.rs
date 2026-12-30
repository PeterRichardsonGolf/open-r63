//! The guest's time-stamp counter in native mode: the real TSC in play, the guest clock (as the
//! translator's `rdtsc`) in a virtual-clock run, from the first guest instruction. Host clock
//! reads on the same thread keep working while the guest's trap. Linux makes the instruction trap;
//! on Windows the loader patches it, which `load` stands for here.
#![cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]

mod deadline;

use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
#[cfg(target_os = "linux")]
use x86_jit::native::CpuidMode;
use x86_jit::native::{NativeOptions, patch_tsc_range};
use x86_jit::{ExecError, HostRet, Machine};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;

static LOCK: Mutex<()> = Mutex::new(());

/// One test at a time, and none of them for ever.
fn lock() -> (deadline::Deadline, std::sync::MutexGuard<'static, ()>) {
    let turn = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    (deadline::Deadline::new(), turn)
}

fn machine(virtual_tsc: bool) -> Machine {
    let mut mem = GuestMemory::new_identity().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    Machine::new_native_with(mem, NativeOptions { virtual_tsc, ..Default::default() }).unwrap()
}

/// Writes `code` at `at` and, like the loader, patches its `rdtsc` sites where the system needs it.
fn load(m: &mut Machine, at: u32, code: &[u8]) {
    m.mem_mut().write_bytes(at, code).unwrap();
    patch_tsc_range(m, at, code.len() as u32).unwrap();
}

/// Two `rdtsc` reads, stored as (low, high) pairs at DATA and DATA + 8.
fn two_reads(m: &mut Machine) -> (u64, u64) {
    let mut a = CodeAssembler::new(32).unwrap();
    for at in [DATA, DATA + 8] {
        a.rdtsc().unwrap();
        a.mov(dword_ptr(at), eax).unwrap();
        a.mov(dword_ptr(at + 4), edx).unwrap();
    }
    a.ret().unwrap();
    load(m, CODE, &a.assemble(u64::from(CODE)).unwrap());
    m.call(CODE, &[]).unwrap();
    let r = |at| u64::from(m.mem().read_u32(at).unwrap()) | u64::from(m.mem().read_u32(at + 4).unwrap()) << 32;
    (r(DATA), r(DATA + 8))
}

#[test]
fn guest_rdtsc_reads_the_virtual_clock() {
    let _g = lock();
    let mut m = machine(true);
    assert_eq!(m.native_tsc(), Some("virtual"));
    x86_jit::set_virtual_clock(Some(5_000_000));
    let got = two_reads(&mut m);
    x86_jit::set_virtual_clock(None);
    assert_eq!(got, (5_000_000, 5_000_001), "one guest-clock read each, as the JIT");
}

#[test]
fn rdtsc_is_real_without_the_option() {
    let _g = lock();
    let mut m = machine(false);
    assert_eq!(m.native_tsc(), Some("real"));
    x86_jit::set_virtual_clock(Some(5_000_000));
    let (a, b) = two_reads(&mut m);
    x86_jit::set_virtual_clock(None);
    assert!(a != 5_000_000 && b > a, "the CPU's counter: {a} {b}");
}

#[test]
fn virtual_tsc_is_on_before_the_first_resume() {
    let _g = lock();
    let mut m = machine(true);
    // No virtual clock yet (as during the game's start-up calibration): the guest still reads
    // the guest clock, never the raw TSC.
    let before = x86_jit::guest_ns_peek();
    let (a, b) = two_reads(&mut m);
    let after = x86_jit::guest_ns_peek();
    assert!(before <= a && a <= b && b <= after, "{before} <= {a} <= {b} <= {after}");
}

#[cfg(target_os = "linux")]
/// The calling thread's TSC access (`PR_TSC_ENABLE` or `PR_TSC_SIGSEGV`).
fn tsc_access() -> libc::c_int {
    let mut mode: libc::c_int = 0;
    // SAFETY: prctl(PR_GET_TSC) writes this thread's flag into `mode`.
    assert_eq!(unsafe { libc::prctl(libc::PR_GET_TSC, &raw mut mode, 0, 0, 0) }, 0);
    mode
}

#[cfg(target_os = "linux")]
/// Whether a `cpuid` on the calling thread traps.
fn cpuid_traps() -> bool {
    const ARCH_GET_CPUID: libc::c_int = 0x1011;
    // SAFETY: arch_prctl(ARCH_GET_CPUID) only reads this thread's flag (1: cpuid enabled).
    unsafe { libc::syscall(libc::SYS_arch_prctl, ARCH_GET_CPUID, 0) == 0 }
}

#[cfg(target_os = "linux")]
/// Whether the kernel lists CPUID faulting among the CPU's features.
fn cpu_offers_cpuid_faulting() -> bool {
    let info = std::fs::read_to_string("/proc/cpuinfo").unwrap();
    info.split_whitespace().any(|flag| flag == "cpuid_fault")
}

#[cfg(target_os = "linux")]
/// Dropping a machine gives the thread its own TSC and `cpuid` back, and the next machine there
/// does not inherit the first one's virtual clock.
#[test]
fn a_second_machine_after_the_first_starts_clean() {
    let _g = lock();
    let vendor = std::arch::x86_64::__cpuid(0).ebx;
    let mut m = machine(true);
    assert_eq!(tsc_access(), libc::PR_TSC_SIGSEGV, "trapped while the machine lives");
    let faulting = cpu_offers_cpuid_faulting();
    let mode = if faulting { CpuidMode::Faulting } else { CpuidMode::Patched };
    assert_eq!((m.native_cpuid_mode(), cpuid_traps()), (Some(mode), faulting));
    x86_jit::set_virtual_clock(Some(5_000_000));
    let got = two_reads(&mut m);
    x86_jit::set_virtual_clock(None);
    assert_eq!(got, (5_000_000, 5_000_001));
    drop(m);
    assert_eq!(tsc_access(), libc::PR_TSC_ENABLE);
    assert!(!cpuid_traps());
    assert_eq!(std::arch::x86_64::__cpuid(0).ebx, vendor, "a host cpuid answers");

    let mut m = machine(false);
    assert_eq!(tsc_access(), libc::PR_TSC_ENABLE);
    let trapped = x86_jit::native::virtual_tsc_reads();
    // SAFETY: rdtsc has no preconditions.
    let before = unsafe { std::arch::x86_64::_rdtsc() };
    let (a, b) = two_reads(&mut m);
    // SAFETY: as above.
    let after = unsafe { std::arch::x86_64::_rdtsc() };
    assert!(before < a && a < b && b < after, "the CPU's counter: {before} < {a} < {b} < {after}");
    assert_eq!(x86_jit::native::virtual_tsc_reads(), trapped, "no read trapped");
}

/// `rdtscp` reads the same clock, names the first processor, and the guest goes on after its three
/// bytes (on Windows the third is a breakpoint now); the other registers and the flags are kept.
#[test]
fn guest_rdtscp_reads_the_virtual_clock() {
    let _g = lock();
    let mut m = machine(true);
    let mut a = CodeAssembler::new(32).unwrap();
    a.push(ebx).unwrap();
    a.mov(ebx, 0x1234_5678).unwrap();
    a.mov(ecx, 9).unwrap();
    // Carry, sign, zero, parity: SAHF loads them from AH.
    a.mov(eax, 0xC500).unwrap();
    a.sahf().unwrap();
    a.rdtscp().unwrap();
    a.mov(dword_ptr(DATA), eax).unwrap();
    a.mov(dword_ptr(DATA + 4), edx).unwrap();
    a.mov(dword_ptr(DATA + 8), ecx).unwrap();
    a.mov(dword_ptr(DATA + 12), ebx).unwrap();
    a.lahf().unwrap();
    a.movzx(eax, ah).unwrap();
    a.pop(ebx).unwrap();
    a.ret().unwrap();
    load(&mut m, CODE, &a.assemble(u64::from(CODE)).unwrap());
    x86_jit::set_virtual_clock(Some(0x1_0000_0005));
    let r = m.call(CODE, &[]);
    x86_jit::set_virtual_clock(None);
    assert_eq!(r.map(|f| f & 0xC5), Ok(0xC5), "the flags are kept");
    let got: Vec<u32> = (0..4).map(|i| m.mem().read_u32(DATA + 4 * i).unwrap()).collect();
    assert_eq!(got, [5, 1, 0, 0x1234_5678]);
}

/// A DLL of one code section at [`DLL`], whose start function is `code`.
fn dll(code: &[u8]) -> Vec<u8> {
    let mut f = vec![0u8; 0x400];
    let mut put = |at: usize, b: &[u8]| f[at..at + b.len()].copy_from_slice(b);
    put(0, b"MZ");
    put(0x3C, &0x40u32.to_le_bytes());
    put(0x40, b"PE\0\0");
    put(0x44, &0x14Cu16.to_le_bytes()); // i386
    put(0x46, &1u16.to_le_bytes()); // one section
    put(0x54, &0xE0u16.to_le_bytes()); // size of the optional header
    put(0x56, &0x2102u16.to_le_bytes()); // a 32-bit DLL
    let o = 0x58;
    put(o, &0x10Bu16.to_le_bytes());
    put(o + 16, &0x1000u32.to_le_bytes()); // entry
    put(o + 28, &DLL.to_le_bytes()); // image base
    put(o + 32, &0x1000u32.to_le_bytes()); // section alignment
    put(o + 36, &0x200u32.to_le_bytes()); // file alignment
    put(o + 56, &0x2000u32.to_le_bytes()); // image size
    put(o + 60, &0x200u32.to_le_bytes()); // headers
    put(o + 92, &16u32.to_le_bytes()); // directories, all empty
    let s = o + 0xE0;
    put(s, b".text");
    put(s + 8, &(code.len() as u32).to_le_bytes());
    put(s + 12, &0x1000u32.to_le_bytes());
    put(s + 16, &0x200u32.to_le_bytes());
    put(s + 20, &0x200u32.to_le_bytes());
    put(s + 36, &0x6000_0020u32.to_le_bytes()); // code, read, execute
    put(0x200, code);
    f
}
const DLL: u32 = 0x0100_0000;

/// A library the loader brings in reads the virtual clock from its start function on, also where an
/// earlier machine had another instruction.
#[test]
fn a_loaded_library_reads_the_virtual_clock_from_its_start() {
    let _g = lock();
    for wide in [true, false] {
        let mut m = machine(true);
        let mut a = CodeAssembler::new(32).unwrap();
        if wide { a.rdtscp().unwrap() } else { a.rdtsc().unwrap() }
        a.mov(dword_ptr(DATA), eax).unwrap();
        a.mov(eax, 1).unwrap();
        a.ret_1(12).unwrap();
        let image = dll(&a.assemble(u64::from(DLL + 0x1000)).unwrap());
        x86_jit::set_virtual_clock(Some(7_000_000));
        let r = m.load_module("clock.dll", &image);
        x86_jit::set_virtual_clock(None);
        assert_eq!(r, Ok(DLL));
        assert_eq!(m.mem().read_u32(DATA).unwrap(), 7_000_000);
    }
}

/// The game's own illegal instruction, where an earlier machine had an `rdtscp`, is still a fault.
#[test]
fn an_earlier_machines_site_is_forgotten() {
    let _g = lock();
    let mut m = machine(true);
    let mut a = CodeAssembler::new(32).unwrap();
    a.rdtscp().unwrap();
    a.ret().unwrap();
    load(&mut m, CODE, &a.assemble(u64::from(CODE)).unwrap());
    m.call(CODE, &[]).unwrap();
    drop(m);
    let mut m = machine(true);
    load(&mut m, CODE, &[0x0F, 0x0B, 0xC3, 0xC3]);
    assert!(m.call(CODE, &[]).is_err(), "a fault, not a clock read");
}

/// After a machine with a virtual clock, the next one's `rdtsc` is left alone and real.
#[test]
fn the_next_machine_reads_the_real_counter() {
    let _g = lock();
    drop(machine(true));
    let mut m = machine(false);
    let trapped = x86_jit::native::virtual_tsc_reads();
    let (a, b) = two_reads(&mut m);
    assert!(a < b, "the CPU's counter: {a} < {b}");
    assert_eq!(x86_jit::native::virtual_tsc_reads(), trapped, "no read trapped");
}

/// A thread that takes the virtual clock away and gives it back all the time, once it is let go.
/// Dropping it ends the thread: that must happen before the machine, which holds the clock, goes.
struct ClockChanger {
    /// 0: wait, 1: change the clock, 2: end.
    phase: Arc<AtomicU8>,
    /// How often the clock was given and taken away so far.
    changes: Arc<AtomicU64>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ClockChanger {
    /// The thread waits. Started before the machine exists, its own counter is not trapped.
    fn waiting() -> Self {
        let (phase, changes) = (Arc::new(AtomicU8::new(0)), Arc::new(AtomicU64::new(0)));
        let (p, c) = (phase.clone(), changes.clone());
        let thread = std::thread::spawn(move || {
            while p.load(SeqCst) == 0 {
                std::thread::yield_now();
            }
            while p.load(SeqCst) == 1 {
                x86_jit::set_virtual_clock(Some(1));
                x86_jit::set_virtual_clock(None);
                c.fetch_add(1, SeqCst);
            }
        });
        Self { phase, changes, thread: Some(thread) }
    }
}

impl Drop for ClockChanger {
    fn drop(&mut self) {
        self.phase.store(2, SeqCst);
        let _ = self.thread.take().unwrap().join();
    }
}

/// Another thread may take the virtual clock away, or give it back, while a trapped `rdtsc` is being
/// answered. The answer comes from one of the two clocks; the handler never reads a trapped counter.
#[test]
fn a_clock_that_changes_during_a_trapped_read_is_harmless() {
    const READS: u32 = 300_000;
    let _g = lock();
    let waiting = ClockChanger::waiting();
    let mut m = machine(true);
    // Declared after the machine, so dropped before it, also when something below panics.
    let changer = waiting;
    let mut a = CodeAssembler::new(32).unwrap();
    let mut top = a.create_label();
    a.mov(ecx, READS).unwrap();
    a.set_label(&mut top).unwrap();
    a.rdtsc().unwrap();
    a.dec(ecx).unwrap();
    a.jnz(top).unwrap();
    a.mov(eax, 77).unwrap();
    a.ret().unwrap();
    load(&mut m, CODE, &a.assemble(u64::from(CODE)).unwrap());
    changer.phase.store(1, SeqCst);
    // On a busy machine the other thread may not run during a call: call again until the clock
    // did change often enough while the guest was reading it.
    let mut during = 0;
    while during < 10_000 {
        let (reads, changes) = (x86_jit::native::virtual_tsc_reads(), changer.changes.load(SeqCst));
        assert_eq!(m.call(CODE, &[]), Ok(77));
        during += changer.changes.load(SeqCst) - changes;
        assert_eq!(x86_jit::native::virtual_tsc_reads() - reads, u64::from(READS));
    }
    drop(changer);
    x86_jit::set_virtual_clock(None);
}

fn host_clocks(m: &mut Machine) -> Result<HostRet, ExecError> {
    let t0 = std::time::Instant::now();
    // SAFETY: rdtsc has no preconditions.
    let tsc = unsafe { std::arch::x86_64::_rdtsc() };
    let t1 = std::time::Instant::now();
    m.set_eax(u32::from(t1 >= t0 && tsc != 0));
    Ok(HostRet::Ret)
}

#[test]
fn host_clock_runs_with_tsc_faulting() {
    let _g = lock();
    let mut m = machine(true);
    let host = m.register_host("test.dll", "host_clocks", host_clocks);
    let mut a = CodeAssembler::new(32).unwrap();
    a.mov(eax, host).unwrap();
    a.call(eax).unwrap();
    a.ret().unwrap();
    load(&mut m, CODE, &a.assemble(u64::from(CODE)).unwrap());
    assert_eq!(m.call(CODE, &[]).unwrap(), 1);
    // On Linux the test thread traps too while the machine lives.
    let t = std::time::Instant::now();
    assert!(t.elapsed().as_secs() < 5);
    drop(m);
    let _ = std::time::Instant::now();
}

/// The guest's `timeGetTime` (and `GetTickCount`) natively: milliseconds of the guest clock, as
/// under the JIT, never the raw TSC divided as if it ran at 1 GHz; and a read costs a crossing,
/// not a trapped `rdtsc` (Core's start-up calibration spins on it 600 million times under a
/// virtual clock).
fn time_get_time(m: &mut Machine) -> u32 {
    let tgt = m.guest_stub("winmm.dll", "timeGetTime").unwrap_or_else(|| m.thunk_for("winmm.dll", "timeGetTime"));
    let mut a = CodeAssembler::new(32).unwrap();
    a.mov(eax, tgt).unwrap();
    a.call(eax).unwrap();
    a.ret().unwrap();
    load(m, CODE + 0x200, &a.assemble(u64::from(CODE + 0x200)).unwrap());
    m.call(CODE + 0x200, &[]).unwrap()
}

fn with_win_api(virtual_tsc: bool) -> Machine {
    let mut m = machine(virtual_tsc);
    let dir = std::env::temp_dir().join(format!("rs3-native-tick-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    win_api::install(&mut m, win_api::ProcessConfig::new(&dir, dir.join("overlay")));
    m
}

#[test]
fn tick_count_reads_the_virtual_clock_natively() {
    let _g = lock();
    let mut m = with_win_api(true);
    assert!(m.guest_stub("winmm.dll", "timeGetTime").is_some(), "the native clock stub");
    assert!(m.guest_stub("kernel32.dll", "GetTickCount").is_some());
    x86_jit::set_virtual_clock(Some(5_000_000_000));
    let a = time_get_time(&mut m);
    assert_eq!(a, 10_000_000 + 5_000, "UPTIME_MS + 5 s of guest clock");
    assert_eq!(x86_jit::virtual_clock_now(), Some(5_000_000_001), "one read, one nanosecond, as the JIT");
    // Core's calibration spins on it: ten million reads stay cheap (no crossing, no signal) and move
    // the clock ten million nanoseconds; reads past the frame's allowance are counted.
    let tgt = m.guest_stub("winmm.dll", "timeGetTime").unwrap();
    let mut a = CodeAssembler::new(32).unwrap();
    let mut top = a.create_label();
    a.push(esi).unwrap();
    a.mov(esi, 10_000_000).unwrap();
    a.set_label(&mut top).unwrap();
    a.mov(eax, tgt).unwrap();
    a.call(eax).unwrap();
    a.dec(esi).unwrap();
    a.jnz(top).unwrap();
    a.pop(esi).unwrap();
    a.ret().unwrap();
    load(&mut m, CODE + 0x400, &a.assemble(u64::from(CODE + 0x400)).unwrap());
    x86_jit::set_virtual_clock(Some(0));
    x86_jit::set_virtual_clock_cap(Some(9_999_999));
    let before = x86_jit::virtual_clock_overruns();
    let t = Instant::now();
    m.call(CODE + 0x400, &[]).unwrap();
    let took = t.elapsed();
    let now = x86_jit::virtual_clock_now();
    let over = x86_jit::virtual_clock_overruns() - before;
    x86_jit::set_virtual_clock_cap(None);
    x86_jit::set_virtual_clock(None);
    assert_eq!(now, Some(10_000_000));
    assert_eq!(over, 0, "reads 0..9,999,999 are within an allowance of 9,999,999");
    assert!(took < std::time::Duration::from_secs(2), "10 M reads took {took:?}");
    assert!(m.crossings() < 10, "no crossing a read: {}", m.crossings());
}

#[test]
fn tick_count_runs_at_the_guest_clock_rate_in_play() {
    let _g = lock();
    let mut m = with_win_api(false);
    let (a, t) = (time_get_time(&mut m), Instant::now());
    while t.elapsed() < std::time::Duration::from_millis(200) {
        std::hint::spin_loop();
    }
    let b = time_get_time(&mut m);
    let d = b.wrapping_sub(a);
    assert!((180..=260).contains(&d), "200 ms of host time read as {d} ms");
}

#[cfg(target_os = "linux")]
/// The thread that runs the guest. The timer is the process's, so the kernel may hand a tick to
/// any thread; another thread's FS base is its own and says nothing about the guest's.
static GUEST_TID: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
#[cfg(target_os = "linux")]
/// The host FS base of the test thread, read before the guest runs.
static HOST_FS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(target_os = "linux")]
/// Sampler signals that landed outside guest code, and those of them whose FS base was not the host's.
static HOST_SAMPLES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(target_os = "linux")]
static FOREIGN_FS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(target_os = "linux")]
static ALL_SAMPLES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(target_os = "linux")]
fn tid() -> i64 {
    // SAFETY: gettid only returns the caller's id; it is safe in a signal handler.
    unsafe { libc::syscall(libc::SYS_gettid) }
}

#[cfg(target_os = "linux")]
fn fs_base() -> u64 {
    let v: u64;
    // SAFETY: native mode runs only where FSGSBASE is enabled (its probe checks it).
    unsafe { std::arch::asm!("rdfsbase {}", out(reg) v, options(nomem, nostack)) };
    v
}

#[cfg(target_os = "linux")]
/// A sampler in the shape of the devenv one: outside guest code it trusts the host FS base.
unsafe extern "C" fn count_prof(_: libc::c_int, _: *mut libc::siginfo_t, uc: *mut libc::c_void) {
    use std::sync::atomic::Ordering::Relaxed;
    if tid() != GUEST_TID.load(Relaxed) {
        return;
    }
    ALL_SAMPLES.fetch_add(1, Relaxed);
    // SAFETY: the kernel's ucontext.
    if unsafe { x86_jit::native::in_guest_code(uc) } {
        return;
    }
    HOST_SAMPLES.fetch_add(1, Relaxed);
    if fs_base() != HOST_FS.load(Relaxed) {
        FOREIGN_FS.fetch_add(1, Relaxed);
    }
}

#[cfg(target_os = "linux")]
/// A profiler's SIGPROF must never land inside the fault handler that answers a trapped `rdtsc`:
/// there the host code runs with the guest's FS base, and both handlers share one small signal
/// stack (a nested sampler overflowed it in debug builds and the kernel killed the process).
#[test]
fn a_sampler_signal_never_lands_inside_the_rdtsc_trap() {
    use std::sync::atomic::Ordering::Relaxed;
    let _g = lock();
    let mut m = machine(true);
    HOST_FS.store(fs_base(), Relaxed);
    GUEST_TID.store(tid(), Relaxed);
    // SAFETY: installs this test's SIGPROF handler; it only reads registers and bumps atomics.
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = count_prof as *const () as usize;
        sa.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK | libc::SA_RESTART;
        libc::sigemptyset(&mut sa.sa_mask);
        libc::sigaction(libc::SIGPROF, &sa, std::ptr::null_mut());
    }
    let mut a = CodeAssembler::new(32).unwrap();
    let mut top = a.create_label();
    a.mov(ecx, 300_000u32).unwrap();
    a.set_label(&mut top).unwrap();
    a.rdtsc().unwrap();
    a.dec(ecx).unwrap();
    a.jnz(top).unwrap();
    a.ret().unwrap();
    load(&mut m, CODE, &a.assemble(u64::from(CODE)).unwrap());
    x86_jit::set_virtual_clock(Some(1));
    let timer = |us: i64| {
        let t = libc::timeval { tv_sec: 0, tv_usec: us };
        let it = libc::itimerval { it_interval: t, it_value: t };
        // SAFETY: plain setitimer.
        unsafe { libc::setitimer(libc::ITIMER_PROF, &it, std::ptr::null_mut()) };
    };
    timer(20);
    let r = m.call(CODE, &[]);
    timer(0);
    x86_jit::set_virtual_clock(None);
    // SAFETY: back to the default action; the timer is off.
    unsafe { libc::signal(libc::SIGPROF, libc::SIG_IGN) };
    r.unwrap();
    assert!(ALL_SAMPLES.load(Relaxed) > 0, "the timer fired while the guest ran");
    assert_eq!(FOREIGN_FS.load(Relaxed), 0, "{} of {} host-side samples ran with the guest's FS base", FOREIGN_FS.load(Relaxed), HOST_SAMPLES.load(Relaxed));
}

#[cfg(target_os = "linux")]
/// The thread a native machine runs on gets a signal stack with room for the fault handler and
/// a host handler's frames (Rust's own is a few KiB).
#[test]
fn the_guest_thread_gets_a_roomy_signal_stack() {
    let _g = lock();
    let _m = machine(false);
    // SAFETY: reads this thread's signal stack.
    let st = unsafe {
        let mut st: libc::stack_t = std::mem::zeroed();
        assert_eq!(libc::sigaltstack(std::ptr::null(), &mut st), 0);
        st
    };
    assert_eq!(st.ss_flags & libc::SS_DISABLE, 0, "a signal stack is registered");
    assert!(st.ss_size >= 64 * 1024, "signal stack of {} bytes", st.ss_size);
}

#[cfg(target_os = "linux")]
/// A machine made on one thread and run on another gets the roomy signal stack there too.
#[test]
fn a_machine_moved_to_another_thread_gets_the_roomy_signal_stack_there() {
    let _g = lock();
    let mut m = machine(false);
    let mut a = CodeAssembler::new(32).unwrap();
    a.ret().unwrap();
    load(&mut m, CODE, &a.assemble(u64::from(CODE)).unwrap());
    // `Machine` is not `Send`; a launcher may move it anyway (see native_cpuid's moved-machine test).
    struct Moved(Machine);
    // SAFETY: the machine is used by one thread at a time: moved in, used, dropped there.
    unsafe impl Send for Moved {}
    let moved = Moved(m);
    let size = std::thread::spawn(move || {
        let mut moved = moved;
        moved.0.call(CODE, &[]).unwrap();
        // SAFETY: reads this thread's signal stack.
        unsafe {
            let mut st: libc::stack_t = std::mem::zeroed();
            assert_eq!(libc::sigaltstack(std::ptr::null(), &mut st), 0);
            assert_eq!(st.ss_flags & libc::SS_DISABLE, 0, "a signal stack is registered");
            st.ss_size
        }
    })
    .join()
    .unwrap();
    assert!(size >= 64 * 1024, "signal stack of {size} bytes on the thread that ran the machine");
}
