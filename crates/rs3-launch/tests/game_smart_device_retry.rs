//! A teammate's order on a device whose stock spot (80 units behind it, at its own height) he cannot reach, such as an
//! intel laptop on a table: he is sent to the floor beside it instead of answering "can't do that". A device with no
//! floor to work it from still draws the refusal. Game-gated.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[("F5", "CmdDeviceRaised_EX"), ("F6", "CmdDeviceFarUp_EX")];
const SPY: &str = "[SmartTarget.SmartTargetCA]\r\nbVoiceSpy=True\r\n";
const REFUSAL: &str = "voice member RMV_TeamOrderFromLeadNil";

fn mission() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_smart_device_retry", &why);
            return None;
        }
        Some(common::run_full_ini("smart-device-retry", include_str!("scripts/smart_device_retry.txt"), false, (640, 480), BINDS, None, Some(SPY)))
    })
    .as_ref()
}

/// The log's lines from the order at height `up` to the next order (or the end).
fn after(r: &common::Run, up: u32) -> Vec<&str> {
    let from = format!("[DeviceTest] order up={up} ");
    let lines: Vec<&str> = r.log.lines().skip_while(|l| !l.contains(&from)).skip(1).take_while(|l| !l.contains("[DeviceTest] order")).collect();
    assert!(!lines.is_empty(), "no order at height {up}");
    lines
}

fn told(lines: &[&str]) -> String {
    let keep = ["DeviceTest", "device order", "voice", "TrapTest"];
    lines.iter().filter(|l| keep.iter().any(|k| l.contains(k))).copied().collect::<Vec<_>>().join("\n")
}

#[test]
fn a_raised_device_is_worked_from_the_floor_beside_it_without_a_refusal() {
    let Some(r) = mission() else { return };
    let l = after(r, 110);
    assert!(l.iter().any(|x| x.contains("[TrapTest] worked by=")), "nobody worked the device:\n{}", told(&l));
    assert!(!l.iter().any(|x| x.contains(REFUSAL)), "the team still refused:\n{}", told(&l));
    let retries = l.iter().filter(|x| x.contains("device order: retry at")).count();
    assert_eq!(retries, 1, "one retry:\n{}", told(&l));
}

#[test]
fn a_device_out_of_reach_still_draws_the_refusal() {
    let Some(r) = mission() else { return };
    let l = after(r, 700);
    assert!(l.iter().any(|x| x.contains(REFUSAL)), "no refusal:\n{}", told(&l));
    assert!(!l.iter().any(|x| x.contains("device order: retry at")), "a retry went out:\n{}", told(&l));
}
