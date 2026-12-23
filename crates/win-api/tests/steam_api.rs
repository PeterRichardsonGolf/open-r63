//! steam_api.dll without a Steam client.

mod common;

use win_api::testing::{cdecl, scratch};

const S: &str = "steam_api.dll";

#[test]
fn steam_init_reports_no_client() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let message = scratch(&mut m, &[0xFF; 1024]);
    assert_eq!(
        cdecl(&mut m, S, "SteamInternal_SteamAPI_Init", &[0, message]).unwrap(),
        2
    );
    let mut text = [0u8; 22];
    m.mem().read_bytes(message, &mut text).unwrap();
    assert_eq!(&text, b"Steam is not running.\0");
    assert_eq!(
        cdecl(&mut m, S, "SteamInternal_SteamAPI_Init", &[0, 0]).unwrap(),
        2,
        "no buffer is fine"
    );
}

/// Runs the test below, which calls every function twice, in a process of its own to read its log.
#[test]
fn each_steam_function_is_logged_once() {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "every_other_steam_function_answers_zero", "--nocapture"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let log = String::from_utf8(out.stderr).unwrap();
    let mut names: Vec<&str> = log
        .lines()
        .filter_map(|l| l.strip_prefix("[win-api] steam_api.dll!"))
        .map(|l| l.split(':').next().unwrap())
        .collect();
    assert_eq!(names.len(), 25, "{log}");
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), 25, "one line for each name: {log}");
}

#[test]
fn every_other_steam_function_answers_zero() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let names: Vec<String> = m
        .host_functions()
        .into_iter()
        .filter(|(dll, name)| dll == S && name != "SteamInternal_SteamAPI_Init")
        .map(|(_, name)| name)
        .collect();
    assert_eq!(names.len(), 25);
    for name in names {
        for _ in 0..2 {
            m.cpu_mut().gpr[2] = 0x55;
            assert_eq!(cdecl(&mut m, S, &name, &[1, 2, 3]).unwrap(), 0, "{name}");
            assert_eq!(
                m.cpu().gpr[2],
                0,
                "{name}: the high half of a 64-bit result"
            );
        }
    }
}
