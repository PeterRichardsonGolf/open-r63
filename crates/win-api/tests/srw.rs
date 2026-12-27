//! Slim locks, condition variables, one-time initialisation and fiber-local storage.

mod common;

use common::Op::{Digit, Inc, Save, Std};
use win_api::testing::{scratch, stdcall};
use x86_jit::Machine;

const K: &str = "kernel32.dll";
const INFINITE: u32 = 0xFFFF_FFFF;
const SHARED: u32 = 1;

fn k32(m: &mut Machine, name: &str, args: &[u32]) -> u32 {
    stdcall(m, K, name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn read(m: &Machine, at: u32) -> u32 {
    m.mem().read_u32(at).unwrap()
}

fn cell(m: &mut Machine) -> u32 {
    scratch(m, &[0u8; 4])
}

fn thread(m: &mut Machine, ops: &[common::Op]) -> u32 {
    let start = common::routine(m, ops, 0, 4);
    let h = k32(m, "CreateThread", &[0, 0, start, 0, 0, 0]);
    assert_ne!(h, 0);
    h
}

/// Every other thread gets turns until it blocks.
fn let_run(m: &mut Machine) {
    for _ in 0..4 {
        k32(m, "Sleep", &[0]);
    }
}

fn join(m: &mut Machine, h: u32) {
    assert_eq!(k32(m, "WaitForSingleObject", &[h, INFINITE]), 0);
}

#[test]
fn srw_shared_blocks_exclusive() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let (lock, count) = (cell(&mut m), cell(&mut m));
    k32(&mut m, "AcquireSRWLockShared", &[lock]);
    let writer = thread(
        &mut m,
        &[
            Std(K, "AcquireSRWLockExclusive", &[lock]),
            Inc(count),
            Std(K, "ReleaseSRWLockExclusive", &[lock]),
        ],
    );
    let_run(&mut m);
    assert_eq!(read(&m, count), 0, "the writer waits for the reader");
    k32(&mut m, "ReleaseSRWLockShared", &[lock]);
    join(&mut m, writer);
    assert_eq!(
        (read(&m, count), read(&m, lock)),
        (1, 0),
        "it got the lock and gave it back"
    );
}

/// Two threads on one lock, one of them holding it shared: the reader may read again although a
/// writer waits (no deadlock), and the writer runs once both are released (no lost wake).
#[test]
fn a_reader_reads_again_while_a_writer_waits() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let (lock, order) = (cell(&mut m), cell(&mut m));
    let reader = thread(
        &mut m,
        &[
            Std(K, "AcquireSRWLockShared", &[lock]),
            Digit(order, 1),
            Std(K, "Sleep", &[5]),
            Std(K, "AcquireSRWLockShared", &[lock]),
            Digit(order, 2),
            Std(K, "ReleaseSRWLockShared", &[lock]),
            Std(K, "Sleep", &[5]),
            Digit(order, 3),
            Std(K, "ReleaseSRWLockShared", &[lock]),
        ],
    );
    let_run(&mut m);
    // The main thread is the writer.
    k32(&mut m, "AcquireSRWLockExclusive", &[lock]);
    assert_eq!(read(&m, order), 123, "the writer came after both reads");
    k32(&mut m, "ReleaseSRWLockExclusive", &[lock]);
    join(&mut m, reader);
    assert_eq!(read(&m, lock), 0);
}

#[test]
fn srw_try_acquire_fails_when_held() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let lock = cell(&mut m);
    assert_eq!(k32(&mut m, "TryAcquireSRWLockExclusive", &[lock]) & 0xFF, 1);
    assert_eq!(
        k32(&mut m, "TryAcquireSRWLockExclusive", &[lock]) & 0xFF,
        0,
        "held exclusive"
    );
    k32(&mut m, "ReleaseSRWLockExclusive", &[lock]);
    k32(&mut m, "AcquireSRWLockShared", &[lock]);
    assert_eq!(
        k32(&mut m, "TryAcquireSRWLockExclusive", &[lock]) & 0xFF,
        0,
        "held shared"
    );
    k32(&mut m, "ReleaseSRWLockShared", &[lock]);
    assert_eq!(
        k32(&mut m, "TryAcquireSRWLockExclusive", &[lock]) & 0xFF,
        1,
        "free again"
    );
}

#[test]
fn releasing_a_lock_that_is_not_held_is_an_error() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let lock = cell(&mut m);
    let e = stdcall(&mut m, K, "ReleaseSRWLockExclusive", &[lock]).unwrap_err();
    assert!(e.to_string().contains("slim lock"), "{e}");
}

#[test]
fn a_lock_nobody_can_release_is_reported() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let lock = cell(&mut m);
    k32(&mut m, "AcquireSRWLockExclusive", &[lock]);
    let e = stdcall(&mut m, K, "AcquireSRWLockExclusive", &[lock]).unwrap_err();
    assert!(e.to_string().contains("deadlock"), "{e}");
}

/// Waits on `cv` under `lock` (held shared or not), then notes `digit` while it holds the lock.
fn waiter(m: &mut Machine, cv: u32, lock: u32, shared: bool, order: u32, digit: u8) -> u32 {
    let how = if shared { "Shared" } else { "Exclusive" };
    let (take, give) = (
        format!("AcquireSRWLock{how}"),
        format!("ReleaseSRWLock{how}"),
    );
    thread(
        m,
        &[
            Std(K, &take, &[lock]),
            Std(
                K,
                "SleepConditionVariableSRW",
                &[cv, lock, INFINITE, u32::from(shared) * SHARED],
            ),
            Digit(order, digit),
            Std(K, &give, &[lock]),
        ],
    )
}

#[test]
fn condition_wakes_one() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let (cv, lock, order) = (cell(&mut m), cell(&mut m), cell(&mut m));
    let all: Vec<_> = (1..=3)
        .map(|i| waiter(&mut m, cv, lock, i == 2, order, i))
        .collect();
    let_run(&mut m);
    assert_eq!(
        (read(&m, order), read(&m, lock)),
        (0, 0),
        "all wait and none holds the lock"
    );
    k32(&mut m, "WakeConditionVariable", &[cv]);
    let_run(&mut m);
    assert_eq!(read(&m, order), 1, "one, and it is the first that waited");
    k32(&mut m, "WakeAllConditionVariable", &[cv]);
    for h in all {
        join(&mut m, h);
    }
    assert_eq!(read(&m, order), 123);
    assert_eq!(read(&m, lock), 0);
}

/// The wake comes while the waker still holds the lock: the woken thread has to wait for it and the
/// wake is not lost.
#[test]
fn a_wake_under_the_lock_is_not_lost() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    for shared in [false, true] {
        let (cv, lock, order) = (cell(&mut m), cell(&mut m), cell(&mut m));
        let h = waiter(&mut m, cv, lock, shared, order, 7);
        let_run(&mut m);
        k32(&mut m, "AcquireSRWLockExclusive", &[lock]);
        k32(&mut m, "WakeConditionVariable", &[cv]);
        let_run(&mut m);
        assert_eq!(read(&m, order), 0, "still waiting for the lock");
        k32(&mut m, "ReleaseSRWLockExclusive", &[lock]);
        join(&mut m, h);
        assert_eq!((read(&m, order), read(&m, lock)), (7, 0));
    }
}

#[test]
fn condition_wait_times_out() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let (cv, lock) = (cell(&mut m), cell(&mut m));
    for ms in [0, 5] {
        k32(&mut m, "AcquireSRWLockExclusive", &[lock]);
        k32(&mut m, "SetLastError", &[0]);
        assert_eq!(
            k32(&mut m, "SleepConditionVariableSRW", &[cv, lock, ms, 0]),
            0
        );
        assert_eq!(k32(&mut m, "GetLastError", &[]), 1460, "ERROR_TIMEOUT");
        assert_eq!(
            k32(&mut m, "TryAcquireSRWLockExclusive", &[lock]) & 0xFF,
            0,
            "the lock is held again"
        );
        k32(&mut m, "ReleaseSRWLockExclusive", &[lock]);
    }
}

/// A thread in a critical section sleeps; the other one, which wants the section, is not a deadlock.
#[test]
fn a_critical_section_whose_owner_sleeps_is_waited_for() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let (cs, count) = (scratch(&mut m, &[0u8; 24]), cell(&mut m));
    k32(&mut m, "InitializeCriticalSection", &[cs]);
    thread(
        &mut m,
        &[
            Std(K, "EnterCriticalSection", &[cs]),
            Std(K, "Sleep", &[10]),
            Inc(count),
            Std(K, "LeaveCriticalSection", &[cs]),
        ],
    );
    k32(&mut m, "Sleep", &[0]);
    k32(&mut m, "EnterCriticalSection", &[cs]);
    assert_eq!(read(&m, count), 1);
}

/// The owner ends without leaving the section: nobody can run again, and the error says who waits for
/// what.
#[test]
fn a_section_whose_owner_ended_is_reported_with_its_waiter() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let cs = scratch(&mut m, &[0u8; 24]);
    k32(&mut m, "InitializeCriticalSection", &[cs]);
    thread(&mut m, &[Std(K, "EnterCriticalSection", &[cs]), Std(K, "Sleep", &[5])]);
    k32(&mut m, "Sleep", &[0]);
    let owner = read(&m, cs + 12);
    let main = win_api::testing::main_tid(&m);
    assert!(owner != 0 && owner != main, "the other thread has it");
    let e = stdcall(&mut m, K, "EnterCriticalSection", &[cs]).unwrap_err().to_string();
    let want = format!("thread 0x{main:x} waits for critical section 0x{cs:08x}, held by thread 0x{owner:x} (ended)");
    assert!(e.contains(&want), "{e}");
}

/// Two threads want the section while its owner sleeps: they block. Taking turns asking for it would
/// switch threads all the time until the owner wakes.
#[test]
fn threads_that_want_a_critical_section_block() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let (cs, count) = common::sleeping_owner_and_a_waiter(&mut m, 50);
    let before = win_api::testing::thread_switches(&m);
    k32(&mut m, "EnterCriticalSection", &[cs]);
    k32(&mut m, "LeaveCriticalSection", &[cs]);
    let_run(&mut m);
    assert_eq!(read(&m, count), 2, "the owner and the other waiter had it");
    let switches = win_api::testing::thread_switches(&m) - before;
    assert!(switches < 20, "{switches} thread switches");
}

/// `BOOL once(INIT_ONCE*, void* parameter, void** context)`: Sleep(5); ++*parameter;
/// *context = 0x1230; return `ok`.
fn once_routine(m: &mut Machine, ok: u32) -> u32 {
    let sleep = m.thunk_for(K, "Sleep");
    let mut code = vec![0x6A, 5, 0xB8];
    code.extend(sleep.to_le_bytes());
    code.extend([0xFF, 0xD0, 0x8B, 0x44, 0x24, 0x08, 0xFF, 0x00]);
    code.extend([0x8B, 0x44, 0x24, 0x0C, 0xC7, 0x00, 0x30, 0x12, 0, 0, 0xB8]);
    code.extend(ok.to_le_bytes());
    code.extend([0xC2, 0x0C, 0x00]);
    scratch(m, &code)
}

#[test]
fn init_once_runs_once() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let (once, count, context, other) = (cell(&mut m), cell(&mut m), cell(&mut m), cell(&mut m));
    // A failed run does not count.
    let failing = once_routine(&mut m, 0);
    assert_eq!(
        k32(
            &mut m,
            "InitOnceExecuteOnce",
            &[once, failing, count, context]
        ),
        0
    );
    assert_eq!(
        (read(&m, once), read(&m, count), read(&m, context)),
        (0, 1, 0)
    );
    // The thread is inside the function, asleep, when the main thread wants it too.
    let f = once_routine(&mut m, 1);
    let h = thread(
        &mut m,
        &[Std(K, "InitOnceExecuteOnce", &[once, f, count, other])],
    );
    k32(&mut m, "Sleep", &[0]);
    assert_eq!(
        k32(&mut m, "InitOnceExecuteOnce", &[once, f, count, context]),
        1
    );
    assert_eq!(read(&m, count), 2, "one run for both");
    assert_eq!(read(&m, context), 0x1230);
    join(&mut m, h);
    assert_eq!(
        read(&m, other),
        0x1230,
        "the thread that ran it gets the context too"
    );
    assert_eq!(k32(&mut m, "InitOnceExecuteOnce", &[once, f, count, 0]), 1);
    assert_eq!(read(&m, count), 2);
}

#[test]
fn fls_value_is_per_thread() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let (seen, freed) = (cell(&mut m), cell(&mut m));
    // `void callback(void* value)`: *freed = value.
    let mut callback = vec![0x8B, 0x44, 0x24, 0x04, 0xA3];
    callback.extend(freed.to_le_bytes());
    callback.extend([0xC2, 4, 0]);
    let callback = scratch(&mut m, &callback);
    let i = k32(&mut m, "FlsAlloc", &[callback]);
    assert_ne!(i, INFINITE);
    assert_eq!(k32(&mut m, "FlsSetValue", &[i, 111]), 1);
    m.mem_mut().write_u32(seen, 5).unwrap();
    let start = common::routine(
        &mut m,
        &[
            Std(K, "FlsGetValue", &[i]),
            Save(seen),
            Std(K, "FlsSetValue", &[i, 222]),
            Std(K, "Sleep", &[0]),
        ],
        9,
        4,
    );
    let h = k32(&mut m, "CreateThread", &[0, 0, start, 0, 0, 0]);
    k32(&mut m, "Sleep", &[0]);
    assert_eq!(read(&m, seen), 0, "a new thread starts without a value");
    assert_eq!(
        k32(&mut m, "FlsGetValue", &[i]),
        111,
        "the main thread kept its own"
    );
    assert_eq!(read(&m, freed), 0);
    join(&mut m, h);
    assert_eq!(
        read(&m, freed),
        222,
        "the callback got the ending thread's value"
    );
    let code = cell(&mut m);
    k32(&mut m, "GetExitCodeThread", &[h, code]);
    assert_eq!(
        read(&m, code),
        9,
        "the callback does not change the exit code"
    );
    k32(&mut m, "SetLastError", &[0]);
    assert_eq!(k32(&mut m, "FlsSetValue", &[99, 1]), 0);
    assert_eq!(
        k32(&mut m, "GetLastError", &[]),
        87,
        "ERROR_INVALID_PARAMETER"
    );
}
