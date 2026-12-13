//! The hip reticle's hide flag after a possession, in the real game under the overhaul profile.
//!
//! The controller is passed to the next team member (`NextMember`, the operator switch key) twice
//! in our Island_Night plan. The launcher's reticle watch (`reticle_watch`) logs the
//! flag and the new operator's weapon state at the possession and again two seconds on, and its
//! guard clears a flag that stays set since the possession with the gun idle. This test checks
//! that the possession was seen and that the reticle is shown a few seconds later.
//!
//! With `RS3_RETICLE_GUARD=0` (a diagnosis run) the guard is off and the test only prints what
//! the watch saw: whether the flag really stays set, and in which weapon state. Needs the game
//! and the Community Edition layers (`RS3_MOD_DATA_DIR`, profile `RS3_MOD_PROFILE`, default
//! `overhaul`) and our overlay seed (`RS3_HOLO_SEED`: its `Save` and `system`, for the plan);
//! skipped without them. Game-gated.

use std::path::{Path, PathBuf};

use rs3_launch::modprofile::ModProfile;
use rs3_launch::{Backend, PlayConfig, RendererKind, Script, play};

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() {
            copy_dir(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).unwrap();
        }
    }
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn after_a_possession_the_reticle_comes_back_without_a_reload() {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return;
    }
    let (Some(data), Some(seed)) = (
        std::env::var_os("RS3_MOD_DATA_DIR").map(PathBuf::from),
        std::env::var_os("RS3_HOLO_SEED").map(PathBuf::from),
    ) else {
        eprintln!("skipping: RS3_MOD_DATA_DIR and RS3_HOLO_SEED are not both set");
        return;
    };
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let name = std::env::var("RS3_MOD_PROFILE").unwrap_or_else(|_| "overhaul".into());
    let profile = ModProfile::load(&data, &name).expect("the launch profile");
    let layers = profile.resolve_layers(&data).expect("its layers");
    let guard = std::env::var("RS3_RETICLE_GUARD").map(|v| v != "0").unwrap_or(true);

    let base = root().join(".run/tests/reticle-possession");
    let _ = std::fs::remove_dir_all(&base);
    let overlay = base.join("overlay");
    copy_dir(&seed.join("Save"), &overlay.join("Save"));
    copy_dir(&seed.join("system"), &overlay.join("system"));
    let script = Script::parse(include_str!("scripts/reticle_possession.txt")).unwrap();
    let mut cfg = PlayConfig::new(&game, &overlay);
    cfg.layers = layers;
    cfg.start_mod = Some(profile.mod_keyword.clone());
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.max_frames = Some(script.last_frame() + 10);
    cfg.data_dir = Some(base.join("data"));
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}\nrecent: {:x?}", out.exit, out.recent_blocks);
    let dir = out.session.expect("a session");
    let events: Vec<serde_json::Value> = std::fs::read_to_string(dir.join("events.jsonl"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let of = |k: &str| events.iter().filter(|e| e["kind"] == k).collect::<Vec<_>>();
    for k in ["pawn_change", "possession_body", "possession_reticle", "reticle_missing", "reticle_guard", "reticle_back"] {
        for e in of(k) {
            eprintln!("{e}");
        }
    }
    let poss = of("possession_reticle");
    assert!(!poss.is_empty(), "no possession was seen (pawn_change events: {})", of("pawn_change").len());
    let first = poss[0];
    assert!(first["hide"].is_boolean() && first["weapon_state"].is_string(), "{first}");
    if !guard {
        return;
    }
    // Two seconds on, the flag is down, or the guard took it down and said so.
    let settled = poss.iter().find(|e| e["why"] == "settled");
    if let Some(s) = settled {
        assert!(s["hide"] == false || !of("reticle_guard").is_empty(), "the reticle is still hidden: {s}");
    }
    // The new body rests on the floor and the camera is at its eyes, once the possession is over.
    let bodies = of("possession_body");
    assert!(bodies.len() >= 3, "the body was sampled after the possession: {}", bodies.len());
    let last = bodies[bodies.len() - 1];
    assert_ne!(last["physics_name"], "Falling", "the new body is not left falling: {last}");
    assert_eq!(last["base_is_pawn"], false, "the new body does not stand on another pawn: {last}");
    assert_eq!(last["view_target_is_pawn"], true, "the view follows the new body: {last}");
    assert_eq!(last["behind_view"], false, "first person: {last}");
    if let (Some(dz), Some(eye)) = (last["ctrl_above_pawn"].as_f64(), last["eye_height"].as_f64()) {
        assert!((dz - eye).abs() < 40.0, "the camera is at the new body's eyes (camera {dz} above the body, eye height {eye}): {last}");
    }
    let last_missing = of("reticle_missing").len();
    let backs = of("reticle_back").len();
    assert!(backs >= last_missing, "every missing reticle came back ({last_missing} missing, {backs} back)");
}
