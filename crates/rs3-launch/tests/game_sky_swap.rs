//! Static mesh actors a script gives another mesh (`docs/re/static-mesh-batches.md`). Game-gated.

mod common;

use std::sync::{Arc, Mutex};

use rs3_launch::devenv::guest_reflect::Reflect;
use rs3_launch::devenv::objects;
use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, play, staticbatch};
use x86_jit::Machine;

const LOCATION: u32 = 0x234;
const XLEVEL: u32 = 0x328;
const STATIC_MESH: u32 = 0x170;
const BATCHES: u32 = 0x21c;
const SKINS: u32 = 0x1e0;
/// An `m_Batches` entry's size, and a batch's material.
const ENTRY: u32 = 0x1c;
const BATCH_MATERIAL: u32 = 0x4;
/// `UStaticMesh`'s sections and materials (`TArray`s), and a material entry's size.
const SECTIONS: u32 = 0x58;
const MESH_MATERIALS: u32 = 0xfc;
const MATERIAL_ENTRY: u32 = 0xc;

fn word(m: &Machine, at: u32) -> u32 {
    m.mem().read_u32(at).unwrap_or(0)
}

/// The live `class` object called `name` that is in a level.
fn actor(m: &mut Machine, r: &Reflect, class: &str, name: &str) -> Option<u32> {
    let all = r.objects_of_class(m, class);
    all.into_iter()
        .map(|(o, _)| o)
        .find(|&o| word(m, o + XLEVEL) != 0 && r.object_name(m, o).as_deref() == Some(name))
}

/// Puts `player` where `other` is.
fn stand_at(m: &mut Machine, player: u32, other: u32) {
    for k in (0..12).step_by(4) {
        let v = word(m, other + LOCATION + k);
        m.mem_mut().write_u32(player + LOCATION + k, v).unwrap();
    }
}

/// The pawn of the newest player controller in a level.
fn player_pawn(m: &mut Machine, r: &Reflect) -> Option<u32> {
    let all = r.objects_of_class(m, "PlayerController");
    all.into_iter().rev().find_map(|(pc, class)| {
        let p = r.find_property(m, class, "Pawn")?;
        (word(m, pc + XLEVEL) != 0)
            .then(|| r.read_ref(m, pc, &p))
            .flatten()
            .filter(|&p| p != 0)
    })
}

/// The crash of 2026-12-22, which the original game with the pack has too. The sky is drawn from its
/// batches only when the main view sees the sky actor itself, so the test stands the player there after
/// the second restart.
#[test]
fn the_packs_swapped_sky_survives_two_restarts() {
    if let Some(why) = common::skip_reason(false) {
        return common::skipped("game_sky_swap", &why);
    }
    let Some((layers, start_mod)) = common::overhaul_layers() else {
        return common::skipped("game_sky_swap", "RS3_OVERHAUL_DATA is not set");
    };
    common::fixed_fps(30);
    let seen = Arc::new(Mutex::new((String::new(), u32::MAX, 0, None)));
    let s = seen.clone();
    let probe = FrameProbe::new(move |frame, m| {
        if !(1210..1450).contains(&frame) {
            return;
        }
        let Ok(r) = Reflect::probe(m) else { return };
        let Some(sky) = actor(m, &r, "StaticMeshActor", "SM_SkyBoxIslandDay_304") else {
            return;
        };
        let mesh = word(m, sky + STATIC_MESH);
        let name = r.object_name(m, mesh).unwrap_or_default();
        let Some(pawn) = player_pawn(m, &r) else {
            return;
        };
        stand_at(m, pawn, sky);
        let mut s = s.lock().unwrap();
        *s = (
            name,
            word(m, sky + BATCHES + 4),
            s.2 + 1,
            staticbatch::stats(m),
        );
    });
    let run = common::run_mod_probe_at(
        "sky-swap",
        include_str!("scripts/sky_swap.txt"),
        false,
        (640, 480),
        &[("F6", "SearchRestart_EX")],
        layers,
        &start_mod,
        probe,
    );
    // The game says so at the first start too.
    let resets = run.lines("Resetting Level (total=");
    assert_eq!(resets.len(), 3, "the start and two restarts: {resets:?}");
    let (mesh, batches, frames, stats) = seen.lock().unwrap().clone();
    eprintln!("sky mesh {mesh}, {batches} batch entries, {frames} frames at the sky, {stats:?}");
    assert_eq!(mesh, "skyext_deco_sm", "the pack's sky is in place");
    assert!(
        frames > 100,
        "the player stood at the sky for {frames} frames"
    );
    assert_eq!(batches, 0, "the old sky's batches are gone");
    assert!(stats.is_some_and(|s| s.mesh_swaps >= 1), "{stats:?}");
}

/// The first word of each `stride`-sized element of the `TArray` at `array`.
fn heads(m: &Machine, array: u32, stride: u32) -> Vec<u32> {
    let (data, num) = (word(m, array), word(m, array + 4));
    (0..num).map(|i| word(m, data + stride * i)).collect()
}

/// The static mesh actors in a level that have batch entries.
fn batched(m: &mut Machine, r: &Reflect) -> Vec<u32> {
    let all = r.objects_of_class(m, "StaticMeshActor");
    all.into_iter()
        .map(|(o, _)| o)
        .filter(|&a| word(m, a + XLEVEL) != 0 && word(m, a + BATCHES + 4) != 0)
        .collect()
}

/// An actor of `among` with a batch whose material only its skins hold, and the places of those skins.
fn with_a_batched_skin(m: &Machine, among: &[u32]) -> Option<(u32, Vec<u32>)> {
    among.iter().find_map(|&a| {
        let of_mesh = heads(m, word(m, a + STATIC_MESH) + MESH_MATERIALS, MATERIAL_ENTRY);
        let skins = heads(m, a + SKINS, 4);
        let batch = heads(m, a + BATCHES, ENTRY).into_iter().find(|&b| {
            let material = word(m, b + BATCH_MATERIAL);
            b != 0 && !of_mesh.contains(&material) && skins.contains(&material)
        })?;
        let material = word(m, batch + BATCH_MATERIAL);
        let at = (0u32..).zip(&skins).filter(|(_, s)| **s == material);
        Some((a, at.map(|(i, _)| word(m, a + SKINS) + 4 * i).collect()))
    })
}

/// What the run without a mod saw.
#[derive(Default, Clone, Debug)]
struct Stock {
    /// The actor given another mesh: itself, its entries before, the new mesh's sections, and its
    /// entries after.
    swapped: (u32, u32, u32, Option<u32>),
    /// The actor whose batched skin was replaced: itself, its entries before the collection and after.
    reskinned: (u32, u32, Option<u32>),
    /// How many other actors had entries, before the new mesh and before the collection.
    others: Vec<usize>,
    /// Those of them whose entries were not the same right after it: itself, before and after.
    changed: Vec<(u32, Vec<u32>, Vec<u32>)>,
    stats: Option<staticbatch::Stats>,
}

impl Stock {
    /// Runs `f`, and notes which of `actors` have other entries right after it. No frame is drawn in
    /// between: the engine itself empties the entries of an actor a dynamic light reaches.
    fn watch(&mut self, m: &mut Machine, actors: &[u32], f: impl FnOnce(&mut Machine)) {
        let entries = |m: &Machine, a: u32| heads(m, a + BATCHES, ENTRY);
        let before: Vec<_> = actors.iter().map(|&a| (a, entries(m, a))).collect();
        f(m);
        self.others.push(actors.len());
        for (a, old) in before {
            let new = entries(m, a);
            if new != old {
                self.changed.push((a, old, new));
            }
        }
    }
}

/// Without a mod: an actor given a mesh with more sections than its own has no old entries left while
/// the view is at it, one that lost a batched skin has none after a garbage collection, and no other
/// actor of the map loses its own.
#[test]
fn only_the_actors_with_stale_entries_lose_them() {
    let game = std::env::var_os("RS3_GAME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| common::root().join("game"));
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") || !game.join("system").is_dir() {
        return common::skipped("game_sky_swap", "RS3_SKIP_GAME_TESTS=1 or no game");
    }
    common::fixed_fps(30);
    let base = common::root().join(".run/tests/sky-swap-stock");
    let _ = std::fs::remove_dir_all(&base);
    let script =
        Script::parse("520 map Island_Dawn plan Island Estate 2/Terrorist Hunt/IL2_TERRORIST_ACTION.pln\n1000 quit\n")
            .unwrap();
    let mut cfg = PlayConfig::new(&game, base.join("overlay"));
    cfg.start_mod = Some("RavenShield".into());
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.max_frames = Some(script.last_frame() + 30);
    cfg.data_dir = Some(base.join("data"));
    cfg.add_script(&script);
    let seen = Arc::new(Mutex::new(Stock::default()));
    let s = seen.clone();
    cfg.frame_probe = Some(FrameProbe::new(move |frame, m| {
        if !(800..990).contains(&frame) {
            return;
        }
        let Ok(r) = Reflect::probe(m) else { return };
        let mut s = s.lock().unwrap();
        if frame == 800 {
            let all = batched(m, &r);
            let sky =
                actor(m, &r, "StaticMeshActor", "SM_SkyBoxIslandDay_304").expect("the map's sky");
            let mesh = word(m, sky + STATIC_MESH);
            let (skinned, skins) =
                with_a_batched_skin(m, &all).expect("an actor with a batched skin");
            let one = |a: &&u32| **a != skinned && word(m, **a + BATCHES + 4) == 1;
            let small = *all.iter().find(one).expect("an actor with one section");
            let mut others = all;
            others.retain(|&a| a != small && a != skinned);
            s.swapped = (small, 1, word(m, mesh + SECTIONS + 4), None);
            s.reskinned = (skinned, word(m, skinned + BATCHES + 4), None);
            let engine = m.module_handle(Some("engine.dll")).unwrap();
            let set = m
                .get_proc_address(engine, "?SetStaticMesh@AActor@@QAEXPAVUStaticMesh@@@Z")
                .unwrap();
            s.watch(m, &others, |m| {
                m.call_this(set, small, &[mesh]).unwrap();
            });
            // No skin there: the mesh's own material.
            for at in skins {
                m.mem_mut().write_u32(at, 0).unwrap();
            }
        }
        if let Some(pawn) = player_pawn(m, &r) {
            stand_at(m, pawn, s.swapped.0);
        }
        if frame == 900 {
            s.reskinned.1 = word(m, s.reskinned.0 + BATCHES + 4);
            let mut others = batched(m, &r);
            let (small, skinned) = (s.swapped.0, s.reskinned.0);
            others.retain(|&a| a != small && a != skinned);
            s.watch(m, &others, |m| {
                assert_eq!(objects::exec(m, "OBJ GARBAGE"), Ok(1));
            });
            s.reskinned.2 = Some(word(m, s.reskinned.0 + BATCHES + 4));
        }
        if frame == 980 {
            s.swapped.3 = Some(word(m, s.swapped.0 + BATCHES + 4));
            s.stats = staticbatch::stats(m);
        }
    }));
    let out = play(cfg);
    let s = seen.lock().unwrap().clone();
    let (swapped, reskinned, others) = (s.swapped, s.reskinned, &s.others);
    eprintln!(
        "{swapped:x?} {reskinned:x?}, {others:?} others, {:?}",
        s.stats
    );
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let (_, before, sections, after) = s.swapped;
    assert!(
        sections > before,
        "the new mesh has more sections: {sections}"
    );
    assert_eq!(after, Some(0), "entries of the old mesh");
    let (_, before, after) = s.reskinned;
    assert!(
        before > 0,
        "a new skin alone changes nothing before a collection"
    );
    assert_eq!(
        after,
        Some(0),
        "entries with the lost skin after a collection"
    );
    assert!(
        others.len() == 2 && others.iter().all(|&n| n > 100),
        "{others:?}"
    );
    assert!(
        s.changed.is_empty(),
        "every other actor keeps its own entries: {:x?}",
        s.changed
    );
    let stats = s.stats.expect("the fix is on");
    assert_eq!((stats.mesh_swaps, stats.lost_materials), (1, 1));
}
