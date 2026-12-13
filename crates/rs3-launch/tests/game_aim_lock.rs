//! The aim-assist lock in a real mission, headless: aim at a terrorist and the hook's lock
//! reads true; turn away and it reads false.
//!
//! The Training map as Terrorist Hunt (no menus, no renderer). Once the player's pawn and the
//! terrorists exist, a frame probe stands the player some way off a terrorist, at the same
//! height and facing it, and turns the game's auto-aim on (`m_wAutoAim`; the pad sets it from
//! the profile). The game's own `UpdateReticule` native then picks `m_targetedPawn` in the
//! controller tick, and the hook reads it as a live hostile (`aim::lock_stats`). Several
//! approach angles are tried (a wall can hide the head). Then the player turns about and the
//! lock must drop. Game-gated.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rs3_launch::devenv::guest_reflect::Reflect;
use rs3_launch::script::Script;
use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, aim, play};
use x86_jit::Machine;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let g = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    g.join("system").is_dir().then_some(g)
}

const SCRIPT: &str = "\
10 map Training plan (MP) Training/Terrorist Hunt/TRN_TERRORIST_ACTION.pln
4000 quit
";

/// `AActor::Location` (FVector) and `Rotation` (FRotator: pitch, yaw, roll as ints, 65536 to a
/// turn), `AController::Pawn`, `AR6PlayerController::m_wAutoAim`.
const LOCATION: u32 = 0x234;
const ROTATION: u32 = 0x240;
const VELOCITY: u32 = 0x24c;
const PAWN: u32 = 0x3d8;
const AUTO_AIM: u32 = 0x7ef;
/// How far from the terrorist the player stands, and frames each stance is held.
const DISTANCE: f32 = 220.0;
const HOLD: u64 = 14;

/// The first frame the probe acts on (the mission is up long before).
const START: u64 = 900;
const ANGLES: u32 = 8;

fn f32_at(m: &Machine, at: u32) -> f32 {
    f32::from_bits(m.mem().read_u32(at).unwrap_or(0))
}

fn put_f32(m: &mut Machine, at: u32, v: f32) {
    m.mem_mut().write_u32(at, v.to_bits()).unwrap();
}

#[derive(Debug, Default)]
struct Log {
    /// The pawns used, as the probe found them.
    controller: u32,
    terrorists: usize,
    /// Per stance: (label, frames held, frames the lock read true, frames the pad's lock read true).
    stances: Vec<(String, u32, u32, u32)>,
    error: Option<String>,
}

struct Probe {
    reflect: Option<Reflect>,
    controller: u32,
    terrorists: Vec<u32>,
    /// Which terrorist, angle and phase the probe is on, and when the stance began.
    terrorist: usize,
    angle: u32,
    away: u32,
    since: u64,
    hits: u32,
    pad_hits: u32,
    done: bool,
    log: Arc<Mutex<Log>>,
}

impl Probe {
    fn frame(&mut self, frame: u64, m: &mut Machine) {
        if self.done || frame < START {
            return;
        }
        if self.reflect.is_none() {
            self.reflect = Reflect::new(m);
        }
        let Some(reflect) = self.reflect.as_ref() else { return };
        if self.controller == 0 || self.since == 0 {
            // Find the player's controller (one with a pawn) and the live terrorists.
            let ctrl = reflect
                .objects_of_class(m, "R6PlayerController")
                .into_iter()
                .map(|(o, _)| o)
                .find(|&o| m.mem().read_u32(o + PAWN).is_ok_and(|p| p != 0));
            let Some(ctrl) = ctrl else { return };
            let terrorists: Vec<u32> =
                reflect.objects_of_class(m, "R6Terrorist").into_iter().map(|(o, _)| o).collect();
            if terrorists.is_empty() {
                return;
            }
            self.controller = ctrl;
            self.terrorists = terrorists;
            self.since = frame;
            let mut l = self.log.lock().unwrap();
            l.controller = ctrl;
            l.terrorists = self.terrorists.len();
        }
        let ctrl = self.controller;
        let Ok(pawn) = m.mem().read_u32(ctrl + PAWN) else { return };
        if pawn == 0 {
            self.log.lock().unwrap().error = Some("the player's pawn is gone".into());
            self.done = true;
            return;
        }
        // The game's auto-aim, as the profile's AutoTargetSlider sets it for a pad.
        m.mem_mut().write_u8(ctrl + AUTO_AIM, 3).unwrap();
        let Some(&t) = self.terrorists.get(self.terrorist) else {
            self.log.lock().unwrap().error = Some("no terrorist could be aimed at from any side".into());
            self.done = true;
            return;
        };
        let target = [
            f32_at(m, t + LOCATION),
            f32_at(m, t + LOCATION + 4),
            f32_at(m, t + LOCATION + 8),
        ];
        // The player stands DISTANCE away on this angle, facing the terrorist (or, turned
        // about, facing off to the far side).
        let a = std::f32::consts::TAU * self.angle as f32 / ANGLES as f32;
        let dir = [a.cos(), a.sin()];
        let at = [target[0] - dir[0] * DISTANCE, target[1] - dir[1] * DISTANCE, target[2]];
        // Stances: 0 on the terrorist, 1 looking at the sky (35 terrorists are about: any
        // other way a second one may be in the circle).
        let facing = a;
        let pitch = if self.away == 1 { 14_000 } else { 0 };
        let yaw = (facing / std::f32::consts::TAU * 65536.0) as i32;
        for who in [pawn, ctrl] {
            for k in 0..3 {
                put_f32(m, who + LOCATION + 4 * k, at[k as usize]);
                put_f32(m, who + VELOCITY + 4 * k, 0.0);
            }
            m.mem_mut().write_u32(who + ROTATION, pitch).unwrap();
            m.mem_mut().write_u32(who + ROTATION + 4, yaw as u32).unwrap();
            m.mem_mut().write_u32(who + ROTATION + 8, 0).unwrap();
        }
        // Let the stance settle for a few frames, then count.
        let held = frame - self.since;
        if held >= 4 {
            // Standing on the terrorist, the lock must be on that one.
            let on_it = m.mem().read_u32(ctrl + 0x8b0).ok() == Some(t);
            if aim::lock_stats(m).is_some_and(|(locked, _)| locked) && (self.away == 1 || on_it) {
                self.hits += 1;
            }
            if rs3_launch::aim_lock_now() == Some(true) {
                self.pad_hits += 1;
            }
        }
        if held < HOLD {
            return;
        }
        let label = format!("terrorist {} angle {} {}", self.terrorist, self.angle, ["on", "away"][self.away as usize]);
        self.log.lock().unwrap().stances.push((label, (held - 3) as u32, self.hits, self.pad_hits));
        let (hits, pad_hits) = (self.hits, self.pad_hits);
        self.hits = 0;
        self.pad_hits = 0;
        self.since = frame;
        let _ = pad_hits;
        if self.away == 1 {
            self.done = true;
        } else if hits > 0 {
            self.away += 1;
        } else {
            self.angle += 1;
            if self.angle == ANGLES {
                self.angle = 0;
                self.terrorist += 1;
            }
        }
    }
}

#[test]
fn aiming_at_a_terrorist_locks_and_turning_away_lets_go() {
    let Some(game) = game() else { return };
    let overlay = root().join(".run/tests/aim_lock");
    let _ = std::fs::remove_dir_all(&overlay);
    std::fs::create_dir_all(&overlay).unwrap();
    // A pad that does nothing: the scripted driver reads the game's lock like a real pad.
    let pad = overlay.join("pad.txt");
    std::fs::write(&pad, "1 stick r 0 0\n").unwrap();
    let script = Script::parse(SCRIPT).unwrap();
    let log = Arc::new(Mutex::new(Log::default()));
    let mut probe = Probe {
        reflect: None,
        controller: 0,
        terrorists: Vec::new(),
        terrorist: 0,
        angle: 0,
        away: 0,
        since: 0,
        hits: 0,
        pad_hits: 0,
        done: false,
        log: log.clone(),
    };
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.pad_script = Some(pad);
    cfg.pad_aim_assist = 1;
    cfg.max_frames = Some(script.last_frame() + 10);
    cfg.add_script(&script);
    cfg.frame_probe = Some(FrameProbe::new(move |frame, m| probe.frame(frame, m)));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);

    let l = log.lock().unwrap();
    eprintln!("{l:#?}");
    assert!(l.error.is_none(), "{:?}\n{l:#?}", l.error);
    assert!(l.terrorists > 0, "the mission has terrorists: {l:#?}");
    let on = l.stances.iter().find(|s| s.0.ends_with(" on") && s.2 > 0).unwrap_or_else(|| panic!("never locked: {l:#?}"));
    assert!(on.3 > 0, "the pad's lock followed the game's: {l:#?}");
    let away = l.stances.iter().find(|s| s.0.ends_with("away")).unwrap_or_else(|| panic!("never turned away: {l:#?}"));
    assert_eq!(away.2, 0, "turned away from the terrorist, the lock reads false: {l:#?}");
    assert_eq!(away.3, 0, "and so does the pad's: {l:#?}");
}
