//! The `fov` setting with Community Edition 2.6, whose camera and gun classes and whose OpenRVS write
//! the field of view themselves: ours counts at the hip, after a zoom, after a change of weapon and in
//! the next mission, a zoom divides it, and no script writes over it again and again. Game-gated: needs
//! `RS3_SMART_TARGET_LAYER` (see `common/mod.rs`) and `RS3_CE26_DATA_DIR`, a player data folder whose
//! `overhaul` profile has the 2.6 layers.

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rs3_launch::modprofile::ModProfile;
use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, fov, play};

/// What is looked at, and when. Shift is the zoom key, which the pack wants held, 1 and 2 are the guns,
/// and the right button runs (two presses: a sprint, which widens the view a little).
const LOOKS: [(&str, u64); 9] = [
    ("hip", 1500),
    ("zoomed", 1590),
    ("back", 1680),
    ("zoomed-again", 1770),
    ("pistol", 1880),
    ("pistol-zoomed", 1970),
    ("rifle", 2180),
    ("sprint", 2280),
    ("after-sprint", 2380),
];
/// The hip view of the second mission.
const SECOND: u64 = 5000;

fn script(plan: &Path) -> Script {
    let hold = |from: u64, to: u64, key: &str| format!("{from} key {key} down\n{to} key {key} up\n");
    let mut s = format!("10 map Bank plan {}\n1400 console GodAll\n", plan.display());
    for (from, to, key) in [
        (1530, 1620, "0x10"),
        (1710, 1800, "0x10"),
        (1810, 1812, "0x32"),
        (1910, 2000, "0x10"),
        (2060, 2062, "0x31"),
    ] {
        s += &hold(from, to, key);
    }
    s += "2200 key 0x57 down\n2202 button 1 down\n2204 button 1 up\n2209 button 1 down\n2300 button 1 up\n2302 key 0x57 up\n";
    for (name, frame) in LOOKS {
        s += &format!("{frame} shot {name}\n");
    }
    s += "2400 leave\n3600 map Garage plan Garage/Terrorist Hunt/GAR_TERRORIST_ACTION.pln\n";
    s += &format!("{SECOND} shot second\n{} quit\n", SECOND + 10);
    Script::parse(&s).unwrap()
}

/// The view and the number of patches at each frame.
type Views = Vec<(u64, f32, u64)>;

fn views(degrees: u32, data: &Path) -> Views {
    let profile = ModProfile::load(data, "overhaul").expect("the overhaul profile");
    let ours = PathBuf::from(std::env::var_os("RS3_SMART_TARGET_LAYER").expect("checked before"));
    let layers = profile.resolve_layers(data).expect("its layers");
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| common::root().join("game"));
    let base = common::root().join(format!(".run/tests/ce26-fov-{degrees}"));
    let _ = std::fs::remove_dir_all(&base);
    let plan = common::plan_with("ce26-fov", |p| {
        for o in &mut p.teams[0].operatives {
            o.weapons[0] = "R6AKM.AKMDescription".into();
            o.bullets[0] = "FMJ".into();
            o.weapon_gadgets[0] = "EOTECH".into();
        }
    });
    let script = script(&plan);
    let mut cfg = PlayConfig::new(&game, base.join("overlay"));
    cfg.layers = layers.into_iter().map(|l| if l.ends_with("smart-target") { ours.clone() } else { l }).collect();
    cfg.start_mod = Some(profile.mod_keyword.clone());
    cfg.backend = Backend::Headless(1280, 720);
    cfg.desktop = Some((1280, 720));
    cfg.settings.render_size = rs3_launch::settings::RenderSize::Native;
    cfg.settings.fov = degrees;
    // The pictures are for a reader; the checks need no GPU.
    let gpu = common::skip_reason(true).is_none();
    cfg.renderer = if gpu { RendererKind::Wgpu } else { RendererKind::Null };
    cfg.audio = false;
    cfg.max_frames = Some(script.last_frame() + 30);
    cfg.data_dir = Some(base.join("data"));
    cfg.add_script(&script);
    let seen: Arc<Mutex<Views>> = Arc::default();
    let out = seen.clone();
    cfg.frame_probe = Some(FrameProbe::new(move |frame, m| {
        if let Some(s) = fov::stats(m) {
            out.lock().unwrap().push((frame, s.view, s.patches));
        }
    }));
    let out = play(cfg);
    for (frame, name) in &script.shots {
        if let Some((_, img)) = out.screenshots.iter().find(|(f, _)| f == frame) {
            let _ = rs3_launch::save_png(&base.join(format!("{name}.png")), img);
        }
    }
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let seen = seen.lock().unwrap().clone();
    // Each change of the view, for a reader.
    let mut last = (0.0, 0);
    for &(frame, view, patches) in &seen {
        if (view, patches) != last {
            eprintln!("fov {degrees}: frame {frame}: view {view}, patches {patches}");
            last = (view, patches);
        }
    }
    seen
}

#[test]
fn our_field_of_view_counts_in_the_2_6_pack() {
    const NAME: &str = "game_ce26_fov";
    if let Some(why) = common::skip_reason(false) {
        common::skipped(NAME, &why);
        return;
    }
    let Some(data) = std::env::var_os("RS3_CE26_DATA_DIR").map(PathBuf::from) else {
        common::skipped(NAME, "RS3_CE26_DATA_DIR is not set (a data folder whose overhaul profile has the 2.6 layers)");
        return;
    };
    common::fixed_fps(30);
    let mut zooms = Vec::new();
    for degrees in [75, 120] {
        let seen = views(degrees, &data);
        let at = |frame: u64| *seen.iter().find(|s| s.0 == frame).unwrap_or_else(|| panic!("{degrees}: no frame {frame}"));
        let view = |name: &str| at(LOOKS.iter().find(|l| l.0 == name).unwrap().1).1;
        let told: Vec<_> = LOOKS.iter().map(|&(n, f)| (n, at(f).1, at(f).2)).collect();
        eprintln!("fov {degrees}: {told:?}, second mission {:?}", at(SECOND));
        let ours = degrees as f32;
        for name in ["hip", "back", "pistol", "rifle", "after-sprint"] {
            assert!((view(name) - ours).abs() < 0.5, "{degrees}, {name}: {told:?}");
        }
        assert!((at(SECOND).1 - ours).abs() < 0.5, "{degrees}: the second mission: {}", at(SECOND).1);
        let sprint = view("sprint") - ours;
        assert!(sprint > 1.0 && sprint < 10.5, "{degrees}, the sprint: {told:?}");
        assert!(view("zoomed") < ours * 0.95 && view("zoomed-again") < ours * 0.95, "{degrees}: {told:?}");
        assert_eq!(at(LOOKS[0].1).2, at(LOOKS[8].1).2, "{degrees}: a script writes it while playing");
        zooms.push(["zoomed", "pistol-zoomed"].map(|n| ours / view(n)));
    }
    let same = zooms[0].iter().zip(&zooms[1]).all(|(a, b)| (a - b).abs() < 0.02);
    assert!(same, "the zoom is the same at both: {zooms:?}");
}
