//! The wall clock a recorded run is replayed under. Its own test binary: the clock is a
//! process-wide setting.

mod common;

use win_api::testing::{scratch, stdcall};

/// 2003-03-04 05:06:07.000 UTC.
const FT_2003: u64 = 126_912_279_670_000_000;

fn read(m: &mut x86_jit::Machine) -> u64 {
    let p = scratch(m, &[0u8; 8]);
    stdcall(m, "kernel32.dll", "GetSystemTimeAsFileTime", &[p]).unwrap();
    m.mem().read_u64(p).unwrap()
}

#[test]
fn a_pinned_clock_starts_at_the_recorded_time_and_a_real_one_reports_its_first_read() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    win_api::reset_wall_clock(None);
    assert_eq!(win_api::first_wall_read(), None);
    let real = read(&mut m);
    assert!(real > FT_2003 + 100_000_000_000_000, "the real clock: {real}");
    assert_eq!(win_api::first_wall_read(), Some(real), "the first read is kept");
    read(&mut m);
    assert_eq!(win_api::first_wall_read(), Some(real), "only the first");

    win_api::reset_wall_clock(Some(FT_2003));
    assert_eq!(win_api::first_wall_read(), None);
    let first = read(&mut m);
    assert_eq!(first, FT_2003, "the first read is the recorded one");
    std::thread::sleep(std::time::Duration::from_millis(30));
    let later = read(&mut m);
    assert!((FT_2003 + 300_000..FT_2003 + 30_000_000).contains(&later), "advances in real time: {}", later - FT_2003);
    win_api::reset_wall_clock(None);
}
