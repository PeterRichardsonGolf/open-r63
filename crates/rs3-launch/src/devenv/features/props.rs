//! Script properties reaching a value, for the feature log: the listed properties of the objects
//! the shared scan found ([`PawnCount::found`]), read each frame. Read-only.
//!
//! Limits: an object is known only from the scan after it appears, so one that lives less than one
//! scan interval can be missed, and a value it reaches before that counts only for a feature with
//! `at_first_sight`.
//!
//! [`PawnCount::found`]: crate::devenv::pawn_count::PawnCount::found

use std::collections::HashMap;

use x86_jit::Machine;

use super::{Feature, Signal};
use crate::devenv::guest_reflect::{MAX_TEXT, Prop, PropKind, Reflect, layout};

/// A feature that wants a goal.
#[derive(Debug)]
struct Wanted {
    /// Its index in the list.
    feature: usize,
    /// The other properties that must hold, all of them.
    when: Vec<(String, String)>,
    /// A value already there at the first read counts.
    at_first_sight: bool,
}

/// A property and the value to reach, shared by the features that differ only in the rest.
#[derive(Debug)]
struct Goal {
    /// Its class, as an index into [`PropWatch::classes`].
    class: usize,
    prop: String,
    value: String,
    features: Vec<Wanted>,
    /// Said once that a found class lacks one of its properties.
    warned: bool,
}

/// A goal on one object.
#[derive(Debug)]
struct Read {
    goal: usize,
    prop: Prop,
    /// The last raw value, and whether it was the goal's; None before the first read.
    last: Option<(u32, bool)>,
}

#[derive(Debug)]
struct Target {
    /// The class number, the object and its class, as found.
    at: (usize, u32, u32),
    /// The name indexes of the object and its class at the last read, None while it is gone. An
    /// object with others is a new one in the same memory.
    names: Option<(u32, u32)>,
    reads: Vec<Read>,
}

/// Watches the [`Signal::Prop`] features of a list.
#[derive(Debug, Default)]
pub struct PropWatch {
    classes: Vec<String>,
    goals: Vec<Goal>,
    /// The last `found`, to see when a scan changed it.
    found: Vec<(usize, u32, u32)>,
    targets: Vec<Target>,
    /// (goal, class) to the class's name index and the goal's property there.
    props: HashMap<(usize, u32), (u32, Option<Prop>)>,
    warnings: Vec<String>,
}

impl PropWatch {
    pub fn new(list: &[Feature]) -> PropWatch {
        let mut w = PropWatch::default();
        for (i, f) in list.iter().enumerate() {
            let Signal::Prop {
                class,
                prop,
                value,
                when,
                at_first_sight,
            } = &f.signal
            else {
                continue;
            };
            let known = w.classes.iter().position(|c| c.eq_ignore_ascii_case(class));
            let class = known.unwrap_or_else(|| {
                w.classes.push(class.clone());
                w.classes.len() - 1
            });
            let feature = Wanted {
                feature: i,
                when: when.clone(),
                at_first_sight: *at_first_sight,
            };
            let same = |g: &&mut Goal| {
                g.class == class && g.prop.eq_ignore_ascii_case(prop) && g.value == *value
            };
            match w.goals.iter_mut().find(same) {
                Some(g) => g.features.push(feature),
                None => w.goals.push(Goal {
                    class,
                    prop: prop.clone(),
                    value: value.clone(),
                    features: vec![feature],
                    warned: false,
                }),
            }
        }
        w
    }

    /// The classes to have the shared scan find. `found`'s class numbers index them; `step`
    /// ignores numbers past them, so a caller can append classes of its own.
    pub fn classes(&self) -> &[String] {
        &self.classes
    }

    /// The features used since the last call, as indexes into the list, one per use: an object's
    /// property came to its value, and at that moment the feature's `when` held. The first read of
    /// an object is a use only with `at_first_sight`. Values compare as the reader's text,
    /// ignoring case.
    ///
    /// Call it every frame. While nothing changes it only compares raw values.
    pub fn step(
        &mut self,
        r: &Reflect,
        m: &mut Machine,
        found: &[(usize, u32, u32)],
    ) -> Vec<usize> {
        if self.found != found {
            self.take_over(found);
        }
        let mut used = Vec::new();
        let mut targets = std::mem::take(&mut self.targets);
        for t in &mut targets {
            let (_, obj, class) = t.at;
            // The memory may be freed or hold something else since the scan, or since last time.
            let names = if r.is_alive(m, obj, class) {
                name_index(m, obj).zip(name_index(m, class))
            } else {
                None
            };
            let Some((_, class_name)) = names else {
                t.names = None;
                continue;
            };
            if t.names != names {
                t.reads = self.resolve(r, m, t.at, class_name);
                t.names = names;
            }
            for read in &mut t.reads {
                let Some(raw) = raw(m, obj, &read.prop) else {
                    continue;
                };
                if read.last.is_some_and(|(before, _)| before == raw) {
                    continue;
                }
                let goal = &self.goals[read.goal];
                let there = is_text(r, m, obj, &read.prop, &goal.value);
                if there && read.last.is_none_or(|(_, was)| !was) {
                    for w in &goal.features {
                        let new = read.last.is_some() || w.at_first_sight;
                        let mut holds = w.when.iter().map(|(prop, value)| {
                            r.find_property(m, class, prop)
                                .is_some_and(|p| is_text(r, m, obj, &p, value))
                        });
                        if new && holds.all(|h| h) {
                            used.push(w.feature);
                        }
                    }
                }
                read.last = Some((raw, there));
            }
        }
        self.targets = targets;
        used
    }

    /// Listed properties (a `when`'s too) that a found class does not have, so that they can
    /// never be seen: one text for each property and value listed, the first time it shows.
    pub fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }

    /// Takes a new scan's objects; those known already keep what was read of them.
    fn take_over(&mut self, found: &[(usize, u32, u32)]) {
        let mut old: HashMap<_, _> = self.targets.drain(..).map(|t| (t.at, t)).collect();
        self.targets = found
            .iter()
            .filter(|at| at.0 < self.classes.len())
            .map(|&at| {
                old.remove(&at).unwrap_or(Target {
                    at,
                    names: None,
                    reads: Vec::new(),
                })
            })
            .collect();
        self.found.clear();
        self.found.extend_from_slice(found);
    }

    /// The goals on a new object, each property looked up once per class.
    fn resolve(
        &mut self,
        r: &Reflect,
        m: &mut Machine,
        (number, _, class): (usize, u32, u32),
        class_name: u32,
    ) -> Vec<Read> {
        let mut reads = Vec::new();
        for (goal, g) in self.goals.iter_mut().enumerate() {
            if g.class != number {
                continue;
            }
            let prop = match self.props.get(&(goal, class)) {
                Some(&(name, prop)) if name == class_name => prop,
                _ => {
                    let prop = r.find_property(m, class, &g.prop);
                    self.props.insert((goal, class), (class_name, prop));
                    if !g.warned {
                        let whens = g.features.iter().flat_map(|w| &w.when);
                        let mut missing: Vec<&str> = whens
                            .map(|(name, _)| name.as_str())
                            .filter(|name| r.find_property(m, class, name).is_none())
                            .collect();
                        if prop.is_none() {
                            missing.insert(0, &g.prop);
                        }
                        missing.dedup();
                        if !missing.is_empty() {
                            g.warned = true;
                            let class = &self.classes[number];
                            let missing = missing.join(", ");
                            self.warnings
                                .push(format!("class {class} has no readable property {missing}"));
                        }
                    }
                    prop
                }
            };
            reads.extend(prop.map(|prop| Read {
                goal,
                prop,
                last: None,
            }));
        }
        reads
    }
}

fn name_index(m: &Machine, obj: u32) -> Option<u32> {
    m.mem().read_u32(obj.checked_add(layout::OBJ_NAME)?).ok()
}

fn is_text(r: &Reflect, m: &mut Machine, obj: u32, p: &Prop, value: &str) -> bool {
    r.read(m, obj, p)
        .is_some_and(|t| t.eq_ignore_ascii_case(value))
}

/// The value of `p` in `obj` as a number that changes when the value does: its own bits, and for
/// a string a hash of its text (which can change in place).
fn raw(m: &Machine, obj: u32, p: &Prop) -> Option<u32> {
    let at = obj.checked_add(p.offset)?;
    let mem = m.mem();
    match p.kind {
        PropKind::Bool => Some(mem.read_u32(at).ok()? & p.bitmask),
        PropKind::Byte => Some(mem.read_u8(at).ok()?.into()),
        PropKind::Int | PropKind::Float | PropKind::Name | PropKind::Object => {
            mem.read_u32(at).ok()
        }
        PropKind::Str => {
            let data = mem.read_u32(at).ok()?;
            let len = mem.read_u32(at.checked_add(4)?).ok()?;
            let mut hash = 0x811c_9dc5u32;
            if data != 0 {
                for i in 0..len.min(MAX_TEXT) {
                    let unit = mem.read_u16(data.checked_add(2 * i)?).ok()?;
                    if unit == 0 {
                        break;
                    }
                    hash = (hash ^ u32::from(unit)).wrapping_mul(0x0100_0193);
                }
            }
            Some(hash)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devenv::guest_reflect::world::{self, World};

    const DONE: u32 = 0x40;
    const NOTED: u32 = 0x44;
    const KIND: u32 = 0x48;

    fn feature(prop: &str, value: &str, when: Option<(&str, &str)>) -> Feature {
        Feature {
            id: "x".into(),
            label: "X".into(),
            signal: Signal::Prop {
                class: "CEPoint".into(),
                prop: prop.into(),
                value: value.into(),
                when: when
                    .into_iter()
                    .map(|(p, v)| (p.into(), v.into()))
                    .collect(),
                at_first_sight: false,
            },
        }
    }

    /// An actor class with a bool, another bool in the same word, an int and a string, one
    /// object of it, and the watch of `list`.
    struct Scene {
        w: World,
        r: Reflect,
        class: u32,
        obj: u32,
        watch: PropWatch,
    }

    impl Scene {
        fn new(list: &[Feature]) -> Scene {
            let mut w = World::new();
            let (b, actor) = (w.bool_prop, w.actor_class);
            let int = w.class("IntProperty", 0);
            let text = w.class("StrProperty", 0);
            let class = w.class("CEPoint", actor);
            w.prop(class, "Done", b, DONE, 4);
            w.prop(class, "Lost", b, DONE, 8);
            w.prop(class, "Required", b, DONE, 16);
            w.prop(class, "Noted", int, NOTED, 0);
            w.prop(class, "Kind", text, KIND, 0);
            let obj = w.object("CEPoint0", class);
            let ge = w.get_entry;
            let r = Reflect::probe_at(&mut w.m, world::OBJECTS, ge).unwrap();
            let watch = PropWatch::new(list);
            Scene {
                w,
                r,
                class,
                obj,
                watch,
            }
        }

        fn step(&mut self, found: &[(usize, u32, u32)]) -> Vec<usize> {
            self.watch.step(&self.r, &mut self.w.m, found)
        }

        /// Sets the word `Done` is in and steps with the one object.
        fn done(&mut self, word: u32) -> Vec<usize> {
            self.w.set(self.obj + DONE, word);
            self.step(&[(0, self.obj, self.class)])
        }
    }

    const NONE: [usize; 0] = [];

    #[test]
    fn a_property_reaching_its_value_is_seen_once() {
        let mut s = Scene::new(&[feature("Done", "True", None)]);
        assert_eq!(s.watch.classes(), ["CEPoint"]);
        assert_eq!(s.done(0), NONE);
        assert_eq!(s.done(8), NONE, "another bool of the word");
        assert_eq!(s.done(4), [0]);
        assert_eq!(s.done(4), NONE);
        assert_eq!(s.done(12), NONE);
        assert_eq!(s.done(0), NONE);
        assert_eq!(s.done(4), [0], "reached again");
    }

    #[test]
    fn a_value_already_set_at_first_sight_is_not_a_use() {
        let mut s = Scene::new(&[feature("Done", "True", None)]);
        assert_eq!(s.done(4), NONE);
        assert_eq!(s.done(4), NONE);
    }

    #[test]
    fn a_new_scan_keeps_what_was_read() {
        let mut s = Scene::new(&[feature("Done", "True", None)]);
        s.done(0);
        let (obj, class) = (s.obj, s.class);
        let other = s.w.object("CEPoint1", class);
        s.w.set(obj + DONE, 4);
        // Another class number (not ours) and a new object come with the same step.
        assert_eq!(
            s.step(&[(1, other, class), (0, other, class), (0, obj, class)]),
            [0]
        );
    }

    #[test]
    fn a_freed_object_is_dropped() {
        for flag in [layout::RF_DESTROYED, layout::RF_UNREACHABLE] {
            let mut s = Scene::new(&[feature("Done", "True", None)]);
            s.done(0);
            s.w.set(s.obj + layout::OBJ_FLAGS, flag);
            assert_eq!(s.done(4), NONE);
            // Its memory holds a new object with the value set: the first read of that one.
            s.w.set(s.obj + layout::OBJ_FLAGS, 0);
            assert_eq!(s.done(4), NONE);
            s.done(0);
            assert_eq!(s.done(4), [0]);
        }
        // `Actor.bDeleteMe`.
        let mut s = Scene::new(&[feature("Done", "True", None)]);
        s.done(0);
        s.w.set(s.obj + 0x58, 2);
        assert_eq!(s.done(4), NONE);
    }

    #[test]
    fn a_reused_address_is_another_object() {
        let mut s = Scene::new(&[feature("Done", "True", None)]);
        s.done(0);
        // The same class under another name, seen only after the change.
        let name = s.w.name("CEPoint7");
        s.w.set(s.obj + layout::OBJ_NAME, name);
        assert_eq!(s.done(4), NONE);
        // Another class, whose word happens to have the bit.
        s.done(0);
        let other = s.w.actor_class;
        s.w.set(s.obj + layout::OBJ_CLASS, other);
        assert_eq!(s.done(4), NONE);
    }

    #[test]
    fn a_bad_pointer_is_no_use_and_no_fault() {
        let mut s = Scene::new(&[feature("Done", "True", None)]);
        let class = s.class;
        for bad in [0, 4, s.obj + 4, 0xF000_0000, u32::MAX] {
            assert_eq!(s.step(&[(0, bad, class), (0, bad, bad)]), NONE, "{bad:#x}");
        }
        // The string of `when` points nowhere.
        let mut s = Scene::new(&[feature("Done", "True", Some(("Kind", "intel")))]);
        s.w.set(s.obj + KIND, 0xF000_0000);
        s.w.set(s.obj + KIND + 4, 6);
        s.done(0);
        assert_eq!(s.done(4), NONE);
    }

    #[test]
    fn a_property_the_class_lacks_is_told_once() {
        let good = feature("Done", "True", None);
        let lost = feature("Dnoe", "True", None);
        let typo = feature("Lost", "True", Some(("Kidn", "device")));
        let mut s = Scene::new(&[good, lost, typo]);
        assert_eq!(s.watch.take_warnings(), Vec::<String>::new());
        s.done(0);
        let told = s.watch.take_warnings();
        assert_eq!(told.len(), 2, "{told:?}");
        assert!(told[0].contains("CEPoint") && told[0].contains("Dnoe"));
        assert!(told[1].contains("Kidn") && !told[1].contains("Lost"));
        // Another object, and one of a subclass.
        let class = s.class;
        let sub = s.w.class("CEPointB", class);
        let (a, b) = (s.w.object("CEPoint1", class), s.w.object("CEPointB0", sub));
        s.step(&[(0, a, class), (0, b, sub)]);
        assert_eq!(s.watch.take_warnings(), Vec::<String>::new());
    }

    #[test]
    fn when_filters_the_object() {
        let intel = feature("Done", "True", Some(("Kind", "intel")));
        let device = feature("Done", "True", Some(("Kind", "device")));
        let noted = feature("Done", "True", Some(("Noted", "3")));
        let typo = feature("Done", "True", Some(("Kidn", "device")));
        let mut s = Scene::new(&[intel, device, noted, typo]);
        assert_eq!(s.watch.classes().len(), 1);
        // Still empty when the object is first seen.
        s.done(0);
        let kind = s.obj + KIND;
        s.w.set_str(kind, "device");
        assert_eq!(s.done(4), [1]);
        s.done(0);
        s.w.set(s.obj + NOTED, 3);
        s.w.set_str(kind, "camera");
        assert_eq!(s.done(4), [2]);
    }

    /// The built-in list's mission point features.
    fn objectives() -> Vec<Feature> {
        let (mut list, errors) = super::super::load(std::path::Path::new("/none"), "ce-2.6");
        assert_eq!(errors, Vec::<String>::new());
        list.retain(|f| f.id.starts_with("objective-"));
        list
    }

    /// The ids of what [`Scene::done`] returned.
    fn ids(list: &[Feature], used: Vec<usize>) -> Vec<&str> {
        used.iter().map(|&i| list[i].id.as_str()).collect()
    }

    #[test]
    fn a_required_point_marks_only_its_own_kind() {
        let list = objectives();
        let mut s = Scene::new(&list);
        let kind = s.obj + KIND;
        s.w.set_str(kind, "intel");
        assert_eq!(s.done(16), NONE);
        assert_eq!(ids(&list, s.done(16 | 4)), ["objective-intel"]);
        s.w.set_str(kind, "trigger");
        s.done(0);
        assert_eq!(s.done(4), NONE, "a scripted event");
        s.done(16);
        assert_eq!(ids(&list, s.done(16 | 4)), ["objective-trigger"]);
    }

    #[test]
    fn a_point_done_before_the_scan_found_it_counts() {
        let list = objectives();
        let mut s = Scene::new(&list);
        s.w.set_str(s.obj + KIND, "pickup");
        assert_eq!(ids(&list, s.done(4)), ["objective-pickup"]);
        assert_eq!(s.done(4), NONE, "once");
    }

    #[test]
    fn numbers_and_strings_compare_as_text() {
        let mut s = Scene::new(&[
            feature("Noted", "-2", None),
            feature("Kind", "site", None),
            feature("Gone", "1", None),
        ]);
        s.done(0);
        s.w.set(s.obj + NOTED, -2i32 as u32);
        assert_eq!(s.done(0), [0]);
        let kind = s.obj + KIND;
        s.w.set_str(kind, "sits");
        assert_eq!(s.done(0), NONE);
        // The text changes in place: same memory, same length.
        let data = s.w.m.mem().read_u32(kind).unwrap();
        s.w.m
            .mem_mut()
            .write_u16(data + 6, u16::from(b'e'))
            .unwrap();
        assert_eq!(s.done(0), [1]);
    }
}
