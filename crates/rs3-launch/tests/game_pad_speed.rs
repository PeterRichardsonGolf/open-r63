//! The pad's look turns the player by the same angle at every speed of the game's own mouse
//! slider, and `pad_look_sensitivity` scales it.
//!
//! The Training map, no menus, no renderer. A scripted pad holds the look stick to the side for a
//! second, three times; before each, a frame probe puts another speed into the player's input
//! object, as the slider would. Game-gated.

mod common;

use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rs3_launch::devenv::guest_reflect::Reflect;
use rs3_launch::script::Script;
use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, play};
use x86_jit::Machine;

/// `AActor::Rotation`'s yaw (65536 to a turn) and `AController::Pawn`.
const YAW: u32 = 0x244;
const PAWN: u32 = 0x3d8;

/// The game's speed (its slider at 0, 16 and 100), and when the stick is out.
const TURNS: [(f32, Range<u64>); 3] = [(1.0, 1000..1030), (3.0, 1200..1230), (15.0, 1400..1430)];
/// Frames before the stick at which the speed is set and after it at which the turn is over.
const AROUND: u64 = 60;

/// How far the player turned at each of [`TURNS`].
fn turns(name: &str, sensitivity: u32) -> Vec<f64> {
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| common::root().join("game"));
    let overlay = common::root().join(".run/tests").join(name);
    let _ = std::fs::remove_dir_all(&overlay);
    std::fs::create_dir_all(&overlay).unwrap();
    let pad = overlay.join("pad.txt");
    let lines = TURNS.iter().map(|(_, t)| format!("{} stick r 1 0\n{} stick r 0 0\n", t.start, t.end));
    std::fs::write(&pad, lines.collect::<String>()).unwrap();
    let script = "10 map Training plan (MP) Training/Terrorist Hunt/TRN_TERRORIST_ACTION.pln\n\
                  800 console GodAll\n1500 quit\n";
    let script = Script::parse(script).unwrap();

    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.pad_script = Some(pad);
    cfg.settings.pad_look_sensitivity_milli = sensitivity;
    cfg.max_frames = Some(script.last_frame() + 10);
    cfg.add_script(&script);
    let turned = Arc::new(Mutex::new(vec![0.0; TURNS.len()]));
    let out = turned.clone();
    // The controller, where its input object has the speed, and the last yaw.
    let mut found: Option<(u32, u32)> = None;
    let mut last = 0i32;
    cfg.frame_probe = Some(FrameProbe::new(move |frame, m: &mut Machine| {
        let turn = |t: &Range<u64>| (t.start - AROUND..t.end + AROUND).contains(&frame);
        let Some(i) = TURNS.iter().position(|(_, t)| turn(t)) else { return };
        let (ctrl, speed_at) = *found.get_or_insert_with(|| {
            let r = Reflect::new(m).expect("the object table");
            let all = r.objects_of_class(m, "R6PlayerController");
            let ctrl = all.into_iter().map(|c| c.0).find(|&c| m.mem().read_u32(c + PAWN).is_ok_and(|p| p != 0));
            let ctrl = ctrl.expect("the player");
            let prop = |m: &mut Machine, o: u32, name: &str| {
                let class = r.class_of(m, o).unwrap();
                o + r.find_property(m, class, name).unwrap_or_else(|| panic!("no {name}")).offset
            };
            let input = prop(m, ctrl, "PlayerInput");
            let input = m.mem().read_u32(input).unwrap();
            (ctrl, prop(m, input, "MouseSensitivity"))
        });
        let yaw = m.mem().read_u32(ctrl + YAW).unwrap() as i32;
        if frame == TURNS[i].1.start - AROUND {
            m.mem_mut().write_u32(speed_at, TURNS[i].0.to_bits()).unwrap();
        } else {
            // The short way round.
            out.lock().unwrap()[i] += f64::from((yaw.wrapping_sub(last)) as u16 as i16);
        }
        last = yaw;
    }));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let turned = turned.lock().unwrap().clone();
    eprintln!("{name}: {turned:?}");
    turned
}

#[test]
fn the_games_mouse_slider_does_not_change_the_pads_look() {
    const NAME: &str = "game_pad_speed";
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        common::skipped(NAME, "RS3_SKIP_GAME_TESTS");
        return;
    }
    common::fixed_fps(30);
    let one = turns("pad-speed-1", 1000);
    assert!(one[0].abs() > 1000.0, "it turned: {one:?}");
    for t in &one {
        assert!((t / one[0] - 1.0).abs() < 0.05, "the same turn at each speed: {one:?}");
    }
    let half = turns("pad-speed-half", 500);
    for (h, o) in half.iter().zip(&one) {
        assert!((h / o - 0.5).abs() < 0.03, "half as far: {half:?} of {one:?}");
    }
}
