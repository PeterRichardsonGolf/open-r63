//! Static mesh actors whose mesh or skins are swapped in play (`docs/re/static-mesh-batches.md`).
//!
//! When a level loads, build 412's Engine.dll copies each world static mesh actor's sections into
//! vertex batches, one set per material, and notes them in the actor's `m_Batches`: one entry per
//! section of the mesh it has then. An actor with entries is drawn from the batches, not from its
//! mesh. `AActor::SetStaticMesh` leaves the entries alone, so after a swap the renderer draws the
//! old mesh's sections, reads past the array when the new mesh has more of them, and calls
//! through the old material once the garbage collector has freed it.
//!
//! The engine draws an actor with no entries from its own mesh and skins, and empties the array
//! itself for actors a dynamic light reaches. The fix does the same at the two places an entry
//! goes stale:
//! - **`AActor::SetStaticMesh`:** a new mesh empties the actor's entries.
//! - **`UObject::CollectGarbage`:** before it runs, an actor with an entry whose material neither
//!   its skins nor its mesh hold any more (a script wrote `Skins`) loses its entries, so none is
//!   left pointing at a texture the collection may free. Until then it is drawn with the old skin,
//!   as in 1.60.
//!
//! `RS3_STATIC_BATCH_FIX=0` keeps 1.60's behaviour.

use x86_jit::{ExecError, HostRet, Machine};

use crate::devenv::guest_reflect::Reflect;
use crate::hle::{detour, identity};

const SET_STATIC_MESH: &str = "?SetStaticMesh@AActor@@QAEXPAVUStaticMesh@@@Z";
const COLLECT_GARBAGE: &str = "?CollectGarbage@UObject@@SAXK@Z";

/// `ULevel::Actors` (`TArray<AActor*>`: data, count, max).
const LEVEL_ACTORS: u32 = 0x30;
/// More slots than any level has: a header that says more is not read as one.
const MOST_ACTORS: u32 = 1 << 20;
/// `AActor`: `StaticMesh`, `Skins`, `NightVisionSkins`, `m_Batches` (the last three `TArray`s).
const ACTOR_STATIC_MESH: u32 = 0x170;
const ACTOR_SKINS: u32 = 0x1e0;
const ACTOR_NIGHT_SKINS: u32 = 0x1ec;
const ACTOR_BATCHES: u32 = 0x21c;
/// An `m_Batches` entry's size (the batch first, null for a section that has none) and the
/// batch's material.
const ENTRY: u32 = 0x1c;
const BATCH_MATERIAL: u32 = 0x4;
/// `UStaticMesh`'s materials, one `MATERIAL_ENTRY` per section, the material first.
const MESH_MATERIALS: u32 = 0xfc;
const MATERIAL_ENTRY: u32 = 0xc;

/// What the fix did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Actors whose entries a new mesh emptied.
    pub mesh_swaps: u64,
    /// Actors whose entries were emptied before a garbage collection: one had a material the actor
    /// no longer refers to.
    pub lost_materials: u64,
    /// Garbage collections run, for [`collections`].
    pub collections: u64,
}

struct Hook {
    set_static_mesh: u32,
    collect_garbage: u32,
    stats: Stats,
}

/// The first word of each `stride`-sized element of the `TArray` at `array`.
fn heads(m: &Machine, array: u32, stride: u32) -> Result<Vec<u32>, ExecError> {
    let (data, num) = (m.mem().read_u32(array)?, m.mem().read_u32(array + 4)?);
    (0..num)
        .map(|i| {
            Ok(m.mem()
                .read_u32(data.wrapping_add(stride.wrapping_mul(i)))?)
        })
        .collect()
}

/// Empties `actor`'s entries. The count alone: the engine reads nothing else, and frees or reuses
/// the memory with the array.
fn drop_batches(m: &mut Machine, actor: u32) -> Result<(), ExecError> {
    Ok(m.mem_mut().write_u32(actor + ACTOR_BATCHES + 4, 0)?)
}

/// Before `actor` gets the static mesh `mesh`: whether its entries were emptied.
fn mesh_changes(m: &mut Machine, actor: u32, mesh: u32) -> Result<bool, ExecError> {
    let stale = m.mem().read_u32(actor + ACTOR_BATCHES + 4)? != 0
        && m.mem().read_u32(actor + ACTOR_STATIC_MESH)? != mesh;
    if stale {
        drop_batches(m, actor)?;
    }
    Ok(stale)
}

/// Whether one of `actor`'s entries has a material the actor no longer refers to.
fn holds_a_lost_material(m: &Machine, actor: u32) -> Result<bool, ExecError> {
    let batches = heads(m, actor + ACTOR_BATCHES, ENTRY)?;
    if batches.is_empty() {
        return Ok(false);
    }
    let mut kept = heads(m, actor + ACTOR_SKINS, 4)?;
    kept.extend(heads(m, actor + ACTOR_NIGHT_SKINS, 4)?);
    let mesh = m.mem().read_u32(actor + ACTOR_STATIC_MESH)?;
    if mesh != 0 {
        kept.extend(heads(m, mesh + MESH_MATERIALS, MATERIAL_ENTRY)?);
    }
    for batch in batches.into_iter().filter(|&b| b != 0) {
        if !kept.contains(&m.mem().read_u32(batch + BATCH_MATERIAL)?) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The actors in the `TArray` at `actors`, without the slots that cannot be read. None when its header
/// is no array's.
fn readable_actors(m: &Machine, actors: u32) -> Vec<u32> {
    let word = |at: u32| m.mem().read_u32(at).ok();
    let (Some(data), Some(num), Some(max)) = (word(actors), word(actors + 4), word(actors + 8))
    else {
        return Vec::new();
    };
    if num > max || max > MOST_ACTORS {
        return Vec::new();
    }
    (0..num)
        .filter_map(|i| word(data.wrapping_add(4 * i)))
        .collect()
}

/// Empties the entries of each actor in the `TArray` at `actors` that holds a lost material;
/// how many. What cannot be read is left alone: the sweep must not end a game that would go on.
fn sweep(m: &mut Machine, actors: u32) -> u64 {
    let mut dropped = 0;
    for actor in readable_actors(m, actors) {
        if actor != 0
            && holds_a_lost_material(m, actor).unwrap_or(false)
            && drop_batches(m, actor).is_ok()
        {
            dropped += 1;
        }
    }
    dropped
}

/// Installs the two hooks on Engine.dll at `engine` and Core.dll at `core`. False, with nothing
/// changed, unless both are build 412's, or with `RS3_STATIC_BATCH_FIX=0`.
pub fn install(m: &mut Machine, engine: u32, core: u32) -> Result<bool, ExecError> {
    if std::env::var("RS3_STATIC_BATCH_FIX").as_deref() == Ok("0")
        || !identity::image_is_412(m, engine, "Engine.dll")
        || !identity::image_is_412(m, core, "Core.dll")
    {
        return Ok(false);
    }
    let (Some(set), Some(collect)) = (
        m.get_proc_address(engine, SET_STATIC_MESH),
        m.get_proc_address(core, COLLECT_GARBAGE),
    ) else {
        return Ok(false);
    };
    // The state is there before the second detour, so the first one works if the second is refused.
    let set_static_mesh =
        detour::entry(m, set, "StaticBatchSetMesh", set_static_mesh_entry)?.original;
    m.set_ext(Hook {
        set_static_mesh,
        collect_garbage: 0,
        stats: Stats::default(),
    });
    let collect_garbage = detour::entry(
        m,
        collect,
        "StaticBatchCollectGarbage",
        collect_garbage_entry,
    )?
    .original;
    m.ext_mut::<Hook>().expect("set above").collect_garbage = collect_garbage;
    Ok(true)
}

/// `AActor::SetStaticMesh(UStaticMesh*)` (thiscall).
fn set_static_mesh_entry(m: &mut Machine) -> Result<HostRet, ExecError> {
    let actor = m.cpu().gpr[1];
    let mesh = m.arg(0)?;
    let dropped = mesh_changes(m, actor, mesh)?;
    let h = m.ext_mut::<Hook>().expect("installed with the detour");
    h.stats.mesh_swaps += u64::from(dropped);
    let original = h.set_static_mesh;
    Ok(detour::pass(m, original))
}

/// `UObject::CollectGarbage(DWORD)` (cdecl, static).
fn collect_garbage_entry(m: &mut Machine) -> Result<HostRet, ExecError> {
    let mut dropped = 0;
    if let Some(r) = Reflect::new(m) {
        for (level, _) in r.objects_of_class(m, "Level") {
            dropped += sweep(m, level + LEVEL_ACTORS);
        }
    }
    let h = m.ext_mut::<Hook>().expect("installed with the detour");
    h.stats.lost_materials += dropped;
    h.stats.collections += 1;
    let original = h.collect_garbage;
    Ok(detour::pass(m, original))
}

/// Garbage collections so far, as they run. Without the hook, those in the game's log, which
/// reaches the host in blocks and so can tell of one a mission late.
pub fn collections(m: &Machine) -> u64 {
    counted(m).unwrap_or_else(crate::devenv::logtap::gc_runs)
}

/// Tests: a machine whose hook has seen `n` collections; `None`: it lacks the hook.
#[cfg(test)]
pub fn set_counted(m: &mut Machine, n: Option<u64>) {
    let stats = Stats { collections: n.unwrap_or(0), ..Stats::default() };
    m.set_ext(Hook { set_static_mesh: 1, collect_garbage: n.is_some().into(), stats });
}

/// The collections the hook on `CollectGarbage` has seen; `None` without that hook (also when only
/// the one on `SetStaticMesh` went in).
pub fn counted(m: &Machine) -> Option<u64> {
    m.ext::<Hook>().filter(|h| h.collect_garbage != 0).map(|h| h.stats.collections)
}

/// What the fix did, if installed.
pub fn stats(m: &Machine) -> Option<Stats> {
    m.ext::<Hook>().map(|h| h.stats)
}

#[cfg(test)]
mod tests {
    use guest_mem::{GuestMemory, Prot};

    use super::*;

    const ACTOR: u32 = 0x1_0000;
    const MESH: u32 = 0x1_1000;
    const NEW_MESH: u32 = 0x1_2000;
    const ARRAYS: u32 = 0x1_3000;
    const BATCHES: u32 = 0x1_4000;
    const OLD_SKY: u32 = 0xAAAA_0000;
    const OLD_CLOUDS: u32 = 0xBBBB_0000;
    const NEW_SKY: u32 = 0xCCCC_0000;

    fn array(m: &mut Machine, at: u32, data: u32, stride: u32, items: &[u32]) {
        m.mem_mut().write_u32(at, data).unwrap();
        for k in [4, 8] {
            m.mem_mut().write_u32(at + k, items.len() as u32).unwrap();
        }
        for (i, v) in items.iter().enumerate() {
            m.mem_mut().write_u32(data + stride * i as u32, *v).unwrap();
        }
    }

    /// An actor whose mesh has the materials `OLD_SKY` and `OLD_CLOUDS` and a third section
    /// without a batch.
    fn batched() -> Machine {
        let mut mem = GuestMemory::new().unwrap();
        mem.map(ACTOR, 0x5000, Prot::RW).unwrap();
        let mut m = Machine::new(mem).unwrap();
        m.mem_mut()
            .write_u32(ACTOR + ACTOR_STATIC_MESH, MESH)
            .unwrap();
        array(
            &mut m,
            MESH + MESH_MATERIALS,
            ARRAYS,
            MATERIAL_ENTRY,
            &[OLD_SKY, OLD_CLOUDS],
        );
        array(
            &mut m,
            ACTOR + ACTOR_BATCHES,
            BATCHES,
            ENTRY,
            &[BATCHES + 0x100, BATCHES + 0x200, 0],
        );
        m.mem_mut()
            .write_u32(BATCHES + 0x100 + BATCH_MATERIAL, OLD_SKY)
            .unwrap();
        m.mem_mut()
            .write_u32(BATCHES + 0x200 + BATCH_MATERIAL, OLD_CLOUDS)
            .unwrap();
        array(&mut m, ARRAYS + 0x800, ARRAYS + 0x900, 4, &[0, ACTOR]);
        m
    }

    fn entries(m: &Machine) -> u32 {
        m.mem().read_u32(ACTOR + ACTOR_BATCHES + 4).unwrap()
    }

    #[test]
    fn a_new_mesh_empties_the_entries_and_the_same_mesh_keeps_them() {
        let mut m = batched();
        assert!(!mesh_changes(&mut m, ACTOR, MESH).unwrap());
        assert_eq!(entries(&m), 3);
        assert!(mesh_changes(&mut m, ACTOR, NEW_MESH).unwrap());
        assert_eq!(entries(&m), 0);
        assert!(
            !mesh_changes(&mut m, ACTOR, NEW_MESH).unwrap(),
            "nothing left to empty"
        );
    }

    #[test]
    fn a_collection_keeps_the_entries_of_an_unchanged_actor() {
        let mut m = batched();
        assert_eq!(sweep(&mut m, ARRAYS + 0x800), 0);
        assert_eq!(entries(&m), 3);
    }

    #[test]
    fn a_material_the_actors_skins_hold_counts_as_held() {
        let mut m = batched();
        // Built for a skin over the mesh's own material.
        m.mem_mut()
            .write_u32(BATCHES + 0x100 + BATCH_MATERIAL, NEW_SKY)
            .unwrap();
        array(&mut m, ACTOR + ACTOR_SKINS, ARRAYS + 0x100, 4, &[NEW_SKY]);
        assert_eq!(sweep(&mut m, ARRAYS + 0x800), 0);
        array(&mut m, ACTOR + ACTOR_SKINS, ARRAYS + 0x100, 4, &[]);
        array(
            &mut m,
            ACTOR + ACTOR_NIGHT_SKINS,
            ARRAYS + 0x100,
            4,
            &[NEW_SKY],
        );
        assert_eq!(sweep(&mut m, ARRAYS + 0x800), 0);
        assert_eq!(entries(&m), 3);
    }

    #[test]
    fn a_collection_empties_the_entries_of_an_actor_that_lost_a_batched_skin() {
        let mut m = batched();
        m.mem_mut()
            .write_u32(BATCHES + 0x100 + BATCH_MATERIAL, NEW_SKY)
            .unwrap();
        // The skin the batch was built for has been replaced by a script.
        array(
            &mut m,
            ACTOR + ACTOR_SKINS,
            ARRAYS + 0x100,
            4,
            &[OLD_CLOUDS],
        );
        assert_eq!(sweep(&mut m, ARRAYS + 0x800), 1);
        assert_eq!(entries(&m), 0);
    }

    #[test]
    fn an_actor_that_cannot_be_read_does_not_stop_the_sweep() {
        let mut m = batched();
        m.mem_mut()
            .write_u32(BATCHES + 0x100 + BATCH_MATERIAL, NEW_SKY)
            .unwrap();
        array(
            &mut m,
            ARRAYS + 0x800,
            ARRAYS + 0x900,
            4,
            &[0x7000_0000, ACTOR],
        );
        assert_eq!(sweep(&mut m, ARRAYS + 0x800), 1, "the actor after it");
        assert_eq!(entries(&m), 0);
        assert_eq!(
            sweep(&mut m, 0x7000_0000),
            0,
            "nor does a list that cannot be read"
        );
    }

    #[test]
    fn collections_are_counted_only_with_the_hook_that_counts_them() {
        let mut m = batched();
        assert_eq!(counted(&m), None);
        // `install` with its second detour refused.
        m.set_ext(Hook { set_static_mesh: 1, collect_garbage: 0, stats: Stats::default() });
        assert_eq!(counted(&m), None, "the game's log has to tell");
        m.ext_mut::<Hook>().unwrap().collect_garbage = 1;
        assert_eq!(counted(&m), Some(0));
    }

    /// One page of the list is not there: the actors before and after it are looked at all the same.
    #[test]
    fn a_slot_that_cannot_be_read_does_not_hide_the_others() {
        const LIST: u32 = 0x2_0FFC;
        const HEAD: u32 = ARRAYS + 0x800;
        let last = 0x401;
        for slot in [0, last] {
            let mut m = batched();
            m.mem_mut().map(0x2_0000, 0x1000, Prot::RW).unwrap();
            m.mem_mut().map(0x2_2000, 0x1000, Prot::RW).unwrap();
            for (k, v) in [LIST, last + 1, last + 1].into_iter().enumerate() {
                m.mem_mut().write_u32(HEAD + 4 * k as u32, v).unwrap();
            }
            m.mem_mut().write_u32(LIST + 4 * slot, ACTOR).unwrap();
            m.mem_mut()
                .write_u32(BATCHES + 0x100 + BATCH_MATERIAL, NEW_SKY)
                .unwrap();
            assert_eq!(sweep(&mut m, HEAD), 1, "slot {slot}");
            // More actors than there is room for: not a list.
            array(
                &mut m,
                ACTOR + ACTOR_BATCHES,
                BATCHES,
                ENTRY,
                &[BATCHES + 0x100],
            );
            m.mem_mut().write_u32(HEAD + 8, last).unwrap();
            assert_eq!(sweep(&mut m, HEAD), 0, "slot {slot}");
        }
    }
}
