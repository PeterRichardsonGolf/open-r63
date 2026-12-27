//! The guest's waits and wall clock on the virtual clock (`RS3_FIXED_FPS`): nothing in them reads
//! host time. Its own test binary: the clock is a process-wide setting.

mod common;

use std::time::Duration;

use win_api::clock::Instant;
use win_api::testing::{scratch, stdcall};

/// The clock is process-wide: the tests take turns.
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn read_ft(m: &mut x86_jit::Machine) -> u64 {
    let p = scratch(m, &[0u8; 8]);
    stdcall(m, "kernel32.dll", "GetSystemTimeAsFileTime", &[p]).unwrap();
    m.mem().read_u64(p).unwrap()
}

#[test]
fn guest_waits_and_the_wall_clock_run_on_the_virtual_clock() {
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    let d = common::dirs();
    let mut m = common::machine(&d);
    win_api::clock::set_virtual(Some(1_000_000_000));
    // A sleep with nothing else to run jumps the clock to its deadline instead of waiting.
    let start = std::time::Instant::now();
    let deadline = Instant::now() + Duration::from_secs(5);
    win_api::clock::sleep_until(deadline);
    assert!(start.elapsed() < Duration::from_millis(500), "no real sleep: {:?}", start.elapsed());
    assert!(Instant::now() >= deadline);
    assert!(Instant::now().saturating_duration_since(deadline) < Duration::from_millis(10));
    // The wall clock is a fixed date plus the virtual time: the same in every run.
    x86_jit::set_virtual_clock(Some(20_000_000_000));
    let a = read_ft(&mut m);
    x86_jit::set_virtual_clock(Some(20_000_000_000));
    let b = read_ft(&mut m);
    assert_eq!(a, b, "the same virtual time reads the same wall time");
    // The launcher's setter never goes back.
    win_api::clock::set_virtual(Some(1_000));
    assert!(x86_jit::virtual_clock_now().unwrap() >= 20_000_000_000, "set_virtual does not go back");
    win_api::clock::set_virtual(Some(21_000_000_000));
    let c = read_ft(&mut m);
    assert!((c - a) / 10_000_000 == 1, "one virtual second is a second of wall time: {}", c - a);
    // The tick count follows too.
    let t1 = stdcall(&mut m, "kernel32.dll", "GetTickCount", &[]).unwrap();
    std::thread::sleep(Duration::from_millis(30));
    let t2 = stdcall(&mut m, "kernel32.dll", "GetTickCount", &[]).unwrap();
    assert_eq!(t1, t2, "host time passing does not move the tick count");
    win_api::clock::set_virtual(None);
}

#[test]
fn guest_called_clock_thunks_advance_the_virtual_clock() {
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    let d = common::dirs();
    let mut m = common::machine(&d);
    x86_jit::set_virtual_clock(Some(40_000_000_000));
    let p = scratch(&mut m, &[0u8; 8]);
    let mut last = 0;
    for _ in 0..1000 {
        stdcall(&mut m, "kernel32.dll", "QueryPerformanceCounter", &[p]).unwrap();
        let v = m.mem().read_u64(p).unwrap();
        assert!(v >= last);
        last = v;
    }
    let moved = x86_jit::virtual_clock_now().unwrap() - 40_000_000_000;
    assert!(moved >= 1000, "a guest spinning on QueryPerformanceCounter sees time move: {moved} ns");
    let before = x86_jit::virtual_clock_now().unwrap();
    for _ in 0..100 {
        stdcall(&mut m, "kernel32.dll", "GetTickCount", &[]).unwrap();
    }
    assert!(x86_jit::virtual_clock_now().unwrap() >= before + 100, "GetTickCount reads count too");
    x86_jit::set_virtual_clock(None);
}

#[test]
fn win_api_set_virtual_after_an_overrun_counts_behind_and_stays_monotonic() {
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    x86_jit::set_virtual_clock(Some(1_000));
    x86_jit::set_virtual_clock_cap(Some(99));
    for _ in 0..500 {
        x86_jit::guest_ns();
    }
    let behind = x86_jit::virtual_clock_behind();
    win_api::clock::set_virtual(Some(1_100));
    assert_eq!(x86_jit::virtual_clock_behind(), behind + 1);
    assert_eq!(x86_jit::virtual_clock_now(), Some(1_500));
    win_api::clock::set_virtual(Some(2_000));
    assert_eq!(x86_jit::virtual_clock_now(), Some(2_000));
    x86_jit::set_virtual_clock_cap(None);
    x86_jit::set_virtual_clock(None);
}

/// The virtual clock stands still while guest threads run: threads that take turns asking for a held
/// critical section would never let its sleeping owner's time come.
#[test]
fn a_critical_section_two_threads_want_lets_the_clock_reach_its_sleeping_owner() {
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    let d = common::dirs();
    let mut m = common::machine(&d);
    m.set_budget(1_000_000);
    win_api::clock::set_virtual(Some(1_000_000_000));
    let (cs, count) = common::sleeping_owner_and_a_waiter(&mut m, 50);
    let r = stdcall(&mut m, "kernel32.dll", "EnterCriticalSection", &[cs]);
    let now = x86_jit::virtual_clock_now();
    win_api::clock::set_virtual(None);
    r.unwrap();
    assert!(m.mem().read_u32(count).unwrap() >= 1, "the owner is done");
    assert!(now.unwrap() >= 1_050_000_000, "its sleep has passed");
}
