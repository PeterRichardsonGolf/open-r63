//! Why Rainbow operators go down: each `pawns` scan compares every Rainbow pawn's
//! `m_eHealth` with the last scan's, and a worse value (healthy to wounded, wounded to dead)
//! becomes a `rainbow_hit` event with the context the guest holds at that moment: the pawn, its
//! stance and position, its controller and the controller's state (`GetStateName`), who it
//! believes hit it, how far that is and whether it saw it, and the team's mode.
//!
//! The engine keeps no record of who hurt a pawn short of the kill (`R6Pawn.m_KilledBy`), so the
//! instigator is `m_KilledBy` when the pawn died of it and otherwise the controller's `Enemy`
//! (`R6RainbowAI.IsBeingAttacked` sets it from the attacker when it had none): the opponent
//! the pawn was engaging, which is the shooter unless a second one hit it. `instigator.source`
//! says which. Health has four values, so a hit that changes none (armour) shows nothing, and
//! the scan is once a second, so two hits in a second are one event. Read-only on the guest.
//!
//! A pawn that goes down has usually lost its controller's enemy by the time the scan sees it (the
//! controller is `Dead`, and our first session recorded `instigator: null` three times). So
//! the tracker also keeps, for each Rainbow pawn that is still up, the same description taken at
//! the previous scan; the hit carries it as `prior` and, when the instigator is unknown now, the
//! prior one stands in for it with `source: "prior_enemy"` (the opponent the pawn was engaging up
//! to a second earlier). The damage itself (kill and stun result, who fired) is in the game
//! script's `[ECTFix] hit` line, reported by the session as an `ect_fix` event.

use std::collections::HashMap;

use serde_json::{Value, json};
use x86_jit::Machine;

use super::guest_reflect::{Prop, PropKind, Reflect, layout};

/// `Pawn.eHealth` names, in value order.
pub fn health_name(h: u8) -> &'static str {
    match h {
        0 => "Healthy",
        1 => "Wounded",
        2 => "Incapacitated",
        3 => "Dead",
        _ => "Unknown",
    }
}

/// Last scan's health per pawn object.
#[derive(Debug, Default)]
pub struct Tracker {
    prev: HashMap<u32, u8>,
    /// Each pawn's description at the last scan it was still up (healthy or wounded).
    prior: HashMap<u32, Value>,
}

impl Tracker {
    /// Records `health` for `obj`. Returns (before, after) when it is worse than the last scan's
    /// (a higher value); the first sight of a pawn only sets the baseline.
    pub fn observe(&mut self, obj: u32, health: u8) -> Option<(u8, u8)> {
        let before = self.prev.insert(obj, health)?;
        (health > before).then_some((before, health))
    }

    /// Forgets pawns no longer in `live`.
    pub fn retain(&mut self, live: &[u32]) {
        self.prev.retain(|obj, _| live.contains(obj));
        self.prior.retain(|obj, _| live.contains(obj));
    }

    /// Keeps `desc` as the pawn's last description while it was still up.
    pub fn remember(&mut self, obj: u32, desc: Value) {
        self.prior.insert(obj, desc);
    }

    /// The description kept at the last scan, for the hit that follows it.
    pub fn recall(&self, obj: u32) -> Option<&Value> {
        self.prior.get(&obj)
    }
}

/// How a pawn stands.
pub fn stance(crouched: bool, prone: bool) -> &'static str {
    if prone {
        "prone"
    } else if crouched {
        "crouched"
    } else {
        "standing"
    }
}

/// Distance between two positions.
pub fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = |k: usize| a[k] - b[k];
    (d(0) * d(0) + d(1) * d(1) + d(2) * d(2)).sqrt()
}

/// A property of `class` by name and kind.
pub(super) fn prop(r: &Reflect, m: &mut Machine, class: u32, name: &str, kind: PropKind) -> Option<Prop> {
    r.find_property(m, class, name).filter(|p| p.kind == kind)
}

/// The `rainbow_hit` event for the pawn `obj` (of `class`) whose health went `before` to
/// `after`, read from the guest now, with `prior` (the description kept while it was up) standing
/// in for an instigator the guest no longer knows. Fields the game does not have (a mod's pawn
/// without one) are `null`.
pub fn describe(r: &Reflect, m: &mut Machine, obj: u32, class: u32, before: u8, after: u8, prior: Option<&Value>) -> Value {
    let mut v = read(r, m, obj, class, before, after);
    if let Some(p) = prior {
        if v["instigator"].is_null()
            && let Some(i) = p["instigator"].as_object()
        {
            let mut i = i.clone();
            i.insert("source".into(), json!("prior_enemy"));
            i.insert("visible".into(), Value::Null);
            v["instigator"] = Value::Object(i);
        }
        v["prior"] = json!({
            "controller": p["controller"],
            "state": p["state"],
            "instigator": p["instigator"],
            "pos": p["pos"],
        });
    }
    v
}

/// The pawn as it is now (before and after are its health).
pub fn read(r: &Reflect, m: &mut Machine, obj: u32, class: u32, before: u8, after: u8) -> Value {
    let get = |m: &mut Machine, c: u32, name: &str, kind| prop(r, m, c, name, kind);
    let class_of = |m: &mut Machine, o: u32| m.mem().read_u32(o.checked_add(layout::OBJ_CLASS)?).ok().filter(|&c| c != 0);
    let text = |m: &mut Machine, o: u32, name: &str, kind: PropKind| {
        let c = class_of(m, o)?;
        let p = get(m, c, name, kind)?;
        r.read(m, o, &p)
    };
    let flag = |m: &mut Machine, o: u32, name: &str| text(m, o, name, PropKind::Bool).map(|v| v == "True");
    let byte = |m: &mut Machine, o: u32, name: &str| text(m, o, name, PropKind::Byte).and_then(|v| v.parse::<u8>().ok());
    let int = |m: &mut Machine, o: u32, name: &str| text(m, o, name, PropKind::Int).and_then(|v| v.parse::<i32>().ok());
    let refer = |m: &mut Machine, o: u32, name: &str| {
        let c = class_of(m, o)?;
        let p = get(m, c, name, PropKind::Object)?;
        r.read_ref(m, o, &p)
    };
    let pos = |m: &mut Machine, o: u32| {
        let c = class_of(m, o)?;
        let at = r.find_struct(m, c, "Location")?;
        r.read_vec3(m, o, at)
    };

    let mine = pos(m, obj);
    let controller = refer(m, obj, "Controller");
    let ctl_name = controller.and_then(|c| r.object_name(m, c));
    let state = controller.and_then(|c| r.state_name(m, c));
    // Who did it: the killer when the pawn died of it, else the controller's enemy.
    let killer = if after >= 3 { refer(m, obj, "m_KilledBy") } else { None };
    let enemy = controller.and_then(|c| refer(m, c, "Enemy"));
    let (who, source) = match (killer, enemy) {
        (Some(k), _) => (Some(k), "killed_by"),
        (None, Some(e)) => (Some(e), "enemy"),
        (None, None) => (None, "none"),
    };
    let instigator = who.map(|w| {
        let theirs = pos(m, w);
        // The controller's last sight of its enemy against the level clock.
        let visible = (source == "enemy")
            .then(|| {
                let c = controller?;
                let cc = class_of(m, c)?;
                let seen_p = get(m, cc, "LastSeenTime", PropKind::Float)?;
                let seen = r.read_f32(m, c, &seen_p)?;
                let level = refer(m, obj, "Level")?;
                let lc = class_of(m, level)?;
                let now_p = get(m, lc, "TimeSeconds", PropKind::Float)?;
                let now = r.read_f32(m, level, &now_p)?;
                Some(now - seen <= VISIBLE_WITHIN)
            })
            .flatten();
        json!({
            "name": r.object_name(m, w),
            "class": r.class_name(m, w),
            "source": source,
            "distance": mine.zip(theirs).map(|(a, b)| distance(a, b)),
            "visible": visible,
        })
    });
    let team = controller.and_then(|c| refer(m, c, "m_TeamManager"));
    let team_state = team.map(|t| {
        json!({
            "leader_is_player": flag(m, t, "m_bLeaderIsAPlayer"),
            "movement_mode": byte(m, t, "m_eMovementMode"),
            "movement_speed": byte(m, t, "m_eMovementSpeed"),
            "team_state": byte(m, t, "m_eTeamState"),
            "plan_action": byte(m, t, "m_ePlanAction"),
        })
    });
    let crouched = flag(m, obj, "bIsCrouched");
    let prone = flag(m, obj, "m_bIsProne");
    json!({
        "pawn": r.object_name(m, obj),
        "class": r.object_name(m, class),
        "team": int(m, obj, "m_iTeam"),
        "health_before": health_name(before),
        "health_after": health_name(after),
        "stance": (crouched.is_some() || prone.is_some()).then(|| stance(crouched == Some(true), prone == Some(true))),
        "pos": mine,
        "controller": ctl_name,
        "state": state,
        "last_hit_part": byte(m, obj, "m_eLastHitPart"),
        "instigator": instigator,
        "team_state": team_state,
    })
}

/// The pawn `obj`'s `m_KilledBy`, when it has one.
pub fn killed_by(r: &Reflect, m: &mut Machine, obj: u32) -> Option<u32> {
    let c = m.mem().read_u32(obj.checked_add(layout::OBJ_CLASS)?).ok().filter(|&c| c != 0)?;
    let p = prop(r, m, c, "m_KilledBy", PropKind::Object)?;
    r.read_ref(m, obj, &p)
}

/// Whether the controller of the pawn `watcher` has `target` as its `Enemy` and saw it within
/// [`VISIBLE_WITHIN`] level seconds. `None` when the guest has no such fields; `Some(false)` when
/// the watcher is engaged with someone else, or saw `target` longer ago.
pub fn saw_recently(r: &Reflect, m: &mut Machine, watcher: u32, target: u32) -> Option<bool> {
    let class_of = |m: &mut Machine, o: u32| m.mem().read_u32(o.checked_add(layout::OBJ_CLASS)?).ok().filter(|&c| c != 0);
    let wc = class_of(m, watcher)?;
    let cp = prop(r, m, wc, "Controller", PropKind::Object)?;
    let ctl = r.read_ref(m, watcher, &cp)?;
    let cc = class_of(m, ctl)?;
    let ep = prop(r, m, cc, "Enemy", PropKind::Object)?;
    if r.read_ref(m, ctl, &ep)? != target {
        return Some(false);
    }
    let seen_p = prop(r, m, cc, "LastSeenTime", PropKind::Float)?;
    let seen = r.read_f32(m, ctl, &seen_p)?;
    let lp = prop(r, m, wc, "Level", PropKind::Object)?;
    let level = r.read_ref(m, watcher, &lp)?;
    let lc = class_of(m, level)?;
    let np = prop(r, m, lc, "TimeSeconds", PropKind::Float)?;
    let now = r.read_f32(m, level, &np)?;
    Some(now - seen <= VISIBLE_WITHIN)
}

/// What a Rainbow operator's controller is doing, for a `rainbow_stuck` event: the pawn's position,
/// its controller's class and state, the team's movement mode, where it was heading (`MoveTarget`
/// object, `Destination` point), the nearest door (`doors` are the `R6IORotatingDoor` objects of
/// the level: distance, and its open, closed or moving state) and, when the controller is the ECT
/// patch, what it has in flight for this member; the nearest other operator (`mates`) and its
/// distance, the last bump (`m_BumpedBy`, `m_fLastBump` against the level clock), and the pawn's
/// potential action (`m_potentialActionActor`: a ladder approach waits for it to be the ladder's
/// volume). Fields the guest lacks are `null`.
pub fn stuck_fields(r: &Reflect, m: &mut Machine, obj: u32, class: u32, doors: &[u32], mates: &[u32]) -> Value {
    let class_of = |m: &mut Machine, o: u32| m.mem().read_u32(o.checked_add(layout::OBJ_CLASS)?).ok().filter(|&c| c != 0);
    let pos_of = |m: &mut Machine, o: u32, name: &str| {
        let c = class_of(m, o)?;
        let at = r.find_struct(m, c, name)?;
        r.read_vec3(m, o, at)
    };
    let refer = |m: &mut Machine, o: u32, name: &str| {
        let c = class_of(m, o)?;
        let p = prop(r, m, c, name, PropKind::Object)?;
        r.read_ref(m, o, &p)
    };
    let value = |m: &mut Machine, o: u32, name: &str, kind: PropKind| {
        let c = class_of(m, o)?;
        let p = prop(r, m, c, name, kind)?;
        r.read(m, o, &p)
    };
    let controller = refer(m, obj, "Controller");
    let target = controller.and_then(|c| refer(m, c, "MoveTarget"));
    let mine = pos_of(m, obj, "Location");
    let team = controller.and_then(|c| refer(m, c, "m_TeamManager"));
    let mode = team.and_then(|t| value(m, t, "m_eMovementMode", PropKind::Byte));
    let door = mine.and_then(|me| {
        doors
            .iter()
            .filter_map(|&d| Some((d, distance(me, pos_of(m, d, "Location")?))))
            .min_by(|a, b| a.1.total_cmp(&b.1))
    });
    let door_json = door.map(|(d, dist)| {
        let flag = |m: &mut Machine, n: &str| value(m, d, n, PropKind::Bool).map(|v| v == "True");
        let state = match (flag(m, "m_bInProcessOfOpening"), flag(m, "m_bInProcessOfClosing"), flag(m, "m_bIsDoorClosed")) {
            (Some(true), _, _) => "opening",
            (_, Some(true), _) => "closing",
            (_, _, Some(true)) => "closed",
            (_, _, Some(false)) => "open",
            _ => "unknown",
        };
        json!({"name": r.object_name(m, d), "distance": dist, "state": state, "locked": flag(m, "m_bIsDoorLocked")})
    });
    // The patch's own counters for this member (null for a stock or plain ECT controller).
    let ectfix = controller.filter(|&c| r.class_name(m, c).is_some_and(|n| n.eq_ignore_ascii_case("ECTFixAI"))).map(|c| {
        json!({
            "enabled": value(m, c, "bEnabled", PropKind::Bool).map(|v| v == "True"),
            "door_trace": value(m, c, "bFixDoorTrace", PropKind::Bool).map(|v| v == "True"),
            "path_retry": value(m, c, "bFixPathRetry", PropKind::Bool).map(|v| v == "True"),
            "ladder_top": value(m, c, "bFixLadderTop", PropKind::Bool).map(|v| v == "True"),
            "stuck_s": value(m, c, "m_fStuck", PropKind::Float),
            "path_failures": value(m, c, "m_iStuck", PropKind::Int),
            "wait_idle_s": value(m, c, "m_fIdle", PropKind::Float),
        })
    });
    let mate = mine.and_then(|me| {
        mates
            .iter()
            .filter(|&&o| o != obj)
            .filter_map(|&o| Some((o, distance(me, pos_of(m, o, "Location")?))))
            .min_by(|a, b| a.1.total_cmp(&b.1))
    });
    let bumped = controller.and_then(|c| refer(m, c, "m_BumpedBy"));
    let bump_ago = controller.and_then(|c| {
        let cc = class_of(m, c)?;
        let p = prop(r, m, cc, "m_fLastBump", PropKind::Float)?;
        let at = r.read_f32(m, c, &p)?;
        let level = refer(m, obj, "Level")?;
        let lc = class_of(m, level)?;
        let np = prop(r, m, lc, "TimeSeconds", PropKind::Float)?;
        (at > 0.0).then(|| r.read_f32(m, level, &np).map(|now| now - at))?
    });
    json!({
        "pawn": r.object_name(m, obj),
        "class": r.object_name(m, class),
        "nearest_operator": mate.map(|(o, d)| json!({"name": r.object_name(m, o), "distance": d})),
        "last_bump": json!({
            "by": bumped.and_then(|b| r.object_name(m, b)),
            "by_operator": bumped.map(|b| mates.contains(&b)),
            "seconds_ago": bump_ago,
        }),
        "pos": mine,
        "controller": controller.and_then(|c| r.object_name(m, c)),
        "controller_class": controller.and_then(|c| r.class_name(m, c)),
        "state": controller.and_then(|c| r.state_name(m, c)),
        "movement_mode": mode.and_then(|v| v.parse::<u8>().ok()),
        "move_target": target.and_then(|t| r.object_name(m, t)),
        "move_target_pos": target.and_then(|t| pos_of(m, t, "Location")),
        "destination": controller.and_then(|c| pos_of(m, c, "Destination")),
        // What the pawn would act on (1.60's ladder approach climbs only when it is the ladder's volume).
        "potential_action": refer(m, obj, "m_potentialActionActor").and_then(|a| r.object_name(m, a)),
        "door": door_json,
        "ectfix": ectfix,
    })
}

/// A sight of the enemy no older than this (level seconds) counts as visible.
const VISIBLE_WITHIN: f32 = 1.0;

#[cfg(test)]
mod tests {
    use super::super::guest_reflect::{layout, world};
    use super::*;

    #[test]
    fn a_worse_health_is_a_hit_the_first_sight_and_a_better_one_are_not() {
        let mut t = Tracker::default();
        assert_eq!(t.observe(1, 0), None, "first sight is the baseline");
        assert_eq!(t.observe(1, 0), None);
        assert_eq!(t.observe(1, 1), Some((0, 1)), "healthy to wounded");
        assert_eq!(t.observe(1, 1), None, "unchanged");
        assert_eq!(t.observe(1, 3), Some((1, 3)), "wounded to dead");
        assert_eq!(t.observe(2, 2), None, "another pawn first seen already incapacitated");
        assert_eq!(t.observe(2, 3), Some((2, 3)));
        assert_eq!(t.observe(3, 1), None);
        assert_eq!(t.observe(3, 0), None, "healing is not a hit");
        assert_eq!(t.observe(3, 1), Some((0, 1)), "and the baseline followed it");
    }

    #[test]
    fn a_pawn_that_left_is_a_new_baseline_when_its_address_returns() {
        let mut t = Tracker::default();
        t.observe(1, 0);
        t.observe(2, 0);
        t.retain(&[2]);
        assert_eq!(t.observe(1, 3), None, "a different pawn at a reused address");
        assert_eq!(t.observe(2, 1), Some((0, 1)), "the kept one still has its baseline");
    }

    #[test]
    fn names_and_geometry() {
        assert_eq!(health_name(0), "Healthy");
        assert_eq!(health_name(3), "Dead");
        assert_eq!(health_name(9), "Unknown");
        assert_eq!(stance(false, false), "standing");
        assert_eq!(stance(true, false), "crouched");
        assert_eq!(stance(true, true), "prone");
        assert_eq!(stance(false, true), "prone");
        assert!((distance([0.0, 0.0, 0.0], [3.0, 4.0, 12.0]) - 13.0).abs() < 1e-5);
    }

    const HEALTH: u32 = 0x40;
    const LOCATION: u32 = 0x44;
    const FLAGS: u32 = 0x50;
    const TEAM: u32 = 0x54;
    const CONTROLLER: u32 = 0x58;
    const KILLED_BY: u32 = 0x5c;
    const HIT_PART: u32 = 0x60;
    const LEVEL: u32 = 0x64;

    struct Game {
        w: world::World,
        rainbow: u32,
        terrorist: u32,
        ai: u32,
        team_class: u32,
        level: u32,
    }

    /// Pawn, controller, team and level classes shaped like the game's, as far as the event
    /// reads them.
    fn game() -> Game {
        let mut w = world::World::new();
        let class_class = w.m.mem().read_u32(w.actor_class + layout::OBJ_CLASS).unwrap();
        let kind = |w: &world::World, owner: u32, field: &str| {
            let mut f = w.m.mem().read_u32(owner + layout::STRUCT_CHILDREN).unwrap();
            while f != 0 {
                let n = w.m.mem().read_u32(f + layout::OBJ_NAME).unwrap();
                if field_name(w, n) == field {
                    return w.m.mem().read_u32(f + layout::OBJ_CLASS).unwrap();
                }
                f = w.m.mem().read_u32(f + layout::FIELD_NEXT).unwrap();
            }
            panic!("no {field}")
        };
        fn field_name(w: &world::World, idx: u32) -> String {
            // Names are in the world's table; read back through the entry text.
            let table = w.m.mem().read_u32(world::NAMES).unwrap();
            let entry = w.m.mem().read_u32(table + 4 * idx).unwrap();
            let mut units = Vec::new();
            for i in 0.. {
                let u = w.m.mem().read_u16(entry + layout::NAME_ENTRY_TEXT + 2 * i).unwrap();
                if u == 0 {
                    break;
                }
                units.push(u);
            }
            String::from_utf16(&units).unwrap()
        }
        let base = w.base;
        let (byte, int, boolp, float, objp, structp) = (
            kind(&w, base, "eMode"),
            kind(&w, base, "iCount"),
            kind(&w, base, "bOn"),
            kind(&w, base, "fSpeed"),
            kind(&w, w.derived, "Target"),
            kind(&w, base, "Location"),
        );
        let object = w.m.mem().read_u32(base + layout::FIELD_SUPER).unwrap();
        let cls = |w: &mut world::World, n: &str, sup: u32| {
            let c = w.class(n, sup);
            w.set(c + layout::OBJ_CLASS, class_class);
            c
        };
        let pawn = cls(&mut w, "Pawn", object);
        w.prop(pawn, "m_eHealth", byte, HEALTH, 0);
        w.prop(pawn, "Location", structp, LOCATION, 0);
        w.prop(pawn, "bIsCrouched", boolp, FLAGS, 1);
        w.prop(pawn, "m_bIsProne", boolp, FLAGS, 2);
        w.prop(pawn, "m_iTeam", int, TEAM, 0);
        w.prop(pawn, "Controller", objp, CONTROLLER, 0);
        w.prop(pawn, "m_KilledBy", objp, KILLED_BY, 0);
        w.prop(pawn, "m_eLastHitPart", byte, HIT_PART, 0);
        w.prop(pawn, "Level", objp, LEVEL, 0);
        let rainbow = cls(&mut w, "R6Rainbow", pawn);
        let terrorist = cls(&mut w, "R6Terrorist", pawn);
        let controller = cls(&mut w, "Controller", object);
        w.prop(controller, "Enemy", objp, 0x40, 0);
        w.prop(controller, "LastSeenTime", float, 0x44, 0);
        w.prop(controller, "m_TeamManager", objp, 0x48, 0);
        let ai = cls(&mut w, "R6RainbowAI", controller);
        let team_class = cls(&mut w, "R6RainbowTeam", object);
        w.prop(team_class, "m_bLeaderIsAPlayer", boolp, 0x40, 1);
        w.prop(team_class, "m_eMovementMode", byte, 0x44, 0);
        w.prop(team_class, "m_eMovementSpeed", byte, 0x45, 0);
        w.prop(team_class, "m_eTeamState", byte, 0x46, 0);
        w.prop(team_class, "m_ePlanAction", byte, 0x47, 0);
        let level_class = cls(&mut w, "LevelInfo", object);
        w.prop(level_class, "TimeSeconds", float, 0x40, 0);
        let level = w.object("LevelInfo0", level_class);
        w.set(level + 0x40, 100.0f32.to_bits());
        Game { w, rainbow, terrorist, ai, team_class, level }
    }

    fn set_vec(w: &mut world::World, obj: u32, at: u32, v: [f32; 3]) {
        for (i, f) in v.iter().enumerate() {
            w.set(obj + at + 4 * i as u32, f.to_bits());
        }
    }

    fn reflect(g: &mut Game) -> Reflect {
        let ge = g.w.get_entry;
        Reflect::probe_at(&mut g.w.m, world::OBJECTS, ge).unwrap()
    }

    #[test]
    fn a_hit_event_carries_the_pawn_its_controller_the_shooter_and_the_team() {
        let mut g = game();
        let (rainbow, terrorist, ai, team_class, level) = (g.rainbow, g.terrorist, g.ai, g.team_class, g.level);
        let pawn = g.w.object("ECTMediumPawn7", rainbow);
        let ctl = g.w.object("ECTRainbowAI3", ai);
        let team = g.w.object("R6RainbowTeam0", team_class);
        let foe = g.w.object("R6MP1TMilitant2", terrorist);
        // A state frame whose StateNode is the state "FollowLeader".
        let state_class = g.w.m.mem().read_u32(g.w.actor_class + layout::OBJ_CLASS).unwrap();
        let state = g.w.object("FollowLeader", state_class);
        let frame = g.w.object("Frame", state_class);
        g.w.set(frame + layout::FRAME_STATE_NODE, state);
        g.w.set(ctl + layout::OBJ_STATE_FRAME, frame);
        g.w.set(pawn + CONTROLLER, ctl);
        g.w.set(pawn + LEVEL, level);
        g.w.set(pawn + TEAM, 2);
        g.w.set(pawn + FLAGS, 1);
        g.w.set(pawn + HIT_PART, 4);
        set_vec(&mut g.w, pawn, LOCATION, [10.0, 20.0, 30.0]);
        set_vec(&mut g.w, foe, LOCATION, [10.0, 20.0 + 3.0, 30.0 + 4.0]);
        g.w.set(ctl + 0x40, foe);
        g.w.set(ctl + 0x44, 99.5f32.to_bits());
        g.w.set(ctl + 0x48, team);
        g.w.set(team + 0x40, 1);
        g.w.set(team + 0x44, 1);
        g.w.set(team + 0x46, 3);
        let r = reflect(&mut g);
        let v = describe(&r, &mut g.w.m, pawn, rainbow, 0, 1, None);
        assert_eq!(v["pawn"], "ECTMediumPawn7", "{v}");
        assert_eq!(v["class"], "R6Rainbow");
        assert_eq!(v["health_before"], "Healthy");
        assert_eq!(v["health_after"], "Wounded");
        assert_eq!(v["team"], 2);
        assert_eq!(v["stance"], "crouched");
        assert_eq!(v["pos"], json!([10.0, 20.0, 30.0]));
        assert_eq!(v["controller"], "ECTRainbowAI3");
        assert_eq!(v["state"], "FollowLeader");
        assert_eq!(v["last_hit_part"], 4);
        let i = &v["instigator"];
        assert_eq!(i["name"], "R6MP1TMilitant2", "{v}");
        assert_eq!(i["class"], "R6Terrorist");
        assert_eq!(i["source"], "enemy");
        assert!((i["distance"].as_f64().unwrap() - 5.0).abs() < 1e-4, "{i}");
        assert_eq!(i["visible"], true, "seen half a second ago");
        let t = &v["team_state"];
        assert_eq!(t["leader_is_player"], true);
        assert_eq!(t["movement_mode"], 1);
        assert_eq!(t["team_state"], 3);
        // Seen long ago: not visible now. A killer on a dead pawn wins over the enemy.
        g.w.set(ctl + 0x44, 90.0f32.to_bits());
        let other = g.w.object("R6MP1TMilitant9", terrorist);
        set_vec(&mut g.w, other, LOCATION, [10.0, 20.0, 31.0]);
        g.w.set(pawn + KILLED_BY, other);
        let v = describe(&r, &mut g.w.m, pawn, rainbow, 1, 3, None);
        assert_eq!(v["health_after"], "Dead");
        assert_eq!(v["instigator"]["name"], "R6MP1TMilitant9");
        assert_eq!(v["instigator"]["source"], "killed_by");
        assert_eq!(v["instigator"]["visible"], Value::Null, "the controller's sight says nothing of the killer");
        g.w.set(pawn + KILLED_BY, 0);
        let v = describe(&r, &mut g.w.m, pawn, rainbow, 0, 1, None);
        assert_eq!(v["instigator"]["visible"], false, "last seen ten seconds ago");
    }

    #[test]
    fn a_pawn_with_nothing_around_it_still_reports() {
        let mut g = game();
        let rainbow = g.rainbow;
        let pawn = g.w.object("R6Rainbow0", rainbow);
        let r = reflect(&mut g);
        let v = describe(&r, &mut g.w.m, pawn, rainbow, 0, 3, None);
        assert_eq!(v["pawn"], "R6Rainbow0");
        assert_eq!(v["health_after"], "Dead");
        assert_eq!(v["controller"], Value::Null);
        assert_eq!(v["state"], Value::Null);
        assert_eq!(v["instigator"], Value::Null);
        assert_eq!(v["team_state"], Value::Null);
    }

    #[test]
    fn the_enemy_kept_before_the_hit_stands_in_when_the_controller_has_lost_it() {
        let mut g = game();
        let (rainbow, terrorist, ai, level) = (g.rainbow, g.terrorist, g.ai, g.level);
        let pawn = g.w.object("ECTHeavyPawn2", rainbow);
        let ctl = g.w.object("ECTFixAI4", ai);
        let foe = g.w.object("R6MP1TMilitant5", terrorist);
        g.w.set(pawn + CONTROLLER, ctl);
        g.w.set(pawn + LEVEL, level);
        set_vec(&mut g.w, pawn, LOCATION, [0.0, 0.0, 0.0]);
        set_vec(&mut g.w, foe, LOCATION, [30.0, 40.0, 0.0]);
        g.w.set(ctl + 0x40, foe);
        let r = reflect(&mut g);
        let mut t = Tracker::default();
        t.observe(pawn, 0);
        t.remember(pawn, read(&r, &mut g.w.m, pawn, rainbow, 0, 0));
        // The pawn goes down: its controller is gone, nothing names the shooter any more.
        g.w.set(pawn + CONTROLLER, 0);
        let v = describe(&r, &mut g.w.m, pawn, rainbow, 0, 2, t.recall(pawn));
        assert_eq!(v["controller"], Value::Null, "{v}");
        assert_eq!(v["instigator"]["name"], "R6MP1TMilitant5", "{v}");
        assert_eq!(v["instigator"]["class"], "R6Terrorist");
        assert_eq!(v["instigator"]["source"], "prior_enemy");
        assert_eq!(v["prior"]["controller"], "ECTFixAI4", "{v}");
        assert_eq!(v["prior"]["instigator"]["name"], "R6MP1TMilitant5");
        // A pawn that was never seen up has no prior; a live instigator is not replaced.
        let none = describe(&r, &mut g.w.m, pawn, rainbow, 0, 2, None);
        assert_eq!(none["instigator"], Value::Null);
        assert!(none.get("prior").is_none());
        g.w.set(pawn + CONTROLLER, ctl);
        let live = describe(&r, &mut g.w.m, pawn, rainbow, 0, 2, t.recall(pawn));
        assert_eq!(live["instigator"]["source"], "enemy", "the guest still knows: no stand-in");
        // The kept description goes with the pawn.
        t.retain(&[]);
        assert!(t.recall(pawn).is_none());
    }

    #[test]
    fn a_killer_is_visible_when_a_teammate_engaged_with_it_saw_it_within_a_second() {
        let mut g = game();
        let (rainbow, terrorist, ai, level) = (g.rainbow, g.terrorist, g.ai, g.level);
        let victim = g.w.object("ECTLightPawn15", rainbow);
        let mate = g.w.object("ECTLightPawn19", rainbow);
        let foe = g.w.object("R6TParaMilitary13", terrorist);
        let other = g.w.object("R6MP1TMilitant1", terrorist);
        let ctl = g.w.object("ECTFixAI2", ai);
        g.w.set(victim + KILLED_BY, foe);
        g.w.set(mate + CONTROLLER, ctl);
        g.w.set(mate + LEVEL, level);
        g.w.set(ctl + 0x40, foe);
        g.w.set(ctl + 0x44, 99.6f32.to_bits());
        let r = reflect(&mut g);
        assert_eq!(killed_by(&r, &mut g.w.m, victim), Some(foe));
        assert_eq!(saw_recently(&r, &mut g.w.m, mate, foe), Some(true));
        g.w.set(ctl + 0x44, 90.0f32.to_bits());
        assert_eq!(saw_recently(&r, &mut g.w.m, mate, foe), Some(false), "seen long ago");
        g.w.set(ctl + 0x44, 99.9f32.to_bits());
        assert_eq!(saw_recently(&r, &mut g.w.m, mate, other), Some(false), "engaged with someone else");
        g.w.set(mate + CONTROLLER, 0);
        assert_eq!(saw_recently(&r, &mut g.w.m, mate, foe), None, "no controller: unknown, not false");
    }

    #[test]
    fn a_stuck_operator_event_names_state_mode_target_nearest_door_and_the_patch() {
        let mut g = game();
        let (rainbow, terrorist, ai, team_class) = (g.rainbow, g.terrorist, g.ai, g.team_class);
        let pawn = g.w.object("ECTMediumPawn3", rainbow);
        let ctl = g.w.object("ECTFixAI4", ai);
        let team = g.w.object("R6RainbowTeam0", team_class);
        let goal = g.w.object("R6MP1TMilitant2", terrorist);
        let state_class = g.w.m.mem().read_u32(g.w.actor_class + layout::OBJ_CLASS).unwrap();
        let state = g.w.object("FollowLeader", state_class);
        let frame = g.w.object("Frame", state_class);
        g.w.set(frame + layout::FRAME_STATE_NODE, state);
        g.w.set(ctl + layout::OBJ_STATE_FRAME, frame);
        g.w.set(pawn + CONTROLLER, ctl);
        g.w.set(ctl + 0x48, team);
        g.w.set(ctl + 0x40, 0);
        g.w.set(team + 0x44, 2);
        set_vec(&mut g.w, pawn, LOCATION, [1.0, 2.0, 3.0]);
        set_vec(&mut g.w, goal, LOCATION, [9.0, 8.0, 7.0]);
        let r = reflect(&mut g);
        let v = stuck_fields(&r, &mut g.w.m, pawn, rainbow, &[], &[pawn]);
        assert_eq!(v["pawn"], "ECTMediumPawn3", "{v}");
        assert_eq!(v["controller"], "ECTFixAI4");
        assert_eq!(v["state"], "FollowLeader");
        assert_eq!(v["movement_mode"], 2);
        assert_eq!(v["pos"], json!([1.0, 2.0, 3.0]));
        assert_eq!(v["door"], Value::Null, "no door in the level");
        assert_eq!(v["move_target"], Value::Null);
        assert_eq!(v["potential_action"], Value::Null, "no potential action field in this world");
        // The synthetic controller class is R6RainbowAI, not the patch: no counters.
        assert_eq!(v["ectfix"], Value::Null);
        // A teammate 5 units away is the nearest operator.
        let mate_pawn = g.w.object("ECTMediumPawn4", rainbow);
        set_vec(&mut g.w, mate_pawn, LOCATION, [1.0, 2.0 + 3.0, 3.0 + 4.0]);
        let v = stuck_fields(&r, &mut g.w.m, pawn, rainbow, &[], &[pawn, mate_pawn]);
        assert_eq!(v["nearest_operator"]["name"], "ECTMediumPawn4", "{v}");
        assert!((v["nearest_operator"]["distance"].as_f64().unwrap() - 5.0).abs() < 1e-4);
        assert_eq!(v["last_bump"]["by"], Value::Null, "no bump fields in this world");
        // A door nearby: the nearest one is named with its distance.
        let door_class = terrorist; // any class with a Location stands in for the door class
        let door = g.w.object("R6IORotatingDoor7", door_class);
        let far = g.w.object("R6IORotatingDoor9", door_class);
        set_vec(&mut g.w, door, LOCATION, [1.0, 2.0, 103.0]);
        set_vec(&mut g.w, far, LOCATION, [500.0, 2.0, 3.0]);
        let v = stuck_fields(&r, &mut g.w.m, pawn, rainbow, &[far, door], &[pawn, mate_pawn]);
        assert_eq!(v["door"]["name"], "R6IORotatingDoor7", "{v}");
        assert!((v["door"]["distance"].as_f64().unwrap() - 100.0).abs() < 1e-3);
        assert_eq!(v["door"]["state"], "unknown", "the synthetic door class has no door fields");
    }
}
