//! The player's weapon and sight, for the feature log: what the controlled pawn holds, read each
//! controller tick, and the uses that show between two reads. Read-only.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Value, json};
use x86_jit::Machine;

use super::{Features, Signal};
use crate::devenv::guest_reflect::{Prop, PropKind, Reflect, default_of, layout};

/// What one tick showed of the player's weapon and sight.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlayerSample {
    pub pawn: u32,
    pub weapon: u32,
    /// The class names are shared with the reader: a sample allocates nothing.
    pub weapon_class: Arc<str>,
    pub rounds: u8,
    /// Which of the weapon's clips is in it.
    pub clip: i32,
    /// The pawn is reloading: set when a reload starts, cleared as it changes the clip.
    pub reloading: bool,
    /// The weapon's selected gadget (0 for none), and its class.
    pub gadget: u32,
    pub sight_class: Option<Arc<str>>,
    pub sight: i32,
    pub aiming: bool,
    /// How often the colour key was tapped on this sight.
    pub colour_taps: i32,
    /// The reticle colour settings ([`PRESETS`] and the EXPS-3's); empty while their object is
    /// not known.
    pub presets: Arc<[i32]>,
}

/// A use of a weapon or sight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Use {
    Fired(String),
    Aimed { class: String, sight: i32 },
    ColourTap(String),
    ColourChanged(String),
}

/// How many samples after a tap a colour change can still be its result. The pack's script changes
/// the colour when it next draws the sight.
const TAP_LASTS: u32 = 8;

/// Turns the samples into uses.
#[derive(Debug, Default)]
pub struct PlayerTracker {
    last: Option<PlayerSample>,
    /// The last colour settings read (kept while their object is away).
    presets: Arc<[i32]>,
    /// The sight whose key was tapped, until its colour changes, and the samples left for that.
    tapped: Option<(u32, u32)>,
}

impl PlayerTracker {
    /// Drops the last read, after a gap in the ticks or one with nothing to read: a new level can
    /// reuse its addresses. The colour settings are kept.
    pub fn forget(&mut self) {
        self.last = None;
        self.tapped = None;
    }

    pub fn step(&mut self, s: PlayerSample) -> Vec<Use> {
        let mut out = Vec::new();
        // The same operator holding the same gun as at the last read.
        let before = self.last.as_ref().filter(|l| {
            (l.pawn, l.weapon) == (s.pawn, s.weapon) && l.weapon_class == s.weapon_class
        });
        // A shot takes rounds from the clip in the weapon. A reload takes the fullest clip, but a
        // light machine gun with under 8 rounds in its belt throws it away, so the count can drop:
        // then the clip changes or, with every other belt empty, the pawn was reloading until
        // now. Not seen: a shot in the same tick as the end of a reload.
        if before.is_some_and(|l| !l.reloading && s.clip == l.clip && s.rounds < l.rounds) {
            out.push(Use::Fired(s.weapon_class.to_string()));
        }
        self.tapped = self
            .tapped
            .filter(|&(gadget, left)| gadget == s.gadget && left > 0)
            .map(|(gadget, left)| (gadget, left - 1));
        if let Some(class) = &s.sight_class {
            let same = before.filter(|l| (l.gadget, &l.sight_class) == (s.gadget, &s.sight_class));
            if s.aiming && !same.is_some_and(|l| l.aiming && l.sight == s.sight) {
                out.push(Use::Aimed {
                    class: class.to_string(),
                    sight: s.sight,
                });
            }
            if same.is_some_and(|l| s.colour_taps > l.colour_taps) {
                out.push(Use::ColourTap(class.to_string()));
                self.tapped = Some((s.gadget, TAP_LASTS));
            }
            let changed = |i: usize| {
                let was = self.presets.get(i);
                was.zip(s.presets.get(i)).is_some_and(|(a, b)| a != b)
            };
            if self.tapped.is_some() && own_preset(class).is_some_and(changed) {
                self.tapped = None;
                out.push(Use::ColourChanged(class.to_string()));
            }
        }
        // Any other change (the gear menu's, the laser's) is no use of the sight in hand, nor of
        // one held later.
        if !s.presets.is_empty() {
            self.presets = s.presets.clone();
        }
        self.last = Some(s);
        out
    }
}

/// The colour setting that the key changes on a sight of `class`, as an index into
/// [`PlayerSample::presets`]: the pack's script knows its sights by their class. A canted dot
/// beside an ACOG is set with the red dots' setting, which is not the ACOG's.
fn own_preset(class: &str) -> Option<usize> {
    const RED_DOTS: [&str; 6] = [
        "OpticsAimpoint",
        "OpticsFastFire",
        "OpticsFastFireGlock",
        "Opticsrmr",
        "OpticsrmrGlock",
        "Opticsrmrglockc",
    ];
    const ACOGS: [&str; 2] = ["OpticsACOG", "OpticsACOGa"];
    const EXPS: [&str; 2] = ["OpticsEotecheb", "OpticsEotechet"];
    let is = |classes: &[&str]| classes.iter().any(|c| c.eq_ignore_ascii_case(class));
    if is(&RED_DOTS) {
        Some(3)
    } else if is(&ACOGS) {
        Some(6)
    } else {
        is(&EXPS).then_some(PRESETS)
    }
}

/// A class's name, and the name index it was read for (a class object freed with its package can
/// be another class at the same address).
#[derive(Debug)]
struct Class<P> {
    name_index: u32,
    name: Arc<str>,
    props: P,
}

/// Properties resolved once per class.
type Cache<P> = HashMap<u32, Class<P>>;

#[derive(Debug, Clone, Copy)]
struct PawnProps {
    weapon: Option<Prop>,
    reloading: Option<Prop>,
}

#[derive(Debug, Clone, Copy)]
struct WeaponProps {
    rounds: Option<Prop>,
    gadget: Option<Prop>,
    clip: Option<Prop>,
}

#[derive(Debug, Clone, Copy)]
struct SightProps {
    sight: Option<Prop>,
    in_pos: Option<Prop>,
    in_zoom: Option<Prop>,
    taps: Option<Prop>,
}

fn find(r: &Reflect, m: &mut Machine, class: u32, name: &str, kind: PropKind) -> Option<Prop> {
    r.find_property(m, class, name).filter(|p| p.kind == kind)
}

/// The cached entry of `obj`'s class, made by `resolve` on first sight. None for anything that is
/// not a live object: a pointer can outlive what it named.
fn class_of<'a, P>(
    cache: &'a mut Cache<P>,
    r: &Reflect,
    m: &mut Machine,
    obj: u32,
    resolve: impl FnOnce(&mut Machine, u32) -> P,
) -> Option<&'a Class<P>> {
    let class = r.class_of(m, obj)?;
    if !r.is_alive(m, obj, class) {
        return None;
    }
    let name_index = m
        .mem()
        .read_u32(class.checked_add(layout::OBJ_NAME)?)
        .ok()?;
    if cache.get(&class).is_none_or(|c| c.name_index != name_index) {
        let name = r.name(m, name_index)?.into();
        let props = resolve(m, class);
        cache.insert(
            class,
            Class {
                name_index,
                name,
                props,
            },
        );
    }
    cache.get(&class)
}

fn int(m: &Machine, obj: u32, p: Option<Prop>) -> Option<i32> {
    Some(m.mem().read_u32(obj.checked_add(p?.offset)?).ok()? as i32)
}

fn set(m: &Machine, obj: u32, p: Option<Prop>) -> bool {
    p.is_some_and(|p| int(m, obj, Some(p)).is_some_and(|v| v as u32 & p.bitmask != 0))
}

/// Reads [`PlayerSample`]s from the guest.
#[derive(Debug, Default)]
pub struct PlayerReader {
    pawns: Cache<PawnProps>,
    weapons: Cache<WeaponProps>,
    sights: Cache<SightProps>,
}

impl PlayerReader {
    /// What `pawn` holds; None without a weapon that counts its rounds. `presets` is left empty
    /// ([`PlayerWatch::step`] fills it).
    pub fn read(&mut self, m: &mut Machine, r: &Reflect, pawn: u32) -> Option<PlayerSample> {
        let held = class_of(&mut self.pawns, r, m, pawn, |m, c| PawnProps {
            weapon: find(r, m, c, "EngineWeapon", PropKind::Object),
            reloading: find(r, m, c, "m_bReloadingWeapon", PropKind::Bool),
        })?;
        let weapon = r.read_ref(m, pawn, &held.props.weapon?)?;
        let reloading = set(m, pawn, held.props.reloading);
        let gun = class_of(&mut self.weapons, r, m, weapon, |m, c| WeaponProps {
            rounds: find(r, m, c, "m_iNbBulletsInWeapon", PropKind::Byte),
            gadget: find(r, m, c, "m_SelectedWeaponGadget", PropKind::Object),
            clip: find(r, m, c, "m_iCurrentClip", PropKind::Int),
        })?;
        let rounds = m
            .mem()
            .read_u8(weapon.checked_add(gun.props.rounds?.offset)?)
            .ok()?;
        let mut s = PlayerSample {
            pawn,
            weapon,
            weapon_class: gun.name.clone(),
            rounds,
            clip: int(m, weapon, gun.props.clip).unwrap_or(0),
            reloading,
            ..PlayerSample::default()
        };
        let Some(gadget) = gun.props.gadget.and_then(|p| r.read_ref(m, weapon, &p)) else {
            return Some(s);
        };
        let resolve = |m: &mut Machine, c| SightProps {
            sight: find(r, m, c, "iCurrentSight", PropKind::Int),
            in_pos: find(r, m, c, "bInPos", PropKind::Bool),
            in_zoom: find(r, m, c, "bInZoom", PropKind::Bool),
            taps: find(r, m, c, "RuntimeColorSerial", PropKind::Int),
        };
        if let Some(sight) = class_of(&mut self.sights, r, m, gadget, resolve) {
            let p = sight.props;
            s.gadget = gadget;
            s.sight_class = Some(sight.name.clone());
            s.sight = int(m, gadget, p.sight).unwrap_or(0);
            // Zoomed, and done moving there.
            s.aiming = set(m, gadget, p.in_pos) && set(m, gadget, p.in_zoom);
            s.colour_taps = int(m, gadget, p.taps).unwrap_or(0);
        }
        Some(s)
    }
}

/// How many elements the settings' `Preset` array has, one per kind of sight.
const PRESETS: usize = 12;

/// Reads the reticle colour settings: the `Preset` array, then `EXPSChoice`.
#[derive(Debug, Default)]
struct ColourReader {
    /// The class object the properties were resolved on and its name index, then the properties.
    class: Option<(u32, u32, Option<Prop>, Option<Prop>)>,
    last: Arc<[i32]>,
}

impl ColourReader {
    /// The settings of `at`, the class object (and its class) found by the last scan; None when
    /// it is no longer that, or when one cannot be read. Builds a new value only when one changed.
    fn read(&mut self, m: &mut Machine, r: &Reflect, at: (u32, u32)) -> Option<Arc<[i32]>> {
        let (class, meta) = at;
        if !r.is_live(m, class, meta) {
            return None;
        }
        let name_index = m
            .mem()
            .read_u32(class.checked_add(layout::OBJ_NAME)?)
            .ok()?;
        if self
            .class
            .is_none_or(|(c, n, ..)| (c, n) != (class, name_index))
        {
            self.class = None;
            if !default_of(COLOURS)?.eq_ignore_ascii_case(&r.name(m, name_index)?) {
                return None;
            }
            let preset = find(r, m, class, "Preset", PropKind::Int);
            let exps = find(r, m, class, "EXPSChoice", PropKind::Int);
            self.class = Some((class, name_index, preset, exps));
        }
        let (_, _, preset, exps) = self.class?;
        let preset = preset?;
        let data = r.class_defaults(m, class)?;
        let size = m
            .mem()
            .read_u32(class.checked_add(layout::STRUCT_PROPS_SIZE)?)
            .ok()?;
        let mut words = [0u8; 4 * PRESETS];
        if preset.offset.checked_add(words.len() as u32)? > size {
            return None;
        }
        m.mem()
            .read_bytes(data.checked_add(preset.offset)?, &mut words)
            .ok()?;
        let mut now = [0i32; PRESETS + 1];
        for (v, w) in now.iter_mut().zip(words.as_chunks::<4>().0) {
            *v = i32::from_le_bytes(*w);
        }
        if let Some(p) = exps {
            if p.offset.checked_add(4)? > size {
                return None;
            }
            now[PRESETS] = int(m, data, Some(p))?;
        }
        if self.last[..] != now {
            self.last = now.into();
        }
        Some(self.last.clone())
    }
}

/// What to have the shared scan find for the reticle colours: the class object of the pack's
/// `ReticleSettings`, which has no instances (its functions are static and change the defaults).
pub const COLOURS: &str = "Default__ReticleSettings";

/// The reader and the tracker, stepped once a tick.
#[derive(Debug, Default)]
pub struct PlayerWatch {
    reader: PlayerReader,
    colours: ColourReader,
    tracker: PlayerTracker,
}

impl PlayerWatch {
    /// As [`PlayerTracker::forget`].
    pub fn forget(&mut self) {
        self.tracker.forget();
    }

    /// The uses since the last tick, for the player's `pawn`. `colours` is the found [`COLOURS`]:
    /// (class object, its class).
    pub fn step(
        &mut self,
        m: &mut Machine,
        r: &Reflect,
        pawn: u32,
        colours: Option<(u32, u32)>,
    ) -> Vec<Use> {
        let Some(mut s) = self.reader.read(m, r, pawn) else {
            self.forget();
            return Vec::new();
        };
        if let Some(presets) = colours.and_then(|at| self.colours.read(m, r, at)) {
            s.presets = presets;
        }
        self.tracker.step(s)
    }
}

/// Records `used` against the listed features; returns the `feature` events' fields.
pub fn record(used: &Use, features: &mut Features, frame: u64, t: f64) -> Vec<Value> {
    let (class, detail) = match used {
        Use::Fired(class) | Use::ColourTap(class) | Use::ColourChanged(class) => {
            (class, json!({"class": class}))
        }
        Use::Aimed { class, sight } => (class, json!({"class": class, "sight": sight})),
    };
    let listed = |classes: &[String]| classes.iter().any(|c| c.eq_ignore_ascii_case(class));
    let ids: Vec<String> = features
        .list()
        .iter()
        .filter(|f| match (&f.signal, used) {
            (Signal::Fired { classes }, Use::Fired(_)) => listed(classes),
            (Signal::Sight { classes, colour }, Use::Aimed { .. }) => !colour && listed(classes),
            (Signal::Sight { classes, colour }, Use::ColourTap(_) | Use::ColourChanged(_)) => {
                *colour && listed(classes)
            }
            _ => false,
        })
        .map(|f| f.id.clone())
        .collect();
    let mut events = Vec::new();
    for id in ids {
        if matches!(used, Use::ColourTap(_)) {
            features.note(&id, frame, t, json!({"class": class, "tap": true}));
        } else {
            events.extend(features.seen(&id, frame, t, detail.clone()));
        }
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devenv::features::Feature;
    use crate::devenv::guest_reflect::world::{self, World};

    fn gun() -> PlayerSample {
        PlayerSample {
            pawn: 1,
            weapon: 2,
            weapon_class: "AKMNormal".into(),
            rounds: 30,
            gadget: 3,
            sight_class: Some("Opticsrmr".into()),
            ..PlayerSample::default()
        }
    }

    /// The uses of the last of `samples`.
    fn last(samples: &[PlayerSample]) -> Vec<Use> {
        let mut t = PlayerTracker::default();
        let mut out = Vec::new();
        for s in samples {
            out = t.step(s.clone());
        }
        out
    }

    fn rounds(n: u8) -> PlayerSample {
        PlayerSample { rounds: n, ..gun() }
    }

    #[test]
    fn a_lost_round_is_a_shot() {
        assert_eq!(
            last(&[rounds(30), rounds(29)]),
            [Use::Fired("AKMNormal".into())]
        );
    }

    #[test]
    fn a_reload_is_not_a_shot() {
        assert_eq!(last(&[rounds(5), rounds(30)]), []);
    }

    #[test]
    fn a_change_to_an_emptier_belt_is_not_a_shot() {
        let other = PlayerSample {
            clip: 1,
            ..rounds(3)
        };
        assert_eq!(last(&[rounds(5), other]), []);
    }

    #[test]
    fn a_belt_thrown_away_in_a_reload_is_not_a_shot() {
        let reloading = |n| PlayerSample {
            reloading: true,
            ..rounds(n)
        };
        // Every other belt is empty: the clip stays and the count drops as the reload ends.
        assert_eq!(last(&[reloading(5), rounds(0)]), []);
        assert_eq!(last(&[rounds(5), reloading(5), rounds(0)]), []);
        // The last shot and the start of the reload in one tick, and a shot after it.
        let shot = [Use::Fired("AKMNormal".into())];
        assert_eq!(last(&[rounds(6), reloading(5)]), shot);
        assert_eq!(last(&[reloading(5), rounds(30), rounds(29)]), shot);
    }

    #[test]
    fn another_weapon_or_operator_is_not_a_shot() {
        assert_eq!(
            last(&[
                rounds(30),
                PlayerSample {
                    weapon: 9,
                    ..rounds(7)
                }
            ]),
            []
        );
        assert_eq!(
            last(&[
                rounds(30),
                PlayerSample {
                    pawn: 9,
                    ..rounds(7)
                }
            ]),
            []
        );
    }

    #[test]
    fn a_sight_counts_only_when_aimed() {
        let hip = gun();
        let up = PlayerSample {
            aiming: true,
            ..gun()
        };
        let aimed = Use::Aimed {
            class: "Opticsrmr".into(),
            sight: 0,
        };
        assert_eq!(last(&[hip.clone(), hip.clone()]), []);
        assert_eq!(last(&[hip.clone(), up.clone()]), vec![aimed.clone()]);
        assert_eq!(last(&[hip.clone(), up.clone(), up.clone()]), []);
        assert_eq!(last(&[up.clone(), hip, up.clone()]), [aimed]);
        let second = PlayerSample {
            sight: 1,
            ..up.clone()
        };
        assert_eq!(
            last(&[up, second]),
            [Use::Aimed {
                class: "Opticsrmr".into(),
                sight: 1
            }]
        );
    }

    /// A sight of `class` with its key tapped `taps` times, and the settings with `changed`
    /// elements set to 9.
    fn sight(class: &str, taps: i32, changed: &[usize]) -> PlayerSample {
        let mut presets = [0; PRESETS + 1];
        changed.iter().for_each(|&i| presets[i] = 9);
        PlayerSample {
            sight_class: Some(class.into()),
            colour_taps: taps,
            presets: presets.into(),
            ..gun()
        }
    }

    #[test]
    fn a_colour_change_follows_a_tap_on_the_sight() {
        let tap = |class: &str| Use::ColourTap(class.into());
        let changed = |class: &str| Use::ColourChanged(class.into());
        let rmr = |taps, set: &[usize]| sight("Opticsrmr", taps, set);
        assert_eq!(last(&[rmr(0, &[]), rmr(1, &[])]), [tap("Opticsrmr")]);
        // The script changes the colour in the same tick or in a later one.
        let both = [tap("Opticsrmr"), changed("Opticsrmr")];
        assert_eq!(last(&[rmr(0, &[]), rmr(1, &[3])]), both);
        let seen = [rmr(0, &[]), rmr(1, &[]), rmr(1, &[3])];
        assert_eq!(last(&seen), [changed("Opticsrmr")]);
        for (class, own) in [("OpticsACOGa", 6), ("OpticsEotecheb", PRESETS)] {
            let seen = [sight(class, 4, &[]), sight(class, 5, &[own])];
            assert_eq!(last(&seen), [tap(class), changed(class)], "{class}");
        }
        // One tap is one change.
        let seen = [
            rmr(0, &[]),
            rmr(1, &[3]),
            PlayerSample {
                presets: [1; PRESETS + 1].into(),
                ..rmr(1, &[])
            },
        ];
        assert_eq!(last(&seen), []);
    }

    #[test]
    fn a_colour_change_without_a_tap_is_none() {
        let rmr = |taps, set: &[usize]| sight("Opticsrmr", taps, set);
        // The gear menu's: with the sight in hand, and with none, which is not kept for later.
        assert_eq!(last(&[rmr(1, &[]), rmr(1, &[3])]), []);
        let none = PlayerSample {
            gadget: 0,
            sight_class: None,
            ..rmr(0, &[3])
        };
        assert_eq!(last(&[rmr(1, &[]), none, rmr(1, &[3])]), []);
        // A tap that changed nothing, and a change of another origin much later.
        let mut seen = vec![rmr(0, &[]), rmr(1, &[])];
        seen.extend(vec![rmr(1, &[]); 100]);
        seen.push(rmr(1, &[3]));
        assert_eq!(last(&seen), []);
        // Tapped on one sight, changed with another one up.
        let other = PlayerSample {
            gadget: 9,
            ..rmr(1, &[3])
        };
        assert_eq!(last(&[rmr(0, &[]), rmr(1, &[]), other]), []);
        // The settings turn up, or come back changed after a time without them.
        let away = PlayerSample {
            presets: [].into(),
            ..rmr(0, &[])
        };
        assert_eq!(last(&[away.clone(), rmr(0, &[3])]), []);
        assert_eq!(last(&[rmr(0, &[]), away, rmr(0, &[3])]), []);
    }

    #[test]
    fn a_colour_change_of_another_kind_of_sight_is_none() {
        // The laser's setting, and a canted dot's on an ACOG.
        for (class, other) in [("Opticsrmr", 11), ("OpticsACOG", 3), ("R6Gadget", 3)] {
            let seen = [sight(class, 0, &[]), sight(class, 1, &[other])];
            assert_eq!(last(&seen), [Use::ColourTap(class.into())], "{class}");
        }
    }

    #[test]
    fn another_sights_counter_is_not_a_tap() {
        let other = PlayerSample {
            weapon: 9,
            ..sight("Opticsrmr", 5, &[])
        };
        assert_eq!(last(&[sight("Opticsrmr", 0, &[]), other]), []);
    }

    #[test]
    fn a_colour_feature_needs_the_colour_to_change() {
        let feature = |id: &str, signal: Signal| Feature {
            id: id.into(),
            label: id.into(),
            signal,
        };
        let classes = || vec!["OpticsRMR".to_string()];
        let mut f = Features::new(vec![
            feature(
                "gun",
                Signal::Fired {
                    classes: vec!["AKMNormal".into()],
                },
            ),
            feature(
                "sight",
                Signal::Sight {
                    classes: classes(),
                    colour: false,
                },
            ),
            feature(
                "colour",
                Signal::Sight {
                    classes: classes(),
                    colour: true,
                },
            ),
        ]);
        let ids = |events: Vec<Value>| -> Vec<String> {
            events
                .iter()
                .map(|e| e["id"].as_str().unwrap().to_string())
                .collect()
        };
        let aimed = Use::Aimed {
            class: "Opticsrmr".into(),
            sight: 0,
        };
        assert_eq!(ids(record(&aimed, &mut f, 1, 0.1)), ["sight"]);
        let tap = Use::ColourTap("Opticsrmr".into());
        assert_eq!(ids(record(&tap, &mut f, 2, 0.2)), Vec::<String>::new());
        let colour = &f.summary()["features"][2];
        assert_eq!(
            (&colour["state"], &colour["count"]),
            (&json!("not_seen"), &json!(0))
        );
        assert_eq!(
            colour["first"]["detail"],
            json!({"class": "Opticsrmr", "tap": true})
        );
        let changed = Use::ColourChanged("Opticsrmr".into());
        assert_eq!(ids(record(&changed, &mut f, 3, 0.3)), ["colour"]);
        record(&tap, &mut f, 4, 0.4);
        assert_eq!(
            f.summary()["features"][2]["first"]["frame"],
            3,
            "a tap does not replace a use"
        );
        assert_eq!(
            ids(record(&Use::Fired("AKMNormal".into()), &mut f, 5, 0.5)),
            ["gun"]
        );
        assert_eq!(f.counts(), (3, 3));
    }

    /// The settings' class object with its defaults: `Preset` at 0x40, `EXPSChoice` at 0x70.
    fn colour_settings(w: &mut World) -> (u32, u32) {
        let int = w.class("IntProperty", 0);
        let meta = w.m.mem().read_u32(w.base + layout::OBJ_CLASS).unwrap();
        let class = w.class("ReticleSettings", 0);
        w.set(class + layout::OBJ_CLASS, meta);
        w.prop(class, "Preset", int, 0x40, 0);
        w.prop(class, "EXPSChoice", int, 0x70, 0);
        (class, w.give_defaults(class, 0x74))
    }

    #[test]
    fn the_colours_are_read_from_the_class_defaults() {
        let mut w = World::new();
        let (class, data) = colour_settings(&mut w);
        for k in 0..12 {
            w.set(data + 0x40 + 4 * k, k);
        }
        w.set(data + 0x70, 6);
        let ge = w.get_entry;
        let r = Reflect::probe_at(&mut w.m, world::OBJECTS, ge).unwrap();
        let found = r.objects_of_classes(&mut w.m, &[COLOURS]);
        assert_eq!(found.len(), 1);
        let at = (found[0].1, found[0].2);
        assert_eq!(at.0, class);
        let mut c = ColourReader::default();
        let first = c.read(&mut w.m, &r, at).unwrap();
        assert_eq!(first[..], [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 6]);
        let again = c.read(&mut w.m, &r, at).unwrap();
        assert!(Arc::ptr_eq(&first, &again), "nothing new is built");
        w.set(data + 0x40 + 4 * 6, 9);
        assert_eq!(c.read(&mut w.m, &r, at).unwrap()[6], 9);
        w.set(data + 0x70, 2);
        assert_eq!(c.read(&mut w.m, &r, at).unwrap()[12], 2);
        // Defaults too short for the last setting or for the array, or not readable.
        w.set(class + layout::STRUCT_PROPS_SIZE, 0x70);
        assert_eq!(c.read(&mut w.m, &r, at), None);
        w.set(class + layout::STRUCT_PROPS_SIZE, 0x60);
        w.set(class + layout::CLASS_DEFAULTS + 4, 0x60);
        assert_eq!(c.read(&mut w.m, &r, at), None);
        w.set(class + layout::STRUCT_PROPS_SIZE, 0x74);
        w.set(class + layout::CLASS_DEFAULTS + 4, 0x74);
        w.set(class + layout::CLASS_DEFAULTS, 0xF000_0000);
        assert_eq!(c.read(&mut w.m, &r, at), None);
        w.set(class + layout::CLASS_DEFAULTS, data);
        assert!(c.read(&mut w.m, &r, at).is_some());
        // The class object went, and another class took its memory.
        let other = w.name("Other");
        w.set(class + layout::OBJ_NAME, other);
        assert_eq!(c.read(&mut w.m, &r, at), None);
        assert_eq!(c.read(&mut w.m, &r, (0xF000_0000, at.1)), None);
    }

    /// A pawn holding a gun with a sight; the gadget's class has all the sight's properties.
    #[test]
    fn the_sample_is_read_from_the_pawn_and_missing_properties_give_nothing() {
        let mut w = World::new();
        let (by, b, o) = (w.byte_prop, w.bool_prop, w.obj_prop);
        let int = w.class("IntProperty", 0);
        let pc = w.class("R6Rainbow", 0);
        w.prop(pc, "EngineWeapon", o, 0x40, 0);
        w.prop(pc, "m_bReloadingWeapon", b, 0x44, 4);
        let gc = w.class("AKMNormal", 0);
        w.prop(gc, "m_iNbBulletsInWeapon", by, 0x40, 0);
        w.prop(gc, "m_SelectedWeaponGadget", o, 0x44, 0);
        w.prop(gc, "m_iCurrentClip", int, 0x48, 0);
        let sc = w.class("Opticsrmr", 0);
        w.prop(sc, "iCurrentSight", int, 0x40, 0);
        w.prop(sc, "bInPos", b, 0x44, 1);
        w.prop(sc, "bInZoom", b, 0x44, 2);
        w.prop(sc, "RuntimeColorSerial", int, 0x48, 0);
        // A stock gadget and a pawn without the weapon property.
        let plain = w.class("R6Gadget", 0);
        let odd = w.class("Odd", 0);
        let pawn = w.object("Pawn0", pc);
        let weapon = w.object("Gun0", gc);
        let sight = w.object("Sight0", sc);
        let other = w.object("Gadget0", plain);
        let stranger = w.object("Odd0", odd);
        w.set(pawn + 0x40, weapon);
        w.set(pawn + 0x44, 4);
        w.set(weapon + 0x40, 30);
        w.set(weapon + 0x44, sight);
        w.set(weapon + 0x48, 1);
        w.set(sight + 0x40, 2);
        w.set(sight + 0x44, 3);
        w.set(sight + 0x48, 4);
        let ge = w.get_entry;
        let r = Reflect::probe_at(&mut w.m, world::OBJECTS, ge).unwrap();
        let mut reader = PlayerReader::default();
        assert_eq!(
            reader.read(&mut w.m, &r, pawn),
            Some(PlayerSample {
                pawn,
                weapon,
                weapon_class: "AKMNormal".into(),
                rounds: 30,
                clip: 1,
                reloading: true,
                gadget: sight,
                sight_class: Some("Opticsrmr".into()),
                sight: 2,
                aiming: true,
                colour_taps: 4,
                presets: [].into(),
            })
        );
        // The names are built once, not each tick.
        let (one, two) = (
            reader.read(&mut w.m, &r, pawn).unwrap(),
            reader.read(&mut w.m, &r, pawn).unwrap(),
        );
        assert!(Arc::ptr_eq(&one.weapon_class, &two.weapon_class));
        assert!(Arc::ptr_eq(
            &one.sight_class.unwrap(),
            &two.sight_class.unwrap()
        ));
        // An object that is gone, with its memory still as it was.
        for (gone, left) in [(pawn, None), (weapon, None), (sight, Some(None))] {
            w.set(gone + layout::OBJ_FLAGS, layout::RF_DESTROYED);
            let s = reader.read(&mut w.m, &r, pawn);
            assert_eq!(s.map(|s| s.sight_class), left, "{gone:#x}");
            w.set(gone + layout::OBJ_FLAGS, 0);
        }
        // Moving into the zoomed position is not aiming yet.
        w.set(sight + 0x44, 2);
        assert!(!reader.read(&mut w.m, &r, pawn).unwrap().aiming);
        w.set(weapon + 0x44, other);
        let s = reader.read(&mut w.m, &r, pawn).unwrap();
        assert_eq!(
            (s.sight_class.as_deref(), s.sight, s.aiming, s.colour_taps),
            (Some("R6Gadget"), 0, false, 0)
        );
        w.set(weapon + 0x44, 0);
        assert_eq!(reader.read(&mut w.m, &r, pawn).unwrap().sight_class, None);
        assert_eq!(reader.read(&mut w.m, &r, stranger), None);
        // A weapon with no round count.
        w.set(pawn + 0x40, stranger);
        assert_eq!(reader.read(&mut w.m, &r, pawn), None);
    }
}
