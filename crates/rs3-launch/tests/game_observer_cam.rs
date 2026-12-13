//! The Community Edition observer's helmet camera must not show the operator's own helmet.
//!
//! The pack's `R6CinematicObserver` has a helmet camera (left mouse cycles to it) that sits just
//! off the observed operator's head bone. Its view target is the controller, so the engine does
//! not hide the operator's gear from it the way it does in the native first-person view, and the
//! helmet's visor and shell fill the picture. The launcher hides the helmet while that camera is
//! up and shows it again in any other.
//!
//! State check on the real game: Training as an observer, the camera cycled (native first
//! person, native 3rd person fixed and free, then the mod's free, helmet and gun cameras), and
//! at each stage the mod's `CameraMode` is read together with the `bHidden` of its selected
//! operator's `m_Helmet`. Needs the game and the Community Edition layers
//! (`RS3_MOD_DATA_DIR`, profile `RS3_MOD_PROFILE`, default `overhaul`); skipped without them.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rs3_launch::devenv::guest_reflect::{PropKind, Reflect};
use rs3_launch::modprofile::ModProfile;
use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, play};
use x86_jit::Machine;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `UObject::Class`.
const OBJ_CLASS: u32 = 0x24;
/// The mod's `CameraMode` values.
const HELMET: u8 = 1;

/// One look at the mod: its camera and whether the selected operator's helmet is hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Sample {
    frame: u64,
    camera: u8,
    helmet_hidden: bool,
}

fn sample(m: &mut Machine, r: &Reflect, frame: u64) -> Option<Sample> {
    let (actor, class) = r.objects_of_class(m, "R6CinematicObserverActor").into_iter().next()?;
    let u32_at = |m: &Machine, a: u32| m.mem().read_u32(a).ok().filter(|&v| v != 0);
    let mode = r.find_property(m, class, "CameraMode").filter(|p| p.kind == PropKind::Byte)?;
    let selected = r.find_property(m, class, "Selected").filter(|p| p.kind == PropKind::Object)?;
    let camera = m.mem().read_u8(actor + mode.offset).ok()?;
    let pawn = u32_at(m, actor + selected.offset)?;
    let pawn_class = u32_at(m, pawn + OBJ_CLASS)?;
    let helmet_prop = r.find_property(m, pawn_class, "m_Helmet").filter(|p| p.kind == PropKind::Object)?;
    let helmet = u32_at(m, pawn + helmet_prop.offset)?;
    let helmet_class = u32_at(m, helmet + OBJ_CLASS)?;
    let hidden = r.find_property(m, helmet_class, "bHidden").filter(|p| p.kind == PropKind::Bool)?;
    let helmet_hidden = m.mem().read_u32(helmet + hidden.offset).ok()? & hidden.bitmask != 0;
    Some(Sample { frame, camera, helmet_hidden })
}

#[test]
fn the_helmet_camera_hides_the_operators_helmet_and_other_cameras_do_not() {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return;
    }
    let Some(data) = std::env::var_os("RS3_MOD_DATA_DIR").map(PathBuf::from) else {
        eprintln!("skipping: RS3_MOD_DATA_DIR is not set");
        return;
    };
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let name = std::env::var("RS3_MOD_PROFILE").unwrap_or_else(|_| "overhaul".into());
    let profile = ModProfile::load(&data, &name).expect("the launch profile");
    let layers = profile.resolve_layers(&data).expect("its layers");

    let base = root().join(".run/tests/observer-cam");
    let _ = std::fs::remove_dir_all(&base);
    let script = Script::parse(include_str!("scripts/observer_cam.txt")).unwrap();
    let mut cfg = PlayConfig::new(&game, base.join("overlay"));
    cfg.layers = layers;
    cfg.start_mod = Some(profile.mod_keyword.clone());
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.max_frames = Some(script.last_frame() + 10);
    cfg.data_dir = Some(base.join("data"));
    cfg.add_script(&script);
    let seen = Arc::new(Mutex::new(Vec::<Sample>::new()));
    let (s, mut reflect) = (seen.clone(), None::<Reflect>);
    cfg.frame_probe = Some(FrameProbe::new(move |frame, m| {
        if !frame.is_multiple_of(5) || frame < 1000 {
            return;
        }
        if reflect.is_none() {
            reflect = Reflect::new(m);
        }
        if let Some(sm) = reflect.as_ref().and_then(|r| sample(m, r, frame)) {
            s.lock().unwrap().push(sm);
        }
    }));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}\nrecent: {:x?}", out.exit, out.recent_blocks);

    let seen = seen.lock().unwrap();
    let modes: Vec<u8> = seen.iter().map(|s| s.camera).fold(Vec::new(), |mut v, c| {
        if v.last() != Some(&c) {
            v.push(c);
        }
        v
    });
    eprintln!("camera modes seen, in order: {modes:?}");
    assert!(modes.contains(&HELMET), "the helmet camera was reached: {modes:?}");
    // The launcher follows a camera change within a frame or two: judge a sample only when the
    // two before it had the same camera.
    let steady = |i: usize| i >= 2 && seen[i - 2].camera == seen[i].camera && seen[i - 1].camera == seen[i].camera;
    let shown: Vec<&Sample> =
        (0..seen.len()).filter(|&i| steady(i) && seen[i].camera == HELMET && !seen[i].helmet_hidden).map(|i| &seen[i]).collect();
    let judged = (0..seen.len()).filter(|&i| steady(i) && seen[i].camera == HELMET).count();
    assert!(judged > 3, "the helmet camera was sampled steadily: {modes:?}");
    assert!(shown.is_empty(), "the helmet shows in the helmet camera ({} of {judged} samples): {shown:?}", shown.len());
    let first = seen.iter().position(|s| s.camera == HELMET).unwrap();
    let hidden_elsewhere: Vec<&Sample> = (0..seen.len())
        .filter(|&i| steady(i) && seen[i].camera != HELMET && seen[i].helmet_hidden)
        .map(|i| &seen[i])
        .collect();
    assert!(
        seen[first..].iter().any(|s| s.camera != HELMET),
        "the camera left the helmet camera again: {modes:?}"
    );
    assert!(hidden_elsewhere.is_empty(), "the helmet stays hidden in other cameras: {hidden_elsewhere:?}");
}
