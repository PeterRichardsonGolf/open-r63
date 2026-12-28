//! The pad's L3 and R3 while aiming, in a real mission with the pack: its input hook (`R6InputModes`) takes the lean keys,
//! and a frame probe reads how the man really leans (`R6Pawn.m_fPeekingGoal`: 1000 straight, less to the left, more to
//! the right), with either value of the pack's setting. The game without the pack leans
//! while the key is down. Game-gated; the scenes with the pack need it (`RS3_OVERHAUL_DATA`).

mod common;

use std::sync::{Arc, Mutex};

use rs3_launch::FrameProbe;
use rs3_launch::devenv::guest_reflect::{PropKind, Reflect};
use x86_jit::Machine;

/// One run at a time from the setting of its environment to its end (`common::fixed_fps`).
static GAME: Mutex<()> = Mutex::new(());

/// The test's own orders: nobody hurts the player, and there is nobody to fight.
const BINDS: &[(&str, &str)] = &[("CapsLock", "CmdZoneSafe_EX"), ("Comma", "CmdTestNoTerro_EX")];
const SAFE: &str = "1490 key 0x14 down\n1493 key 0x14 up\n1496 key 0xBC down\n1499 key 0xBC up\n";

const FPS: u32 = 12;
/// The pack's mission is up this much later than frame 1500.
const PACK_LATER: u32 = 1500;
/// The frame the options change the setting in, with the menu up.
const CHANGED: u64 = 1964;

#[derive(Default)]
struct Eye {
    reflect: Option<Reflect>,
    player: Option<(u32, u32)>,
    changed: bool,
    /// Frame, pawn, goal.
    seen: Vec<(u64, u32, f32)>,
}

impl Eye {
    fn look(&mut self, m: &mut Machine, frame: u64) {
        if self.reflect.is_none() {
            self.reflect = Reflect::new(m);
        }
        let Some(r) = self.reflect.as_ref() else { return };
        let object = |m: &mut Machine, obj: u32, class: u32, name: &str| {
            let p = r.find_property(m, class, name).filter(|p| p.kind == PropKind::Object)?;
            let o = r.read_ref(m, obj, &p)?;
            Some((o, r.class_of(m, o)?))
        };
        if self.player.is_none_or(|(o, c)| !r.is_live(m, o, c)) {
            self.player = r.objects_of_class(m, "R6PlayerController").into_iter().find(|&(o, c)| object(m, o, c, "Player").is_some());
        }
        // What the button of the pack's options page does: the setting's default is turned over.
        if frame >= CHANGED && !self.changed {
            let class = r.classes_derived_from(m, &["R6InputSettings"]).first().expect("the pack's settings").1;
            let p = r.find_property(m, class, "bTogglePeek").expect("bTogglePeek");
            let at = r.class_defaults(m, class).expect("defaults") + p.offset;
            let v = m.mem().read_u32(at).unwrap();
            m.mem_mut().write_u32(at, v ^ p.bitmask).unwrap();
            self.changed = true;
        }
        let Some((pc, class)) = self.player else { return };
        let Some((pawn, class)) = object(m, pc, class, "Pawn") else { return };
        let Some(goal) = r.find_property(m, class, "m_fPeekingGoal").and_then(|p| r.read_f32(m, pawn, &p)) else { return };
        self.seen.push((frame, pawn, goal));
    }
}

fn side(goal: f32) -> i32 {
    if goal < 990.0 { -1 } else { i32::from(goal > 1010.0) }
}

fn leans(name: &str, toggle: bool) {
    let _one = GAME.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(why) = common::skip_reason(false) {
        return common::skipped(name, &why);
    }
    let Some((mut layers, kw)) = common::overhaul_layers() else {
        return common::skipped(name, "RS3_OVERHAUL_DATA is not set");
    };
    // The setting comes from a layer over the pack's own file, as the overlay's copy does in play.
    let layer = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
    std::fs::create_dir_all(layer.join("system")).unwrap();
    let word = if toggle { "True" } else { "False" };
    std::fs::write(layer.join("system/R6InputModes.ini"), format!("[R6InputModes.R6InputSettings]\r\nbHoldAim=True\r\nbTogglePeek={word}\r\nbDebugPeek=False\r\n")).unwrap();
    layers.push(layer.clone());

    let click = |f: u32, b: &str| format!("{f} btn {b} down\n{} btn {b} up\n", f + 2);
    // A click, and the side he leans to right before the next thing happens.
    let steps: &[(u32, &str, i32, &str)] = &[
        (1520, "l3", -1, "left"),
        (1540, "l3", 0, "left again: straight"),
        (1560, "r3", 1, "right"),
        (1580, "l3", -1, "from right to left"),
        (1600, "r3", 1, "from left to right"),
        (1620, "r3", 0, "right again: straight"),
        (1640, "l3", -1, "left, then a run"),
        (1730, "l3", -1, "left after the run"),
        (1750, "l3", 0, "straight"),
        (1770, "r3", 1, "right, then the menu"),
        (1830, "r3", 1, "right after the menu"),
        (1850, "l3", -1, "left, then another man"),
        (1920, "l3", -1, "left, the other man"),
        (1940, "r3", 1, "right, then the setting is changed in a menu"),
        (1990, "r3", 1, "right after the change"),
        (2010, "l3", -1, "from right to left after the change"),
        (2030, "l3", 0, "straight after the change"),
    ];
    let mut pad: String = steps.iter().map(|&(f, b, ..)| click(f, b)).collect();
    for l in ["1500 trig l 1", "1660 trig l 0", "1670 stick l 0 -1", "1690 stick l 0 0", "1710 trig l 1", "1790 trig l 0", "1815 trig l 1", "1959 trig l 0", "1976 trig l 1"] {
        pad += &format!("{l}\n");
    }
    pad += &(click(1672, "l3") + &click(1870, "rg2"));
    let pad = {
        // The pad's script runs in the order of its frames.
        let mut v: Vec<&str> = pad.lines().collect();
        v.sort_by_key(|l| l.split(' ').next().unwrap().parse::<u32>().unwrap());
        v.join("\n")
    };
    let script = &format!("10 map Bank plan Banking House/Mission/BNK_MISSION.pln\n{SAFE}\
                  1788 key 0x1b down\n1790 key 0x1b up\n1800 key 0x1b down\n1802 key 0x1b up\n1958 key 0x1b down\n1960 key 0x1b up\n1968 key 0x1b down\n1970 key 0x1b up\n2070 quit\n");
    let eye = Arc::new(Mutex::new(Eye::default()));
    let probe = {
        let eye = eye.clone();
        FrameProbe::new(move |frame, m| {
            if frame >= u64::from(1480 + PACK_LATER) {
                eye.lock().unwrap().look(m, frame - u64::from(PACK_LATER));
            }
        })
    };
    common::fixed_fps(FPS);
    let (script, pad) = (common::shifted(script, PACK_LATER), common::shifted(&pad, PACK_LATER));
    let r = common::run_mod_pad(name, &script, BINDS, layers, &kw, &pad, probe);
    let _ = std::fs::remove_dir_all(&layer);
    let seen = std::mem::take(&mut eye.lock().unwrap().seen);
    let at = |f: u32| seen.iter().find(|s| s.0 == u64::from(f)).copied().unwrap_or_else(|| panic!("no frame {f}"));
    let mut text = String::new();
    let (mut got, mut want) = (Vec::new(), Vec::new());
    for &(f, b, lean, what) in steps {
        let (_, _, goal) = at(f + 17);
        text += &format!("{f} {b}: {goal:.0} ({what})\n");
        got.push((what, side(goal)));
        want.push((what, lean));
    }
    eprintln!("[{name}] bTogglePeek={word}, m_fPeekingGoal 17 frames after each click\n{text}");
    // Each thing that ends a lean did end it, and the other man is another.
    for (f, what) in [(1705, "the run"), (1812, "the menu"), (1910, "the other man"), (1988, "the setting")] {
        assert_eq!(side(at(f).2), 0, "{what} did not end the lean: {}", at(f).2);
    }
    assert_ne!(at(1865).1, at(1910).1, "no other man was taken");
    assert!(r.events_of("menu_mode").iter().any(|e| e["on"] == true), "no menu");
    assert_eq!(got, want, "bTogglePeek={word}");
}

#[test]
fn the_stick_clicks_lean_without_the_pack() {
    let _one = GAME.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(why) = common::skip_reason(false) {
        return common::skipped("pad-lean-stock", &why);
    }
    let steps = [(1520u32, "l3", -1), (1540, "l3", 0), (1560, "r3", 1), (1580, "l3", -1), (1600, "r3", 1), (1620, "r3", 0)];
    let mut pad = String::from("1500 trig l 1\n");
    for (f, b, _) in steps {
        pad += &format!("{f} btn {b} down\n{} btn {b} up\n", f + 2);
    }
    let script = &format!("10 map Bank plan Banking House/Mission/BNK_MISSION.pln\n{SAFE}1645 quit\n");
    let eye = Arc::new(Mutex::new(Eye::default()));
    let probe = {
        let eye = eye.clone();
        FrameProbe::new(move |frame, m| {
            if frame >= 1480 {
                eye.lock().unwrap().look(m, frame);
            }
        })
    };
    common::fixed_fps(FPS);
    common::run_mod_pad("pad-lean-stock", script, BINDS, Vec::new(), "RavenShield", &pad, probe);
    let eye = eye.lock().unwrap();
    let got = steps.map(|(f, b, _)| (f, b, eye.seen.iter().find(|s| s.0 == u64::from(f + 17)).map(|s| side(s.2))));
    eprintln!("[pad-lean-stock] {got:?}");
    assert_eq!(got, steps.map(|(f, b, lean)| (f, b, Some(lean))));
}

#[test]
fn the_stick_clicks_lean_with_the_packs_toggle() {
    leans("pad-lean-toggle", true);
}

#[test]
fn the_stick_clicks_lean_with_the_packs_hold() {
    leans("pad-lean-hold", false);
}
