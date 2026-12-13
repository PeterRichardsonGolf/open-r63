//! The smart-target roses must not outlive the controller they were made for.
//!
//! A rose keeps its controller in `m_Player`, and the game's own rose code calls through it on
//! every key event (`m_Player.GetKey(m_ActionKey)`). Controllers are replaced on a level change
//! and when a mission restarts in place, and the engine does not clear an interaction's pointer
//! to one it frees: `ULevel::CleanupDestroyed` deletes destroyed actors outright, and the garbage
//! collector only clears references to the objects `UGameEngine::LoadMap` marks for elimination.
//! The game removes its own roses in `R6PlayerController.ClearReferences`; the mod's roses have
//! to let go themselves. A rose that keeps a freed controller makes the next key a GPF in
//! `UObject::IsA` under `APlayerController::execGetKey` once that memory is reused.
//!
//! Here: the roses install on the Training controller, a console `open` moves to a mission
//! map's planning (whose controller is not the player's), and a second later no live rose may
//! still hold the old controller.
//!
//! Needs the game and a smart-target layer (`RS3_SMART_TARGET_LAYER`: a folder with
//! `rs3-smart-target.txt` and `system/SmartTarget.u`); skipped without either.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, play};
use x86_jit::Machine;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `UObject`: the object's index in `GObjObjects`, its name and its class.
const OBJ_INDEX: u32 = 0x4;
const OBJ_NAME: u32 = 0x20;
const OBJ_CLASS: u32 = 0x24;
/// `UInteraction::ViewportOwner`.
const VIEWPORT_OWNER: u32 = 0x30;
/// `UPlayer::Actor`, the viewport's controller.
const PLAYER_ACTOR: u32 = 0x34;
/// When the roses are looked at (on the Training controller), and how long after the
/// viewport's controller changes they are checked (the roses tick every frame).
const SNAPSHOT_FRAME: u64 = 1350;
const CHECK_AFTER: u64 = 60;

struct Objects {
    data: u32,
    count: u32,
    get_entry: u32,
}

impl Objects {
    fn new(m: &Machine) -> Option<Self> {
        let core = m.module_handle(Some("core.dll"))?;
        let array = m.get_proc_address(core, "?GObjObjects@UObject@@0V?$TArray@PAVUObject@@@@A")?;
        let get_entry = m.get_proc_address(core, "?GetEntry@FName@@SAPAUFNameEntry@@H@Z")?;
        Some(Self {
            data: m.mem().read_u32(array).ok()?,
            count: m.mem().read_u32(array + 4).ok()?.min(1 << 20),
            get_entry,
        })
    }

    fn name(&self, m: &mut Machine, obj: u32) -> Option<String> {
        let index = m.mem().read_u32(obj + OBJ_NAME).ok()?;
        let entry = m.call(self.get_entry, &[index]).ok().filter(|&e| e != 0)?;
        win_api::read_wstr(m, entry + 0xc).ok()
    }

    /// Live objects as (address, class, class name), each class named once.
    fn all(&self, m: &mut Machine) -> Vec<(u32, u32, String)> {
        let mut names = std::collections::HashMap::<u32, String>::new();
        let mut out = Vec::new();
        for i in 0..self.count {
            let Some(p) = m.mem().read_u32(self.data + 4 * i).ok().filter(|&p| p != 0) else { continue };
            let Some(class) = m.mem().read_u32(p + OBJ_CLASS).ok().filter(|&c| c != 0) else { continue };
            let name = match names.get(&class) {
                Some(n) => n.clone(),
                None => {
                    let n = self.name(m, class).unwrap_or_default();
                    names.insert(class, n.clone());
                    n
                }
            };
            out.push((p, class, name));
        }
        out
    }

    /// Whether `obj` is still a live object (its `GObjObjects` slot points back at it).
    fn is_live(&self, m: &Machine, obj: u32) -> bool {
        let Ok(index) = m.mem().read_u32(obj + OBJ_INDEX) else { return false };
        index < self.count && m.mem().read_u32(self.data + 4 * index).ok() == Some(obj)
    }
}

/// A rose seen on the Training controller: where it keeps that controller (`m_Player`'s offset,
/// found by value).
#[derive(Debug, Clone, Copy)]
struct Rose {
    addr: u32,
    class: u32,
    player_at: u32,
}

#[derive(Debug, Default)]
struct Watch {
    viewport: u32,
    old_controller: Option<u32>,
    /// The old controller's object index and name: a new object can take its address.
    old_identity: (u32, u32),
    roses: Vec<Rose>,
    /// The frame the viewport's controller changed.
    changed_at: Option<u64>,
    /// Roses still holding the old controller after the change.
    stale: Vec<String>,
    checked: bool,
}

fn identity(m: &Machine, obj: u32) -> (u32, u32) {
    (m.mem().read_u32(obj + OBJ_INDEX).unwrap_or(0), m.mem().read_u32(obj + OBJ_NAME).unwrap_or(0))
}

fn snapshot(m: &mut Machine, w: &mut Watch) {
    let Some(objs) = Objects::new(m) else { return };
    let all = objs.all(m);
    let Some(&(installer, ..)) = all.iter().find(|(p, _, n)| {
        n == "SmartTargetInstaller" && m.mem().read_u32(p + VIEWPORT_OWNER).is_ok_and(|v| v != 0)
    }) else {
        return;
    };
    let Ok(viewport) = m.mem().read_u32(installer + VIEWPORT_OWNER) else { return };
    let Some(actor) = m.mem().read_u32(viewport + PLAYER_ACTOR).ok().filter(|&a| a != 0) else { return };
    w.viewport = viewport;
    w.old_controller = Some(actor);
    w.old_identity = identity(m, actor);
    for &(p, class, ref name) in &all {
        if !(name.starts_with("SmartTarget") && name.ends_with("Rose"))
            || m.mem().read_u32(p + VIEWPORT_OWNER).ok() != Some(viewport)
        {
            continue;
        }
        // m_Player sits after UInteraction's own fields.
        if let Some(off) = (0x34..0x400).step_by(4).find(|&o| m.mem().read_u32(p + o).ok() == Some(actor)) {
            w.roses.push(Rose { addr: p, class, player_at: off });
        }
    }
}

/// Whether the viewport's controller is no longer the snapshot's.
fn controller_changed(m: &Machine, w: &Watch) -> bool {
    let Some(old) = w.old_controller else { return false };
    let Ok(actor) = m.mem().read_u32(w.viewport + PLAYER_ACTOR) else { return false };
    actor != 0 && (actor != old || identity(m, actor) != w.old_identity)
}

fn check(m: &mut Machine, w: &mut Watch) {
    let Some(objs) = Objects::new(m) else { return };
    let Some(old) = w.old_controller else { return };
    for r in &w.roses {
        // A rose that is gone (removed and collected) holds nothing.
        if !objs.is_live(m, r.addr) || m.mem().read_u32(r.addr + OBJ_CLASS).ok() != Some(r.class) {
            continue;
        }
        if m.mem().read_u32(r.addr + r.player_at).ok() == Some(old) {
            let name = objs.name(m, r.class).unwrap_or_default();
            w.stale.push(format!("{name} at {:#x} (m_Player at +{:#x})", r.addr, r.player_at));
        }
    }
    w.checked = true;
}

#[test]
fn the_roses_let_go_of_a_replaced_controller() {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return;
    }
    let Some(layer) = std::env::var_os("RS3_SMART_TARGET_LAYER").map(PathBuf::from) else {
        eprintln!("skipping: RS3_SMART_TARGET_LAYER is not set");
        return;
    };
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let base = root().join(".run/tests/smart-target-level-change");
    let _ = std::fs::remove_dir_all(&base);
    let script = Script::parse(include_str!("scripts/smart_target_level_change.txt")).unwrap();
    let mut cfg = PlayConfig::new(&game, base.join("overlay"));
    cfg.layers = vec![layer];
    cfg.start_mod = Some("RavenShield".into());
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.max_frames = Some(script.last_frame() + 30);
    cfg.data_dir = Some(base.join("data"));
    cfg.add_script(&script);
    let watch = Arc::new(Mutex::new(Watch::default()));
    let w = watch.clone();
    cfg.frame_probe = Some(FrameProbe::new(move |frame, m| {
        let mut w = w.lock().unwrap();
        if frame == SNAPSHOT_FRAME {
            snapshot(m, &mut w);
        } else if frame > SNAPSHOT_FRAME && w.changed_at.is_none() && controller_changed(m, &w) {
            w.changed_at = Some(frame);
        } else if !w.checked && w.changed_at.is_some_and(|at| frame >= at + CHECK_AFTER) {
            check(m, &mut w);
        }
    }));
    let out = play(cfg);
    let w = watch.lock().unwrap();

    assert!(w.old_controller.is_some(), "the Training controller and the installer were found");
    assert!(w.roses.len() >= 4, "the four roses hold the Training controller: {:?}", w.roses);
    assert!(w.checked, "the level change happened and was checked: {w:?}\n{:?}", out.exit);
    assert!(w.stale.is_empty(), "roses still hold the replaced controller: {:?}", w.stale);
    assert!(out.exit.is_ok(), "{:?}\nrecent: {:x?}", out.exit, out.recent_blocks);
}
