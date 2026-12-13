//! The script watcher: named properties of the live objects of named classes, read from the
//! guest each frame (`RS3_WATCH="Class.prop,prop;Class2.prop"`, or `watch <spec>` in the
//! session's `control` file). A change is a `watch` event; `live.json` gets the current values
//! and the overlay shows them. Read-only on the guest.
//!
//! Objects are found by a scan of the object table once a second, and at once when a watched
//! object goes away (a level change: the garbage collector frees the old level's objects and
//! empties their table slots). Each frame's read first checks that the object is still the one
//! found ([`Reflect::is_live`], and the same name), so a freed object is never read as if it
//! were still there.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use x86_jit::Machine;

use super::guest_reflect::{NotReady, Prop, Reflect, layout};

/// How often the object table is scanned for new objects.
const RESCAN: Duration = Duration::from_secs(1);
/// How often a reader that is not ready yet (the game still booting) is tried again.
const RETRY: Duration = Duration::from_secs(1);

/// A parsed watch spec: classes, each with its properties, in the order given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub classes: Vec<(String, Vec<String>)>,
}

impl Spec {
    /// `Class.prop,prop;Class2.prop`. Spaces around names are ignored and a class named twice
    /// gets the properties of both.
    pub fn parse(spec: &str) -> Result<Spec, String> {
        let mut classes: Vec<(String, Vec<String>)> = Vec::new();
        for part in spec.split(';').map(str::trim).filter(|p| !p.is_empty()) {
            let Some((class, props)) = part.split_once('.') else {
                return Err(format!("{part:?}: expected Class.prop[,prop]"));
            };
            let class = class.trim();
            let props: Vec<String> =
                props.split(',').map(str::trim).filter(|p| !p.is_empty()).map(str::to_owned).collect();
            if class.is_empty() || props.is_empty() {
                return Err(format!("{part:?}: expected Class.prop[,prop]"));
            }
            match classes.iter_mut().find(|(c, _)| c.eq_ignore_ascii_case(class)) {
                Some((_, have)) => {
                    for p in props {
                        if !have.iter().any(|h| h.eq_ignore_ascii_case(&p)) {
                            have.push(p);
                        }
                    }
                }
                None => classes.push((class.to_owned(), props)),
            }
        }
        if classes.is_empty() {
            return Err("an empty watch spec".into());
        }
        Ok(Spec { classes })
    }

    /// The number of properties named.
    pub fn props(&self) -> usize {
        self.classes.iter().map(|(_, p)| p.len()).sum()
    }
}

/// One watched object.
struct Target {
    obj: u32,
    class: u32,
    obj_name: String,
    /// The name index it had when found: a new object in the same memory and slot has another.
    name_index: u32,
    class_name: String,
    /// A class's defaults (`Default__X`): `obj` is the class object and the values are read
    /// from its `Defaults` array.
    defaults: bool,
    /// Each spec property of its class: resolved, and its last value read.
    props: Vec<(String, Option<Prop>, Option<String>)>,
}

enum Reader {
    /// Not tried yet, or not ready at the last try.
    Waiting(Option<Instant>),
    Ready(Reflect),
    /// A layout mismatch: the watcher is off for the run.
    Off,
}

/// The watcher.
pub struct Watch {
    spec: Spec,
    reader: Reader,
    targets: Vec<Target>,
    last_scan: Option<Instant>,
    /// A watched object went away: scan at the next frame.
    dirty: bool,
    count: u32,
    /// (class, property) pairs already reported missing.
    missing: HashSet<(String, String)>,
    /// How long the last scan of the object table took.
    scan_ms: f64,
}

impl Watch {
    pub fn new(spec: Spec) -> Watch {
        Watch {
            spec,
            reader: Reader::Waiting(None),
            targets: Vec::new(),
            last_scan: None,
            dirty: true,
            count: 0,
            missing: HashSet::new(),
            scan_ms: 0.0,
        }
    }

    /// A watcher over an already-made reader (tests on synthetic memory).
    pub fn with_reflect(spec: Spec, r: Reflect) -> Watch {
        Watch { reader: Reader::Ready(r), ..Watch::new(spec) }
    }

    /// Replaces the spec (a `watch` line in the `control` file). Values are emitted afresh.
    pub fn set_spec(&mut self, spec: Spec) {
        self.spec = spec;
        self.targets.clear();
        self.missing.clear();
        self.dirty = true;
    }

    pub fn spec(&self) -> &Spec {
        &self.spec
    }

    /// Reads the watched values after a frame; returns the events to log as (kind, fields).
    pub fn frame(&mut self, m: &mut Machine, frame: u64, now: Instant) -> Vec<(&'static str, Value)> {
        let mut events = Vec::new();
        if let Reader::Waiting(last) = self.reader {
            if last.is_some_and(|t| now.saturating_duration_since(t) < RETRY) {
                return events;
            }
            match Reflect::probe(m) {
                Ok(r) => self.reader = Reader::Ready(r),
                Err(NotReady::Later) => {
                    self.reader = Reader::Waiting(Some(now));
                    return events;
                }
                Err(NotReady::Mismatch(why)) => {
                    self.reader = Reader::Off;
                    events.push(("warn", json!({"frame": frame, "what": "watch", "error": why})));
                    return events;
                }
            }
        }
        let Reader::Ready(r) = &self.reader else { return events };
        // Objects that are gone: a last event each, then a scan for what replaced them.
        let mut kept = Vec::with_capacity(self.targets.len());
        for t in self.targets.drain(..) {
            let same_name = m.mem().read_u32(t.obj.wrapping_add(layout::OBJ_NAME)).ok() == Some(t.name_index);
            if same_name && r.is_alive(m, t.obj, t.class) {
                kept.push(t);
            } else {
                self.dirty = true;
                gone(&mut events, frame, &t);
            }
        }
        self.targets = kept;
        let count = r.object_count(m);
        if count < self.count {
            self.dirty = true;
        }
        self.count = count;
        if self.dirty || self.last_scan.is_none_or(|t| now.saturating_duration_since(t) >= RESCAN) {
            self.dirty = false;
            self.last_scan = Some(now);
            let started = Instant::now();
            // Names and classes may have been freed and reused since the last scan.
            r.forget();
            let old = std::mem::take(&mut self.targets);
            self.targets = scan(r, m, &self.spec, frame, old, &mut self.missing, &mut events);
            self.scan_ms = started.elapsed().as_secs_f64() * 1000.0;
        }
        for t in &mut self.targets {
            let base = if t.defaults { r.class_defaults(m, t.obj) } else { Some(t.obj) };
            if base.is_none() && self.missing.insert((t.obj_name.clone(), "(defaults)".into())) {
                let w = |o: u32| m.mem().read_u32(t.obj.wrapping_add(o)).ok();
                events.push((
                    "watch_missing",
                    json!({"frame": frame, "class": t.obj_name, "prop": "(defaults)", "why": "the class's Defaults array is not readable",
                           "properties_size": w(layout::STRUCT_PROPS_SIZE), "data": w(layout::CLASS_DEFAULTS), "count": w(layout::CLASS_DEFAULTS + 4)}),
                ));
            }
            for (name, prop, last) in &mut t.props {
                let Some(p) = prop else { continue };
                let value = base.and_then(|b| r.read(m, b, p));
                if value != *last {
                    events.push((
                        "watch",
                        json!({"frame": frame, "obj": t.obj_name, "class": t.class_name, "prop": name, "value": value}),
                    ));
                    *last = value;
                }
            }
        }
        events
    }

    /// The current values, `obj.prop` to value, for `live.json`.
    pub fn values(&self) -> Value {
        let mut out = serde_json::Map::new();
        for t in &self.targets {
            for (name, prop, last) in &t.props {
                if prop.is_some() {
                    out.insert(format!("{}.{name}", t.obj_name), last.clone().into());
                }
            }
        }
        Value::Object(out)
    }

    /// `live.json`'s `watch`: the values, the objects watched and the last scan's cost.
    pub fn telemetry(&self) -> Value {
        json!({"values": self.values(), "objects": self.targets.len(), "scan_ms": self.scan_ms})
    }

    /// The overlay's lines, at most `max` (one per object).
    pub fn lines(&self, max: usize) -> Vec<String> {
        if max == 0 {
            return Vec::new();
        }
        let mut out: Vec<String> = self
            .targets
            .iter()
            .map(|t| {
                let values: Vec<String> = t
                    .props
                    .iter()
                    .filter(|(_, p, _)| p.is_some())
                    .map(|(n, _, v)| format!("{n}={}", v.as_deref().unwrap_or("?")))
                    .collect();
                format!("{}: {}", t.obj_name, values.join(" "))
            })
            .collect();
        match &self.reader {
            Reader::Off => out.push("watch: off (layout mismatch, see events)".into()),
            Reader::Waiting(_) => out.push("watch: waiting for the game".into()),
            Reader::Ready(_) if out.is_empty() => out.push("watch: no live objects".into()),
            Reader::Ready(_) => {}
        }
        if out.len() > max {
            let more = out.len() - max + 1;
            out.truncate(max - 1);
            out.push(format!("watch: {more} more in live.json"));
        }
        out
    }
}

/// The last event of each value of an object that is gone.
fn gone(events: &mut Vec<(&'static str, Value)>, frame: u64, t: &Target) {
    for (name, prop, _) in &t.props {
        if prop.is_some() {
            events.push((
                "watch",
                json!({"frame": frame, "obj": t.obj_name, "class": t.class_name, "prop": name, "value": null}),
            ));
        }
    }
}

/// `X` of a spec class `Default__X`: the defaults of class X and its subclasses.
fn default_of(class: &str) -> Option<&str> {
    class.get(..9).filter(|p| p.eq_ignore_ascii_case("Default__")).map(|_| &class[9..]).filter(|n| !n.is_empty())
}

/// The live objects of the spec's classes. Objects still there keep their last values (so
/// they are not emitted again); objects no longer found get a last event.
fn scan(
    r: &Reflect,
    m: &mut Machine,
    spec: &Spec,
    frame: u64,
    old: Vec<Target>,
    missing: &mut HashSet<(String, String)>,
    events: &mut Vec<(&'static str, Value)>,
) -> Vec<Target> {
    let names: Vec<&str> = spec
        .classes
        .iter()
        .map(|(c, _)| if default_of(c).is_some() { "" } else { c.as_str() })
        .collect();
    let default_names: Vec<&str> = spec.classes.iter().map(|(c, _)| default_of(c).unwrap_or("")).collect();
    let mut old: HashMap<(u32, u32), Target> = old.into_iter().map(|t| ((t.obj, t.class), t)).collect();
    let mut props_of = HashMap::<u32, (String, Vec<(String, Option<Prop>)>)>::new();
    let mut out: Vec<Target> = Vec::new();
    let mut found: Vec<(usize, u32, u32, bool)> =
        r.objects_of_classes(m, &names).into_iter().map(|(k, o, c)| (k, o, c, false)).collect();
    if default_names.iter().any(|n| !n.is_empty()) {
        found.extend(r.classes_derived_from(m, &default_names).into_iter().filter(|&(k, _)| !default_names[k].is_empty()).map(
            |(k, c)| (k, c, c, true),
        ));
    }
    for (k, obj, class, defaults) in found {
        props_of
            .entry(class)
            .or_insert_with(|| (r.object_name(m, class).unwrap_or_else(|| format!("{class:#x}")), Vec::new()));
        // The properties named for this spec entry, resolved once per class.
        for p in &spec.classes[k].1 {
            if props_of[&class].1.iter().any(|(n, _)| n == p) {
                continue;
            }
            let prop = r.find_property(m, class, p);
            let class_name = props_of[&class].0.clone();
            if prop.is_none() && missing.insert((class_name.clone(), p.clone())) {
                events.push((
                    "watch_missing",
                    json!({"frame": frame, "class": class_name, "prop": p, "why": "no such property of a supported type"}),
                ));
            }
            props_of.get_mut(&class).unwrap().1.push((p.clone(), prop));
        }
        if out.iter().any(|t| t.obj == obj) {
            continue;
        }
        let (class_name, props) = &props_of[&class];
        // A class object's own class is `Class`; its properties are those of the class itself.
        let own_class = if defaults { m.mem().read_u32(obj.wrapping_add(layout::OBJ_CLASS)).unwrap_or(0) } else { class };
        let t = match old.remove(&(obj, own_class)) {
            Some(mut t) => {
                // Keep what was read; add properties a changed spec named.
                for (n, p) in props {
                    if !t.props.iter().any(|(have, _, _)| have == n) {
                        t.props.push((n.clone(), *p, None));
                    }
                }
                t
            }
            None => Target {
                obj,
                class: own_class,
                obj_name: match r.object_name(m, obj) {
                    Some(n) if defaults => format!("Default__{n}"),
                    Some(n) => n,
                    None => format!("{obj:#x}"),
                },
                name_index: m.mem().read_u32(obj.wrapping_add(layout::OBJ_NAME)).unwrap_or(0),
                class_name: class_name.clone(),
                defaults,
                props: props.iter().map(|(n, p)| (n.clone(), *p, None)).collect(),
            },
        };
        out.push(t);
    }
    // An object matched by two spec entries (a class and its super) gets both entries' props.
    for t in &mut out {
        let key = if t.defaults { t.obj } else { t.class };
        if let Some((_, props)) = props_of.get(&key) {
            for (n, p) in props {
                if !t.props.iter().any(|(have, _, _)| have == n) {
                    t.props.push((n.clone(), *p, None));
                }
            }
        }
    }
    for t in old.values() {
        gone(events, frame, t);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::guest_reflect::world;
    use super::*;

    fn watch(w: &mut world::World, spec: &str) -> Watch {
        let ge = w.get_entry;
        let r = Reflect::probe_at(&mut w.m, world::OBJECTS, ge).unwrap();
        Watch::with_reflect(Spec::parse(spec).unwrap(), r)
    }

    #[test]
    fn watch_spec_parses() {
        let s = Spec::parse("OpticsBase.bInZoom,bInPos;R6ModernHandlingActor.Compression").unwrap();
        assert_eq!(s.classes.len(), 2);
        assert_eq!(s.props(), 3);
        assert_eq!(s.classes[0], ("OpticsBase".into(), vec!["bInZoom".into(), "bInPos".into()]));
        assert_eq!(s.classes[1], ("R6ModernHandlingActor".into(), vec!["Compression".into()]));
        let s = Spec::parse(" A.x ; A.y, z ;").unwrap();
        assert_eq!(s.classes, vec![("A".into(), vec!["x".into(), "y".into(), "z".into()])]);
        assert!(Spec::parse("").is_err());
        assert!(Spec::parse("NoProps").is_err());
        assert!(Spec::parse("A.").is_err());
        assert!(Spec::parse(".x").is_err());
    }

    #[test]
    fn watch_emits_only_on_change() {
        let mut w = world::World::new();
        let (a, t) = (w.a, Instant::now());
        let mut watch = watch(&mut w, "Base.iCount,bOn");
        let first = watch.frame(&mut w.m, 1, t);
        assert_eq!(first.len(), 4, "every value once at the start: {first:?}");
        assert!(first.iter().all(|(k, _)| *k == "watch"));
        assert!(watch.frame(&mut w.m, 2, t).is_empty(), "nothing changed");
        w.set(a + 0x2c, 5);
        let ev = watch.frame(&mut w.m, 3, t);
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert_eq!(
            ev[0].1,
            json!({"frame": 3, "obj": "Derived0", "class": "Derived", "prop": "iCount", "value": "5"}),
            "a subclass's object, labelled by its class"
        );
        assert_eq!(watch.values()["Derived0.iCount"], "5");
        assert_eq!(watch.values()["Base0.bOn"], "False");
        assert!(watch.lines(8).iter().any(|l| l.contains("Derived0") && l.contains("iCount=5")), "{:?}", watch.lines(8));
        // Destroyed: one last event per property, with no value, and it is no longer read.
        w.set(a + layout::OBJ_FLAGS, layout::RF_DESTROYED);
        let ev = watch.frame(&mut w.m, 4, t);
        assert_eq!(ev.len(), 2, "{ev:?}");
        assert!(ev.iter().all(|(_, e)| e["obj"] == "Derived0" && e["value"].is_null()));
        assert!(watch.values().get("Derived0.iCount").is_none());
        w.set(a + 0x2c, 6);
        assert!(watch.frame(&mut w.m, 5, t + RESCAN).is_empty(), "the rescan does not find it again");
    }

    /// A class's defaults (`Default__X`, not in the object table) are read from the class's
    /// `Defaults` array: a write to `X.default.prop` shows, and a subclass has its own copy.
    #[test]
    fn class_defaults_are_watched_as_default_objects() {
        let mut w = world::World::new();
        let (base, derived, t) = (w.base, w.derived, Instant::now());
        let (bd, dd) = (w.give_defaults(base, 0x40), w.give_defaults(derived, 0x40));
        w.set(bd + 0x2c, 7);
        w.set(dd + 0x2c, 9);
        let mut watch = watch(&mut w, "Default__Base.iCount");
        let ev = watch.frame(&mut w.m, 1, t);
        let got: Vec<(String, String)> =
            ev.iter().map(|(_, e)| (e["obj"].as_str().unwrap().into(), e["value"].as_str().unwrap().into())).collect();
        assert_eq!(
            got,
            vec![("Default__Base".into(), "7".into()), ("Default__Derived".into(), "9".into())],
            "{ev:?}"
        );
        assert!(watch.frame(&mut w.m, 2, t).is_empty());
        w.set(bd + 0x2c, 11);
        let ev = watch.frame(&mut w.m, 3, t);
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert_eq!(ev[0].1["obj"], "Default__Base");
        assert_eq!(ev[0].1["value"], "11");
        assert_eq!(watch.values()["Default__Derived.iCount"], "9", "the subclass keeps its own copy");
    }

    #[test]
    fn another_object_in_the_same_memory_is_a_new_one() {
        let mut w = world::World::new();
        let (a, t) = (w.a, Instant::now());
        let mut watch = watch(&mut w, "Derived.iCount");
        assert_eq!(watch.frame(&mut w.m, 1, t).len(), 1);
        let n = w.name("Derived7");
        w.set(a + layout::OBJ_NAME, n);
        let ev = watch.frame(&mut w.m, 2, t);
        let seen: Vec<_> = ev.iter().map(|(_, e)| (e["obj"].clone(), e["value"].clone())).collect();
        assert_eq!(seen, vec![(json!("Derived0"), Value::Null), (json!("Derived7"), json!("0"))]);
    }

    #[test]
    fn a_destroyed_actor_reads_as_gone() {
        let mut w = world::World::new();
        let (actor, t) = (w.actor, Instant::now());
        let mut watch = watch(&mut w, "Actor.iHealth");
        assert_eq!(watch.frame(&mut w.m, 1, t).len(), 1);
        // `Destroy` sets `bDeleteMe`; the memory stays until the level cleans up.
        w.set(actor + 0x58, 2);
        let ev = watch.frame(&mut w.m, 2, t);
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert!(ev[0].1["value"].is_null());
        w.set(actor + 0x5c, 9);
        assert!(watch.frame(&mut w.m, 3, t + RESCAN).is_empty(), "the rescan skips it");
        assert!(watch.values().as_object().unwrap().is_empty());
    }

    #[test]
    fn live_json_has_values_and_scan_time() {
        let mut w = world::World::new();
        let mut watch = watch(&mut w, "Base.iCount");
        watch.frame(&mut w.m, 1, Instant::now());
        let t = watch.telemetry();
        assert_eq!(t["values"]["Derived0.iCount"], "0");
        assert_eq!(t["objects"], 2);
        assert!(t["scan_ms"].as_f64().is_some_and(|ms| ms >= 0.0), "{t}");
        assert!(watch.lines(0).is_empty());
        assert_eq!(watch.lines(1).len(), 1, "{:?}", watch.lines(1));
    }

    #[test]
    fn new_objects_are_found_by_the_rescan() {
        let mut w = world::World::new();
        let t = Instant::now();
        let mut watch = watch(&mut w, "Derived.Tag");
        assert_eq!(watch.frame(&mut w.m, 1, t).len(), 1);
        let derived = w.derived;
        w.object("Derived1", derived);
        assert!(watch.frame(&mut w.m, 2, t).is_empty(), "not scanned yet");
        let ev = watch.frame(&mut w.m, 3, t + RESCAN);
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert_eq!(ev[0].1["obj"], "Derived1");
        assert_eq!(ev[0].1["value"], "None");
    }

    #[test]
    fn a_missing_property_is_reported_once() {
        let mut w = world::World::new();
        let t = Instant::now();
        let mut watch = watch(&mut w, "Base.nope,iCount");
        let ev = watch.frame(&mut w.m, 1, t);
        let missing: Vec<_> = ev.iter().filter(|(k, _)| *k == "watch_missing").collect();
        assert_eq!(missing.len(), 2, "once per class that lacks it: {ev:?}");
        assert!(watch.frame(&mut w.m, 2, t + RESCAN).is_empty());
    }
}
