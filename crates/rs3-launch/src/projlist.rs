//! The triangle count of a projector's draw list on the level's BSP
//! (`docs/re/projector-draw-lists.md`).
//!
//! `UModel::AttachProjector` clips a BSP node's polygon with the projector's planes and keeps the
//! clipped polygon in the node's entry. A node that lies wholly inside keeps an **empty** polygon:
//! "draw the node as it is". For each frame build 412's Engine.dll gathers the entries of one
//! projector in a list, and whether the list draws clipped polygons or whole nodes is decided by
//! its first entry. In a list of clipped polygons each entry adds its vertices less two to the
//! list's triangle count, so a wholly covered node takes two triangles away. The renderer then
//! reserves space for that count in the shared vertex buffer and writes every triangle there is.
//! Near the end of the buffer it writes past it, over whatever the heap holds next.
//!
//! The fix counts the polygons' triangles before the list is drawn. The space, the triangles
//! written and the triangles drawn then agree. `RS3_PROJECTOR_LIST_FIX=0` keeps 1.60's behaviour.

use x86_jit::{ExecError, HostRet, Machine};

use crate::hle::{detour, identity};

/// `FBspProjectorDrawList::Render(FLevelSceneNode*, FRenderInterface*)`, not exported.
const RENDER_RVA: u32 = 0x10_9400;

/// The list: its entries' count, its triangle count, the entries, and whether it draws clipped
/// polygons.
const LIST_ENTRIES: u32 = 0x08;
const LIST_TRIANGLES: u32 = 0x0c;
const LIST_POLYGONS: u32 = 0x18;
const LIST_CLIPPED: u32 = 0x1c;
/// A node's projector entry: the vertex count of its clipped polygon (a `TArray` at +4).
const ENTRY_VERTICES: u32 = 0x08;

/// What the fix did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Lists the renderer came to.
    pub drawn: u64,
    /// Of those, the ones whose count was wrong.
    pub lists: u64,
    /// Triangles those lists had too few, in all.
    pub triangles: u64,
}

struct Hook {
    render: u32,
    stats: Stats,
}

/// Sets the triangle count of the clipped `list` to what its polygons have; how many it was short.
fn recount(m: &mut Machine, list: u32) -> Result<i32, ExecError> {
    if m.mem().read_u32(list + LIST_CLIPPED)? == 0 {
        return Ok(0);
    }
    let (entries, polygons) = (m.mem().read_u32(list + LIST_ENTRIES)?, m.mem().read_u32(list + LIST_POLYGONS)?);
    let mut triangles = 0i32;
    for i in 0..entries {
        let entry = m.mem().read_u32(polygons.wrapping_add(4 * i))?;
        let vertices = m.mem().read_u32(entry.wrapping_add(ENTRY_VERTICES))? as i32;
        triangles = triangles.wrapping_add(vertices.saturating_sub(2).max(0));
    }
    let had = m.mem().read_u32(list + LIST_TRIANGLES)? as i32;
    if had != triangles {
        m.mem_mut().write_u32(list + LIST_TRIANGLES, triangles as u32)?;
    }
    Ok(triangles.wrapping_sub(had))
}

/// Installs the hook on Engine.dll at `engine`. False, with nothing changed, unless it is build
/// 412's, or with `RS3_PROJECTOR_LIST_FIX=0`.
pub fn install(m: &mut Machine, engine: u32) -> Result<bool, ExecError> {
    if std::env::var("RS3_PROJECTOR_LIST_FIX").as_deref() == Ok("0")
        || !identity::image_is_412(m, engine, "Engine.dll")
    {
        return Ok(false);
    }
    let render = detour::entry(m, engine + RENDER_RVA, "ProjectorListRender", render_entry)?.original;
    m.set_ext(Hook { render, stats: Stats::default() });
    Ok(true)
}

/// `FBspProjectorDrawList::Render` (thiscall).
fn render_entry(m: &mut Machine) -> Result<HostRet, ExecError> {
    let list = m.cpu().gpr[1];
    let short = recount(m, list)?;
    let h = m.ext_mut::<Hook>().expect("installed with the detour");
    h.stats.drawn += 1;
    if short != 0 {
        h.stats.lists += 1;
        h.stats.triangles += u64::from(short.unsigned_abs());
    }
    let original = h.render;
    Ok(detour::pass(m, original))
}

/// What the fix did, if installed.
pub fn stats(m: &Machine) -> Option<Stats> {
    m.ext::<Hook>().map(|h| h.stats)
}

#[cfg(test)]
mod tests {
    use guest_mem::{GuestMemory, Prot};

    use super::*;

    const LIST: u32 = 0x1_0000;
    const POLYGONS: u32 = 0x1_1000;
    const ENTRIES: u32 = 0x1_2000;

    /// A list whose entries have polygons of `vertices`, with the count the engine gives it.
    fn list(clipped: bool, vertices: &[u32], count: i32) -> Machine {
        let mut mem = GuestMemory::new().unwrap();
        mem.map(LIST, 0x3000, Prot::RW).unwrap();
        let mut m = Machine::new(mem).unwrap();
        let w = m.mem_mut();
        w.write_u32(LIST + LIST_ENTRIES, vertices.len() as u32).unwrap();
        w.write_u32(LIST + LIST_TRIANGLES, count as u32).unwrap();
        w.write_u32(LIST + LIST_POLYGONS, POLYGONS).unwrap();
        w.write_u32(LIST + LIST_CLIPPED, u32::from(clipped)).unwrap();
        for (i, &v) in vertices.iter().enumerate() {
            let entry = ENTRIES + 0x10 * i as u32;
            w.write_u32(POLYGONS + 4 * i as u32, entry).unwrap();
            w.write_u32(entry + ENTRY_VERTICES, v).unwrap();
        }
        m
    }

    fn count(m: &Machine) -> i32 {
        m.mem().read_u32(LIST + LIST_TRIANGLES).unwrap() as i32
    }

    #[test]
    fn a_wholly_covered_node_takes_no_triangles_from_a_clipped_list() {
        // 3 + 2 + 3 triangles, less two for each of the two empty polygons: 4.
        let mut m = list(true, &[5, 0, 4, 0, 5], 4);
        assert_eq!(recount(&mut m, LIST).unwrap(), 4);
        assert_eq!(count(&m), 8);
    }

    #[test]
    fn a_right_count_and_a_list_of_whole_nodes_stay() {
        let mut m = list(true, &[5, 4], 5);
        assert_eq!(recount(&mut m, LIST).unwrap(), 0);
        assert_eq!(count(&m), 5);
        // Whole nodes are counted from the nodes, not from the (empty) polygons.
        let mut m = list(false, &[0, 0, 5], 9);
        assert_eq!(recount(&mut m, LIST).unwrap(), 0);
        assert_eq!(count(&m), 9);
    }
}
