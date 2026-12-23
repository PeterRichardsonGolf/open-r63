//! Community Edition 2.6's canted sights button on the gear page, next to our fix that keeps the
//! plan windows (Save, Load, messages) in front of that page. The pack's `CantedMenuHook` outlives a
//! level change and is attached to the new level's `CantedMenuActor` by that actor's timer alone, so
//! the fix may stop the timer only after that: else the button is gone from the second mission of a
//! session on. Game-gated: needs `RS3_SMART_TARGET_LAYER` (see `common/mod.rs`) and
//! `RS3_CE26_DATA_DIR`, a player data folder whose `overhaul` profile has the 2.6 layers.

mod common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rs3_launch::FrameProbe;
use rs3_launch::devenv::guest_reflect::{PropKind, Reflect};
use rs3_launch::modprofile::ModProfile;
use x86_jit::Machine;

/// The second mission's frames: on the gear page, with the Save window open, and after it closed.
const GEAR: u64 = 3250;
const SAVE: std::ops::RangeInclusive<u64> = 3290..=3400;
const CLOSED: u64 = 3500;

#[derive(Debug, Clone, Default)]
struct State {
    frame: u64,
    /// The hook's `Manager` is the running level's actor.
    attached: bool,
    /// The actor's gear page and primary weapon button: its refresh has run on that page.
    gear: bool,
    button: bool,
    hook_visible: bool,
    save_open: bool,
    /// The Save window comes after the gear page in the root's children, so it is drawn over it.
    save_in_front: bool,
}

fn object(r: &Reflect, m: &mut Machine, obj: u32, name: &str) -> Option<u32> {
    let class = r.class_of(m, obj)?;
    let p = r.find_property(m, class, name).filter(|p| p.kind == PropKind::Object).unwrap_or_else(|| panic!("no object property {name}"));
    r.read_ref(m, obj, &p)
}

fn is_set(r: &Reflect, m: &mut Machine, obj: u32, name: &str) -> bool {
    let class = r.class_of(m, obj).expect("a class");
    let p = r.find_property(m, class, name).unwrap_or_else(|| panic!("no property {name}"));
    r.read(m, obj, &p).as_deref() == Some("True")
}

fn state(m: &mut Machine, frame: u64) -> State {
    let r = Reflect::probe(m).expect("the object table");
    let mut s = State { frame, ..State::default() };
    let actors = r.objects_of_class(m, "CantedMenuActor");
    let actor = actors.into_iter().map(|a| a.0).find(|&a| r.describe(m, a).is_some_and(|d| d.starts_with("Garage.")));
    let hook = r.objects_of_class(m, "CantedMenuHook").first().map(|h| h.0);
    let root = r.objects_of_class(m, "R6MenuRootWindow").first().map(|w| w.0);
    let (Some(actor), Some(hook), Some(root)) = (actor, hook, root) else { return s };
    s.attached = object(&r, m, hook, "Manager") == Some(actor);
    s.gear = object(&r, m, actor, "Gear").is_some();
    s.button = object(&r, m, actor, "PrimaryButton").is_some();
    s.hook_visible = is_set(&r, m, hook, "bVisible");
    let save = object(&r, m, root, "m_PopUpSavePlan").expect("the Save window");
    s.save_open = is_set(&r, m, save, "bWindowVisible");
    let mut w = object(&r, m, root, "m_GearRoomWidget");
    for _ in 0..200 {
        let Some(at) = w else { break };
        if at == save {
            s.save_in_front = true;
            break;
        }
        w = object(&r, m, at, "NextSiblingWindow");
    }
    s
}

#[test]
fn the_canted_sights_button_and_the_plan_windows_work_in_a_second_mission() {
    const NAME: &str = "game_ce26_canted";
    if let Some(why) = common::skip_reason(false) {
        common::skipped(NAME, &why);
        return;
    }
    let Some(data) = std::env::var_os("RS3_CE26_DATA_DIR").map(PathBuf::from) else {
        common::skipped(NAME, "RS3_CE26_DATA_DIR is not set (a data folder whose overhaul profile has the 2.6 layers)");
        return;
    };
    let ours = PathBuf::from(std::env::var_os("RS3_SMART_TARGET_LAYER").expect("checked above"));
    let profile = ModProfile::load(&data, "overhaul").expect("the overhaul profile");
    let layers = profile.resolve_layers(&data).expect("its layers");
    let layers = layers.into_iter().map(|l| if l.ends_with("smart-target") { ours.clone() } else { l }).collect();

    common::fixed_fps(30);
    let states: Arc<Mutex<Vec<State>>> = Arc::default();
    let seen = states.clone();
    let probe = FrameProbe::new(move |frame, m| {
        if frame == GEAR || frame == CLOSED || (SAVE.contains(&frame) && frame.is_multiple_of(5)) {
            let s = state(m, frame);
            seen.lock().unwrap().push(s);
        }
    });
    // The pictures are for a reader of a failure; the checks need no GPU.
    let gpu = common::skip_reason(true).is_none();
    // The pack puts its button on a gun with one of its own sights, and raising that button is what raises
    // the gear page.
    let plan = common::plan_of("ce26-canted", "Garage/Terrorist Hunt/GAR_TERRORIST_ACTION.pln", |p| {
        for o in &mut p.teams[0].operatives {
            o.weapons[0] = "R6AKM.AKMDescription".into();
            o.bullets[0] = "FMJ".into();
            o.weapon_gadgets[0] = "EOTECH".into();
        }
    });
    let script = include_str!("scripts/ce26_canted.txt").replace("GARAGE_PLAN", &plan.display().to_string());
    let _ = common::run_mod_probe("ce26-canted", &script, gpu, layers, &profile.mod_keyword, probe);

    let states = states.lock().unwrap().clone();
    let told = states.iter().map(|s| format!("{s:?}")).collect::<Vec<_>>().join("\n");
    eprintln!("{told}");
    let at = |frame: u64| states.iter().find(|s| s.frame == frame).unwrap_or_else(|| panic!("frame {frame} was not read:\n{told}"));

    let gear = at(GEAR);
    assert!(gear.attached, "the hook has no Manager in the second mission:\n{told}");
    assert!(gear.gear && gear.button, "no canted sights button on the gear page:\n{told}");
    let save: Vec<_> = states.iter().filter(|s| SAVE.contains(&s.frame)).collect();
    assert!(save.len() > 20 && save.iter().all(|s| s.save_open), "the Save window did not stay open:\n{told}");
    assert!(save.iter().all(|s| s.save_in_front), "the gear page covered the Save window:\n{told}");
    assert!(save.iter().all(|s| !s.hook_visible), "the pack's refresh ran under the Save window:\n{told}");
    let closed = at(CLOSED);
    assert!(!closed.save_open && closed.hook_visible && closed.attached, "the refresh is not back after the Save window:\n{told}");
}
