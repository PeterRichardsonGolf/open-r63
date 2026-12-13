//! Hidden gadget descriptions: weapon attachments (`R6WeaponGadgetDescription` classes) the
//! gear and planning menus must not offer.
//!
//! The gear menu lists every entry of the chosen weapon description's `m_MyGadgets` (a class
//! default, `R6MenuEquipmentDetailControl.FillListBox`), so a description that is not in the
//! list is not offered. The Community Edition's optics catalog (`optics20_d.OpticsCombinedCatalog`)
//! adds its descriptions to those lists from script, to every weapon it patches, and again
//! when it runs again; a class default cannot be left alone once the catalog has run. So this
//! takes the named descriptions out of every weapon description's list, and out of the
//! catalog's own `PrimaryOptics` source list (the list `AddPrimaryOptics` copies from, which
//! would otherwise put them back on the next patch), a few times a second. A weapon patched
//! between two looks shows the description for at most one look.
//!
//! A saved plan or loadout that names a hidden description needs no special handling: the
//! menu finds its gadget with `R6DescriptionManager.GetPrimaryWeaponGadgetDesc`, which returns
//! the `None` gadget when the weapon's list does not hold the name, so the operative shows no
//! attachment until the player picks one.
//!
//! The list of names is the profile's `hidden_gadgets` (`RS3_HIDE_GADGETS`, comma separated,
//! replaces it; empty turns it off). A name is a class name, with or without its package.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use x86_jit::Machine;

use crate::devenv::guest_reflect::{NotReady, Reflect, layout};

/// The wait between two looks at the lists.
pub const CHECK_EVERY: Duration = Duration::from_millis(50);
/// The wait before the loaded classes are listed again when the object count changed.
const RESCAN: Duration = Duration::from_secs(1);
/// The longest wait before the loaded classes are listed again with nothing changed.
const RESCAN_MAX: Duration = Duration::from_secs(10);
/// A list longer than this is not a gadget list (garbage).
const MAX_LIST: u32 = 4096;
/// Weapons named in one event.
const EVENT_WEAPONS: usize = 12;

/// The names to hide: `env` (`RS3_HIDE_GADGETS`) when set, else the profile's. Lower case, no
/// package, no duplicates.
pub fn names(profile: &[String], env: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |n: &str| {
        let n = n.trim().rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        if !n.is_empty() && !out.contains(&n) {
            out.push(n);
        }
    };
    match env {
        Some(e) => e.split(',').for_each(&mut add),
        None => profile.iter().for_each(|n| add(n)),
    }
    out
}

/// A weapon description's gadget list: where it is and which class it is.
struct List {
    class: u32,
    class_class: u32,
    name_index: u32,
    /// The `TArray` in the class defaults.
    at: u32,
}

pub struct GadgetHide {
    hidden: Vec<String>,
    reader: Option<Reflect>,
    /// The hidden descriptions found loaded: (name, class).
    found: Vec<(String, u32)>,
    lists: Vec<List>,
    /// The catalog's `PrimaryOptics` (the `TArray`), when the catalog is loaded.
    source: Option<List>,
    scanned: Option<u32>,
    last_scan: Option<Instant>,
    interval: Duration,
    last_check: Option<Instant>,
    announced: bool,
    off: bool,
    /// Passes made, entries removed in all, and weapons that had one removed (for `live.json`).
    pub passes: u64,
    pub removed: u64,
}

impl GadgetHide {
    pub fn new(hidden: Vec<String>) -> Self {
        GadgetHide {
            hidden: names(&hidden, None),
            reader: None,
            found: Vec::new(),
            lists: Vec::new(),
            source: None,
            scanned: None,
            last_scan: None,
            interval: RESCAN,
            last_check: None,
            announced: false,
            off: false,
            passes: 0,
            removed: 0,
        }
    }

    /// Over an already-made reader (tests on synthetic memory).
    pub fn with_reflect(hidden: Vec<String>, r: Reflect) -> Self {
        GadgetHide { reader: Some(r), ..Self::new(hidden) }
    }

    pub fn is_empty(&self) -> bool {
        self.hidden.is_empty()
    }

    pub fn hidden(&self) -> &[String] {
        &self.hidden
    }

    /// One look, at most every [`CHECK_EVERY`]. Returns events as (kind, fields).
    pub fn frame(&mut self, m: &mut Machine, frame: u64, now: Instant) -> Vec<(&'static str, Value)> {
        let mut events = Vec::new();
        if self.off || self.hidden.is_empty() {
            return events;
        }
        if self.last_check.is_some_and(|t| now.saturating_duration_since(t) < CHECK_EVERY) {
            return events;
        }
        self.last_check = Some(now);
        if self.reader.is_none() {
            match Reflect::probe(m) {
                Ok(r) => self.reader = Some(r),
                Err(NotReady::Later) => return events,
                Err(NotReady::Mismatch(why)) => {
                    self.off = true;
                    events.push(("warn", json!({"frame": frame, "what": "gadget_hide", "error": why})));
                    return events;
                }
            }
        }
        let count = self.reader.as_ref().expect("set above").object_count(m);
        let since = self.last_scan.map_or(Duration::MAX, |t| now.saturating_duration_since(t));
        let counted = self.scanned != Some(count) && since >= RESCAN;
        if self.last_scan.is_none() || counted || since >= self.interval {
            let changed = self.rescan(m, count);
            self.interval = if changed { RESCAN } else { (self.interval * 2).min(RESCAN_MAX) };
            self.scanned = Some(count);
            self.last_scan = Some(now);
        }
        if !self.announced && !self.found.is_empty() {
            self.announced = true;
            let missing: Vec<&String> = self.hidden.iter().filter(|h| !self.found.iter().any(|(n, _)| n == *h)).collect();
            eprintln!("[gadget_hide] hiding {:?}", self.found.iter().map(|(n, _)| n).collect::<Vec<_>>());
            events.push((
                "gadget_hide",
                json!({"frame": frame, "hidden": self.hidden, "loaded": self.found.iter().map(|(n, _)| n).collect::<Vec<_>>(),
                       "not_loaded_yet": missing, "weapon_lists": self.lists.len()}),
            ));
        }
        if self.found.is_empty() {
            return events;
        }
        self.passes += 1;
        let ptrs: Vec<u32> = self.found.iter().map(|(_, c)| *c).collect();
        let mut hits: Vec<(String, Vec<String>)> = Vec::new();
        let mut source_hits = Vec::new();
        for i in 0..self.lists.len() {
            let removed = self.strip(m, i, &ptrs);
            if !removed.is_empty() {
                let r = self.reader.as_ref().expect("set above");
                let weapon = r.object_name(m, self.lists[i].class).unwrap_or_default();
                hits.push((weapon, removed));
            }
        }
        if let Some(src) = self.source.as_ref() {
            let (class, class_class, name_index, at) = (src.class, src.class_class, src.name_index, src.at);
            let probe = List { class, class_class, name_index, at };
            let removed = self.strip_list(m, &probe, &ptrs);
            source_hits.extend(removed);
        }
        let total: usize = hits.iter().map(|(_, g)| g.len()).sum::<usize>() + source_hits.len();
        if total > 0 {
            self.removed += total as u64;
            let shown: Vec<Value> = hits
                .iter()
                .take(EVENT_WEAPONS)
                .map(|(w, g)| json!({"weapon": w, "gadgets": g}))
                .collect();
            events.push((
                "gadget_hidden",
                json!({"frame": frame, "removed": total, "weapons": hits.len(), "first_weapons": shown,
                       "from_catalog_source": source_hits, "hidden": self.hidden}),
            ));
        }
        events
    }

    /// Lists the loaded hidden descriptions, weapon descriptions and the catalog's source list.
    /// True when what was found differs from the last listing.
    fn rescan(&mut self, m: &mut Machine, _count: u32) -> bool {
        let Some(r) = self.reader.as_ref() else { return false };
        let mut found = Vec::new();
        for (_, c) in r.classes_derived_from(m, &["R6WeaponGadgetDescription"]) {
            let Some(name) = r.object_name(m, c) else { continue };
            if self.hidden.iter().any(|h| h.eq_ignore_ascii_case(&name)) && !found.iter().any(|(_, p)| *p == c) {
                found.push((name.to_ascii_lowercase(), c));
            }
        }
        let mut lists = Vec::new();
        let mut offsets: [Option<u32>; 2] = [None, None];
        for (k, c) in r.classes_derived_from(m, &["R6PrimaryWeaponDescription", "R6SecondaryWeaponDescription"]) {
            if offsets[k].is_none() {
                offsets[k] = r.find_array(m, c, "m_MyGadgets");
            }
            let (Some(off), Some(defaults)) = (offsets[k], r.class_defaults(m, c)) else { continue };
            let (Some(class_class), Some(name_index)) = (
                m.mem().read_u32(c.wrapping_add(layout::OBJ_CLASS)).ok(),
                m.mem().read_u32(c.wrapping_add(layout::OBJ_NAME)).ok(),
            ) else {
                continue;
            };
            lists.push(List { class: c, class_class, name_index, at: defaults.wrapping_add(off) });
        }
        let mut source = None;
        if let Some((_, c)) = r.classes_derived_from(m, &["OpticsCombinedCatalog"]).into_iter().next()
            && let (Some(off), Some(defaults)) = (r.find_array(m, c, "PrimaryOptics"), r.class_defaults(m, c))
            && let (Some(class_class), Some(name_index)) = (
                m.mem().read_u32(c.wrapping_add(layout::OBJ_CLASS)).ok(),
                m.mem().read_u32(c.wrapping_add(layout::OBJ_NAME)).ok(),
            )
        {
            source = Some(List { class: c, class_class, name_index, at: defaults.wrapping_add(off) });
        }
        let changed = found != self.found || lists.len() != self.lists.len() || source.is_some() != self.source.is_some();
        self.found = found;
        self.lists = lists;
        self.source = source;
        changed
    }

    fn strip(&self, m: &mut Machine, i: usize, ptrs: &[u32]) -> Vec<String> {
        let l = &self.lists[i];
        let probe = List { class: l.class, class_class: l.class_class, name_index: l.name_index, at: l.at };
        self.strip_list(m, &probe, ptrs)
    }

    /// Takes `ptrs` out of the array at `list.at`, when its class is still the one found. The
    /// names of what was removed.
    fn strip_list(&self, m: &mut Machine, list: &List, ptrs: &[u32]) -> Vec<String> {
        let Some(r) = self.reader.as_ref() else { return Vec::new() };
        // A freed class would read as garbage.
        if m.mem().read_u32(list.class.wrapping_add(layout::OBJ_NAME)).ok() != Some(list.name_index)
            || !r.is_alive(m, list.class, list.class_class)
        {
            return Vec::new();
        }
        let Some(words) = r.read_words(m, list.at, MAX_LIST) else { return Vec::new() };
        if !words.iter().any(|w| ptrs.contains(w)) {
            return Vec::new();
        }
        let Ok(data) = m.mem().read_u32(list.at) else { return Vec::new() };
        let mut names = Vec::new();
        let mut kept = 0u32;
        for w in &words {
            if ptrs.contains(w) {
                names.push(r.object_name(m, *w).unwrap_or_else(|| format!("{w:#x}")));
                continue;
            }
            if m.mem_mut().write_u32(data.wrapping_add(4 * kept), *w).is_err() {
                return Vec::new();
            }
            kept += 1;
        }
        if m.mem_mut().write_u32(list.at.wrapping_add(4), kept).is_err() {
            return Vec::new();
        }
        names
    }

    /// For `live.json`.
    pub fn telemetry(&self) -> Value {
        json!({"hidden": self.hidden, "loaded": self.found.iter().map(|(n, _)| n).collect::<Vec<_>>(),
               "weapon_lists": self.lists.len(), "passes": self.passes, "removed": self.removed})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devenv::guest_reflect::world::{self, OBJECTS, World};

    const OFF: u32 = 0x60;

    struct Scene {
        w: World,
        hide: GadgetHide,
        /// The hidden gadget description, a kept one, and two weapon descriptions' defaults.
        hidden: u32,
        kept: u32,
        none: u32,
        weapons: [(u32, u32); 2],
        catalog: (u32, u32),
    }

    fn put(w: &mut World, defaults: u32, items: &[u32]) {
        let data = w.give_defaults_scratch(0x40);
        for (i, &c) in items.iter().enumerate() {
            w.set(data + 4 * i as u32, c);
        }
        w.set(defaults + OFF, data);
        w.set(defaults + OFF + 4, items.len() as u32);
        w.set(defaults + OFF + 8, items.len() as u32);
    }

    fn list(w: &World, defaults: u32) -> Vec<u32> {
        let data = w.m.mem().read_u32(defaults + OFF).unwrap();
        let n = w.m.mem().read_u32(defaults + OFF + 4).unwrap();
        (0..n).map(|i| w.m.mem().read_u32(data + 4 * i).unwrap()).collect()
    }

    fn scene(hidden: &[&str]) -> Scene {
        let mut w = World::new();
        let r = Reflect::probe_at(&mut w.m, OBJECTS, w.get_entry).unwrap();
        let class_class = w.m.mem().read_u32(w.derived + layout::OBJ_CLASS).unwrap();
        let object = w.m.mem().read_u32(w.base + layout::FIELD_SUPER).unwrap();
        let mk = |w: &mut World, name: &str, sup: u32| {
            let c = w.class(name, sup);
            w.set(c + layout::OBJ_CLASS, class_class);
            c
        };
        let gadget = mk(&mut w, "R6WeaponGadgetDescription", object);
        let hidden_c = mk(&mut w, "LegacyDescHolo", gadget);
        let kept = mk(&mut w, "OpticsEotechDesc", gadget);
        let none = mk(&mut w, "R6DescWeaponGadgetNone", gadget);
        let primary = mk(&mut w, "R6PrimaryWeaponDescription", object);
        let secondary = mk(&mut w, "R6SecondaryWeaponDescription", object);
        let ap = w.array_prop;
        w.prop(primary, "m_MyGadgets", ap, OFF, 0);
        w.prop(secondary, "m_MyGadgets", ap, OFF, 0);
        let mp5 = mk(&mut w, "sdlDescMP5SDlaser", primary);
        let pistol = mk(&mut w, "R6DescPistolUSP", secondary);
        let mut weapons = [(mp5, 0), (pistol, 0)];
        for (c, d) in weapons.iter_mut() {
            *d = w.give_defaults(*c, 0x80);
            put(&mut w, *d, &[none, hidden_c, kept]);
        }
        let catalog_c = mk(&mut w, "OpticsCombinedCatalog", object);
        w.prop(catalog_c, "PrimaryOptics", ap, OFF, 0);
        let cd = w.give_defaults(catalog_c, 0x80);
        put(&mut w, cd, &[kept, hidden_c]);
        let hide = GadgetHide::with_reflect(hidden.iter().map(|s| s.to_string()).collect(), r);
        Scene { w, hide, hidden: hidden_c, kept, none, weapons, catalog: (catalog_c, cd) }
    }

    #[test]
    fn a_hidden_description_leaves_every_weapons_list_and_the_catalogs_source() {
        let mut s = scene(&["legacydescholo"]);
        let t = Instant::now();
        let ev = s.hide.frame(&mut s.w.m, 1, t);
        for (_, d) in s.weapons {
            assert_eq!(list(&s.w, d), [s.none, s.kept], "the rest of the list is as it was, in order");
        }
        assert_eq!(list(&s.w, s.catalog.1), [s.kept], "the source list too");
        let kinds: Vec<_> = ev.iter().map(|e| e.0).collect();
        assert_eq!(kinds, ["gadget_hide", "gadget_hidden"], "{ev:?}");
        assert_eq!(ev[1].1["removed"], 3);
        assert_eq!(ev[1].1["weapons"], 2);
        assert_eq!(ev[1].1["first_weapons"][0]["gadgets"][0], "LegacyDescHolo");
        assert_eq!(s.hide.removed, 3);
    }

    #[test]
    fn a_description_the_catalog_adds_again_is_taken_out_again_and_quiet_passes_say_nothing() {
        let mut s = scene(&["optics20_d.LegacyDescHolo"]);
        let t = Instant::now();
        s.hide.frame(&mut s.w.m, 1, t);
        let quiet = s.hide.frame(&mut s.w.m, 2, t + CHECK_EVERY);
        assert!(quiet.is_empty(), "{quiet:?}");
        let (hidden, d) = (s.hidden, s.weapons[0].1);
        put(&mut s.w, d, &[s.none, s.kept, hidden]);
        let ev = s.hide.frame(&mut s.w.m, 3, t + CHECK_EVERY * 2);
        assert_eq!(list(&s.w, d), [s.none, s.kept]);
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert_eq!(ev[0].0, "gadget_hidden");
    }

    #[test]
    fn nothing_hidden_changes_nothing() {
        let mut s = scene(&[]);
        assert!(s.hide.is_empty());
        let before: Vec<_> = s.weapons.iter().map(|(_, d)| list(&s.w, *d)).collect();
        assert!(s.hide.frame(&mut s.w.m, 1, Instant::now()).is_empty());
        let after: Vec<_> = s.weapons.iter().map(|(_, d)| list(&s.w, *d)).collect();
        assert_eq!(before, after);
    }

    #[test]
    fn a_name_that_is_not_loaded_is_reported_and_touches_nothing() {
        let mut s = scene(&["nosuchdesc"]);
        let ev = s.hide.frame(&mut s.w.m, 1, Instant::now());
        assert!(ev.is_empty(), "no event until a hidden class is loaded: {ev:?}");
        assert_eq!(list(&s.w, s.weapons[0].1).len(), 3);
    }

    #[test]
    fn the_name_list_takes_the_environment_over_the_profile() {
        let profile = vec!["optics20_d.LegacyDescHolo".to_string(), "LegacyDescHoloS".into(), "legacydescholo".into()];
        assert_eq!(names(&profile, None), ["legacydescholo", "legacydescholos"]);
        assert_eq!(names(&profile, Some(" A.b , c ,,")), ["b", "c"]);
        assert!(names(&profile, Some("")).is_empty(), "empty turns it off");
    }

    #[test]
    fn a_list_in_a_freed_class_is_left_alone() {
        let mut s = scene(&["legacydescholo"]);
        let t = Instant::now();
        s.hide.frame(&mut s.w.m, 1, t);
        let (c, d) = s.weapons[0];
        let hidden = s.hidden;
        put(&mut s.w, d, &[s.none, hidden]);
        // The class is destroyed: its name index no longer reads as it did.
        s.w.set(c + layout::OBJ_NAME, 0);
        s.hide.frame(&mut s.w.m, 2, t + CHECK_EVERY);
        assert_eq!(list(&s.w, d), [s.none, hidden], "not written");
        let _ = world::CODE;
    }
}
