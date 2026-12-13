//! A mod's write to a parent class's default that its subclasses never see.
//!
//! Twi's Tango AI (a Community Edition mod) sets `R6Terrorist.default.ControllerClass` to its own
//! AI class from an actor that OpenRVS spawns once the mission is up. A class's defaults are its
//! own copy, taken from its parent when the class loads, and the terrorist pawns
//! (`R6TerroristPawn`, `R6TParamilitary01`, the mission's `R6MP1TMilitant*`) were loaded at boot,
//! before the actor ran: they keep `R6TerroristAI`, so the terrorists are never given Tango's
//! controller (measured with `RS3_WATCH=Default__R6Terrorist.ControllerClass`, `docs/re/tango-load.md`).
//! The mod's author meant every terrorist that does not choose its own controller.
//!
//! This copies the new value into each loaded subclass whose default is a value the parent has
//! held (the one before the first write, and each value a write since put there), except the
//! classes on the keep list. Equality with the parent's old value does not prove a subclass merely
//! inherited it (one may have been given that controller on purpose, and the memory cannot say),
//! so the rule is: every subclass that had the parent's old value follows, unless it is on the
//! keep list. A subclass whose value is anything else (its own controller) is never touched.
//! The keep list is the `RS3_TANGO_KEEP` environment variable (class names, comma separated) and
//! the lines of a layer's `rs3-tango-keep.txt`; a class named there keeps the stock controller.
//! It runs only for profiles that ship Tango (see [`crate::tango`]), and only for
//! `R6Terrorist.ControllerClass`. `RS3_TANGO_PROPAGATE=0` turns it off (to compare with what the
//! game itself does).
//!
//! The steady-state look (two guest reads) is taken at most [`CHECK_EVERY`] apart, and the pass
//! over the loaded classes is repeated on a schedule that backs off from a second to
//! [`RESCAN_MAX`] (a class can load without the object count changing, when it reuses a freed
//! slot), and sooner, at most once a second, when the count changed.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use x86_jit::Machine;

use crate::devenv::guest_reflect::{Prop, PropKind, Reflect, layout};

const RETRY: Duration = Duration::from_secs(1);
/// The steady-state check (the parent's default and the object count) runs at most this often:
/// 10 Hz is far inside the gap between the mod's write and the first terrorist spawn.
pub const CHECK_EVERY: Duration = Duration::from_millis(100);
/// The longest wait between two passes over the loaded subclasses once nothing has changed.
pub const RESCAN_MAX: Duration = Duration::from_secs(30);

/// The base class object, where the property sits in the defaults and the value before any write.
struct Base {
    class: u32,
    class_class: u32,
    name_index: u32,
    off: u32,
    baseline: u32,
}

/// The file at a layer's root that lists classes to keep (one per line).
pub const KEEP_FILE: &str = "rs3-tango-keep.txt";

/// The names (lower case) of the subclasses that keep the stock controller: `RS3_TANGO_KEEP`, and
/// the lines (`//` comments allowed) of each layer's `rs3-tango-keep.txt`.
pub fn keep_list(env: Option<&str>, layer_files: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut add = |n: &str| {
        let n = n.trim().to_ascii_lowercase();
        if !n.is_empty() && !out.contains(&n) {
            out.push(n);
        }
    };
    env.into_iter().flat_map(|e| e.split(',')).for_each(&mut add);
    for f in layer_files {
        f.lines().map(|l| l.split("//").next().unwrap_or("")).for_each(&mut add);
    }
    out
}

pub struct DefaultPropagation {
    class: String,
    prop: String,
    reader: Option<Reflect>,
    base: Option<Base>,
    last_try: Option<Instant>,
    /// The object count and written value at the last pass over the subclasses.
    scanned: Option<(u32, u32)>,
    last_scan: Option<Instant>,
    /// The wait before the next pass when nothing changed (doubles up to [`RESCAN_MAX`]).
    interval: Duration,
    last_check: Option<Instant>,
    /// The values the parent's default has held: the baseline, then each value written since.
    held: Vec<u32>,
    keep: Vec<String>,
    /// Keep-list classes already reported.
    kept_seen: Vec<String>,
    off: bool,
}

impl DefaultPropagation {
    pub fn new(class: &str, prop: &str) -> Self {
        DefaultPropagation {
            class: class.into(),
            prop: prop.into(),
            reader: None,
            base: None,
            last_try: None,
            scanned: None,
            last_scan: None,
            interval: RETRY,
            last_check: None,
            held: Vec::new(),
            keep: Vec::new(),
            kept_seen: Vec::new(),
            off: false,
        }
    }

    /// The subclasses (by name, any case) that keep the stock controller.
    pub fn with_keep(mut self, keep: Vec<String>) -> Self {
        self.keep = keep;
        self
    }

    /// Over an already-made reader (tests on synthetic memory).
    pub fn with_reflect(class: &str, prop: &str, r: Reflect) -> Self {
        DefaultPropagation { reader: Some(r), ..Self::new(class, prop) }
    }

    /// Looks at the parent's default (two reads) at most every [`CHECK_EVERY`]; passes over the
    /// loaded subclasses when it changed, when classes were loaded, and on the back-off schedule.
    /// Returns events as (kind, fields).
    pub fn frame(&mut self, m: &mut Machine, frame: u64, now: Instant) -> Vec<(&'static str, Value)> {
        let mut events = Vec::new();
        if self.off {
            return events;
        }
        if self.base.is_some() && self.last_check.is_some_and(|t| now.saturating_duration_since(t) < CHECK_EVERY) {
            return events;
        }
        self.last_check = Some(now);
        if self.base.is_none() || self.reader.is_none() {
            if self.last_try.is_some_and(|t| now.saturating_duration_since(t) < RETRY) {
                return events;
            }
            self.last_try = Some(now);
            if self.reader.is_none() {
                match Reflect::probe(m) {
                    Ok(r) => self.reader = Some(r),
                    Err(crate::devenv::guest_reflect::NotReady::Later) => return events,
                    Err(crate::devenv::guest_reflect::NotReady::Mismatch(why)) => {
                        self.off = true;
                        events.push(("warn", json!({"frame": frame, "what": "class_default_fix", "error": why})));
                        return events;
                    }
                }
            }
            let r = self.reader.as_ref().unwrap();
            self.base = find_base(r, m, &self.class, &self.prop);
            let Some(b) = self.base.as_ref() else { return events };
            self.held = vec![b.baseline];
        }
        let (Some(r), Some(b)) = (self.reader.as_ref(), self.base.as_ref()) else { return events };
        // The class object is still the one found (a freed one would read as garbage).
        if m.mem().read_u32(b.class.wrapping_add(layout::OBJ_NAME)).ok() != Some(b.name_index)
            || !r.is_alive(m, b.class, b.class_class)
        {
            self.base = None;
            self.scanned = None;
            self.held.clear();
            return events;
        }
        let Some(defaults) = r.class_defaults(m, b.class) else { return events };
        let Ok(cur) = m.mem().read_u32(defaults.wrapping_add(b.off)) else { return events };
        if cur == 0 || cur == b.baseline {
            return events;
        }
        let count = r.object_count(m);
        // A new value at once. The same value again: when the count changed (classes loaded), at
        // most once a second; and on the back-off schedule whatever the count says.
        let new_value = !matches!(self.scanned, Some((_, v)) if v == cur);
        if !new_value {
            let since = self.last_scan.map_or(Duration::MAX, |t| now.saturating_duration_since(t));
            let counted = self.scanned.is_some_and(|(n, _)| n != count) && since >= RETRY;
            if !counted && since < self.interval {
                return events;
            }
        }
        self.interval = if new_value { RETRY } else { (self.interval * 2).min(RESCAN_MAX) };
        self.scanned = Some((count, cur));
        self.last_scan = Some(now);
        let to = r.object_name(m, cur).unwrap_or_else(|| format!("{cur:#x}"));
        let mut subs = Vec::new();
        let mut kept: Vec<String> = Vec::new();
        for (_, c) in r.classes_derived_from(m, &[self.class.as_str()]) {
            if c == b.class {
                continue;
            }
            let Some(d) = r.class_defaults(m, c) else { continue };
            let Some(v) = m.mem().read_u32(d.wrapping_add(b.off)).ok() else { continue };
            if v == cur || !self.held.contains(&v) {
                continue;
            }
            let name = r.object_name(m, c).unwrap_or_else(|| format!("{c:#x}"));
            if self.keep.iter().any(|k| k.eq_ignore_ascii_case(&name)) {
                if !self.kept_seen.contains(&name) {
                    self.kept_seen.push(name.clone());
                    kept.push(name);
                }
                continue;
            }
            subs.push((d, name, v));
        }
        if !self.held.contains(&cur) {
            self.held.push(cur);
        }
        if !kept.is_empty() {
            events.push(("class_default_kept", json!({"frame": frame, "classes": kept, "prop": self.prop, "why": "on the keep list"})));
        }
        for (d, name, v) in subs {
            if m.mem_mut().write_u32(d.wrapping_add(b.off), cur).is_ok() {
                let from = r.object_name(m, v).unwrap_or_else(|| format!("{v:#x}"));
                events.push((
                    "class_default",
                    json!({"frame": frame, "class": name, "prop": self.prop, "from": from, "to": to,
                           "why": format!("{}.default.{} was written; this subclass had a value the parent held before", self.class, self.prop)}),
                ));
            }
        }
        events
    }
}

fn find_base(r: &Reflect, m: &mut Machine, class: &str, prop: &str) -> Option<Base> {
    let (_, obj) = r
        .classes_derived_from(m, &[class])
        .into_iter()
        .find(|&(_, c)| r.object_name(m, c).is_some_and(|n| n.eq_ignore_ascii_case(class)))?;
    let Prop { offset, kind, .. } = r.find_property(m, obj, prop)?;
    if kind != PropKind::Object {
        return None;
    }
    let defaults = r.class_defaults(m, obj)?;
    let baseline = m.mem().read_u32(defaults.wrapping_add(offset)).ok().filter(|&v| v != 0)?;
    Some(Base {
        class: obj,
        class_class: m.mem().read_u32(obj.wrapping_add(layout::OBJ_CLASS)).ok()?,
        name_index: m.mem().read_u32(obj.wrapping_add(layout::OBJ_NAME)).ok()?,
        off: offset,
        baseline,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devenv::guest_reflect::world::{self, OBJECTS, World};

    /// `Derived` plays R6Terrorist (its `Target` object property plays `ControllerClass`).
    fn setup() -> (World, DefaultPropagation, [u32; 3]) {
        let mut w = World::new();
        let r = Reflect::probe_at(&mut w.m, OBJECTS, w.get_entry).unwrap();
        let leaf1 = w.class("Leaf1", w.derived);
        let leaf2 = w.class("Leaf2", w.derived);
        let class_class = w.m.mem().read_u32(w.derived + layout::OBJ_CLASS).unwrap();
        w.set(leaf1 + layout::OBJ_CLASS, class_class);
        w.set(leaf2 + layout::OBJ_CLASS, class_class);
        let (old, own) = (w.a, w.b);
        let mut d = [0; 3];
        for (i, c) in [w.derived, leaf1, leaf2].into_iter().enumerate() {
            d[i] = w.give_defaults(c, 0x80);
            w.set(d[i] + 0x48, if c == leaf2 { own } else { old });
        }
        let _ = old;
        (w, DefaultPropagation::with_reflect("Derived", "Target", r), d)
    }

    const STEP: Duration = CHECK_EVERY;

    /// A leaf class of `Derived` whose default is `value`.
    fn leaf(w: &mut World, name: &str, value: u32) -> (u32, u32) {
        let c = w.class(name, w.derived);
        let class_class = w.m.mem().read_u32(w.derived + layout::OBJ_CLASS).unwrap();
        w.set(c + layout::OBJ_CLASS, class_class);
        let d = w.give_defaults(c, 0x80);
        w.set(d + 0x48, value);
        (c, d)
    }

    #[test]
    fn a_write_to_the_parents_default_reaches_subclasses_that_still_had_the_old_value() {
        let (mut w, mut fix, d) = setup();
        let (old, own, new) = (w.a, w.b, w.actor);
        let t = Instant::now();
        assert!(fix.frame(&mut w.m, 1, t).is_empty(), "nothing written yet");
        w.set(d[0] + 0x48, new);
        let ev = fix.frame(&mut w.m, 2, t + STEP);
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert_eq!(ev[0].0, "class_default");
        assert_eq!(ev[0].1["class"], "Leaf1");
        assert_eq!(w.m.mem().read_u32(d[1] + 0x48).unwrap(), new, "the subclass follows");
        assert_eq!(w.m.mem().read_u32(d[2] + 0x48).unwrap(), own, "one with its own value keeps it");
        assert_ne!(old, new);
        assert!(fix.frame(&mut w.m, 3, t + STEP * 2).is_empty(), "once");
    }

    #[test]
    fn a_class_loaded_later_with_the_old_value_is_caught_on_the_next_pass() {
        let (mut w, mut fix, d) = setup();
        let (old, new) = (w.a, w.actor);
        let t = Instant::now();
        assert!(fix.frame(&mut w.m, 0, t).is_empty());
        w.set(d[0] + 0x48, new);
        assert_eq!(fix.frame(&mut w.m, 1, t + STEP).len(), 1);
        let (_, d3) = leaf(&mut w, "Leaf3", old);
        assert!(fix.frame(&mut w.m, 2, t + STEP * 2).is_empty(), "within the second, not yet");
        let ev = fix.frame(&mut w.m, 3, t + STEP + RETRY);
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert_eq!(w.m.mem().read_u32(d3 + 0x48).unwrap(), new);
    }

    #[test]
    fn a_class_that_reuses_a_freed_slot_is_caught_though_the_object_count_is_the_same() {
        let (mut w, mut fix, d) = setup();
        let (old, new) = (w.a, w.actor);
        // Leaf3's slot is empty (freed) when the first pass runs: the table has the same length later.
        let (c3, d3) = leaf(&mut w, "Leaf3", old);
        let table = w.m.mem().read_u32(world::OBJECTS).unwrap();
        let slot = table + 4 * w.m.mem().read_u32(c3 + layout::OBJ_INDEX).unwrap();
        w.set(slot, 0);
        let t = Instant::now();
        assert!(fix.frame(&mut w.m, 0, t).is_empty());
        w.set(d[0] + 0x48, new);
        let first = fix.frame(&mut w.m, 1, t + STEP);
        assert_eq!(first.len(), 1, "{first:?}");
        // The slot is taken again by a class with the old value; the count did not change.
        w.set(slot, c3);
        let mut at = t + STEP;
        let mut caught = false;
        for _ in 0..8 {
            at += RETRY;
            if !fix.frame(&mut w.m, 2, at).is_empty() {
                caught = true;
                break;
            }
        }
        assert!(caught, "no pass found the class in the reused slot");
        assert_eq!(w.m.mem().read_u32(d3 + 0x48).unwrap(), new);
    }

    #[test]
    fn the_idle_rescans_back_off_to_the_cap() {
        let (mut w, mut fix, d) = setup();
        let t = Instant::now();
        fix.frame(&mut w.m, 0, t);
        w.set(d[0] + 0x48, w.actor);
        fix.frame(&mut w.m, 1, t + STEP);
        // After enough quiet passes the wait is the cap: a pass is not due a second after the last.
        let mut at = t + STEP;
        for _ in 0..8 {
            at += RESCAN_MAX;
            fix.frame(&mut w.m, 2, at);
        }
        assert_eq!(fix.interval, RESCAN_MAX);
    }

    #[test]
    fn a_second_change_of_the_parent_reaches_the_subclasses_the_first_one_changed() {
        let (mut w, mut fix, d) = setup();
        let (own, y, z) = (w.b, w.actor, w.actor_class);
        let t = Instant::now();
        fix.frame(&mut w.m, 0, t);
        w.set(d[0] + 0x48, y);
        assert_eq!(fix.frame(&mut w.m, 1, t + STEP).len(), 1);
        w.set(d[0] + 0x48, z);
        let ev = fix.frame(&mut w.m, 2, t + STEP * 2);
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert_eq!(ev[0].1["class"], "Leaf1");
        assert_eq!(w.m.mem().read_u32(d[1] + 0x48).unwrap(), z, "followed both writes");
        assert_eq!(w.m.mem().read_u32(d[2] + 0x48).unwrap(), own, "its own value still stands");
    }

    #[test]
    fn a_subclass_on_the_keep_list_keeps_the_stock_controller_and_is_reported_once() {
        let (mut w, fix, d) = setup();
        let mut fix = fix.with_keep(keep_list(Some(" leaf1 "), &[]));
        let (old, new) = (w.a, w.actor);
        let t = Instant::now();
        fix.frame(&mut w.m, 0, t);
        w.set(d[0] + 0x48, new);
        let ev = fix.frame(&mut w.m, 1, t + STEP);
        assert_eq!(w.m.mem().read_u32(d[1] + 0x48).unwrap(), old, "pinned on purpose: not touched");
        assert!(ev.iter().all(|(k, _)| *k != "class_default"), "{ev:?}");
        let kept: Vec<_> = ev.iter().filter(|(k, _)| *k == "class_default_kept").collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].1["classes"], json!(["Leaf1"]));
        let again = fix.frame(&mut w.m, 2, t + STEP + RETRY);
        assert!(again.is_empty(), "{again:?}");
    }

    #[test]
    fn the_keep_list_reads_the_environment_and_layer_files() {
        let l = keep_list(Some("A, b ,,A"), &["c // why\n\n// all comment\nD\n".into()]);
        assert_eq!(l, ["a", "b", "c", "d"]);
        assert!(keep_list(None, &[]).is_empty());
    }

    #[test]
    fn the_steady_state_look_is_rate_limited_but_a_write_is_seen_within_the_interval() {
        let (mut w, mut fix, d) = setup();
        let new = w.actor;
        let t = Instant::now();
        fix.frame(&mut w.m, 0, t);
        w.set(d[0] + 0x48, new);
        assert!(fix.frame(&mut w.m, 1, t + Duration::from_millis(10)).is_empty(), "too soon after the last look");
        assert_eq!(w.m.mem().read_u32(d[1] + 0x48).unwrap(), w.a, "not looked at yet");
        let ev = fix.frame(&mut w.m, 2, t + CHECK_EVERY);
        assert_eq!(ev.len(), 1, "{ev:?}");
    }
}
