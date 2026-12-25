//! Community Edition 2.6 with the two DLLs it ships (`R6CommunityCoop.dll`, `R6CEMenuHD.dll`): the
//! menus, the Mod Options page and a mission, with menus of a size that gets the high-resolution menu
//! pictures and with the game's own 640x480, which does not. A function either DLL lacks ends the run
//! with its name, so a finished run called none. Game-gated: needs `RS3_SMART_TARGET_LAYER` (see `common/mod.rs`) and
//! `RS3_CE26_DATA_DIR`, a player data folder whose `overhaul` profile has the 2.6 layers.

mod common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rs3_launch::devenv::guest_reflect::Reflect;
use rs3_launch::modprofile::ModProfile;
use rs3_launch::settings::RenderSize;
use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, play};
use x86_jit::Machine;

const DLLS: [&str; 2] = ["r6communitycoop.dll", "r6cemenuhd.dll"];
/// Frames of the script below.
const MOD_OPTIONS: u64 = 500;
const MISSION: u64 = 1800;

#[derive(Debug, Default)]
struct Seen {
    mod_options_open: bool,
    terrorists: usize,
    /// The pack's DLLs that are loaded, and what they import that nothing offers.
    loaded: Vec<String>,
    missing: Vec<String>,
}

fn mod_options_open(m: &mut Machine) -> bool {
    let r = Reflect::probe(m).expect("the object table");
    let panels = r.objects_of_class(m, "MMModOptionsPanel");
    panels.into_iter().any(|(panel, _)| {
        let class = r.class_of(m, panel).expect("a class");
        let visible = r
            .find_property(m, class, "bWindowVisible")
            .expect("a window");
        r.read(m, panel, &visible).as_deref() == Some("True")
    })
}

/// The size of the screen.
const SCREEN: (u32, u32) = (1920, 1080);

/// One run with menus of `size`; gives what the probe saw and the game's log.
fn run(size: (u32, u32), data: &std::path::Path, ours: &std::path::Path) -> (Seen, String) {
    let profile = ModProfile::load(data, "overhaul").expect("the overhaul profile");
    let layers = profile.resolve_layers(data).expect("its layers");
    let game = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| common::root().join("game"));
    let base = common::root().join(format!(".run/tests/ce26-start-{}x{}", size.0, size.1));
    let _ = std::fs::remove_dir_all(&base);
    let overlay = base.join("overlay");

    // The menus are 640x480 in the middle of the picture: Options, then Mod Options.
    let at = |x: u32, y: u32| format!("{} {}", (size.0 - 640) / 2 + x, (size.1 - 480) / 2 + y);
    let set = match size {
        (640, 480) => String::new(),
        (w, h) => format!("35 console SETRES {w}x{h}\n"),
    };
    let script = format!(
        "{set}300 shot menu\n310 click {}\n400 shot options\n410 click {}\n{MOD_OPTIONS} shot mod-options\n\
         520 map Bank plan Banking House/Mission/BNK_MISSION.pln\n{MISSION} shot mission\n{} quit\n",
        at(560, 254),
        at(43, 362),
        MISSION + 10,
    );
    let script = Script::parse(&script).unwrap();

    let mut cfg = PlayConfig::new(&game, &overlay);
    cfg.layers = layers
        .into_iter()
        .map(|l| {
            if l.ends_with("smart-target") {
                ours.to_path_buf()
            } else {
                l
            }
        })
        .collect();
    cfg.start_mod = Some(profile.mod_keyword.clone());
    cfg.backend = Backend::Headless(SCREEN.0, SCREEN.1);
    cfg.desktop = Some(SCREEN);
    cfg.settings.render_size = RenderSize::Native;
    if size != (640, 480) {
        // The menus stay at a size of their own only without the hook, after the console's SETRES.
        cfg.settings.render_size = RenderSize::Game;
    }
    // The pictures are for a reader of a failure; the checks need no GPU.
    cfg.renderer = if common::skip_reason(true).is_none() {
        RendererKind::Wgpu
    } else {
        RendererKind::Null
    };
    cfg.audio = false;
    cfg.max_frames = Some(script.last_frame() + 30);
    cfg.data_dir = Some(base.join("data"));
    cfg.add_script(&script);
    let seen: Arc<Mutex<Seen>> = Arc::default();
    let out = seen.clone();
    cfg.frame_probe = Some(FrameProbe::new(move |frame, m| {
        let mut s = out.lock().unwrap();
        if frame == MOD_OPTIONS {
            s.mod_options_open = mod_options_open(m);
        }
        if frame == MISSION {
            let r = Reflect::probe(m).expect("the object table");
            s.terrorists = r.objects_of_class(m, "R6Terrorist").len();
            let ours = |name: &str| DLLS.contains(&name);
            s.loaded = m
                .modules()
                .iter()
                .map(|i| x86_jit::module_key(&i.name))
                .filter(|n| ours(n))
                .collect();
            let missing = m.unresolved_imports().iter().filter(|u| ours(&u.module));
            s.missing = missing.map(|u| format!("{}!{}", u.dll, u.name)).collect();
        }
    }));

    let out = play(cfg);
    for (frame, name) in &script.shots {
        if let Some((_, img)) = out.screenshots.iter().find(|(f, _)| f == frame) {
            let _ = rs3_launch::save_png(&base.join(format!("{name}.png")), img);
        }
    }
    assert!(out.exit.is_ok(), "{size:?}: {:?}", out.exit);
    let log = std::fs::read(overlay.join("system/RavenShield.log")).unwrap_or_default();
    let seen = std::mem::take(&mut *seen.lock().unwrap());
    (seen, String::from_utf8_lossy(&log).replace('\0', ""))
}

#[test]
fn ce26_starts_a_mission() {
    const NAME: &str = "game_ce26_start";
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
    common::fixed_fps(30);
    for size in [SCREEN, (640, 480)] {
        let (seen, log) = run(size, &data, &ours);
        eprintln!("{size:?}: {seen:?}");
        assert!(
            seen.mod_options_open,
            "{size:?}: the Mod Options page did not open"
        );
        assert!(seen.terrorists > 0, "{size:?}: no mission is running");
        assert!(
            seen.missing.is_empty(),
            "{size:?}: missing functions: {:?}",
            seen.missing
        );
        assert!(
            seen.loaded.contains(&DLLS[0].to_owned()),
            "{size:?}: {:?}",
            seen.loaded
        );

        // The menu pictures are replaced on a screen of 900 lines or more, all of them.
        let hd: Vec<&str> = log.lines().filter(|l| l.contains("HDRES")).collect();
        if size.1 < 900 {
            assert!(hd.is_empty(), "{size:?}: {hd:#?}");
            continue;
        }
        assert!(
            seen.loaded.contains(&DLLS[1].to_owned()),
            "{size:?}: {:?}",
            seen.loaded
        );
        assert!(
            !hd.iter()
                .any(|l| l.contains("failed") || l.contains("missing")),
            "{hd:#?}"
        );
        let summary = hd
            .iter()
            .find_map(|l| l.split("HDRES summary ").nth(1))
            .expect("a summary line");
        let (done, all) = summary
            .split(' ')
            .next()
            .and_then(|n| n.split_once('/'))
            .expect("<done>/<all>");
        assert!(done == all && done != "0", "{summary}");
    }
}
