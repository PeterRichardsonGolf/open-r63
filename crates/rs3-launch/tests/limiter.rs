//! The frame-rate limiter's pacing.

use std::time::{Duration, Instant};

use rs3_launch::devenv::limiter::FrameLimiter;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn off_never_waits() {
    let mut l = FrameLimiter::new(0);
    let t = Instant::now();
    assert!(!l.is_on());
    assert_eq!(l.wait_for(t), Duration::ZERO);
    assert_eq!(l.wait_for(t), Duration::ZERO);
}

#[test]
fn a_fast_frame_waits_out_the_rest_of_the_period() {
    // 100 fps: a 10 ms period.
    let mut l = FrameLimiter::new(100);
    let t0 = Instant::now();
    assert_eq!(l.wait_for(t0), Duration::ZERO, "the first frame starts the clock");
    // The next frame is done 3 ms later: 7 ms to wait.
    assert_eq!(l.wait_for(t0 + ms(3)), ms(7));
    // Woke on time at t0+10; the frame took 4 ms: wait 6 ms to land on t0+20.
    assert_eq!(l.wait_for(t0 + ms(14)), ms(6));
}

#[test]
fn pacing_does_not_drift_when_frames_vary() {
    let mut l = FrameLimiter::new(100);
    let t0 = Instant::now();
    l.wait_for(t0);
    // Frames finish at varying times; after each wait the loop is at the deadline.
    let mut now = t0;
    for work in [2u64, 9, 1, 5, 0, 8] {
        let finished = now + ms(work);
        let w = l.wait_for(finished);
        now = finished + w;
    }
    assert_eq!(now - t0, ms(60), "six frames at 10 ms");
}

#[test]
fn a_slow_frame_is_not_made_up_with_a_burst() {
    let mut l = FrameLimiter::new(100);
    let t0 = Instant::now();
    l.wait_for(t0);
    // A 55 ms hitch: no wait, and the next frames are paced from now, not rushed to catch up.
    assert_eq!(l.wait_for(t0 + ms(55)), Duration::ZERO);
    assert_eq!(l.wait_for(t0 + ms(58)), ms(7));
}

#[test]
fn the_rate_can_change_and_turn_off() {
    let mut l = FrameLimiter::new(50);
    let t0 = Instant::now();
    l.wait_for(t0);
    assert_eq!(l.wait_for(t0 + ms(5)), ms(15));
    l.set_limit(0);
    assert_eq!(l.wait_for(t0 + ms(20)), Duration::ZERO);
}

#[test]
fn sleeping_holds_the_period_in_real_time() {
    let mut l = FrameLimiter::new(100);
    l.wait(); // starts the clock
    let t = Instant::now();
    for _ in 0..10 {
        l.wait();
    }
    let took = t.elapsed();
    // Ten periods of 10 ms. Never early; a generous bound late for a loaded machine.
    assert!(took >= ms(99), "{took:?}");
    assert!(took < ms(150), "{took:?}");
}

use rs3_launch::devenv::limiter::effective_limit;

#[test]
fn the_menu_cap_applies_only_in_menus() {
    // No game cap, menu cap 60.
    assert_eq!(effective_limit(0, 60, true), 60);
    assert_eq!(effective_limit(0, 60, false), 0);
}

#[test]
fn the_lower_of_the_game_cap_and_the_menu_cap_wins_in_menus() {
    assert_eq!(effective_limit(30, 60, true), 30);
    assert_eq!(effective_limit(144, 60, true), 60);
    assert_eq!(effective_limit(144, 60, false), 144);
}

#[test]
fn a_zero_menu_cap_leaves_menus_at_the_game_cap() {
    assert_eq!(effective_limit(0, 0, true), 0);
    assert_eq!(effective_limit(144, 0, true), 144);
}
