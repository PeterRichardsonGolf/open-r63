//! The pointer over the menus, and the training's instructions with a large HUD. It has a file to itself: the clock of its runs is a fixed one, and
//! `game_menu_pad` goes by the real one. Game-gated; needs a GPU.

mod common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rs3_launch::devenv::guest_reflect::Reflect;
use rs3_launch::settings::RenderSize;
use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, play};
use x86_jit::Machine;

/// The right stick over a mission's Escape menu goes by the size that menu is drawn at, and not by the picture:
/// a menu of the screen's height at 4K takes 4.5 times the pixels, the game's own small one takes none more.
#[test]
fn the_pointer_goes_by_the_size_of_the_escape_menu() {
    if let Some(why) = common::skip_reason(true) {
        return common::skipped("the_pointer_goes_by_the_size_of_the_escape_menu", &why);
    }
    common::fixed_fps(60);
    let counts = |name: &str, (w, h): (u32, u32), screen: bool| -> i32 {
        let game = std::env::var_os("RS3_GAME_DIR").map_or_else(|| common::root().join("game"), PathBuf::from);
        let base = common::root().join(".run/tests").join(name);
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("pad.txt"), "760 stick r -1 0\n790 stick r 0 0\n").unwrap();
        let mut cfg = PlayConfig::new(&game, base.join("overlay"));
        cfg.backend = Backend::Headless(w, h);
        cfg.desktop = Some((w, h));
        cfg.renderer = RendererKind::Wgpu;
        cfg.audio = false;
        cfg.settings.render_size = RenderSize::Native;
        cfg.settings.menu_screen = screen;
        cfg.data_dir = Some(base.join("data"));
        cfg.pad_script = Some(base.join("pad.txt"));
        let host = "100 map Training plan (MP) Training/Terrorist Hunt/TRN_TERRORIST_ACTION.pln\n\
                    700 key 0x1B down\n703 key 0x1B up\n800 shot escape\n810 quit\n";
        let script = rs3_launch::Script::parse(host).unwrap();
        cfg.max_frames = Some(script.last_frame() + 5);
        cfg.add_script(&script);
        let out = play(cfg);
        assert!(out.exit.is_ok(), "{:?}", out.exit);
        for (_, img) in &out.screenshots {
            rs3_launch::save_png(&base.join("escape.png"), img).unwrap();
        }
        let rec = std::fs::read_to_string(out.session.unwrap().join("input.txt")).unwrap();
        let dx = |l: &str| {
            let w: Vec<&str> = l.split_whitespace().collect();
            (w.get(1) == Some(&"delta")).then(|| w[2].parse::<i32>().unwrap())
        };
        rec.lines().filter_map(dx).sum()
    };
    let small = counts("menu-pad-own", (3840, 2160), false);
    let large = counts("menu-pad-screen", (3840, 2160), true);
    eprintln!("[pointer] the game's own size {small}, the screen's {large}");
    assert!(small < -100, "the stick moved the pointer: {small}");
    let times = large as f32 / small as f32;
    assert!((times - 4.5).abs() < 0.15, "{times}");
}

/// The mouse in the main menu, drawn at twice its size: 100 pixels to the right are the player's sensitivity times
/// 100 pixels (16 is one to one), whatever it was before. From 40 to 20 the game writes the very number that ours was
/// for 40.
#[test]
fn a_new_mouse_sensitivity_counts_in_an_open_menu() {
    const NAME: &str = "a_new_mouse_sensitivity_counts_in_an_open_menu";
    if let Some(why) = common::skip_reason(true) {
        return common::skipped(NAME, &why);
    }
    common::fixed_fps(60);
    let game = std::env::var_os("RS3_GAME_DIR").map_or_else(|| common::root().join("game"), PathBuf::from);
    let base = common::root().join(".run/tests/menu-mouse-sensitivity");
    let _ = std::fs::remove_dir_all(&base);
    let mut cfg = PlayConfig::new(&game, base.join("overlay"));
    cfg.backend = Backend::Headless(1280, 960);
    cfg.desktop = Some((1280, 960));
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.settings.render_size = RenderSize::Native;
    // Three rounds: to the left, then 100 pixels to the right.
    let rounds = [(400, 40.0f32), (440, 20.0), (480, 40.0)];
    let script: String =
        rounds.iter().map(|(at, _)| format!("{} move 300 300\n{} move 400 300\n", at + 10, at + 20)).collect();
    let script = rs3_launch::Script::parse(&format!("{script}520 quit\n")).unwrap();
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    let ways = Arc::new(Mutex::new(Vec::new()));
    let (out, mut from) = (ways.clone(), 0.0);
    cfg.frame_probe = Some(FrameProbe::new(move |frame, m: &mut Machine| {
        let Some((at, speed)) = rounds.into_iter().find(|(at, _)| (*at..at + 40).contains(&frame)) else { return };
        if ![at, at + 18, at + 30].contains(&frame) {
            return;
        }
        let r = Reflect::new(m).expect("the object table");
        let field = |m: &mut Machine, class: &str, name: &str| {
            let all = r.objects_of_class(m, class);
            let find = |m: &mut Machine, (o, class): (u32, u32)| Some(o + r.find_property(m, class, name)?.offset);
            all.into_iter().filter_map(|o| find(m, o)).collect::<Vec<u32>>()
        };
        if frame == at {
            let all = field(m, "R6GameOptions", "MouseSensitivity");
            assert!(!all.is_empty(), "no game options");
            for o in all {
                m.mem_mut().write_u32(o, speed.to_bits()).unwrap();
            }
            return;
        }
        let x = field(m, "R6Console", "MouseX");
        assert_eq!(x.len(), 1, "one console");
        let x = m.mem().read_f32(x[0]).unwrap();
        if frame == at + 18 {
            from = x;
        } else {
            out.lock().unwrap().push(x - from);
        }
    }));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let ways = ways.lock().unwrap().clone();
    eprintln!("[pointer] {ways:?} units");
    // The game counts a pixel of the mouse as two, and a unit of the menu is two pixels wide here.
    let want = rounds.map(|(_, speed)| 100.0 * speed / 32.0 * 2.0 / 2.0);
    assert!(ways.len() == 3 && ways.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.6), "{ways:?}, not {want:?}");
}

/// The first room of the training at 3840x2160 with the HUD at 150 %: the instruction box has its first lines too. They
/// were cut off, because its window started above the picture. The box opens only in a run with sound.
#[test]
fn an_instruction_is_whole_with_a_large_hud() {
    const NAME: &str = "an_instruction_is_whole_with_a_large_hud";
    if let Some(why) = common::skip_reason(true) {
        return common::skipped(NAME, &why);
    }
    common::fixed_fps(60);
    let game = std::env::var_os("RS3_GAME_DIR").map_or_else(|| common::root().join("game"), PathBuf::from);
    let base = common::root().join(".run/tests/menu-instruction");
    let _ = std::fs::remove_dir_all(&base);
    let mut cfg = PlayConfig::new(&game, base.join("overlay"));
    cfg.backend = Backend::Headless(3840, 2160);
    cfg.desktop = Some((3840, 2160));
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = true;
    cfg.settings.render_size = RenderSize::Native;
    cfg.settings.hud_scale_pct = 150;
    // TRAINING, the first mission and START, where the 640x480 menu has them; then through the door into the
    // dark hall, where nothing behind the box is white.
    let click = |at: u32, (x, y): (u32, u32)| {
        let (x, y) = (480 + x * 9 / 2, y * 9 / 2);
        format!("{at} move 9000 9000\n{} move 0 0\n{} click {x} {y}\n", at + 5, at + 10)
    };
    let script = [click(110, (548, 288)), click(210, (40, 114)), click(300, (590, 464))].concat();
    let script = format!("{script}640 key 0x57 down\n960 shot box\n970 key 0x57 up\n980 quit\n");
    let script = rs3_launch::Script::parse(&script).unwrap();
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let img = &out.screenshots.first().expect("the picture").1;
    rs3_launch::save_png(&base.join("box.png"), img).unwrap();
    assert_eq!((img.w, img.h), (3840, 2160));
    // White pixels in a line of the text: the first, and the last but one, which was always there.
    let white = |(y0, y1): (u32, u32)| {
        let at = |x: u32, y: u32| ((y * img.w + x) * 4) as usize;
        let all = (y0..y1).flat_map(|y| (660..2700).map(move |x| at(x, y)));
        all.filter(|&i| img.rgba[i..i + 3].iter().all(|&c| c > 200)).count()
    };
    let (first, late) = (white((265, 330)), white((1155, 1220)));
    eprintln!("[instruction] white in the first line {first}, in a late one {late}");
    assert!(late > 5000, "the box is open: {late}");
    assert!(first > late / 4, "the first line of the text is there: {first} against {late}");
}
