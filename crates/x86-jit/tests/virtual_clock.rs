//! The guest clock under `RS3_FIXED_FPS`: it follows what the launcher sets, not host time. Its
//! own test binary: the clock is a process-wide setting.

use std::sync::Mutex;
use std::time::Duration;

/// The clock is process-wide: the tests take turns.
static ONE: Mutex<()> = Mutex::new(());

#[test]
fn the_virtual_guest_clock_ignores_host_time_and_moves_only_when_set() {
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    let _ = x86_jit::guest_ns();
    x86_jit::set_virtual_clock(Some(5_000_000));
    let a = x86_jit::guest_ns();
    std::thread::sleep(Duration::from_millis(30));
    let b = x86_jit::guest_ns();
    assert!(a >= 5_000_000, "starts where it was set: {a}");
    assert!(b >= a && b - a < 1_000_000, "host time passed, the guest clock barely moved: {a} {b}");
    x86_jit::set_virtual_clock(Some(50_000_000));
    let c = x86_jit::guest_ns();
    assert!((50_000_000..51_000_000).contains(&c), "{c}");
    // The same sequence of reads gives the same times, run to run.
    x86_jit::set_virtual_clock(Some(7_000_000));
    let first = (x86_jit::guest_ns(), x86_jit::guest_ns(), x86_jit::guest_ns());
    x86_jit::set_virtual_clock(Some(7_000_000));
    let second = (x86_jit::guest_ns(), x86_jit::guest_ns(), x86_jit::guest_ns());
    assert_eq!(first, second);
    assert!(first.0 < first.1 && first.1 < first.2, "a spinning wait still sees time pass: {first:?}");
    // Off again: the host clock.
    x86_jit::set_virtual_clock(None);
    let t = x86_jit::guest_ns();
    std::thread::sleep(Duration::from_millis(20));
    assert!(x86_jit::guest_ns() - t >= 15_000_000);
}

const FRAME: u64 = 50_000_000;

#[test]
fn reads_within_a_frame_stay_before_the_next_frame_and_the_next_set_is_exact() {
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    x86_jit::set_virtual_clock(Some(FRAME));
    x86_jit::set_virtual_clock_cap(Some(FRAME - 1));
    let (over, behind) = (x86_jit::virtual_clock_overruns(), x86_jit::virtual_clock_behind());
    let mut last = 0;
    for _ in 0..1_000_000 {
        let t = x86_jit::guest_ns();
        assert!(t > last, "strictly increasing: {last} then {t}");
        last = t;
    }
    assert!(last < 2 * FRAME, "a load frame's million reads stay inside the frame: {last}");
    assert_eq!(x86_jit::virtual_clock_overruns(), over, "no overrun below the cap");
    // The next frame starts exactly at its base, not ahead by the reads made.
    x86_jit::set_virtual_clock_monotonic(2 * FRAME);
    assert_eq!(x86_jit::virtual_clock_now(), Some(2 * FRAME));
    assert_eq!(x86_jit::virtual_clock_behind(), behind, "not behind");
}

#[test]
fn the_cap_boundary_counts_the_first_read_past_it_and_the_spin_still_advances() {
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    // A 1000 ns frame: reads return base + 0 .. base + 999 inside it.
    x86_jit::set_virtual_clock(Some(10_000));
    x86_jit::set_virtual_clock_cap(Some(999));
    let over = x86_jit::virtual_clock_overruns();
    let mut last = 0;
    for n in 1..=1000u64 {
        last = x86_jit::guest_ns();
        assert_eq!(last, 10_000 + n - 1);
    }
    assert_eq!(x86_jit::virtual_clock_overruns(), over, "1000 reads (dt/step) are inside the frame");
    assert_eq!(x86_jit::guest_ns(), 11_000, "the 1001st read is the first past the boundary");
    assert_eq!(x86_jit::virtual_clock_overruns(), over + 1);
    for _ in 0..4000 {
        last = x86_jit::guest_ns();
    }
    assert!(last > 11_000, "a spin keeps moving time: {last}");
    assert_eq!(x86_jit::virtual_clock_overruns(), over + 4001);
}

#[test]
fn a_set_behind_the_clock_after_an_overrun_is_counted_and_never_goes_back() {
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    x86_jit::set_virtual_clock(Some(100));
    x86_jit::set_virtual_clock_cap(Some(999));
    for _ in 0..5000 {
        x86_jit::guest_ns();
    }
    let behind = x86_jit::virtual_clock_behind();
    let now = x86_jit::virtual_clock_now().unwrap();
    assert_eq!(now, 5100);
    x86_jit::set_virtual_clock_monotonic(2000);
    assert_eq!(x86_jit::virtual_clock_behind(), behind + 1);
    assert_eq!(x86_jit::virtual_clock_now(), Some(now), "the clock stays where it was");
    assert_eq!(x86_jit::guest_ns(), now, "and the next read does not repeat an earlier value");
    x86_jit::set_virtual_clock_monotonic(9000);
    assert_eq!(x86_jit::virtual_clock_now(), Some(9000), "a set ahead is exact");
    assert_eq!(x86_jit::virtual_clock_behind(), behind + 1);
}

#[test]
fn host_side_reads_do_not_move_the_clock() {
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    x86_jit::set_virtual_clock(Some(FRAME));
    x86_jit::set_virtual_clock_cap(Some(FRAME - 1));
    for _ in 0..1000 {
        assert_eq!(x86_jit::guest_ns_peek(), FRAME);
    }
    assert_eq!(x86_jit::guest_ns(), FRAME, "the first guest read still sees the base");
    x86_jit::set_virtual_clock_cap(None);
    x86_jit::set_virtual_clock(None);
}
