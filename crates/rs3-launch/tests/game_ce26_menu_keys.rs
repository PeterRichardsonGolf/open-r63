//! Our team and gun menus next to Community Edition 2.6's own editors: the pack opens a tuning panel on
//! F7 (`R6HandlingRender`) and, with some guns, a sight alignment editor on F8 (`AlignmentInput`). A new
//! profile has our menus on other keys, and keyboard and pad open our menus only. Game-gated: needs
//! `RS3_SMART_TARGET_LAYER` (see `common/mod.rs`) and `RS3_CE26_DATA_DIR`, a player data folder whose
//! `overhaul` profile has the 2.6 layers.

mod common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rs3_launch::FrameProbe;
use rs3_launch::devenv::guest_reflect::Reflect;
use rs3_launch::modprofile::ModProfile;
use x86_jit::Machine;

/// The first frame a key of ours is pressed, and the first one of the pack's F7 and F8.
const OURS: u64 = 2400;
const F7: u64 = 2700;
const F8: u64 = 2760;

/// Whether an object of `class` has `flag` set.
fn any_set(m: &mut Machine, class: &str, flag: &str) -> bool {
    let r = Reflect::probe(m).expect("the object table");
    r.objects_of_class(m, class).into_iter().any(|o| {
        let c = r.class_of(m, o.0).expect("a class");
        r.find_property(m, c, flag)
            .is_some_and(|p| r.read(m, o.0, &p).as_deref() == Some("True"))
    })
}

#[test]
fn our_menu_keys_open_our_menus_and_not_the_packs_editors() {
    const NAME: &str = "game_ce26_menu_keys";
    if let Some(why) = common::skip_reason(false) {
        common::skipped(NAME, &why);
        return;
    }
    let Some(data) = std::env::var_os("RS3_CE26_DATA_DIR").map(PathBuf::from) else {
        common::skipped(
            NAME,
            "RS3_CE26_DATA_DIR is not set (a data folder whose overhaul profile has the 2.6 layers)",
        );
        return;
    };
    let ours = PathBuf::from(std::env::var_os("RS3_SMART_TARGET_LAYER").expect("checked above"));
    let profile = ModProfile::load(&data, "overhaul").expect("the overhaul profile");
    let layers = profile.resolve_layers(&data).expect("its layers");
    let layers = layers
        .into_iter()
        .map(|l| {
            if l.ends_with("smart-target") {
                ours.clone()
            } else {
                l
            }
        })
        .collect();

    common::fixed_fps(30);
    // (frame, the tuning panel is up, the alignment editor is up)
    let seen: Arc<Mutex<Vec<(u64, bool, bool)>>> = Arc::default();
    let out = seen.clone();
    let probe = FrameProbe::new(move |frame, m| {
        if frame >= OURS && frame.is_multiple_of(3) {
            let s = (
                frame,
                any_set(m, "R6HandlingRender", "Showing"),
                any_set(m, "AlignmentInput", "bActive"),
            );
            out.lock().unwrap().push(s);
        }
    });
    let plan = common::plan_with("ce26-menu-keys", |p| {
        let o = &mut p.teams[0].operatives[0];
        o.weapons[0] = "R6AKM.AKMDescription".into();
        o.bullets[0] = "FMJ".into();
        o.weapon_gadgets[0] = String::new();
    });
    let script = include_str!("scripts/ce26_menu_keys.txt")
        .replace("BANK_PLAN", &plan.display().to_string());
    let pad = include_str!("scripts/ce26_menu_keys.pad");
    let r = common::run_mod_pad(
        "ce26-menu-keys",
        &script,
        &[],
        layers,
        &profile.mod_keyword,
        pad,
        probe,
    );

    let ini = std::fs::read_to_string(r.overlay.join("Save/Profiles/user.ini"))
        .expect("the overlay's profile");
    for want in ["SingleQuote=SmartTeamRose", "GreyStar=SmartGunRose"] {
        assert!(
            ini.lines().any(|l| l.trim() == want),
            "no `{want}` in the profile"
        );
    }
    let menus: Vec<&str> = r
        .log
        .lines()
        .filter(|l| {
            ["[Cmd] list open", "[Cmd] list close", "gun rose open"]
                .iter()
                .any(|w| l.contains(w))
        })
        .collect();
    let told = menus.join("\n");
    let kinds: Vec<&str> = menus
        .iter()
        .map(|l| {
            if l.contains("list open") {
                "team"
            } else if l.contains("list close") {
                "closed"
            } else {
                "gun"
            }
        })
        .collect();
    // The keyboard's round, then the pad's.
    assert_eq!(
        kinds,
        ["team", "closed", "gun", "team", "closed", "gun"],
        "{told}"
    );

    let seen = seen.lock().unwrap().clone();
    let early: Vec<_> = seen.iter().filter(|s| s.0 < F7 && (s.1 || s.2)).collect();
    assert!(
        early.is_empty(),
        "an editor of the pack opened with our menu keys: {early:?}"
    );
    // The pack's own keys still do their work, so the checks above can see its editors.
    assert!(
        seen.iter().any(|s| (F7..F8).contains(&s.0) && s.1),
        "F7 did not open the tuning panel"
    );
    assert!(
        seen.iter().any(|s| s.0 >= F8 && s.2),
        "F8 did not open the alignment editor"
    );
}
