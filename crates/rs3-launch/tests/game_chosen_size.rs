//! `render_size = native` or a size: a mission is drawn at that size, and so are the menus and the
//! debriefing, whose 640x480 are scaled into the middle; the mouse hits what is under it in each.
//! GPU- and game-gated.

use std::path::{Path, PathBuf};

use rs3_launch::settings::{DisplayMode, RenderSize};
use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, play};

type Size = (u32, u32);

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

/// Where the menus' `(x, y)` of 640x480 is in a picture of `size`.
fn on((w, h): Size, (x, y): (u32, u32)) -> (u32, u32) {
    let scale = (w as f32 / 640.0).min(h as f32 / 480.0);
    let at = |size: u32, base: f32, v: u32| (size as f32 / 2.0 + (v as f32 - base / 2.0) * scale) as u32;
    (at(w, 640.0, x), at(h, 480.0, y))
}

/// A click at `(x, y)` with a straight way from the click before. In the corner that [`click`] goes to first, the plan
/// scrolls for as long as the pointer is there, and the game takes no point that the team cannot walk to.
fn click_from_there(frame: u64, (x, y): (u32, u32)) -> String {
    format!("{frame} move {x} {y}\n{} click {x} {y}\n", frame + 10)
}

/// As [`click_from_there`], but the button stays down for four seconds.
fn hold_from_there(frame: u64, (x, y): (u32, u32)) -> String {
    format!("{frame} move {x} {y}\n{} button 0 down\n{} button 0 up\n", frame + 10, frame + 250)
}

/// [`changed`] for a part of the menus' 640x480, as a part of all of its pixels.
fn share(a: &d3d8::Image, b: &d3d8::Image, (x, y, w, h): (u32, u32, u32, u32)) -> f32 {
    let ((x0, y0), (x1, y1)) = (on((a.w, a.h), (x, y)), on((a.w, a.h), (x + w, y + h)));
    changed(a, b, (x0, y0, x1 - x0, y1 - y0)) as f32 / ((x1 - x0) * (y1 - y0)) as f32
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

/// Where the start menu has OPTIONS, in its 640x480: the game's own, and the mod pack's.
const STOCK_OPTIONS: (u32, u32) = (550, 323);
const PACK_OPTIONS: (u32, u32) = (550, 253);

/// The main menu, a mission with its Escape menu, the debriefing and the menus again.
fn plays_through(name: &str, screen: Size, mission: Size, options: (u32, u32), set: impl Fn(&mut PlayConfig)) {
    let Some(game) = game() else { return };
    // The Escape menu stands in the middle of the mission's picture and fills its height.
    let scale = |v: i32| (v as f32 * (mission.0 as f32 / 640.0).min(mission.1 as f32 / 480.0)) as i32;
    let at = |x: i32, y: i32| ((mission.0 as i32 / 2 + scale(x)) as u32, (mission.1 as i32 / 2 + scale(y)) as u32);
    let in_mission = at(2, 188);
    let script = [
        "400 shot menu\n",
        &click(420, on(mission, options)),
        "640 shot options\n",
        "700 map Training plan (MP) Training/Terrorist Hunt/TRN_TERRORIST_ACTION.pln\n",
        "1700 shot mission\n1710 key 0x1B down\n1713 key 0x1B up\n1760 shot escape\n",
        &click(1770, in_mission), // the Escape menu's options
        "1840 shot mission-options\n1850 key 0x1B down\n1853 key 0x1B up\n",
        "1870 key 0x1B down\n1873 key 0x1B up\n",
        "1900 console AbortMission\n2100 shot debriefing\n",
        &click(2110, on(mission, (70, 246))), // the last operative
        "2200 shot operative\n2210 leave\n3400 shot back\n3410 quit\n",
    ]
    .concat();
    let shots = shots(&game, name, &script, screen, set);
    let sizes: Vec<(&str, Size)> = shots.iter().map(|(n, i)| (&n[..], (i.w, i.h))).collect();
    let want = [
        ("menu", mission),
        ("options", mission),
        ("mission", mission),
        ("escape", mission),
        ("mission-options", mission),
        ("debriefing", mission),
        ("operative", mission),
        ("back", mission),
    ];
    assert_eq!(sizes, want);
    let img = |name: &str| &shots.iter().find(|s| s.0 == name).unwrap().1;
    // Where the emblem was; the title above the Escape menu; the operative's face.
    let n = share(img("menu"), img("options"), (50, 60, 240, 220));
    assert!(n > 0.25, "OPTIONS: {n}");
    let ((x, y), (w, h)) = (at(100, -238), (scale(210) as u32, scale(40) as u32));
    let n = changed(img("escape"), img("mission-options"), (x, y, w, h));
    assert!(n > (w * h / 2) as usize, "the Escape menu's options: {n}");
    let n = share(img("debriefing"), img("operative"), (330, 310, 150, 70));
    assert!(n > 0.25, "the operative: {n}");
}

#[test]
fn the_menus_fill_a_4k_screen_and_the_mission_is_drawn_at_its_size() {
    plays_through("chosen-size-screen", (3840, 2160), (3840, 2160), STOCK_OPTIONS, |cfg| {
        cfg.settings.render_size = RenderSize::Native;
    });
}

/// The same with a whole mod pack, whose menu fonts and pages are its own: the layers of the `overhaul`
/// profile in `RS3_OVERHAUL_DATA`, with our order pages from `RS3_SMART_TARGET_LAYER`.
#[test]
fn the_menus_of_a_mod_pack_fill_the_screen() {
    let (Some(data), Some(ours)) = (std::env::var_os("RS3_OVERHAUL_DATA"), std::env::var_os("RS3_SMART_TARGET_LAYER")) else {
        return;
    };
    let data = PathBuf::from(data);
    let profile = std::fs::read(data.join("mod-profiles/overhaul.json")).unwrap();
    let profile: serde_json::Value = serde_json::from_slice(&profile).unwrap();
    let layers = profile["layers"].as_array().unwrap().iter().map(|l| match l.as_str().unwrap() {
        "smart-target" => PathBuf::from(&ours),
        l => data.join("mods").join(l),
    });
    let layers: Vec<PathBuf> = layers.collect();
    plays_through("chosen-size-pack", (1920, 1080), (1920, 1080), PACK_OPTIONS, |cfg| {
        cfg.settings.render_size = RenderSize::Native;
        cfg.layers = layers.clone();
        cfg.start_mod = Some(profile["mod_keyword"].as_str().unwrap().into());
    });
}

#[test]
fn the_escape_menu_fits_a_screen_of_any_shape() {
    for (name, screen) in [("chosen-size-1080", (1920, 1080)), ("chosen-size-4x3", (1600, 1200)), ("chosen-size-tall", (1280, 1024))] {
        plays_through(name, screen, screen, STOCK_OPTIONS, |cfg| cfg.settings.render_size = RenderSize::Native);
    }
}

/// In a window, for a player whose resolution in the game is the menus' own.
#[test]
fn a_chosen_size_is_the_missions_also_for_a_640x480_player() {
    plays_through("chosen-size-window", (1920, 1200), (1280, 720), STOCK_OPTIONS, |cfg| {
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
/// screen that says its size late): the picture has the new size, and the game goes on. The Escape
/// menu that is open then stays in the middle.
#[test]
fn a_running_mission_follows_a_size_that_comes_late() {
    let Some(game) = game() else { return };
    let script = format!(
        "300 shot menu\n400 map {HUNT}\n1200 shot before\n1210 key 0x1B down\n1213 key 0x1B up\n1290 shot menu-before\n1400 shot after\n1410 key 0x1B down\n1413 key 0x1B up\n1700 shot later\n1710 quit\n"
    );
    let (small, large) = ((1280, 720), (1600, 900));
    let shots = shots(&game, "chosen-size-late", &script, small, |cfg| {
        cfg.settings.render_size = RenderSize::Native;
        cfg.frame_probe = Some(FrameProbe::new(move |frame, m| {
            if frame == 1300 {
                win_api::window::set_desktop(m, large);
            }
        }));
    });
    let sizes: Vec<(&str, Size)> = shots.iter().map(|(n, i)| (&n[..], (i.w, i.h))).collect();
    let want = [("menu", small), ("before", small), ("menu-before", small), ("after", large), ("later", large)];
    assert_eq!(sizes, want);
    // It is drawn over the whole picture, not only over the old size's corner.
    let last = &shots[4].1;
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
        let sizes: Vec<(&str, Size)> = shots.iter().map(|(n, i)| (&n[..], (i.w, i.h))).collect();
        assert_eq!(sizes, [("menu", mission), ("mission", mission)], "{name}");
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

/// Every way out of the debriefing: the menus fill the picture behind each button, and
/// the mission when it is played again.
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
        share(img(a), img(b), (20, 90, 600, 270))
    };

    // The options and back, then the mission once more.
    let again = [
        &click(1310, on(mission, OPTIONS))[..],
        "1420 shot options\n1430 key 0x1B down\n1433 key 0x1B up\n1500 shot back\n",
        &click(1510, on(mission, AGAIN)),
        "1900 shot again\n1910 quit\n",
    ];
    let want = [("debriefing", mission), ("options", mission), ("back", mission), ("again", mission)];
    let s = run("debriefing-again", &again.concat(), &want);
    assert!(there(&s, "debriefing", "options") > 0.12, "the options are open");
    assert!(there(&s, "debriefing", "back") < 0.012, "the debriefing is back");

    for (name, button, confirm) in [
        ("debriefing-continue", CONTINUE, None),
        ("debriefing-planning", PLANNING, None),
        ("debriefing-to-menu", TO_MENU, Some((396, 193))),
    ] {
        let confirm = confirm.map(|at| format!("1400 shot asks\n{}", click(1410, on(mission, at))));
        let script = [
            click(1310, on(mission, button)),
            confirm.clone().unwrap_or_default(),
            format!("2200 shot after\n{}2280 shot clicked\n2290 quit\n", click(2210, on(mission, (320, 200)))),
        ];
        let mut want = vec![("debriefing", mission), ("asks", mission), ("after", mission), ("clicked", mission)];
        if confirm.is_none() {
            want.remove(1);
        }
        let s = run(name, &script.concat(), &want);
        let last = want[want.len() - 3].0;
        assert!(there(&s, last, "after") > 0.12, "{name}: it was left");
    }
}

/// The click at `at` made a point: its mark is there (the pointer alone changes a sixth of the square), and the small
/// view at the top left shows the map from it. `on`: where a place of the menus' 640x480 is in the picture.
fn a_point_at(before: &d3d8::Image, after: &d3d8::Image, at: (u32, u32), on: impl Fn(Size, (u32, u32)) -> (u32, u32)) {
    let part = |x: u32, y: u32, w: u32, h: u32| {
        let size = (after.w, after.h);
        let ((x0, y0), (x1, y1)) = (on(size, (x, y)), on(size, (x + w, y + h)));
        changed(before, after, (x0, y0, x1 - x0, y1 - y0)) as f32 / ((x1 - x0) * (y1 - y0)) as f32
    };
    let (mark, view) = (part(at.0 - 12, at.1 - 12, 24, 24), part(24, 54, 196, 132));
    assert!(mark > 0.25 && view > 0.5, "a point under the pointer: {mark}, seen from it: {view}");
}

/// Planning: the view of the map stands in its frame, and a click on the plan sets a point under the
/// pointer: the picture changes there.
#[test]
fn the_plan_is_drawn_and_clicked_in_its_frame() {
    let Some(game) = game() else { return };
    let size = (1920, 1080);
    // The 3D view's button is the last of the row below the plan.
    let (plan, at, three_d) = ((375, 427), (270, 240), (590, 372));
    // The page holds the pointer inside the laptop's frame, so a click starts at its corner.
    let on = |(x, y): (u32, u32)| ((x - 20) * 9 / 4, (y - 32) * 9 / 4);
    let script = [
        &format!("10 map {HUNT}\n1100 console AbortMission\n")[..],
        &click(1310, crate::on(size, PLANNING)),
        &click(1500, on(plan)),
        "1700 shot plan\n",
        &click_from_there(1710, on(at)),
        "1790 shot point\n",
        &click(1800, on((330, 250))),
        "1880 shot second\n",
        &click(1890, on(three_d)),
        "1990 shot three-d\n2000 quit\n",
    ]
    .concat();
    let shots = shots(&game, "chosen-size-plan", &script, size, |cfg| cfg.settings.render_size = RenderSize::Native);
    let img = |name: &str| &shots.iter().find(|s| s.0 == name).unwrap().1;
    assert!(shots.iter().all(|(_, i)| (i.w, i.h) == size));
    a_point_at(img("plan"), img("point"), at, crate::on);
}

/// The picture gets as small as the menus' own 640x480 while a mission runs: the plan after it is clicked under the
/// pointer, though nothing in the menus is moved or scaled any more. The main menu is drawn large before it.
/// The plan is zoomed out to its end: the more it is, the more the picture's middle counts for the place of a click.
#[test]
fn a_plan_in_a_smaller_picture_than_the_mission_s_is_clicked_under_the_pointer() {
    let Some(game) = game() else { return };
    let (large, small) = ((1920, 1080), (640, 480));
    let (plan, zoom_out, at) = ((375, 427), (375, 376), (290, 240));
    // The page holds the pointer inside the laptop's frame, so a click starts at its corner.
    let on = |(x, y): (u32, u32)| (x - 20, y - 32);
    let script = [
        &format!("400 shot menu\n410 map {HUNT}\n1450 shot mission\n1600 console AbortMission\n")[..],
        &click(1810, crate::on(small, PLANNING)),
        &click(2000, on(plan)),
        &hold_from_there(2200, on(zoom_out)),
        "2460 shot plan\n",
        &click_from_there(2470, on(at)),
        "2550 shot point\n2560 quit\n",
    ]
    .concat();
    let shots = shots(&game, "chosen-size-smaller", &script, large, |cfg| {
        cfg.settings.render_size = RenderSize::Native;
        cfg.frame_probe = Some(FrameProbe::new(move |frame, m| {
            if frame == 1500 {
                win_api::window::set_desktop(m, small);
                win_api::window::set_host_size(m, small);
            }
        }));
    });
    let sizes: Vec<(&str, Size)> = shots.iter().map(|(n, i)| (&n[..], (i.w, i.h))).collect();
    assert_eq!(sizes, [("menu", large), ("mission", large), ("plan", small), ("point", small)]);
    a_point_at(&shots[2].1, &shots[3].1, at, crate::on);
}

/// The picture gets another size while the Escape menu is open: a click at its Options, where they are in the new
/// picture, opens them.
#[test]
fn an_open_escape_menu_is_clicked_where_it_is_after_a_new_size() {
    let Some(game) = game() else { return };
    let (small, large) = ((1280, 720), (1600, 900));
    // The Escape menu's Options in `plays_through`: 2 right of the middle and 188 below it.
    let options = on(large, (322, 428));
    let script = [
        &format!("10 map {HUNT}\n1100 key 0x1B down\n1103 key 0x1B up\n1180 shot before\n1400 shot escape\n")[..],
        &click(1410, options),
        "1500 shot options\n1510 quit\n",
    ]
    .concat();
    let shots = shots(&game, "chosen-size-late-click", &script, small, |cfg| {
        cfg.settings.render_size = RenderSize::Native;
        cfg.frame_probe = Some(FrameProbe::new(move |frame, m| {
            if frame == 1200 {
                win_api::window::set_desktop(m, large);
            }
        }));
    });
    let sizes: Vec<(&str, Size)> = shots.iter().map(|(n, i)| (&n[..], (i.w, i.h))).collect();
    assert_eq!(sizes, [("before", small), ("escape", large), ("options", large)]);
    // The title above the menu is another one: the place `plays_through` looks at.
    let n = share(&shots[1].1, &shots[2].1, (420, 2, 210, 40));
    assert!(n > 0.5, "the Escape menu's options: {n}");
}

/// A new player's first mission has the screen's size. One who has played before, and never chose a size of ours, keeps the
/// size that is set in the game. (The game folder's own profile has to be the shipped one, or it is not a new player's.)
#[test]
fn a_new_player_gets_the_screens_size_and_an_old_one_keeps_theirs() {
    let Some(game) = game() else { return };
    let script = format!("400 map {HUNT}\n1200 shot mission\n1210 quit\n");
    let screen = (1920, 1080);
    for (name, own, mission) in [("first-start", None, screen), ("later-start", Some((1024, 768)), (1024, 768))] {
        let shots = shots(&game, name, &script, screen, |cfg| {
            if let Some((x, y)) = own {
                let user = std::fs::read(cfg.game_dir.join("system/DefUser.ini")).unwrap();
                let line = |l: &str| match l.split_once('=') {
                    Some((k @ "R6ScreenSizeX", _)) => format!("{k}={x}"),
                    Some((k @ "R6ScreenSizeY", _)) => format!("{k}={y}"),
                    _ => l.to_owned(),
                };
                let user: Vec<String> = String::from_utf8_lossy(&user).lines().map(line).collect();
                std::fs::create_dir_all(cfg.overlay_dir.join("Save/Profiles")).unwrap();
                std::fs::write(cfg.overlay_dir.join("Save/Profiles/user.ini"), user.join("\r\n")).unwrap();
            }
            // As `rs3 play` does it: the first settings, then the settings.
            let data = tempfile::tempdir().unwrap();
            let new = rs3_launch::settings::first_start(data.path(), &cfg.overlay_dir, &cfg.game_dir).unwrap();
            assert_eq!(new, own.is_none(), "{name}");
            cfg.settings.render_size = rs3_launch::settings::load(data.path(), |_| None).settings.render_size;
        });
        let sizes: Vec<(&str, Size)> = shots.iter().map(|(n, i)| (&n[..], (i.w, i.h))).collect();
        assert_eq!(sizes, [("mission", mission)], "{name}");
    }
}

/// Where the menus' `(x, y)` of 640x480 is in a picture of `size` that they fill.
fn on_filled((w, h): Size, (x, y): (u32, u32)) -> (u32, u32) {
    (x * w / 640, y * h / 480)
}

/// The brightest colour in the columns `x0..x1`, below the script's own console lines at the top left.
fn brightest(i: &d3d8::Image, x0: u32, x1: u32) -> u8 {
    let at = |x: u32, y: u32| ((y * i.w + x) * 4) as usize;
    (i.h / 4..i.h).flat_map(|y| (x0..x1).map(move |x| at(x, y))).flat_map(|p| i.rgba[p..p + 3].to_vec()).max().unwrap()
}

/// `menu_fill = true`: the main menus and the debriefing go to the edges and are clicked where they are
/// drawn; a mission's Escape menu is the same as without.
#[test]
fn filled_menus_reach_the_edges_and_are_clicked_where_they_are() {
    let Some(game) = game() else { return };
    let size = (1920, 1080);
    let run = |name: &str, fill: bool| {
        let at = |p| if fill { on_filled(size, p) } else { on(size, p) };
        let script = [
            "400 shot menu\n",
            &click(420, at(STOCK_OPTIONS)),
            "640 shot options\n",
            &format!("700 map {HUNT}\n1690 shot mission\n1710 key 0x1B down\n1713 key 0x1B up\n1760 shot escape\n"),
            "1770 key 0x1B down\n1773 key 0x1B up\n1900 console AbortMission\n2100 shot debriefing\n",
            &click(2110, at((70, 246))), // the last operative
            "2200 shot operative\n2210 quit\n",
        ]
        .concat();
        shots(&game, name, &script, size, |cfg| {
            cfg.settings.render_size = RenderSize::Native;
            cfg.settings.menu_fill = fill;
        })
    };
    let (kept, filled) = (run("menu-fill-off", false), run("menu-fill-on", true));
    let img = |of: &[(String, d3d8::Image)], name: &str| of.iter().find(|s| s.0 == name).unwrap().1.clone();
    // At 16:9 the 4:3 middle leaves 240 columns on each side.
    for name in ["menu", "options", "debriefing"] {
        for (x0, x1) in [(0, 230), (1690, 1920)] {
            assert!(brightest(&img(&kept, name), x0, x1) < 8, "{name}: black sides without");
            assert!(brightest(&img(&filled, name), x0, x1) > 40, "{name}: drawn to the edge at {x0}");
        }
    }
    // The clicks hit: the page changed, and the operative's face.
    let part = |a: &str, b: &str, (x, y, w, h): (u32, u32, u32, u32)| {
        let ((x0, y0), (x1, y1)) = (on_filled(size, (x, y)), on_filled(size, (x + w, y + h)));
        changed(&img(&filled, a), &img(&filled, b), (x0, y0, x1 - x0, y1 - y0)) as f32 / ((x1 - x0) * (y1 - y0)) as f32
    };
    let n = part("menu", "options", (50, 60, 240, 220));
    assert!(n > 0.25, "OPTIONS: {n}");
    let n = part("debriefing", "operative", (330, 310, 150, 70));
    assert!(n > 0.25, "the operative: {n}");
    // The Escape menu's title stands in the same place: 100 to 310 units right of the middle, at the top.
    let n = changed(&img(&kept, "escape"), &img(&filled, "escape"), (960 + 225, 5, 472, 90));
    assert!(n < 472 * 90 / 5, "the Escape menu keeps its shape: {n}");
}

/// The plan in filled menus: a click sets its point under the pointer, and the 3D view is in its frame.
#[test]
fn a_filled_plan_is_clicked_in_its_frame() {
    let Some(game) = game() else { return };
    let size = (1920, 1080);
    let (plan, at, three_d) = ((375, 427), (270, 240), (590, 372));
    // As in the plan's own test: the page holds the pointer inside the laptop's frame.
    let on = |(x, y): (u32, u32)| ((x - 20) * 3, (y - 32) * 9 / 4);
    let script = [
        &format!("10 map {HUNT}\n1100 console AbortMission\n")[..],
        &click(1310, on_filled(size, PLANNING)),
        &click(1500, on(plan)),
        "1700 shot plan\n",
        &click_from_there(1710, on(at)),
        "1790 shot point\n",
        &click(1890, on(three_d)),
        "1990 shot three-d\n2000 quit\n",
    ]
    .concat();
    let shots = shots(&game, "menu-fill-plan", &script, size, |cfg| {
        cfg.settings.render_size = RenderSize::Native;
        cfg.settings.menu_fill = true;
    });
    let img = |name: &str| &shots.iter().find(|s| s.0 == name).unwrap().1;
    a_point_at(img("plan"), img("point"), at, on_filled);
}
