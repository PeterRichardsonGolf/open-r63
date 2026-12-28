//! `render_size = native` or a size: a mission is drawn at that size, the menus and the debriefing at
//! their own 640x480 (the window scales them), and the mouse hits what is under it in each.
//! GPU- and game-gated.

use std::path::{Path, PathBuf};

use rs3_launch::settings::{DisplayMode, RenderSize};
use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, play};

type Size = (u32, u32);
const MENU: Size = (640, 480);

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game() -> Option<PathBuf> {
    let off = std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1")
        || std::env::var_os("RS3_SKIP_GPU_TESTS").is_some()
        || !d3d8::gpu_available();
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from);
    (!off).then(|| game.unwrap_or_else(|| root().join("game")))
}

/// `script`'s pictures by name; they are kept in the run's folder.
fn shots(
    game: &Path,
    name: &str,
    script: &str,
    screen: Size,
    set: impl Fn(&mut PlayConfig),
) -> Vec<(String, d3d8::Image)> {
    let overlay = root().join(".run/tests").join(name);
    let _ = std::fs::remove_dir_all(&overlay);
    let script = Script::parse(script).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(screen.0, screen.1);
    cfg.desktop = Some(screen);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    // The debriefing needs some seconds to open, and the scripts count frames.
    cfg.settings.fps_limit = 60;
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    set(&mut cfg);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let named = |(frame, img)| {
        let name = script
            .shots
            .iter()
            .find(|s| s.0 == frame)
            .unwrap()
            .1
            .clone();
        rs3_launch::save_png(&overlay.join(format!("{name}.png")), &img).unwrap();
        (name, img)
    };
    out.screenshots.into_iter().map(named).collect()
}

/// A click at `(x, y)` of the picture. The game moves its own pointer by what the mouse moves and
/// keeps it inside the picture, so this goes to the first corner, by way of the last, before.
fn click(frame: u64, (x, y): (u32, u32)) -> String {
    format!(
        "{frame} move 9000 9000\n{} move 0 0\n{} click {x} {y}\n",
        frame + 5,
        frame + 10
    )
}

/// How many pixels differ in `w` x `h` at `(x, y)`.
fn changed(a: &d3d8::Image, b: &d3d8::Image, (x, y, w, h): (u32, u32, u32, u32)) -> usize {
    assert_eq!((a.w, a.h), (b.w, b.h));
    let at = |x: u32, y: u32| ((y * a.w + x) * 4) as usize;
    (y..y + h)
        .flat_map(|y| (x..x + w).map(move |x| at(x, y)))
        .filter(|&i| (0..3).any(|c| a.rgba[i + c].abs_diff(b.rgba[i + c]) > 24))
        .count()
}

/// The main menu, a mission with its Escape menu, the debriefing and the menus again.
fn plays_through(name: &str, screen: Size, mission: Size, set: impl Fn(&mut PlayConfig)) {
    let Some(game) = game() else { return };
    // The Escape menu stands in the middle of the mission's picture, as large as ever.
    let in_mission = (mission.0 / 2 + 2, mission.1 / 2 + 188);
    let script = [
        "400 shot menu\n",
        &click(420, (550, 323)), // OPTIONS
        "640 shot options\n",
        "700 map Training plan (MP) Training/Terrorist Hunt/TRN_TERRORIST_ACTION.pln\n",
        "1700 shot mission\n1710 key 0x1B down\n1713 key 0x1B up\n1760 shot escape\n",
        &click(1770, in_mission), // the Escape menu's options
        "1840 shot mission-options\n1850 key 0x1B down\n1853 key 0x1B up\n",
        "1870 key 0x1B down\n1873 key 0x1B up\n",
        "1900 console AbortMission\n2100 shot debriefing\n",
        &click(2110, (70, 246)), // the last operative
        "2200 shot operative\n2210 leave\n3400 shot back\n3410 quit\n",
    ]
    .concat();
    let shots = shots(&game, name, &script, screen, set);
    let sizes: Vec<(&str, Size)> = shots.iter().map(|(n, i)| (&n[..], (i.w, i.h))).collect();
    let want = [
        ("menu", MENU),
        ("options", MENU),
        ("mission", mission),
        ("escape", mission),
        ("mission-options", mission),
        ("debriefing", MENU),
        ("operative", MENU),
        ("back", MENU),
    ];
    assert_eq!(sizes, want);
    let img = |name: &str| &shots.iter().find(|s| s.0 == name).unwrap().1;
    // Where the emblem was; the title above the Escape menu; the operative's face.
    let n = changed(img("menu"), img("options"), (50, 60, 240, 220));
    assert!(n > 240 * 220 / 4, "OPTIONS: {n}");
    let above = (mission.0 / 2 + 100, mission.1 / 2 - 238, 210, 40);
    let n = changed(img("escape"), img("mission-options"), above);
    assert!(n > 210 * 40 / 2, "the Escape menu's options: {n}");
    let n = changed(img("debriefing"), img("operative"), (330, 310, 150, 70));
    assert!(n > 150 * 70 / 4, "the operative: {n}");
}

#[test]
fn the_menus_fill_a_4k_screen_and_the_mission_is_drawn_at_its_size() {
    plays_through("chosen-size-screen", (3840, 2160), (3840, 2160), |cfg| {
        cfg.settings.render_size = RenderSize::Native;
    });
}

/// In a window, for a player whose resolution in the game is the menus' own.
#[test]
fn a_chosen_size_is_the_missions_also_for_a_640x480_player() {
    plays_through("chosen-size-window", (1920, 1200), (1280, 720), |cfg| {
        cfg.settings.display_mode = DisplayMode::Windowed;
        cfg.settings.render_size = RenderSize::Size(1280, 720);
        let user = std::fs::read(cfg.game_dir.join("system/DefUser.ini")).unwrap();
        let line = |l: &str| match l.split_once('=') {
            Some((k @ "R6ScreenSizeX", _)) => format!("{k}=640"),
            Some((k @ "R6ScreenSizeY", _)) => format!("{k}=480"),
            _ => l.to_owned(),
        };
        let user: Vec<String> = String::from_utf8_lossy(&user).lines().map(line).collect();
        assert!(user.iter().any(|l| l == "R6ScreenSizeX=640"));
        std::fs::create_dir_all(cfg.overlay_dir.join("Save/Profiles")).unwrap();
        std::fs::write(
            cfg.overlay_dir.join("Save/Profiles/user.ini"),
            user.join("\r\n"),
        )
        .unwrap();
    });
}

/// The size to follow changes while a mission runs, and the window system sends no message for it (a
/// screen that says its size late): the picture has the new size, and the game goes on. In the menus
/// nothing changes.
#[test]
fn a_running_mission_follows_a_size_that_comes_late() {
    let Some(game) = game() else { return };
    let script = format!(
        "300 shot menu\n400 map {HUNT}\n1200 shot before\n1400 shot after\n1700 shot later\n1710 quit\n"
    );
    let (small, large) = ((1280, 720), (1600, 900));
    let shots = shots(&game, "chosen-size-late", &script, small, |cfg| {
        cfg.settings.render_size = RenderSize::Native;
        cfg.frame_probe = Some(FrameProbe::new(move |frame, m| match frame {
            // For a moment in the menus, and then in the mission.
            200 => win_api::window::set_desktop(m, large),
            260 => win_api::window::set_desktop(m, small),
            1300 => win_api::window::set_desktop(m, large),
            _ => {}
        }));
    });
    let sizes: Vec<(&str, Size)> = shots.iter().map(|(n, i)| (&n[..], (i.w, i.h))).collect();
    let want = [("menu", MENU), ("before", small), ("after", large), ("later", large)];
    assert_eq!(sizes, want);
    // It is drawn over the whole picture, not only over the old size's corner.
    let last = &shots[3].1;
    for (x, y) in [(0, 0), (800, 0), (0, 450), (800, 450)] {
        let lit = (y..y + 450)
            .flat_map(|y| (x..x + 800).map(move |x| ((y * 1600 + x) * 4) as usize))
            .filter(|&i| last.rgba[i..i + 3].iter().any(|&c| c > 16))
            .count();
        assert!(lit > 800 * 450 / 4, "the quarter at {x}, {y}: {lit}");
    }
}

/// `--headless --window 1280x720`: a mission is drawn as a real window of that size would have it.
#[test]
fn a_run_without_a_window_draws_missions_at_the_size_given_for_one() {
    let Some(game) = game() else { return };
    let script = format!("300 shot menu\n400 map {HUNT}\n1200 shot mission\n1210 quit\n");
    for (name, size, mission) in [
        ("no-window-native", RenderSize::Native, (1280, 720)),
        ("no-window-size", RenderSize::Size(800, 600), (800, 600)),
    ] {
        let told = std::sync::Arc::new(std::sync::Mutex::new(serde_json::Value::Null));
        let shots = shots(&game, name, &script, (1920, 1080), |cfg| {
            cfg.window_size = Some((1280, 720));
            cfg.settings.render_size = size;
            let told = told.clone();
            cfg.frame_probe = Some(FrameProbe::new(move |frame, m| {
                if frame == 1200 {
                    let stats = rs3_launch::nativesize::stats(m);
                    *told.lock().unwrap() = rs3_launch::nativesize::json((0, 0), stats);
                }
            }));
        });
        let sizes: Vec<Size> = shots.iter().map(|(_, i)| (i.w, i.h)).collect();
        assert_eq!(sizes, [MENU, mission], "{name}");
        let told = told.lock().unwrap();
        assert_eq!(told["native"], size == RenderSize::Native, "{name}: {told}");
        assert_eq!(told["given"], serde_json::json!([mission.0, mission.1]), "{name}: {told}");
    }
}

/// The debriefing's own buttons, from left to right.
const TO_MENU: (u32, u32) = (58, 425);
const OPTIONS: (u32, u32) = (109, 425);
const AGAIN: (u32, u32) = (256, 425);
const PLANNING: (u32, u32) = (381, 425);
const CONTINUE: (u32, u32) = (501, 425);

const HUNT: &str = "Training plan (MP) Training/Terrorist Hunt/TRN_TERRORIST_ACTION.pln";

/// Every way out of the debriefing: the menus are drawn at their own size behind each button, and
/// the mission at its own when it is played again.
#[test]
fn the_buttons_of_the_debriefing_lead_to_menus_of_full_size() {
    let Some(game) = game() else { return };
    let mission = (1280, 720);
    let debriefing = format!("10 map {HUNT}\n1100 console AbortMission\n1300 shot debriefing\n");
    let run = |name: &str, script: &str, want: &[(&str, Size)]| {
        let script = format!("{debriefing}{script}");
        let shots = shots(&game, name, &script, mission, |cfg| {
            cfg.settings.render_size = RenderSize::Native;
        });
        let sizes: Vec<(&str, Size)> = shots.iter().map(|(n, i)| (&n[..], (i.w, i.h))).collect();
        assert_eq!(sizes, want, "{name}");
        shots
    };
    let there = |shots: &[(String, d3d8::Image)], a: &str, b: &str| {
        let img = |name: &str| &shots.iter().find(|s| s.0 == name).unwrap().1;
        changed(img(a), img(b), (20, 90, 600, 270))
    };

    // The options and back, then the mission once more.
    let again = [
        &click(1310, OPTIONS)[..],
        "1420 shot options\n1430 key 0x1B down\n1433 key 0x1B up\n1500 shot back\n",
        &click(1510, AGAIN),
        "1900 shot again\n1910 quit\n",
    ];
    let want = [("debriefing", MENU), ("options", MENU), ("back", MENU), ("again", mission)];
    let s = run("debriefing-again", &again.concat(), &want);
    assert!(there(&s, "debriefing", "options") > 20_000, "the options are open");
    assert!(there(&s, "debriefing", "back") < 2_000, "the debriefing is back");

    for (name, button, confirm) in [
        ("debriefing-continue", CONTINUE, None),
        ("debriefing-planning", PLANNING, None),
        ("debriefing-to-menu", TO_MENU, Some((396, 193))),
    ] {
        let confirm = confirm.map(|at| format!("1400 shot asks\n{}", click(1410, at)));
        let script = [
            click(1310, button),
            confirm.clone().unwrap_or_default(),
            "2200 shot after\n2210 quit\n".into(),
        ];
        let mut want = vec![("debriefing", MENU), ("asks", MENU), ("after", MENU)];
        if confirm.is_none() {
            want.remove(1);
        }
        let s = run(name, &script.concat(), &want);
        let last = want[want.len() - 2].0;
        assert!(there(&s, last, "after") > 20_000, "{name}: it was left");
    }
}
