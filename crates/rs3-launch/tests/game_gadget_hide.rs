//! The gear lists of the overhaul profile: the Eotech 2018 (`LegacyDescHolo`, `LegacyDescHoloS`)
//! is added by the pack's optics catalog to the weapons' attachment lists, and the profile's
//! `hidden_gadgets` takes it out again, leaving the rest of every list as it was.
//!
//! Reads `m_MyGadgets` of the MP5SD5 (`mp5sdlaser_d.sdlDescMP5SDlaser`) and of every other
//! weapon description from the main menu, once the catalog has patched them. Needs the game and
//! the layers (`RS3_MOD_DATA_DIR`, profile `RS3_MOD_PROFILE`, default `overhaul`). Game-gated.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rs3_launch::devenv::guest_reflect::Reflect;
use rs3_launch::modprofile::ModProfile;
use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

type Lists = BTreeMap<String, Vec<String>>;

/// Every weapon description's gadget list, by class name.
fn read_lists(m: &mut x86_jit::Machine) -> Option<Lists> {
    let r = Reflect::probe(m).ok()?;
    let mut out = Lists::new();
    for (k, c) in r.classes_derived_from(m, &["R6PrimaryWeaponDescription", "R6SecondaryWeaponDescription"]) {
        let _ = k;
        let off = r.find_array(m, c, "m_MyGadgets")?;
        let defaults = r.class_defaults(m, c)?;
        let words = r.read_words(m, defaults + off, 4096)?;
        let names = words.iter().map(|w| r.object_name(m, *w).unwrap_or_default()).collect();
        out.insert(r.object_name(m, c)?, names);
    }
    (!out.is_empty()).then_some(out)
}

fn run(hidden: &[&str], game: &Path, data: &Path) -> (Lists, Vec<serde_json::Value>) {
    let profile_name = std::env::var("RS3_MOD_PROFILE").unwrap_or_else(|_| "overhaul".into());
    let profile = ModProfile::load(data, &profile_name).expect("the launch profile");
    let tag = if hidden.is_empty() { "shown" } else { "hidden" };
    let base = root().join(format!(".run/tests/gadget-hide-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let script = Script::parse(include_str!("scripts/gear_lists.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, base.join("overlay"));
    cfg.layers = profile.resolve_layers(data).expect("its layers");
    cfg.start_mod = Some(profile.mod_keyword.clone());
    cfg.hidden_gadgets = hidden.iter().map(|s| s.to_string()).collect();
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.data_dir = Some(base.join("data"));
    cfg.max_frames = Some(script.last_frame() + 5);
    let seen: Arc<Mutex<Option<Lists>>> = Arc::new(Mutex::new(None));
    let probe = seen.clone();
    cfg.frame_probe = Some(FrameProbe::new(move |frame, m| {
        if frame >= 3000
            && frame % 100 == 0
            && let Some(l) = read_lists(m)
        {
            *probe.lock().unwrap() = Some(l);
        }
    }));
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let events = out
        .session
        .as_ref()
        .map(|d| {
            std::fs::read_to_string(d.join("events.jsonl"))
                .unwrap_or_default()
                .lines()
                .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
                .collect()
        })
        .unwrap_or_default();
    let lists = seen.lock().unwrap().take().expect("the weapon lists were read");
    (lists, events)
}

#[test]
fn the_eotech_2018_is_offered_until_the_profile_hides_it() {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return;
    }
    let Some(data) = std::env::var_os("RS3_MOD_DATA_DIR").map(PathBuf::from) else {
        eprintln!("skipping: RS3_MOD_DATA_DIR is not set");
        return;
    };
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let hide = ["optics20_d.LegacyDescHolo", "LegacyDescHoloS"];
    let (shown, _) = run(&[], &game, &data);
    let mp5 = "sdlDescMP5SDlaser";
    let before = shown.get(mp5).unwrap_or_else(|| panic!("no {mp5} in {:?}", shown.keys().collect::<Vec<_>>()));
    eprintln!("MP5SD5 list before: {before:?}");
    assert!(before.iter().any(|g| g == "LegacyDescHolo"), "the catalog offers the 2018 on the MP5SD5: {before:?}");

    let (hidden, events) = run(&hide, &game, &data);
    let after = &hidden[mp5];
    eprintln!("MP5SD5 list after: {after:?}");
    assert!(!after.iter().any(|g| g.starts_with("LegacyDescHolo")), "the 2018 is hidden: {after:?}");
    // Nothing else changed, on any weapon: each list is the shown one without the two.
    for (weapon, list) in &shown {
        let want: Vec<&String> = list.iter().filter(|g| !g.starts_with("LegacyDescHolo")).collect();
        let got: Vec<&String> = hidden.get(weapon).map(|l| l.iter().collect()).unwrap_or_default();
        assert_eq!(got, want, "{weapon}");
    }
    assert!(
        events.iter().any(|e| e["kind"] == "gadget_hide" && e["loaded"].as_array().is_some_and(|a| !a.is_empty())),
        "the hidden gadgets that were applied are reported"
    );
    assert!(events.iter().any(|e| e["kind"] == "gadget_hidden"), "and what was taken out");
}
