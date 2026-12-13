//! Host replacements of game functions match the originals they replace, in the real game:
//! Training > Basics with `RS3_HLE_CHECK=1`, where every replaced call also runs the
//! original and compares. Game-gated.

use std::path::PathBuf;

use rs3_launch::{Backend, PlayConfig, RendererKind, Script, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let g = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"));
    g.join("system").is_dir().then_some(g)
}

#[test]
fn host_replacements_match_the_originals_on_every_call_in_training() {
    let Some(game) = game() else { return };
    // SAFETY: the only test in this binary; set before the game starts.
    unsafe { std::env::set_var("RS3_HLE_CHECK", "1") };
    // The host octree walk is opt-in (slower than the original on map-fight).
    // SAFETY: as above.
    unsafe { std::env::set_var("RS3_HLE_OCTREE", "1") };
    let base = root().join(".run/tests/hle-check");
    let _ = std::fs::remove_dir_all(&base);
    let script = Script::parse(include_str!("scripts/training.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, base.join("overlay"));
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.data_dir = Some(base.join("data"));
    cfg.max_frames = Some(script.last_frame() + 30);
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let dir = out.session.expect("a session");
    let live: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("live.json")).unwrap()).unwrap();
    if live["exec"]["backend"] == "native" {
        native_ports(&live);
        return;
    }
    let b = &live["hle"]["box_check"];
    assert!(b["checked"].as_u64().unwrap() > 1000, "{b}");
    assert_eq!(b["mismatches"], 0, "{b}");
    // First-use verification ran alongside: no port failed it, and the box check (over 1000
    // calls) finished it and turned on.
    let verify = &live["hle_verify"];
    for (port, p) in verify.as_object().expect("the first-use report") {
        assert_ne!(p["state"], "off", "{port}: {p}");
    }
    assert_eq!(verify["box_check"]["state"], "on", "{verify}");
    let sph = &live["hle"]["sphere_check"];
    assert!(sph["checked"].as_u64().unwrap() > 100, "{sph}");
    assert_eq!(sph["mismatches"], 0, "{sph}");
    let v = &live["hle"]["vector_ctor"];
    assert!(v["checked"].as_u64().unwrap() > 100, "{v}");
    assert_eq!(v["mismatches"], 0, "{v}");
    // The zero-extent octree walk: every line check walked by both, the same hits and tags.
    let oc = &live["hle"]["octree"];
    assert!(oc["checked"].as_u64().unwrap() > 100, "{oc}");
    assert_eq!(oc["mismatches"], 0, "{oc}");
    // The skinning loop is installed on the game's own Engine.dll; the null renderer draws
    // no skinned meshes, so the in-game comparison is the bench's (Embassy, RS3_HLE_CHECK=1).
    let sk = &live["hle"]["skin"];
    assert!(sk["calls"].is_u64(), "{sk}");
    assert_eq!(sk["mismatches"], 0, "{sk}");
    // Core's math natives: the default set on the game's own Core.dll, every call compared.
    let mut checked = 0;
    for key in [
        "mat_mul",
        "transform_plane",
        "determinant",
        "box_add_point",
        "box_add_box",
    ] {
        let f = &live["hle"]["math"][key];
        assert_eq!(f["mismatches"], 0, "{key}: {f}");
        let n = |k: &str| f[k].as_u64().unwrap();
        assert_eq!(n("checked") + n("original"), n("calls"), "{key}: {f}");
        checked += f["checked"].as_u64().unwrap();
    }
    assert!(checked > 0, "{}", live["hle"]["math"]);
    // The weapon-name fit (on by default) matched the game's own R6Game.dll and Engine.dll.
    let fit = &live["hud"]["fit_name"];
    assert_eq!(fit["on"], true, "{fit}");
    assert_eq!(fit["no_font"], 0, "{fit}");
}

/// Native execution (`tools/test-native.sh`) installs only the ports that do not touch the emulated
/// FPU (the step 2 verdicts): the vector constructor, compared on
/// every call here, and the triangle sort; the rest run their originals natively.
fn native_ports(live: &serde_json::Value) {
    for port in ["box_check", "sphere_check", "skin", "octree", "math"] {
        assert!(live["hle"][port].is_null(), "{port} stays native: {}", live["hle"][port]);
    }
    let v = &live["hle"]["vector_ctor"];
    assert!(v["checked"].as_u64().unwrap() > 100, "{v}");
    assert_eq!(v["mismatches"], 0, "{v}");
    let t = &live["hle"]["tri_sort"];
    assert_eq!(t["mismatches"].as_u64().unwrap_or(0), 0, "{t}");
    for (port, p) in live["hle_verify"].as_object().expect("the first-use report") {
        assert_ne!(p["state"], "off", "{port}: {p}");
    }
    let fit = &live["hud"]["fit_name"];
    assert_eq!(fit["on"], true, "{fit}");
    assert_eq!(fit["no_font"], 0, "{fit}");
}
