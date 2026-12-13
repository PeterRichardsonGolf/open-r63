//! Heat vision through the CE Reap-IR thermal scope, in the real game headless on the GPU: the
//! heat-vision state the scripts hold and the picture, for the player's own weapon and for the
//! operators the controller is passed to (`NextMember`), each aimed.
//!
//! Play report (mix16): aimed through the Reap-IR the view was a normal scope with no thermal, and
//! night vision did nothing. The mod's `OpticsReapIR.SetThermalView` turns heat vision on only when
//! the gadget owns the view (`Player`, `OurPawn`, `EngineWeapon` match the controller's) and
//! `Pawn.ToggleHeatVision` acts only with scope vision on and no heartbeat. The probe prints, at
//! each aimed shot, the gadget's class and owner fields, the flags and `Level.m_bHeartBeatOn`.
//! Needs the game, the layers (`RS3_MOD_DATA_DIR`) and our overlay seed (`RS3_HOLO_SEED`);
//! game-gated, GPU. Pictures go to `.run/tests/heat-vision-<pid>/`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rs3_launch::devenv::guest_reflect::{PropKind, Reflect};
use rs3_launch::modprofile::ModProfile;
use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, play};
use x86_jit::Machine;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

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

/// What the scripts hold at one frame.
#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
struct State {
    frame: u64,
    pawn: String,
    gadget: String,
    gadget_player: String,
    gadget_pawn: String,
    in_zoom: Option<bool>,
    in_pos: Option<bool>,
    thermal_active: Option<bool>,
    heat: Option<bool>,
    scope_vision: Option<bool>,
    night: Option<bool>,
    ctrl_heat: Option<bool>,
    sniper: Option<bool>,
    heartbeat: Option<bool>,
}

fn flag(r: &Reflect, m: &mut Machine, obj: u32, class: u32, name: &str) -> Option<bool> {
    let p = r.find_property(m, class, name).filter(|p| p.kind == PropKind::Bool)?;
    Some(m.mem().read_u32(obj + p.offset).ok()? & p.bitmask != 0)
}

fn obj(r: &Reflect, m: &mut Machine, o: u32, class: u32, name: &str) -> Option<u32> {
    let p = r.find_property(m, class, name).filter(|p| p.kind == PropKind::Object)?;
    r.read_ref(m, o, &p)
}

fn name(r: &Reflect, m: &mut Machine, o: Option<u32>) -> String {
    o.map_or("None".into(), |o| r.object_name(m, o).unwrap_or_else(|| "?".into()))
}

fn class_of(m: &Machine, o: u32) -> u32 {
    m.mem().read_u32(o + 0x24).unwrap_or(0)
}

fn sample(r: &Reflect, m: &mut Machine, frame: u64) -> Option<State> {
    let (ctrl, cc) = r.objects_of_class(m, "R6PlayerController").into_iter().next()?;
    let pawn = obj(r, m, ctrl, cc, "Pawn")?;
    let pc = class_of(m, pawn);
    let weapon = obj(r, m, pawn, pc, "EngineWeapon");
    let gadget = weapon.and_then(|w| {
        let wc = class_of(m, w);
        obj(r, m, w, wc, "m_SelectedWeaponGadget")
    });
    let mut s = State { frame, pawn: name(r, m, Some(pawn)), ..State::default() };
    if let Some(g) = gadget {
        let gc = class_of(m, g);
        s.gadget = r.class_name(m, g).unwrap_or_default();
        let (gp, go) = (obj(r, m, g, gc, "Player"), obj(r, m, g, gc, "OurPawn"));
        s.gadget_player = name(r, m, gp);
        s.gadget_pawn = name(r, m, go);
        s.in_zoom = flag(r, m, g, gc, "bInZoom");
        s.in_pos = flag(r, m, g, gc, "bInPos");
        s.thermal_active = flag(r, m, g, gc, "ThermalViewActive");
    }
    s.heat = flag(r, m, pawn, pc, "m_bActivateHeatVision");
    s.scope_vision = flag(r, m, pawn, pc, "m_bActivateScopeVision");
    s.night = flag(r, m, pawn, pc, "m_bActivateNightVision");
    s.ctrl_heat = flag(r, m, ctrl, cc, "m_bHeatVisionActive");
    s.sniper = flag(r, m, ctrl, cc, "m_bSniperMode");
    if let Some((lv, lc)) = r.objects_of_class(m, "LevelInfo").into_iter().next() {
        s.heartbeat = flag(r, m, lv, lc, "m_bHeartBeatOn");
    }
    Some(s)
}

/// The mean colour and the share of pixels in a central window that are grey (thermal's look).
fn centre_stats(img: &d3d8::Image) -> ([f64; 3], f64) {
    let (x0, x1, y0, y1) = (img.w / 3, img.w * 2 / 3, img.h / 3, img.h * 2 / 3);
    let (mut s, mut n, mut grey) = ([0f64; 3], 0f64, 0f64);
    for y in y0..y1 {
        for x in x0..x1 {
            let p = &img.rgba[((y * img.w + x) * 4) as usize..][..4];
            for k in 0..3 {
                s[k] += f64::from(p[k]);
            }
            n += 1.0;
            if p[0].abs_diff(p[1]) < 12 && p[1].abs_diff(p[2]) < 12 {
                grey += 1.0;
            }
        }
    }
    ([s[0] / n, s[1] / n, s[2] / n], grey / n)
}

#[test]
fn heat_vision_through_the_reap_ir_for_each_operator() {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1")
        || std::env::var_os("RS3_SKIP_GPU_TESTS").is_some()
        || !d3d8::gpu_available()
    {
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
    let profile = ModProfile::load(&data, &std::env::var("RS3_MOD_PROFILE").unwrap_or_else(|_| "overhaul".into()))
        .expect("the launch profile");
    let base = root().join(format!(".run/tests/heat-vision-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let overlay = base.join("overlay");
    copy_dir(&seed.join("Save"), &overlay.join("Save"));
    copy_dir(&seed.join("system"), &overlay.join("system"));
    let script = Script::parse(include_str!("scripts/heat_vision.txt")).unwrap();
    let mut cfg = PlayConfig::new(&game, &overlay);
    cfg.layers = profile.resolve_layers(&data).expect("its layers");
    cfg.start_mod = Some(profile.mod_keyword.clone());
    cfg.backend = Backend::Headless(1920, 1080);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.data_dir = Some(base.join("data"));
    cfg.settings.widescreen_reticle = true;
    cfg.settings.center_optics = true;
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    let shots: Vec<u64> = script.shots.iter().map(|(f, _)| *f).collect();
    let seen = Arc::new(Mutex::new(Vec::<State>::new()));
    let (s, mut reflect) = (seen.clone(), None::<Reflect>);
    cfg.frame_probe = Some(FrameProbe::new(move |frame, m| {
        if frame < 2000 || !(shots.contains(&frame) || frame.is_multiple_of(100)) {
            return;
        }
        if reflect.is_none() {
            reflect = Reflect::new(m);
        }
        if let Some(st) = reflect.as_ref().and_then(|r| sample(r, m, frame)) {
            s.lock().unwrap().push(st);
        }
    }));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}\nrecent: {:x?}", out.exit, out.recent_blocks);
    // The F12 mark's draw list (script frame 2851: the aimed Reap-IR view).
    if let Some(dir) = out.session.as_ref() {
        for e in std::fs::read_dir(dir.join("marks")).into_iter().flatten().flatten() {
            let _ = std::fs::copy(e.path().join("draws.jsonl"), base.join(format!("draws-{}.jsonl", e.file_name().to_string_lossy())));
            let _ = std::fs::copy(e.path().join("shot.png"), base.join(format!("mark-{}.png", e.file_name().to_string_lossy())));
        }
    }
    for st in seen.lock().unwrap().iter() {
        eprintln!("[state] {st:?}");
    }
    for (f, n) in &script.shots {
        let Some((_, img)) = out.screenshots.iter().find(|(g, _)| g == f) else { continue };
        rs3_launch::save_png(&base.join(format!("{n}.png")), img).unwrap();
        let (mean, grey) = centre_stats(img);
        eprintln!("[shot] {n} (frame {f}): centre mean {mean:.0?} grey share {grey:.2}");
        // Aimed in position through the Reap-IR: heat vision is on for the operator who holds the
        // gun (the gadget is bound to him), and the view is the thermal one (a grey disc).
        let st = seen.lock().unwrap().iter().find(|s| s.frame == *f).cloned().unwrap_or_else(|| panic!("no state at {f}"));
        assert!(st.gadget.starts_with("OpticsReapIR"), "{n}: the operator's gadget: {st:?}");
        assert_eq!(st.gadget_pawn, st.pawn, "{n}: the gadget is bound to its operator: {st:?}");
        assert_eq!(st.in_pos, Some(true), "{n}: aimed in position: {st:?}");
        assert_eq!(st.heat, Some(true), "{n}: heat vision is on aimed: {st:?}");
        assert_eq!(st.ctrl_heat, Some(true), "{n}: and the controller knows: {st:?}");
        assert!(grey > 0.9, "{n}: the thermal view is grey, not a colour scene: {grey:.2}");
    }
    // And off again at the hip, for every operator.
    for st in seen.lock().unwrap().iter().filter(|s| s.in_zoom == Some(false) && s.in_pos == Some(true)) {
        assert_eq!(st.heat, Some(false), "heat vision is off at the hip: {st:?}");
    }
}
