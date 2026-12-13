//! The breaching shotgun as a gear item: a row
//! in the stock kit menu, either item slot, 6 shells loaded and 6 spare, draw, fire, reload, switch back, frangible
//! shells. The test aids log `[GunTest] ...`. Game-gated: needs `RS3_SMART_TARGET_LAYER` (see `common/mod.rs`).

mod common;

use std::sync::OnceLock;

const DESC: &str = "SmartTarget.SmartTargetDescBreachGun";

const BINDS: &[(&str, &str)] = &[
    ("K", "CmdPawnKit_EX"),
    ("J", "CmdGearListProbe_EX"),
    ("R", "CmdGunRange_EX"),
    ("P", "CmdBreachGunProbe_EX"),
    ("Q", "CmdGunDummy_EX"),
    ("X", "CmdGunDummyProbe_EX"),
    ("B", "CmdGunAimLeaf_EX"),
    ("F2", "CmdZoneDoor_EX"),
    ("F4", "CmdZoneNext_EX"),
    ("F9", "CmdZoneAim_EX"),
    ("Insert", "CmdZoneFaceAway_EX"),
    ("End", "CmdZoneDoorProbe_EX"),
    ("NumPad5", "PrimaryFire"),
    ("NumPad6", "Hold_EX"),
    ("NumPad7", "CmdZoneBullets_EX"),
    ("Y", "CmdZoneSafe_EX"),
];

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=");
    let i = line.find(&pat)? + pat.len();
    let rest = &line[i..];
    Some(rest.split(' ').next().unwrap_or(rest).trim_end_matches(']').trim())
}

fn num(line: &str, key: &str) -> f64 {
    field(line, key).and_then(|v| v.parse().ok()).unwrap_or(f64::NAN)
}

/// The Bank plan with the breaching shotgun (`item`) as the player's first item, in both item slots of the first AI
/// member of his team (the stock double-gadget rule: one gun, 6 more shells) and as the second AI member's second item.
fn plan(name: &str, item: &str) -> std::path::PathBuf {
    let item = item.to_string();
    common::plan_with(name, move |p| {
        let t = &mut p.teams[0];
        t.operatives[0].gadgets[0] = item.clone();
        if t.operatives.len() > 1 {
            t.operatives[1].gadgets[0] = item.clone();
            t.operatives[1].gadgets[1] = item.clone();
        }
        // A single pick in the second item slot (slot 4).
        if t.operatives.len() > 2 {
            t.operatives[2].gadgets[1] = item.clone();
        }
    })
}

fn main_run() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(true) {
            common::skipped("gun-main", &why);
            return None;
        }
        common::fixed_fps(12);
        let p = plan("gun-main", DESC);
        let script = include_str!("scripts/gun_main.txt").replace("{PLAN}", &p.display().to_string());
        Some(common::run_full("gun-main", &script, true, (640, 480), BINDS, None))
    })
    .as_ref()
}

fn overhaul_run() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("gun-overhaul", &why);
            return None;
        }
        let Some((layers, keyword)) = common::overhaul_layers() else {
            common::skipped("gun-overhaul", "RS3_OVERHAUL_DATA is not set");
            return None;
        };
        common::fixed_fps(12);
        let p = plan("gun-overhaul", DESC);
        let script = format!("10 map Bank plan {}\n1750 key 0x4B down\n1753 key 0x4B up\n1760 key 0x4A down\n1763 key 0x4A up\n1770 key 0x50 down\n1773 key 0x50 up\n1800 quit\n", p.display());
        Some(common::run_mod("gun-overhaul", &script, BINDS, layers, &keyword))
    })
    .as_ref()
}

fn absent_run() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("gun-absent", &why);
            return None;
        }
        common::fixed_fps(12);
        // A plan that names the item of a package that is not there (as with our mod absent).
        let p = plan("gun-absent", "SmartTargetGone.SmartTargetDescBreachGun");
        let script = format!("10 map Bank plan {}\n1500 key 0x4B down\n1503 key 0x4B up\n1600 quit\n", p.display());
        Some(common::run_with("gun-absent", &script, false, (640, 480), BINDS))
    })
    .as_ref()
}

fn restart_run() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("gun-restart", &why);
            return None;
        }
        common::fixed_fps(12);
        let p = plan("gun-restart", DESC);
        let script = format!(
            "10 map Bank plan {}\n1440 key 0x4B down\n1443 key 0x4B up\n1500 leave 5\n2700 map Bank game mission plan Backup/Backup.pln\n4300 key 0x4B down\n4303 key 0x4B up\n4400 quit\n",
            p.display()
        );
        Some(common::run_with("gun-restart", &script, false, (640, 480), BINDS))
    })
    .as_ref()
}

fn gun_lines(r: &common::Run) -> String {
    r.lines("[GunTest]").join("\n")
}

/// The `[GunTest] probe` lines for the player's engine weapon, in order.
fn player_probes(r: &common::Run) -> Vec<&str> {
    r.lines("[GunTest] probe ").into_iter().filter(|l| l.contains(" player=True ")).collect()
}

#[test]
fn the_kit_lists_the_breaching_shotgun_with_an_icon() {
    for (tag, r) in [("vanilla", main_run()), ("play profile", overhaul_run())] {
        let Some(r) = r else { continue };
        let rows: Vec<&str> = r.lines("[GunTest] gear gadget ").into_iter().filter(|l| l.contains("SmartTargetDescBreachGun")).collect();
        assert_eq!(rows.len(), 1, "{tag}: one kit row:\n{}", gun_lines(r));
        assert!(rows[0].contains("own_name=Breaching Shotgun"), "{tag}: not named: `{}`", rows[0]);
        // Our own picture (KitBreachGun, tools/gen-kit-art.py) in the gear room's item box (64 x 56, as every stock
        // item picture), not the stock "no item" picture (GadgetNone1, the X).
        assert_eq!(field(rows[0], "icon"), Some("SmartTarget.KitBreachGun"), "{tag}: not the kit picture: `{}`", rows[0]);
        assert_eq!(field(rows[0], "region"), Some("0,4,64,56"), "{tag}: not the item box's region: `{}`", rows[0]);
    }
}

#[test]
fn it_spawns_in_either_slot_with_six_and_six() {
    let Some(r) = main_run() else { return };
    // The first probe, before anything is fired: the player's gun (slot 3), the double pick (slot 3), the slot 4 pick.
    let first: Vec<&str> = r.lines("[GunTest] probe ").into_iter().take_while(|l| !l.contains("cur=3")).collect();
    let guns: Vec<&str> = first.iter().copied().filter(|l| l.contains("SmartTargetBreachGun")).collect();
    assert!(guns.iter().any(|l| l.contains(" slot3 ")), "no gun in slot 3:\n{}", gun_lines(r));
    assert!(guns.iter().any(|l| l.contains(" slot4 ")), "no gun in slot 4:\n{}", gun_lines(r));
    assert!(guns.iter().all(|l| num(l, "clip") == 6.0), "not 6 loaded:\n{}", guns.join("\n"));
    // One pick: 6 spare; the AI member's double pick: 6 more on his guns.
    assert!(guns.iter().any(|l| num(l, "clips") == 6.0), "6 spare on a single pick:\n{}", guns.join("\n"));
    assert!(guns.iter().any(|l| num(l, "clips") == 12.0), "12 spare on a double pick:\n{}", guns.join("\n"));
}

#[test]
fn it_draws_fires_reloads_a_shell_and_switches_back() {
    let Some(r) = main_run() else { return };
    let p = player_probes(r);
    let at = |i: usize| p.get(i).copied().unwrap_or_else(|| panic!("probe {i} missing:\n{}", gun_lines(r)));
    assert!(at(1).contains("cur=3") && at(1).contains("SmartTargetBreachGun"), "not drawn: `{}`", at(1));
    assert_eq!(num(at(2), "clip"), 5.0, "one shell fired: `{}`", at(2));
    assert!(num(at(3), "clip") == 6.0 && num(at(3), "clips") == 5.0, "a shell reloaded from the spares: `{}`", at(3));
    assert!(at(4).contains("cur=1"), "not switched back: `{}`", at(4));
}

/// The breaching shotgun is not drawn on the body while it is
/// not in hand (the player's and the AI member's, in either slot), and it shows again in his hands.
#[test]
fn it_is_stowed_off_the_body_while_not_in_hand() {
    let Some(r) = main_run() else { return };
    let probes = r.lines("[GunTest] probe ");
    let p = player_probes(r);
    let at = |i: usize| p.get(i).copied().unwrap_or_else(|| panic!("probe {i} missing:\n{}", gun_lines(r)));
    // Before anything is drawn: every breaching shotgun in a slot.
    let first: Vec<&str> = probes.iter().copied().take_while(|l| !l.contains("cur=3")).filter(|l| l.contains(" slot") && l.contains("SmartTargetBreachGun")).collect();
    assert!(first.len() >= 2, "no holstered guns:\n{}", gun_lines(r));
    assert!(first.iter().all(|l| field(l, "hidden") == Some("True")), "a holstered gun is drawn on the body:\n{}", first.join("\n"));
    assert!(at(1).contains("cur=3") && field(at(1), "hidden") == Some("False"), "the gun in hand is hidden: `{}`", at(1));
    // Switched back to the primary (probe 4): his gun's slot line right after it is stowed again.
    assert!(at(4).contains("cur=1"), "not switched back: `{}`", at(4));
    let who = at(4).split_whitespace().nth(3).unwrap_or("");
    let i = probes.iter().position(|l| *l == at(4)).unwrap();
    let back: Vec<&str> = probes[i + 1..].iter().copied().take_while(|l| l.contains(&format!(" {who} slot"))).filter(|l| l.contains("SmartTargetBreachGun")).collect();
    assert!(!back.is_empty() && back.iter().all(|l| field(l, "hidden") == Some("True")), "the gun is on the body after the switch back:\n{}", back.join("\n"));
}

#[test]
fn one_shell_takes_one_zone() {
    let Some(r) = main_run() else { return };
    let hits = r.lines("[Zone] hit ");
    assert!(!hits.is_empty() && hits[0].contains("zone=latch"), "no latch hit:\n{}", r.lines("[Zone").join("\n"));
    let first_door = field(hits[0], "door").unwrap();
    assert_eq!(hits.iter().filter(|l| field(l, "door") == Some(first_door)).count(), 1, "one shell, one zone:\n{}", hits.join("\n"));
}

#[test]
fn a_dummy_behind_the_door_takes_no_pellet() {
    let Some(r) = main_run() else { return };
    let placed = r.lines("[GunTest] dummy ");
    let after = r.lines("[GunTest] dummy_probe ");
    assert!(!placed.is_empty() && !after.is_empty(), "no dummy:\n{}", gun_lines(r));
    assert!(placed[0].contains("placed=True"), "dummy not placed: `{}`", placed[0]);
    assert_eq!(field(placed[0], "health"), field(after[0], "health"), "the dummy behind the door was hurt: `{}` / `{}`", placed[0], after[0]);
}

#[test]
fn its_shells_are_weak_at_range_and_stock_buckshot_is_unchanged() {
    let Some(r) = main_run() else { return };
    let row = r.lines("[GunTest] range ");
    let l = row.first().unwrap_or_else(|| panic!("no range row:\n{}", gun_lines(r)));
    assert!(num(l, "ours_1m") >= num(l, "stock_1m"), "weaker than buckshot at 1 m: `{l}`");
    assert!(num(l, "ours_8m") * 4.0 <= num(l, "stock_8m"), "not weak at 8 m: `{l}`");
    // Stock buckshot's own numbers (the 1.60 class: 298 energy, 0.0586 range constant).
    assert!(num(l, "stock_1m") == 297.0 && num(l, "stock_8m") == 294.0, "stock buckshot changed: `{l}`");
    assert!(l.contains("gun_bullet=SmartTarget.SmartTargetAmmoBreach"), "`{l}`");
}

#[test]
fn the_item_is_dropped_with_the_mod_absent() {
    let Some(r) = absent_run() else { return };
    let kit = r.lines("[GunTest] kit ");
    assert!(!kit.is_empty(), "the mission did not run:\n{}", r.log.lines().rev().take(40).collect::<Vec<_>>().join("\n"));
    assert!(!kit.iter().any(|l| l.contains("SmartTargetBreachGun")), "{}", kit.join("\n"));
    assert!(r.log.contains("SmartTargetGone"), "no warning for the missing item");
}

#[test]
fn a_restart_keeps_the_pick() {
    let Some(r) = restart_run() else { return };
    let kit = r.lines("[GunTest] kit ");
    assert!(kit.len() >= 2, "no kit after the restart:\n{}", kit.join("\n"));
    let last = kit.last().unwrap();
    assert!(kit.iter().skip(1).any(|l| l.contains("SmartTargetBreachGun")), "the pick is gone after leave 5: `{last}`");
}
