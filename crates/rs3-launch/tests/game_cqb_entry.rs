//! SPIKE (2026-12-03): the door wheel's closed-door Open, Grenade & Clear as a modern entry
//! (`SmartTargetCQB`): stack, slow crack, peek and engage through the crack, the grenade thrown through
//! the crack, then the door swung open and the team flooding in. Each step logs `[CQB] <step> ...`.
//! Banking House, headless at 640x480; a second run on the overhaul profile's layers (ECT) when
//! `RS3_OVERHAUL_DATA` is set. Game-gated.

mod common;

use std::path::PathBuf;
use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[("F7", "SmartCmdWheel"), ("F6", "CmdFaceDoor_EX"), ("F8", "CqbPlantThreat_EX")];

/// Both runs step the engine at a fixed 1/30 s: the scripts are timed in frames, and on the
/// host's own clock an idle machine (about 4 ms a frame) left the team about 5 s of game time between
/// the order and the quit, too little to walk to the door. The ECT script starts 100 frames after
/// the stock one (its map starts about 75 frames later): a longer wait lets ECT's terrorists end
/// the mission before the order.
const CQB_FPS: u32 = 30;

fn stock() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        let gpu = common::skip_reason(true).is_none();
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_cqb_entry", &why);
            return None;
        }
        common::fixed_fps(CQB_FPS);
        Some(common::run_full("cqb-entry", include_str!("scripts/cqb_entry.txt"), gpu, (640, 480), BINDS, Some((1920, 1080))))
    })
    .as_ref()
}

/// The overhaul profile's layers (the smart-target one replaced by the package under test) and mod keyword.
fn overhaul() -> Option<(Vec<PathBuf>, String)> {
    let data = PathBuf::from(std::env::var_os("RS3_OVERHAUL_DATA")?);
    let st = PathBuf::from(std::env::var_os("RS3_SMART_TARGET_LAYER")?);
    let p: serde_json::Value = serde_json::from_slice(&std::fs::read(data.join("mod-profiles/overhaul.json")).ok()?).ok()?;
    let layers = p["layers"]
        .as_array()?
        .iter()
        .filter_map(|l| l.as_str())
        .map(|l| if l == "smart-target" { st.clone() } else { data.join("mods").join(l) })
        .collect::<Vec<_>>();
    if !layers.iter().any(|l| l.ends_with("ect-fix")) {
        return None;
    }
    Some((layers, p["mod_keyword"].as_str()?.to_string()))
}

fn ect() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_cqb_entry_ect", &why);
            return None;
        }
        let Some((layers, kw)) = overhaul() else {
            common::skipped("game_cqb_entry_ect", "RS3_OVERHAUL_DATA is not set (a data folder with an overhaul profile and ect-fix)");
            return None;
        };
        common::fixed_fps(CQB_FPS);
        Some(common::run_mod("cqb-entry-ect", include_str!("scripts/cqb_entry_ect.txt"), BINDS, layers, &kw))
    })
    .as_ref()
}

fn cqb(r: &common::Run) -> Vec<&str> {
    r.lines("[CQB]")
}

fn step<'a>(lines: &[&'a str], name: &str) -> Option<(usize, &'a str)> {
    let pat = format!("[CQB] {name} ");
    lines.iter().position(|l| l.contains(&pat)).map(|i| (i, lines[i]))
}

fn num(line: &str, key: &str) -> Option<i64> {
    let pat = format!(" {key}=");
    line.split(&pat).nth(1)?.split(|c: char| !(c.is_ascii_digit() || c == '-')).next()?.parse().ok()
}

/// Crack before the throw, the throw before the flood, the door only fully open after the throw.
fn check_order(r: &common::Run, what: &str) {
    let l = cqb(r);
    eprintln!("{what}:\n{}", l.join("\n"));
    assert!(r.lines("[Cmd] order").iter().any(|o| o.contains("cqb=1")), "{what}: the wheel did not start the CQB entry:\n{}", r.lines("[Cmd]").join("\n"));
    let (start, _) = step(&l, "start").unwrap_or_else(|| panic!("{what}: no start"));
    let (crack, c) = step(&l, "crack").unwrap_or_else(|| panic!("{what}: no crack"));
    let (peek, _) = step(&l, "peek").unwrap_or_else(|| panic!("{what}: no peek"));
    let (throw, t) = step(&l, "throw").unwrap_or_else(|| panic!("{what}: no throw"));
    let (flood, _) = step(&l, "flood").unwrap_or_else(|| panic!("{what}: no flood"));
    assert!(start < crack && crack < peek && peek < throw && throw < flood, "{what}: steps out of order");
    let deg = num(c, "deg").unwrap();
    assert!((10..=35).contains(&deg), "{what}: the first crack is {deg} deg: {c}");
    let before = num(t, "deg_max_before").unwrap();
    assert!(before < 80, "{what}: the door was {before} deg open before the throw: {t}");
    assert!(!t.contains("failed="), "{what}: no grenade thrown: {t}");
    let (bang, b) = step(&l, "bang").unwrap_or_else(|| panic!("{what}: no bang"));
    assert!(throw < bang && bang < flood, "{what}: the flood did not wait for the bang");
    assert!(b.contains("in_room=True"), "{what}: the grenade did not land in the room: {b}");
    if let Some((open, _)) = step(&l, "door_open") {
        assert!(open > throw, "{what}: the door opened fully before the throw");
    }
}

#[test]
fn the_grenade_entry_cracks_peeks_throws_through_the_crack_then_floods() {
    let Some(r) = stock() else { return };
    check_order(r, "stock AI");
}

#[test]
fn the_grenade_entry_runs_under_ect() {
    let Some(r) = ect() else { return };
    check_order(r, "ECT");
}
