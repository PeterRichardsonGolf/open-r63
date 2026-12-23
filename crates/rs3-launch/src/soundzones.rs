//! The sound zone at a world position, for the room-aware echo (`eax_rooms`): which of the map's
//! sound zones (`ZoneInfo.m_SoundZone`) a sound and the listener are in.
//!
//! Read-only: the host walks the level's own BSP nodes in guest memory, as `UModel::PointRegion`
//! does (`docs/re/eax-sound-dll.md`), without running any game code. The level is read from the
//! engine at every lookup and must be a live object, so a lookup in a load or the menus gives
//! "unknown", never a stale answer. The answers `dsound` keeps are of one level: it finds them
//! again when [`SoundZones::level_id`] changes.

use x86_jit::Machine;

use crate::devenv::guest_reflect::{PropKind, Reflect, layout};

/// Field offsets in the 1.60 `Engine.dll` objects (`docs/re/eax-sound-dll.md`).
mod at {
    /// `ULevel`: its actor list (`TArray`; actor 0 is the `LevelInfo`) and its BSP model.
    pub const LEVEL_ACTORS: u32 = 0x30;
    pub const LEVEL_MODEL: u32 = 0x90;
    /// `UModel`: the BSP nodes (`TArray`), the number of zones, and the zones.
    pub const MODEL_NODES: u32 = 0x5c;
    pub const MODEL_NUM_ZONES: u32 = 0x11c;
    pub const MODEL_ZONES: u32 = 0x120;
    /// A zone's size in the model; its `ZoneInfo` is the first field.
    pub const ZONE_SIZE: u32 = 72;
    /// A node's size; the plane is at 0, the children (behind, in front) and their zone numbers.
    pub const NODE_SIZE: u32 = 0x90;
    pub const NODE_CHILDREN: u32 = 0x38;
    pub const NODE_ZONES: u32 = 0x6c;
}

/// `UModel` holds at most this many zones (the zone masks are 64 bits).
const MAX_ZONES: u32 = 64;

/// The most nodes a walk goes down. A real map's tree is far shallower; this ends a walk through
/// bad data whatever node count that data gives.
const MAX_DEPTH: u32 = 4096;

/// The most classes from an actor's own up to `Object`.
const MAX_SUPERS: u32 = 64;

/// The class objects of `ULevel` and `UModel` in `Engine.dll`.
const LEVEL_CLASS: &str = "?PrivateStaticClass@ULevel@@0VUClass@@A";
const MODEL_CLASS: &str = "?PrivateStaticClass@UModel@@0VUClass@@A";
const ZONE_CLASS: &str = "?PrivateStaticClass@AZoneInfo@@0VUClass@@A";

/// The sound DLL gives DirectSound positions in metres, 100 units each, with Y and Z turned round
/// (measured, `docs/re/eax-sound-dll.md`): the world position of one.
pub fn world(ds: [f32; 3]) -> [f32; 3] {
    [ds[0] * UNITS, -ds[1] * UNITS, -ds[2] * UNITS]
}

/// Game units to a DirectSound one.
const UNITS: f32 = 100.0;

/// How far a playing sound moves before its zone is looked up again, in game units.
const STEP: f32 = 50.0;

/// Room-aware echo: `dsound` asks the running level for the sound zone of the listener and of each
/// playing 3D sound. `engine` is the engine object. `Err`: why it stays off.
pub fn install(m: &mut Machine, engine: u32) -> Result<(), String> {
    let zones = std::rc::Rc::new(SoundZones::new(m, engine)?);
    let level = zones.clone();
    let find =
        move |m: &Machine, ds: [f32; 3]| zones.at(m, world(ds)).map(|z| u32::from(z.sound_zone));
    let level_id = move |m: &Machine| level.level_id(m);
    dsound::set_room_finder(m, STEP / UNITS, Box::new(level_id), Box::new(find));
    Ok(())
}

/// The zone at a point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Zone {
    /// Its number in the level's model (1 and up; 0 is no zone).
    pub number: u8,
    /// Its `ZoneInfo`, or the level's `LevelInfo` when the zone has none of its own.
    pub actor: u32,
    /// The actor's `m_SoundZone`: zones with the same one sound like one place.
    pub sound_zone: u8,
}

/// The zone reader.
pub struct SoundZones {
    r: Reflect,
    /// Where the engine keeps its level (`GameEngine.GLevel`).
    glevel: u32,
    level_class: u32,
    model_class: u32,
    zone_class: u32,
    /// The offset of `ZoneInfo.m_SoundZone`.
    sound_zone: u32,
}

impl SoundZones {
    /// The reader over the engine object `engine`. `Err` says why there is none (not 1.60 build
    /// 412's DLLs, or script data that does not look as expected).
    pub fn new(m: &mut Machine, engine: u32) -> Result<SoundZones, String> {
        let r = Reflect::probe(m).map_err(|e| format!("{e:?}"))?;
        let dll = m
            .module_handle(Some("engine.dll"))
            .ok_or("Engine.dll is not loaded")?;
        if !crate::hle::identity::image_is_412(m, dll, "Engine.dll") {
            return Err("Engine.dll is not 1.60 build 412".into());
        }
        let class = |name: &str| {
            m.get_proc_address(dll, name)
                .ok_or_else(|| format!("{name} not found"))
        };
        let (level, model, zone) = (class(LEVEL_CLASS)?, class(MODEL_CLASS)?, class(ZONE_CLASS)?);
        Self::with(m, r, engine, level, model, zone)
    }

    fn with(
        m: &mut Machine,
        r: Reflect,
        engine: u32,
        level_class: u32,
        model_class: u32,
        zone_class: u32,
    ) -> Result<SoundZones, String> {
        let class = r.class_of(m, engine).ok_or("the engine has no class")?;
        let mut offset = |class, name, kind| {
            r.find_property(m, class, name)
                .filter(|p| p.kind == kind)
                .map(|p| p.offset)
                .ok_or_else(|| format!("no property {name}"))
        };
        let glevel = engine + offset(class, "GLevel", PropKind::Object)?;
        let sound_zone = offset(zone_class, "m_SoundZone", PropKind::Byte)?;
        Ok(SoundZones {
            r,
            glevel,
            level_class,
            model_class,
            zone_class,
            sound_zone,
        })
    }

    /// The running level and its model, if both are live.
    fn level(&self, m: &Machine) -> Option<(u32, u32)> {
        let read = |a: u32| m.mem().read_u32(a).ok().filter(|&o| o != 0);
        let level = read(self.glevel)?;
        if !self.r.is_live(m, level, self.level_class) {
            return None;
        }
        let model = read(level.checked_add(at::LEVEL_MODEL)?)?;
        self.r
            .is_live(m, model, self.model_class)
            .then_some((level, model))
    }

    /// The level's first actor, its `LevelInfo`. `None` while it has no actors: the list's memory is
    /// not the level's then.
    fn level_info(m: &Machine, level: u32) -> Option<u32> {
        let actors = level.checked_add(at::LEVEL_ACTORS)?;
        let num = m.mem().read_u32(actors.checked_add(4)?).ok()?;
        if num.cast_signed() <= 0 {
            return None;
        }
        m.mem().read_u32(m.mem().read_u32(actors).ok()?).ok()
    }

    /// Identifies the running level for the answers of [`at`](Self::at); `None` without a live
    /// one. Not the addresses alone: a new level can be allocated where the old one was. It takes
    /// in what the answers are made from as well (the BSP's place, its number of nodes and zones,
    /// its first plane) and the map's name, and the game's count of level changes. Two levels
    /// that agree in all of these are the same map loaded again, whose zones are the same.
    pub fn level_id(&self, m: &Machine) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let read = |a: u32, by: u32| m.mem().read_u32(a.checked_add(by)?).ok();
        let (level, model) = self.level(m)?;
        let nodes = read(model, at::MODEL_NODES)?;
        let mut h = std::hash::DefaultHasher::new();
        (level, model, nodes, crate::interactions::stats().0).hash(&mut h);
        read(model, at::MODEL_NODES + 4).hash(&mut h);
        read(model, at::MODEL_NUM_ZONES).hash(&mut h);
        Self::level_info(m, level).hash(&mut h);
        read(read(level, layout::OBJ_OUTER)?, layout::OBJ_NAME).hash(&mut h);
        for k in 0..4 {
            read(nodes, 4 * k).hash(&mut h);
        }
        Some(h.finish())
    }

    /// `class` is `ZoneInfo` or derives from it.
    fn is_zone(&self, m: &Machine, mut class: u32) -> bool {
        for _ in 0..MAX_SUPERS {
            if class == self.zone_class {
                return true;
            }
            match m.mem().read_u32(class.wrapping_add(layout::FIELD_SUPER)) {
                Ok(sup) if sup != 0 => class = sup,
                _ => return false,
            }
        }
        false
    }

    /// The zone at the world position `p` in the running level. `None` without a level, or where
    /// the map has no zone (inside a wall, outside the world).
    pub fn at(&self, m: &Machine, p: [f32; 3]) -> Option<Zone> {
        let (level, model) = self.level(m)?;
        let read = |by: u32| m.mem().read_u32(model.checked_add(by)?).ok();
        let zones = read(at::MODEL_NUM_ZONES)?;
        let number = zone_number(
            m,
            read(at::MODEL_NODES)?,
            read(at::MODEL_NODES + 4)?,
            p,
        )?;
        if number == 0 || u32::from(number) >= zones.min(MAX_ZONES) {
            return None;
        }
        let own = read(at::MODEL_ZONES + at::ZONE_SIZE * u32::from(number))?;
        let actor = if own != 0 {
            own
        } else {
            Self::level_info(m, level)?
        };
        let class = self.r.class_of(m, actor)?;
        if !self.is_zone(m, class) || !self.r.is_live(m, actor, class) {
            return None;
        }
        let sound_zone = m.mem().read_u8(actor.checked_add(self.sound_zone)?).ok()?;
        Some(Zone {
            number,
            actor,
            sound_zone,
        })
    }
}

/// The zone number of the leaf the point `p` falls in: down from node 0, in front of each plane
/// (or on it) or behind it, to the last side that has no node. `None` for an empty or bad tree.
fn zone_number(m: &Machine, nodes: u32, count: u32, p: [f32; 3]) -> Option<u8> {
    let mut i = 0;
    // A path never visits a node twice: more steps than nodes is a loop in bad data.
    for _ in 0..count.min(MAX_DEPTH) {
        if i >= count {
            return None;
        }
        let node = nodes.checked_add(i.checked_mul(at::NODE_SIZE)?)?;
        let f = |k: u32| {
            m.mem()
                .read_f32(node.checked_add(4 * k)?)
                .ok()
                .map(f64::from)
        };
        let d = f64::from(p[0]) * f(0)? + f64::from(p[1]) * f(1)? + f64::from(p[2]) * f(2)? - f(3)?;
        let side = u32::from(d >= 0.0);
        let next = node.checked_add(at::NODE_CHILDREN + 4 * side)?;
        let next = m.mem().read_u32(next).ok()?;
        if next == u32::MAX {
            return m
                .mem()
                .read_u8(node.checked_add(at::NODE_ZONES + side)?)
                .ok();
        }
        i = next;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devenv::guest_reflect::world::{self, World};

    /// Where the test's `m_SoundZone` sits in a zone actor.
    const SOUND_ZONE: u32 = 0x60;

    struct Scene {
        w: World,
        z: SoundZones,
        engine: u32,
        level: u32,
        model: u32,
        nodes: u32,
        /// The zone actors of zones 1 and 2 (3 has none), and the `LevelInfo`.
        actors: [u32; 2],
        info: u32,
    }

    /// A level cut by x = 100 (in front: zone 1) and, behind that, y = 0 (in front: zone 2,
    /// behind: a node whose sides are zone 3 in front of z = 0 and no zone behind it).
    fn scene() -> Scene {
        let mut w = World::new();
        let class_class = w.m.mem().read_u32(w.base + layout::OBJ_CLASS).unwrap();
        let class = |w: &mut World, name: &str, sup: u32| {
            let c = w.class(name, sup);
            w.set(c + layout::OBJ_CLASS, class_class);
            c
        };
        let engine_class = class(&mut w, "GameEngine", 0);
        let level_class = class(&mut w, "Level", 0);
        let model_class = class(&mut w, "Model", 0);
        let actor_class = w.actor_class;
        let zone_class = class(&mut w, "ZoneInfo", actor_class);
        let info_class = class(&mut w, "LevelInfo", zone_class);
        let (obj_prop, byte_prop) = (w.obj_prop, w.byte_prop);
        w.prop(engine_class, "GLevel", obj_prop, 0x48, 0);
        w.prop(zone_class, "m_SoundZone", byte_prop, SOUND_ZONE, 0);
        let engine = w.object("Engine0", engine_class);
        // The objects are 0x80 bytes in the table: the level and the model need more.
        let big = |w: &mut World, name: &str, class: u32| {
            let o = w.class(name, 0);
            w.set(o + layout::OBJ_CLASS, class);
            o
        };
        let level = big(&mut w, "MyLevel", level_class);
        let model = big(&mut w, "Model0", model_class);
        let info = w.object("LevelInfo0", info_class);
        let actors = [
            w.object("ZoneInfo1", zone_class),
            w.object("ZoneInfo2", zone_class),
        ];
        for (a, z) in [(info, 9), (actors[0], 5), (actors[1], 7)] {
            w.set(a + SOUND_ZONE, z);
        }
        let list = w.give_defaults_scratch(16);
        w.set(list, info);
        w.set(level + at::LEVEL_ACTORS, list);
        w.set(level + at::LEVEL_ACTORS + 4, 1);
        w.set(level + at::LEVEL_MODEL, model);
        w.set(engine + 0x48, level);
        let nodes = w.give_defaults_scratch(3 * at::NODE_SIZE);
        // Plane, children (behind, in front), zone numbers (behind, in front).
        let tree = [
            ([1.0f32, 0.0, 0.0, 100.0], [1, u32::MAX], [0u8, 1]),
            ([0.0, 1.0, 0.0, 0.0], [2, u32::MAX], [0, 2]),
            ([0.0, 0.0, 1.0, 0.0], [u32::MAX, u32::MAX], [0, 3]),
        ];
        for (i, (plane, children, zones)) in tree.into_iter().enumerate() {
            let n = nodes + i as u32 * at::NODE_SIZE;
            for (k, v) in plane.into_iter().enumerate() {
                w.set(n + 4 * k as u32, v.to_bits());
            }
            w.set(n + at::NODE_CHILDREN, children[0]);
            w.set(n + at::NODE_CHILDREN + 4, children[1]);
            w.set(n + at::NODE_ZONES, u32::from(u16::from_le_bytes(zones)));
        }
        w.set(model + at::MODEL_NODES, nodes);
        w.set(model + at::MODEL_NODES + 4, 3);
        w.set(model + at::MODEL_NUM_ZONES, 4);
        for (i, a) in [0, actors[0], actors[1], 0].into_iter().enumerate() {
            w.set(model + at::MODEL_ZONES + at::ZONE_SIZE * i as u32, a);
        }
        let ge = w.get_entry;
        let r = Reflect::probe_at(&mut w.m, world::OBJECTS, ge).unwrap();
        let z =
            SoundZones::with(&mut w.m, r, engine, level_class, model_class, zone_class).unwrap();
        Scene {
            w,
            z,
            engine,
            level,
            model,
            nodes,
            actors,
            info,
        }
    }

    #[test]
    fn a_point_is_in_the_zone_of_its_leaf() {
        let s = scene();
        let zone = |p| s.z.at(&s.w.m, p);
        let one = Some(Zone {
            number: 1,
            actor: s.actors[0],
            sound_zone: 5,
        });
        assert_eq!(zone([200.0, -50.0, -9.0]), one);
        assert_eq!(
            zone([100.0, 0.0, 0.0]),
            one,
            "on the plane counts as in front"
        );
        assert_eq!(
            zone([0.0, 1.0, 0.0]),
            Some(Zone {
                number: 2,
                actor: s.actors[1],
                sound_zone: 7
            })
        );
        assert_eq!(
            zone([0.0, -1.0, 1.0]),
            Some(Zone {
                number: 3,
                actor: s.info,
                sound_zone: 9
            }),
            "no ZoneInfo: the LevelInfo's"
        );
        assert_eq!(zone([0.0, -1.0, -1.0]), None, "zone 0 is no zone");
    }

    #[test]
    fn no_level_or_a_dead_one_is_unknown() {
        let p = [200.0, 0.0, 0.0];
        for dead in [layout::RF_DESTROYED, layout::RF_UNREACHABLE] {
            let mut s = scene();
            assert!(s.z.at(&s.w.m, p).is_some());
            s.w.set(s.level + layout::OBJ_FLAGS, dead);
            assert_eq!(s.z.at(&s.w.m, p), None, "the level is being destroyed");
            s.w.set(s.level + layout::OBJ_FLAGS, 0);
            s.w.set(s.model + layout::OBJ_FLAGS, dead);
            assert_eq!(s.z.at(&s.w.m, p), None, "its model is");
        }
        let mut s = scene();
        s.w.set(s.engine + 0x48, 0);
        assert_eq!(s.z.at(&s.w.m, p), None, "no level");
        s.w.set(s.engine + 0x48, 0x0dea_d000);
        assert_eq!(s.z.at(&s.w.m, p), None, "a stale pointer");
        s.w.set(s.engine + 0x48, s.model);
        assert_eq!(s.z.at(&s.w.m, p), None, "another object in its place");
    }

    /// A level going away has no actors, and its list may still point at memory it gave back.
    #[test]
    fn a_level_without_actors_has_no_level_info() {
        let mut s = scene();
        let (own, info) = ([200.0, 0.0, 0.0], [0.0, -1.0, 1.0]);
        let (num, id) = (s.level + at::LEVEL_ACTORS + 4, s.z.level_id(&s.w.m));
        assert!(id.is_some() && s.z.at(&s.w.m, info).is_some());
        for n in [0, u32::MAX] {
            s.w.set(num, n);
            assert_eq!(s.z.at(&s.w.m, info), None, "{n:#x} actors");
            assert!(s.z.at(&s.w.m, own).is_some(), "a zone with its own actor");
            assert_ne!(s.z.level_id(&s.w.m), id);
        }
        s.w.set(num, 0);
        let empty = s.z.level_id(&s.w.m);
        let list = s.level + at::LEVEL_ACTORS;
        let old = s.w.m.mem().read_u32(list).unwrap();
        s.w.set(list, old + 4);
        assert_eq!(
            s.z.level_id(&s.w.m),
            empty,
            "what the list points at does not count"
        );
    }

    #[test]
    fn a_broken_tree_is_unknown() {
        let mut s = scene();
        let p = [0.0, -1.0, 1.0];
        s.w.set(s.nodes + at::NODE_CHILDREN, 0);
        assert_eq!(s.z.at(&s.w.m, p), None, "a loop ends");
        s.w.set(s.nodes + at::NODE_CHILDREN, 77);
        assert_eq!(s.z.at(&s.w.m, p), None, "a child past the nodes");
        s.w.set(s.model + at::MODEL_NODES + 4, 0);
        assert_eq!(s.z.at(&s.w.m, p), None, "no nodes");
        for nodes in [u32::MAX - 3, u32::MAX - at::NODE_SIZE + 1] {
            assert_eq!(
                zone_number(&s.w.m, nodes, 3, p),
                None,
                "nodes at {nodes:#x}"
            );
        }
    }

    #[test]
    fn a_walk_has_a_limit_of_its_own() {
        let mut s = scene();
        // A chain of nodes, each behind the last, that ends in zone 1.
        let chain = |s: &mut Scene, len: u32| {
            s.w.set(s.model + at::MODEL_NODES + 4, len);
            for i in 0..len {
                let n = s.nodes + i * at::NODE_SIZE;
                let last = i + 1 == len;
                s.w.set(n + at::NODE_CHILDREN, if last { u32::MAX } else { i + 1 });
                s.w.set(n + at::NODE_ZONES, u32::from(last));
            }
        };
        s.nodes = s.w.give_defaults_scratch((MAX_DEPTH + 1) * at::NODE_SIZE);
        s.w.set(s.model + at::MODEL_NODES, s.nodes);
        for i in 0..=MAX_DEPTH {
            s.w.set(s.nodes + i * at::NODE_SIZE, 1.0f32.to_bits());
        }
        let p = [-1.0, 0.0, 0.0];
        chain(&mut s, MAX_DEPTH);
        assert_eq!(s.z.at(&s.w.m, p).map(|z| z.number), Some(1));
        chain(&mut s, MAX_DEPTH + 1);
        assert_eq!(s.z.at(&s.w.m, p), None);
    }

    #[test]
    fn a_zone_actor_that_is_no_zone_info_is_unknown() {
        let mut s = scene();
        let p = [200.0, 0.0, 0.0];
        let class = s.w.actor_class;
        let other = s.w.object("Light0", class);
        s.w.set(s.model + at::MODEL_ZONES + at::ZONE_SIZE, other);
        assert_eq!(s.z.at(&s.w.m, p), None, "a live actor of another class");
        s.w.set(s.model + at::MODEL_ZONES + at::ZONE_SIZE, s.info);
        assert!(s.z.at(&s.w.m, p).is_some(), "a class derived from ZoneInfo");
    }

    #[test]
    fn another_level_at_the_same_address_has_another_id() {
        let mut s = scene();
        let id = |s: &Scene| s.z.level_id(&s.w.m);
        let first = id(&s).expect("a level");
        assert_eq!(id(&s), Some(first), "the same level keeps it");
        // The same objects at the same addresses, with another map's tree in them.
        for (at, v) in [
            (s.model + at::MODEL_NODES + 4, 2),
            (s.model + at::MODEL_NUM_ZONES, 3),
            (s.nodes + 12, 50.0f32.to_bits()),
        ] {
            let old = s.w.m.mem().read_u32(at).unwrap();
            s.w.set(at, v);
            assert!(id(&s).is_some_and(|i| i != first), "{at:#x}");
            s.w.set(at, old);
        }
        assert_eq!(id(&s), Some(first));
        s.w.set(s.level + layout::OBJ_FLAGS, layout::RF_DESTROYED);
        assert_eq!(id(&s), None, "no live level");
    }

    #[test]
    fn a_map_without_zones_is_unknown() {
        let mut s = scene();
        s.w.set(s.model + at::MODEL_NUM_ZONES, 0);
        assert_eq!(s.z.at(&s.w.m, [200.0, 0.0, 0.0]), None);
    }
}
