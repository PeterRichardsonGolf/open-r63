//! Events, mutexes and semaphores with state: waits block the calling guest thread until the
//! object is signalled or the timeout passes, and `Sleep` keeps a thread off the processor until
//! its deadline.

mod common;

use std::time::{Duration, Instant};

use win_api::testing::{scratch, stdcall};
use x86_jit::Machine;

const INFINITE: u32 = 0xFFFF_FFFF;
const WAIT_TIMEOUT: u32 = 0x102;

fn k32(m: &mut Machine, name: &str, args: &[u32]) -> u32 {
    stdcall(m, "kernel32.dll", name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// Guest code builder for small thread routines.
struct Code(Vec<u8>);

impl Code {
    fn new() -> Self {
        Self(Vec::new())
    }
    /// `push args (right to left); mov eax, thunk; call eax`
    fn call(mut self, m: &mut Machine, name: &str, args: &[u32]) -> Self {
        for &a in args.iter().rev() {
            self.0.push(0x68);
            self.0.extend(a.to_le_bytes());
        }
        self.0.push(0xB8);
        self.0
            .extend(m.thunk_for("kernel32.dll", name).to_le_bytes());
        self.0.extend([0xFF, 0xD0]);
        self
    }
    /// `mov [at], eax`
    fn store_eax(mut self, at: u32) -> Self {
        self.0.push(0xA3);
        self.0.extend(at.to_le_bytes());
        self
    }
    /// `inc dword [at]`
    fn inc(mut self, at: u32) -> Self {
        self.0.extend([0xFF, 0x05]);
        self.0.extend(at.to_le_bytes());
        self
    }
    /// `xor eax, eax; ret 4`
    fn ret(mut self, m: &mut Machine) -> u32 {
        self.0.extend([0x31, 0xC0, 0xC2, 0x04, 0x00]);
        scratch(m, &self.0)
    }
}

fn word(m: &mut Machine) -> u32 {
    scratch(m, &[0u8; 4])
}

fn read(m: &Machine, at: u32) -> u32 {
    m.mem().read_u32(at).unwrap()
}

fn spawn(m: &mut Machine, start: u32) -> u32 {
    let th = k32(m, "CreateThread", &[0, 0, start, 0, 0, 0]);
    assert_ne!(th, 0);
    th
}

#[test]
fn an_unset_event_blocks_its_waiter_until_set() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let ev = k32(&mut m, "CreateEventA", &[0, 0, 0, 0]); // auto-reset, unsignalled
    let (out, done) = (word(&mut m), word(&mut m));
    m.mem_mut().write_u32(out, 0xDEAD).unwrap();
    let start = Code::new()
        .call(&mut m, "WaitForSingleObject", &[ev, INFINITE])
        .store_eax(out)
        .inc(done)
        .ret(&mut m);
    let th = spawn(&mut m, start);
    k32(&mut m, "Sleep", &[0]);
    assert_eq!(read(&m, done), 0, "still waiting: the event is not set");
    assert_eq!(k32(&mut m, "SetEvent", &[ev]), 1);
    assert_eq!(k32(&mut m, "WaitForSingleObject", &[th, INFINITE]), 0);
    assert_eq!((read(&m, out), read(&m, done)), (0, 1), "WAIT_OBJECT_0");
    assert_eq!(
        k32(&mut m, "WaitForSingleObject", &[ev, 0]),
        WAIT_TIMEOUT,
        "the waiter's wake reset the auto-reset event"
    );
}

#[test]
fn events_poll_with_their_reset_mode() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let auto = k32(&mut m, "CreateEventA", &[0, 0, 0, 0]);
    assert_eq!(k32(&mut m, "WaitForSingleObject", &[auto, 0]), WAIT_TIMEOUT);
    k32(&mut m, "SetEvent", &[auto]);
    assert_eq!(k32(&mut m, "WaitForSingleObject", &[auto, 0]), 0);
    assert_eq!(k32(&mut m, "WaitForSingleObject", &[auto, 0]), WAIT_TIMEOUT);

    let manual = k32(&mut m, "CreateEventA", &[0, 1, 1, 0]); // manual, initially set
    assert_eq!(k32(&mut m, "WaitForSingleObject", &[manual, 0]), 0);
    assert_eq!(
        k32(&mut m, "WaitForSingleObject", &[manual, 0]),
        0,
        "stays set"
    );
    k32(&mut m, "ResetEvent", &[manual]);
    assert_eq!(
        k32(&mut m, "WaitForSingleObject", &[manual, 0]),
        WAIT_TIMEOUT
    );
}

#[test]
fn a_named_event_is_one_object() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let name = win_api::testing::guest_str(&mut m, "RS3_TEST_EVENT");
    let a = k32(&mut m, "CreateEventA", &[0, 1, 0, name]);
    let b = k32(&mut m, "CreateEventA", &[0, 1, 0, name]);
    k32(&mut m, "SetEvent", &[a]);
    assert_eq!(k32(&mut m, "WaitForSingleObject", &[b, 0]), 0);
}

#[test]
fn a_timed_wait_on_an_unset_event_times_out() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let ev = k32(&mut m, "CreateEventA", &[0, 0, 0, 0]);
    let t = Instant::now();
    assert_eq!(k32(&mut m, "WaitForSingleObject", &[ev, 30]), WAIT_TIMEOUT);
    assert!(
        t.elapsed() >= Duration::from_millis(30),
        "{:?}",
        t.elapsed()
    );
}

#[test]
fn a_mutex_held_by_one_thread_blocks_another() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let mx = k32(&mut m, "CreateMutexA", &[0, 1, 0]); // owned by the main thread
    assert_eq!(
        k32(&mut m, "WaitForSingleObject", &[mx, 0]),
        0,
        "recursive for its owner"
    );
    let done = word(&mut m);
    let start = Code::new()
        .call(&mut m, "WaitForSingleObject", &[mx, INFINITE])
        .inc(done)
        .call(&mut m, "ReleaseMutex", &[mx])
        .ret(&mut m);
    let th = spawn(&mut m, start);
    k32(&mut m, "Sleep", &[0]);
    assert_eq!(read(&m, done), 0);
    assert_eq!(k32(&mut m, "ReleaseMutex", &[mx]), 1);
    k32(&mut m, "Sleep", &[0]);
    assert_eq!(read(&m, done), 0, "still held once (taken twice)");
    assert_eq!(k32(&mut m, "ReleaseMutex", &[mx]), 1);
    assert_eq!(k32(&mut m, "WaitForSingleObject", &[th, INFINITE]), 0);
    assert_eq!(read(&m, done), 1);
    assert_eq!(k32(&mut m, "ReleaseMutex", &[mx]), 0, "not the owner");
    assert_eq!(
        k32(&mut m, "WaitForSingleObject", &[mx, 0]),
        0,
        "free again"
    );
}

#[test]
fn semaphores_count() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let s = k32(&mut m, "CreateSemaphoreA", &[0, 1, 2, 0]);
    assert_eq!(k32(&mut m, "WaitForSingleObject", &[s, 0]), 0);
    assert_eq!(k32(&mut m, "WaitForSingleObject", &[s, 0]), WAIT_TIMEOUT);
    let prev = word(&mut m);
    assert_eq!(k32(&mut m, "ReleaseSemaphore", &[s, 2, prev]), 1);
    assert_eq!(read(&m, prev), 0);
    assert_eq!(
        k32(&mut m, "ReleaseSemaphore", &[s, 1, prev]),
        0,
        "past the maximum"
    );
    assert_eq!(k32(&mut m, "WaitForSingleObject", &[s, 0]), 0);
    assert_eq!(k32(&mut m, "WaitForSingleObject", &[s, 0]), 0);
    assert_eq!(k32(&mut m, "WaitForSingleObject", &[s, 0]), WAIT_TIMEOUT);
}

#[test]
fn wait_for_multiple_objects_any_and_all() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let a = k32(&mut m, "CreateEventA", &[0, 1, 0, 0]);
    let b = k32(&mut m, "CreateEventA", &[0, 1, 1, 0]);
    let hs = scratch(&mut m, &[a.to_le_bytes(), b.to_le_bytes()].concat());
    assert_eq!(
        k32(&mut m, "WaitForMultipleObjects", &[2, hs, 0, 0]),
        1,
        "b"
    );
    assert_eq!(
        k32(&mut m, "WaitForMultipleObjects", &[2, hs, 1, 0]),
        WAIT_TIMEOUT,
        "not all"
    );
    k32(&mut m, "SetEvent", &[a]);
    assert_eq!(
        k32(&mut m, "WaitForMultipleObjects", &[2, hs, 1, 0]),
        0,
        "all"
    );
    assert_eq!(
        k32(&mut m, "WaitForMultipleObjects", &[2, hs, 0, 0]),
        0,
        "lowest index"
    );
}

#[test]
fn a_sleeping_thread_waits_for_its_deadline() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let done = word(&mut m);
    let start = Code::new()
        .call(&mut m, "Sleep", &[60])
        .inc(done)
        .ret(&mut m);
    let t = Instant::now();
    let th = spawn(&mut m, start);
    k32(&mut m, "Sleep", &[0]);
    assert_eq!(read(&m, done), 0, "asleep");
    assert_eq!(k32(&mut m, "WaitForSingleObject", &[th, INFINITE]), 0);
    assert_eq!(read(&m, done), 1);
    assert!(
        t.elapsed() >= Duration::from_millis(60),
        "{:?}",
        t.elapsed()
    );
}

#[test]
fn the_host_gives_other_threads_a_turn() {
    // The game's main loop never blocks; the launcher yields once per frame instead.
    let d = common::dirs();
    let mut m = common::machine(&d);
    let counter = word(&mut m);
    // loop: inc [counter]; Sleep(0); jmp loop
    let mut code = Code::new().inc(counter).call(&mut m, "Sleep", &[0]).0;
    let back = -(code.len() as i8 + 2);
    code.extend([0xEB, back as u8]);
    let start = scratch(&mut m, &code);
    spawn(&mut m, start);
    win_api::run_other_threads(&mut m).unwrap();
    assert_eq!(read(&m, counter), 1, "one turn");
    win_api::run_other_threads(&mut m).unwrap();
    assert_eq!(read(&m, counter), 2);
    assert_eq!(
        k32(&mut m, "GetCurrentThreadId", &[]),
        win_api::testing::main_tid(&m),
        "back on the main thread"
    );
}

#[test]
fn open_finds_named_objects_of_its_kind() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let name = win_api::testing::guest_str(&mut m, "RS3_OPEN_ME");
    let missing = win_api::testing::guest_str(&mut m, "RS3_NOT_THERE");
    let ev = k32(&mut m, "CreateEventA", &[0, 1, 0, name]);
    let opened = k32(&mut m, "OpenEventA", &[0x1F_0003, 0, name]);
    assert_ne!(opened, 0);
    assert_ne!(opened, ev, "a new handle");
    k32(&mut m, "SetEvent", &[opened]);
    assert_eq!(
        k32(&mut m, "WaitForSingleObject", &[ev, 0]),
        0,
        "the same event"
    );
    assert_eq!(k32(&mut m, "OpenEventA", &[0x1F_0003, 0, missing]), 0);
    assert_eq!(k32(&mut m, "GetLastError", &[]), 2, "ERROR_FILE_NOT_FOUND");
    assert_eq!(
        k32(&mut m, "OpenMutexA", &[0x1F_0001, 0, name]),
        0,
        "not a mutex"
    );
    let mx_name = win_api::testing::guest_str(&mut m, "RS3_MUTEX");
    k32(&mut m, "CreateMutexA", &[0, 0, mx_name]);
    assert_ne!(k32(&mut m, "OpenMutexA", &[0x1F_0001, 0, mx_name]), 0);
    let sem_name = win_api::testing::guest_wstr(&mut m, "RS3_SEM");
    k32(&mut m, "CreateSemaphoreW", &[0, 0, 1, sem_name]);
    assert_ne!(k32(&mut m, "OpenSemaphoreW", &[0x1F_0003, 0, sem_name]), 0);
}

/// A guest routine that calls `GetTickCount` until `ms` milliseconds have passed: one long main-thread
/// call that makes hosted calls, like a map load.
fn busy_main(m: &mut Machine, ms: u32) -> u32 {
    let tick = m.thunk_for("kernel32.dll", "GetTickCount").to_le_bytes();
    let mut c = vec![0xB8];
    c.extend(tick);
    c.extend([0xFF, 0xD0, 0x89, 0xC6]); // call eax; mov esi, eax
    // top:
    c.push(0xB8);
    c.extend(tick);
    c.extend([0xFF, 0xD0, 0x29, 0xF0, 0x3D]); // call eax; sub eax, esi; cmp eax, ms
    c.extend(ms.to_le_bytes());
    c.extend([0x72, 0xF0, 0xC3]); // jb top (-16); ret
    // The time ends it: a fast processor turns more often than the usual budget allows.
    m.set_budget(u64::MAX);
    scratch(m, &c)
}

/// The sound stream's thread loop: `inc [counter]; Sleep(1); jmp loop`.
fn counting_thread(m: &mut Machine, counter: u32) -> u32 {
    let mut code = Code::new().inc(counter).call(m, "Sleep", &[1]).0;
    let back = -(code.len() as i8 + 2);
    code.extend([0xEB, back as u8]);
    scratch(m, &code)
}

static SERVICE_RUNS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn count_service(_: &mut Machine) {
    SERVICE_RUNS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

#[test]
fn another_thread_runs_during_one_long_main_thread_call() {
    // A map load is one long call that never returns to the frame loop: without stall slicing the
    // music stream thread gets no turn in it.
    let d = common::dirs();
    let mut m = common::machine(&d);
    let counter = word(&mut m);
    let start = counting_thread(&mut m, counter);
    spawn(&mut m, start);
    let main = busy_main(&mut m, 400);
    m.call(main, &[]).unwrap();
    assert_eq!(read(&m, counter), 0, "off by default: the other thread got no turn in a 400 ms call");

    SERVICE_RUNS.store(0, std::sync::atomic::Ordering::SeqCst);
    win_api::enable_stall_slicing(&mut m, Some(count_service));
    let main = busy_main(&mut m, 400);
    m.call(main, &[]).unwrap();
    let turns = read(&m, counter);
    assert!(turns >= 4, "the stream thread ran {turns} times in a 400 ms stall");
    assert!(SERVICE_RUNS.load(std::sync::atomic::Ordering::SeqCst) >= 4, "the audio service ran with each slice");
    assert_eq!(win_api::stall_slices(&m), u64::from(turns), "one slice, one turn");
    assert_eq!(k32(&mut m, "GetCurrentThreadId", &[]), win_api::testing::main_tid(&m), "back on the main thread");
    win_api::disable_stall_slicing(&mut m);
}

#[test]
fn a_frame_loop_that_keeps_turning_is_not_sliced() {
    // run_other_threads each frame is a turn boundary: a main thread that returns to it in time
    // never sees a stall slice.
    let d = common::dirs();
    let mut m = common::machine(&d);
    let counter = word(&mut m);
    let start = counting_thread(&mut m, counter);
    spawn(&mut m, start);
    win_api::enable_stall_slicing(&mut m, None);
    for _ in 0..5 {
        let main = busy_main(&mut m, 10);
        m.call(main, &[]).unwrap();
        win_api::run_other_threads(&mut m).unwrap();
    }
    assert_eq!(win_api::stall_slices(&m), 0);
    assert_eq!(read(&m, counter), 5, "only the frame's own turns");
}
