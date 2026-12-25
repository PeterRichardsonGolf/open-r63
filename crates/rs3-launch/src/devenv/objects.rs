//! Object census: what the guest's object table holds, by class, and how many `Level` objects
//! it keeps. A map that is still in the table after the next one loaded is a leak, and it shows
//! here as a `levels` list longer than the running map plus `Entry`, and as pawn and actor
//! counts that climb mission after mission.
//!
//! The table is counted once it has settled after a level change (the engine announced one,
//! the map loaded and the table stopped growing) and every [`PERIODIC`] otherwise. Result: an
//! `objects` event and `live.json` `objects`.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use x86_jit::Machine;

use super::guest_reflect::Reflect;

/// Between counts when no level change was seen.
pub const PERIODIC: Duration = Duration::from_secs(60);
/// The table has settled when it changed by less than this many slots between two polls.
const SETTLED: u32 = 200;
/// Classes listed per count.
const TOP: usize = 25;

/// Collections the engine runs for a map at least, all after it has announced the change: one in
/// `UGameEngine::LoadMap` once the old level is out, one as the mission starts (the console's
/// `StartR6Game`, after the planning screen). A start that reloads a plan (a retry, a script's
/// `map`) resets the level between the two, which is a third: a long stay on that planning
/// screen is counted there.
const LOAD_COLLECTIONS: u64 = 2;
/// A level change that collects less is counted after this long: `LoadMap` skips its collection
/// for the menus' `Entry`, so the map just left is still in the table there, held or not; and a
/// player can stay on the planning screen.
const NO_COLLECTION: Duration = Duration::from_secs(30);

/// When to count: [`Trigger::poll`] gets the table's size, the number of level changes the
/// engine has announced (`UGameEngine::NotifyLevelChange`, see `crate::interactions`) and the
/// number of garbage collections run (`crate::staticbatch::collections`), once a second. A count right after the
/// announcement could come before the engine's collections and show the map it is about to
/// free, so a change is counted once the table has settled after the load's two collections.
/// They are counted from the announcement (`crate::interactions::collections_at_change`), not
/// from a poll: a load runs inside one frame, so its first collection is over by the time a poll
/// sees the change, and a collection just before the change is not the load's.
#[derive(Debug, Default)]
pub struct Trigger {
    /// The last poll: slots, level changes.
    last: Option<(u32, u64)>,
    /// A level change was seen and has not been counted: when, and the collections at it.
    armed: Option<(Instant, u64)>,
    counted: Option<Instant>,
}

impl Trigger {
    /// The reason to count now (`"level_change"` or `"periodic"`), if any. `at_change` is the
    /// number of collections when the last change was announced.
    pub fn poll(&mut self, slots: u32, changes: u64, gcs: u64, at_change: u64, now: Instant) -> Option<&'static str> {
        let prev = self.last.replace((slots, changes));
        if let Some((p, c)) = prev {
            if changes > c {
                self.armed = Some((now, at_change));
                return None;
            }
            if let Some((since, base)) = self.armed
                && p.abs_diff(slots) < SETTLED
                && (gcs.saturating_sub(base) >= LOAD_COLLECTIONS || now.saturating_duration_since(since) >= NO_COLLECTION)
            {
                self.armed = None;
                self.counted = Some(now);
                return Some("level_change");
            }
        }
        if self.armed.is_none() && self.counted.is_none_or(|t| now.saturating_duration_since(t) >= PERIODIC) {
            self.counted = Some(now);
            return Some("periodic");
        }
        None
    }
}

/// `UObject::StaticExec(const TCHAR* Cmd, FOutputDevice& Ar, INT)` and the global `GLog`, in `Core.dll`.
const STATIC_EXEC: &str = "?StaticExec@UObject@@SAHPBGAAVFOutputDevice@@H@Z";
const GLOG: &str = "?GLog@@3PAVFOutputDevice@@A";

/// Runs an object-subsystem command in the guest (`OBJ REFS CLASS=Level NAME=Embassy.MyLevel`
/// prints what still references a map; `OBJ LIST CLASS=Level`; `OBJ GARBAGE`) with its output
/// going to the game log, like the console's own `OBJ` commands but without a console, which
/// is not reachable in planning or a menu. Returns what `StaticExec` returned (1: handled).
pub fn exec(m: &mut Machine, cmd: &str) -> Result<u32, String> {
    let core = m.module_handle(Some("core.dll")).ok_or("Core.dll is not loaded")?;
    let f = m.get_proc_address(core, STATIC_EXEC).ok_or("Core.dll lacks UObject::StaticExec")?;
    let glog = m.get_proc_address(core, GLOG).ok_or("Core.dll lacks GLog")?;
    let log = m.mem().read_u32(glog).map_err(|e| format!("GLog: {e:?}"))?;
    let bytes: Vec<u8> = cmd.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let text = win_api::alloc_guest(m, &bytes).map_err(|e| format!("{e:?}"))?;
    m.call(f, &[text, log, 0]).map_err(|e| format!("{e:?}"))
}

pub struct ObjectWatch {
    reflect: Reflect,
    trigger: Trigger,
    /// The last count, for `live.json`.
    pub last: Option<Value>,
}

impl ObjectWatch {
    pub fn new(m: &mut Machine) -> Option<ObjectWatch> {
        Reflect::new(m).map(|reflect| ObjectWatch { reflect, trigger: Trigger::default(), last: None })
    }

    /// Call once a second: the `objects` event when a count was taken.
    pub fn tick(&mut self, m: &mut Machine, now: Instant, frame: u64, heap_mb: f64) -> Option<Value> {
        let slots = self.reflect.object_count(m);
        if slots == 0 {
            return None;
        }
        let reason = self.trigger.poll(slots, crate::interactions::stats().0, crate::staticbatch::collections(m), crate::interactions::collections_at_change(), now)?;
        let started = Instant::now();
        self.reflect.forget();
        let c = self.reflect.census(m, TOP);
        let ev = json!({
            "frame": frame,
            "reason": reason,
            "slots": c.slots,
            "objects": c.objects,
            "actors": c.actors,
            "unreachable": c.unreachable,
            "levels": c.levels,
            "level_count": c.levels.len(),
            "guest_heap_mb": heap_mb,
            "by_class": c.by_class.iter().map(|(n, k)| json!({"class": n, "count": k})).collect::<Vec<_>>(),
            "scan_ms": started.elapsed().as_secs_f64() * 1000.0,
        });
        self.last = Some(ev.clone());
        Some(ev)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_after_a_level_change_once_the_map_is_collected_and_loaded() {
        let mut t = Trigger::default();
        let t0 = Instant::now();
        let s = |n| t0 + Duration::from_secs(n);
        // The first poll counts (periodic: never counted yet).
        assert_eq!(t.poll(60_000, 0, 0, 0, s(0)), Some("periodic"));
        assert_eq!(t.poll(60_050, 0, 0, 0, s(1)), None);
        // A level change: the table is still while the engine reads files, before its
        // collections: not yet.
        assert_eq!(t.poll(60_100, 1, 0, 0, s(2)), None, "the change is seen");
        assert_eq!(t.poll(60_110, 1, 0, 0, s(3)), None, "settled, but nothing collected yet");
        assert_eq!(t.poll(60_120, 1, 1, 0, s(4)), None, "one collection: the load is not over");
        assert_eq!(t.poll(75_000, 1, 2, 0, s(5)), None, "both collections, the table is growing");
        assert_eq!(t.poll(75_050, 1, 2, 0, s(6)), Some("level_change"));
        assert_eq!(t.poll(75_060, 1, 2, 0, s(7)), None);
        assert_eq!(t.poll(75_060, 1, 2, 0, s(64)), None);
        assert_eq!(t.poll(75_060, 1, 2, 0, s(67)), Some("periodic"));
    }

    #[test]
    fn collections_that_ran_before_the_change_was_seen_count() {
        // The load is one frame: the poll after it sees the change and both collections.
        let mut t = Trigger::default();
        let t0 = Instant::now();
        let s = |n| t0 + Duration::from_secs(n);
        assert_eq!(t.poll(60_000, 0, 5, 0, s(0)), Some("periodic"));
        assert_eq!(t.poll(75_000, 1, 7, 5, s(4)), None, "the change is seen");
        assert_eq!(t.poll(75_010, 1, 7, 5, s(5)), Some("level_change"));
        // One of the two in that frame, the other as the mission starts.
        assert_eq!(t.poll(80_000, 2, 8, 7, s(9)), None);
        assert_eq!(t.poll(80_010, 2, 8, 7, s(10)), None, "the load is not over");
        assert_eq!(t.poll(80_020, 2, 9, 7, s(20)), Some("level_change"));
    }

    #[test]
    fn a_collection_just_before_the_change_is_not_the_loads() {
        // In one second: a collection, then the change and the load's first. The planning screen
        // is up and the mission's collection still to come.
        let mut t = Trigger::default();
        let t0 = Instant::now();
        let s = |n| t0 + Duration::from_secs(n);
        assert_eq!(t.poll(60_000, 0, 5, 0, s(0)), Some("periodic"));
        assert_eq!(t.poll(75_000, 1, 7, 6, s(1)), None, "the change is seen");
        assert_eq!(t.poll(75_010, 1, 7, 6, s(2)), None, "the load is not over");
        assert_eq!(t.poll(75_020, 1, 8, 6, s(9)), Some("level_change"));
        // Two changes in one second: the first one's collection is not the second one's.
        assert_eq!(t.poll(75_020, 3, 10, 9, s(10)), None);
        assert_eq!(t.poll(75_030, 3, 10, 9, s(11)), None);
        assert_eq!(t.poll(75_040, 3, 11, 9, s(12)), Some("level_change"));
        // A long stay on the planning screen is counted all the same.
        assert_eq!(t.poll(75_040, 4, 12, 11, s(20)), None);
        assert_eq!(t.poll(75_040, 4, 12, 11, s(49)), None);
        assert_eq!(t.poll(75_040, 4, 12, 11, s(50)), Some("level_change"));
    }

    #[test]
    fn a_change_that_collects_nothing_is_counted_after_a_while() {
        // Entering the menus (`Entry`) runs no collection.
        let mut t = Trigger::default();
        let t0 = Instant::now();
        let s = |n| t0 + Duration::from_secs(n);
        assert_eq!(t.poll(60_000, 0, 0, 0, s(0)), Some("periodic"));
        assert_eq!(t.poll(60_500, 1, 0, 0, s(1)), None);
        assert_eq!(t.poll(60_510, 1, 0, 0, s(10)), None, "no collection, not long enough");
        assert_eq!(t.poll(60_520, 1, 0, 0, s(40)), Some("level_change"));
    }
}
