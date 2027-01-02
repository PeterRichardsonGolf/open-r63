//! Object census: what the guest's object table holds, by class, and how many `Level` objects
//! it keeps. A map that is still in the table after the next one loaded is a leak, and it shows
//! here as a `levels` list longer than the running map plus `Entry`, and as pawn and actor
//! counts that climb mission after mission.
//!
//! The table is counted once it has settled after a level change (the engine announced one,
//! the map loaded and the table stopped growing) and every [`PERIODIC`] otherwise. Result: an
//! `objects` event and `live.json` `objects`. The count is spread over frames
//! ([`ObjectWatch::step`]); a garbage collection meanwhile starts it again.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use x86_jit::Machine;

use super::guest_reflect::{CensusWalk, Reflect};
use super::pawn_count::SLOTS_PER_FRAME;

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

/// How often a count begins anew before it is done in one go.
const RESTARTS: u32 = 3;

/// A count under way: why, the collections and level changes at its start, how often it began anew,
/// and its cost so far (ms: all of it, its longest frame's).
struct Counting {
    reason: &'static str,
    at: (u64, u64),
    again: u32,
    walk: CensusWalk,
    ms: f64,
    part_ms: f64,
}

pub struct ObjectWatch {
    reflect: Reflect,
    trigger: Trigger,
    counting: Option<Counting>,
    /// The last count, for `live.json`.
    pub last: Option<Value>,
}

impl ObjectWatch {
    pub fn new(m: &mut Machine) -> Option<ObjectWatch> {
        Reflect::new(m).map(|reflect| ObjectWatch { reflect, trigger: Trigger::default(), counting: None, last: None })
    }

    /// Call once a second: starts a count when one is due.
    pub fn tick(&mut self, m: &mut Machine, now: Instant) {
        let slots = self.reflect.object_count(m);
        if slots == 0 {
            return;
        }
        let gcs = crate::staticbatch::collections(m);
        if let Some(reason) = self.trigger.poll(slots, crate::interactions::stats().0, gcs, crate::interactions::collections_at_change(), now) {
            self.start(reason, (gcs, crate::interactions::stats().0));
        }
    }

    fn start(&mut self, reason: &'static str, at: (u64, u64)) {
        self.reflect.forget();
        self.counting = Some(Counting { reason, at, again: 0, walk: CensusWalk::default(), ms: 0.0, part_ms: 0.0 });
    }

    /// Call every frame: one frame's part of the count under way; the `objects` event at its end.
    pub fn step(&mut self, m: &mut Machine, frame: u64) -> Option<Value> {
        let at = (crate::staticbatch::collections(m), crate::interactions::stats().0);
        self.part(m, frame, at, SLOTS_PER_FRAME)
    }

    /// `at`: the collections and the level changes so far.
    fn part(&mut self, m: &mut Machine, frame: u64, at: (u64, u64), slots: u32) -> Option<Value> {
        // Objects went and their slots were filled anew, or another level is loading: what was
        // counted is not there any more.
        if let Some((reason, again)) = self.counting.as_ref().filter(|c| c.at != at).map(|c| (c.reason, c.again)) {
            self.start(reason, at);
            self.counting.as_mut()?.again = again + 1;
        }
        let mut now = self.counting.take()?;
        let started = Instant::now();
        // Not for ever: a count that has to begin anew so often is done in one go.
        let slots = if now.again >= RESTARTS { u32::MAX } else { slots };
        let done = self.reflect.census_step(m, &mut now.walk, slots);
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        now.ms += ms;
        now.part_ms = now.part_ms.max(ms);
        if !done {
            self.counting = Some(now);
            return None;
        }
        let Counting { reason, walk, ms, part_ms, .. } = now;
        let heap_mb = win_api::guest_memory(m).heap_bytes as f64 / 1_048_576.0;
        let c = walk.finish(TOP);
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
            "scan_ms": ms,
            "scan_part_ms": part_ms,
        });
        self.last = Some(ev.clone());
        Some(ev)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devenv::guest_reflect::world::{self, World};

    #[test]
    fn a_count_is_spread_over_frames_and_starts_again_after_a_collection() {
        let mut w = World::new();
        let actor = w.actor_class;
        for k in 0..20 {
            w.object(&format!("A{k}"), actor);
        }
        let ge = w.get_entry;
        let reflect = Reflect::probe_at(&mut w.m, world::OBJECTS, ge).unwrap();
        let slots = reflect.object_count(&w.m);
        let mut o = ObjectWatch { reflect, trigger: Trigger::default(), counting: None, last: None };
        assert!(o.part(&mut w.m, 1, (0, 0), 10).is_none(), "none was started");
        o.start("periodic", (0, 0));
        let mut frames = 1;
        while o.part(&mut w.m, frames, (0, 0), 10).is_none() {
            frames += 1;
        }
        let parts = u64::from(slots.div_ceil(10));
        assert_eq!(frames, parts);
        let ev = o.last.clone().unwrap();
        assert_eq!((&ev["slots"], &ev["frame"], &ev["reason"]), (&json!(slots), &json!(frames), &json!("periodic")));
        assert!(ev["scan_ms"].as_f64() >= ev["scan_part_ms"].as_f64());
        assert!(o.part(&mut w.m, 1, (0, 0), 10).is_none(), "over");
        // A collection takes an object that was counted already, or another level loads: the count
        // begins anew, so it lacks that one and takes as many frames again.
        let table = w.m.mem().read_u32(world::OBJECTS).unwrap();
        for (k, at) in [(0, (1, 0)), (1, (1, 1))] {
            o.start("periodic", if k == 0 { (0, 0) } else { (1, 0) });
            assert!(o.part(&mut w.m, 1, if k == 0 { (0, 0) } else { (1, 0) }, 10).is_none());
            w.set(table + 4 * k, 0);
            let again = (2..=2 * parts + 2).find_map(|f| o.part(&mut w.m, f, at, 10)).expect("never done");
            assert_eq!(again["frame"], json!(parts + 1));
            assert_eq!(again["objects"].as_u64(), ev["objects"].as_u64().map(|n| n - u64::from(k) - 1));
        }
        // One collection after another: the fourth time all is counted in that frame.
        o.start("periodic", (0, 0));
        let done = (1..20).find(|&n| o.part(&mut w.m, n, (n, 0), 10).is_some());
        assert_eq!(done, Some(3));
    }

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
