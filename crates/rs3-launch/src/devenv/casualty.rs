//! Why Rainbow operators go down, measured at about ten looks a second: the `rainbow_death` event
//! (one per operator, or player, that is incapacitated or killed) and the `first_contact` event (one
//! per Rainbow and terrorist pair that engage each other). Both are read-only on the guest and meant
//! for a casualty baseline of the AI.
//!
//! The pawn scan of `rainbow_hit` runs once a second, which is too coarse for a reaction time and
//! finds a dead pawn's controller already gone. This tracker is fed [`View`]s of every Rainbow and
//! terrorist pawn (the host reads them in `pawn_count.rs`), keeps what each was doing while it was
//! up, and uses that when it goes down. What it can know:
//! - sight: the controller's `Enemy` is the other pawn and its `LastSeenTime` is within
//!   [`SEEN_WITHIN`] of the level clock. The sight time is the `LastSeenTime` itself. A Rainbow
//!   that sees a terrorist but does not engage it (Recon, Infiltrate with an unsilenced gun) has no
//!   `Enemy`, so it shows no sight: that is a result (it never "saw first"), not a gap.
//! - engaged: the controller's `Enemy` is the other pawn, seen or not (a terrorist that heard shots).
//! - a shot: a drop of the pawn's `m_iNbBulletsInWeapon`, counted for the pair the pawn's `Enemy`
//!   names. A reload raises the count and is not a shot; a weapon swap to a fuller or emptier gun
//!   can fake or hide one, and rounds fired between two looks count at the later look.
//!
//! The resolution is one look: [`STEP`] level seconds (a frame, when frames are longer).

use std::collections::HashMap;
use serde_json::{Value, json};

/// A `LastSeenTime` this recent (level seconds) is "sees now".
pub const SEEN_WITHIN: f32 = 0.6;
/// A pair is reported this long after the first shot by either side (the other had that long to
/// answer), or sooner when both have fired or one is down.
pub const REPLY_WINDOW: f32 = 3.0;
/// A pair that sees or hears and never fires is reported after this.
pub const NO_SHOT_AFTER: f32 = 30.0;
/// Standing within this many units of where it was is "still".
pub const STILL_RADIUS: f32 = 50.0;
/// The host looks this often, in level seconds (a frame longer than this gets a look every frame).
pub const STEP: f32 = 0.09;
/// Two first-sight times this close are the same look.
const SAME_LOOK: f32 = 0.15;

/// The `RS3_CASUALTY` switch: `0` turns the events off, `1` on; unset, on for a headless run (the
/// tests and scripted runs) and off for a player.
pub fn enabled(headless: bool) -> bool {
    match std::env::var("RS3_CASUALTY").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => headless,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Rainbow,
    Terrorist,
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Side::Rainbow => "rainbow",
            Side::Terrorist => "terrorist",
        }
    }
}

/// Who `m_KilledBy` names.
#[derive(Clone, Debug)]
pub struct Killer {
    pub obj: u32,
    pub name: String,
    pub class: String,
}

/// One pawn at one look.
#[derive(Clone, Debug)]
pub struct View {
    pub obj: u32,
    pub side: Side,
    pub name: String,
    pub class: String,
    pub pos: [f32; 3],
    /// `Rotation.Yaw`, 65536 to the turn.
    pub yaw: i32,
    /// `Pawn.m_eHealth`: 0 healthy, 1 wounded, 2 incapacitated, 3 dead.
    pub health: u8,
    /// The controller's `Enemy` pawn.
    pub enemy: Option<u32>,
    /// Level seconds since the controller's `LastSeenTime`.
    pub seen_age: Option<f32>,
    /// The weapon's `m_iNbBulletsInWeapon`.
    pub bullets: Option<u8>,
    /// `m_KilledBy`, read once the pawn is down.
    pub killer: Option<Killer>,
    /// `m_eLastHitPart`, read once the pawn is down.
    pub hit_part: Option<u8>,
}

fn up(health: u8) -> bool {
    health <= 1
}

/// `eBodyPart` names.
pub fn part_name(p: u8) -> &'static str {
    match p {
        0 => "Head",
        1 => "Chest",
        2 => "Abdomen",
        3 => "Legs",
        4 => "Arms",
        _ => "Unknown",
    }
}

/// `EMovementMode` (the rules of engagement) names.
pub fn mode_name(m: u8) -> &'static str {
    match m {
        0 => "Assault",
        1 => "Infiltrate",
        2 => "Recon",
        _ => "Unknown",
    }
}

/// `EMovementSpeed` names.
pub fn speed_name(s: u8) -> &'static str {
    match s {
        0 => "Blitz",
        1 => "Normal",
        2 => "Cautious",
        _ => "Unknown",
    }
}

/// `eMovementPace` names.
pub fn pace_name(p: u8) -> &'static str {
    match p {
        0 => "None",
        1 => "Prone",
        2 => "CrouchWalk",
        3 => "CrouchRun",
        4 => "Walk",
        5 => "Run",
        _ => "Unknown",
    }
}

/// The angle in degrees (0 to 180) between where a pawn with `yaw` faces and the direction from
/// `from` to `to`, flat.
pub fn off_axis_deg(yaw: i32, from: [f32; 3], to: [f32; 3]) -> f32 {
    let facing = (yaw & 0xFFFF) as f32 * 360.0 / 65536.0;
    let bearing = (to[1] - from[1]).atan2(to[0] - from[0]).to_degrees();
    let mut d = (bearing - facing).rem_euclid(360.0);
    if d > 180.0 {
        d = 360.0 - d;
    }
    d
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    super::rainbow_hit::distance(a, b)
}

/// What the tracker keeps for a pawn while it is up.
struct PawnState {
    enemy: Option<u32>,
    /// When `enemy` became the enemy.
    enemy_since: f32,
    /// When this enemy was first seen (level time of the sighting).
    first_seen: Option<f32>,
    shots_at_enemy: u32,
    shots_total: u32,
    last_shot: Option<f32>,
    bullets: Option<u8>,
    anchor: ([f32; 3], f32),
    last_pos: Option<([f32; 3], f32)>,
    speed: f32,
    /// The last look while up, and when.
    last: Option<(View, f32)>,
    ever_wounded: bool,
    reported: bool,
}

impl PawnState {
    fn new(v: &View, now: f32) -> PawnState {
        PawnState {
            enemy: None,
            enemy_since: now,
            first_seen: None,
            shots_at_enemy: 0,
            shots_total: 0,
            last_shot: None,
            bullets: None,
            anchor: (v.pos, now),
            last_pos: None,
            speed: 0.0,
            last: None,
            ever_wounded: false,
            reported: false,
        }
    }
}

/// One Rainbow and terrorist pair's first contact.
#[derive(Clone, Debug, Default)]
struct Pair {
    rainbow: String,
    terrorist: String,
    started: f32,
    enemy: [Option<f32>; 2],
    sight: [Option<f32>; 2],
    shot: [Option<f32>; 2],
    shots: [u32; 2],
    dist: Option<f32>,
    emitted: bool,
}

const R: usize = 0;
const T: usize = 1;

/// The tracker.
#[derive(Default)]
pub struct Tracker {
    pawns: HashMap<u32, PawnState>,
    pairs: HashMap<(u32, u32), Pair>,
    started: bool,
}

impl Tracker {
    /// One look at every Rainbow and terrorist pawn at level time `now`. `ctx` holds, per pawn
    /// object, what the host read once a second while it was up: for a Rainbow the controller's
    /// class and state, the team's rules of engagement, pace, last bump and ECT patch counters.
    /// Returns the events (`rainbow_death`, `first_contact`) to write.
    pub fn tick(&mut self, now: f32, views: &[View], ctx: &HashMap<u32, Value>) -> Vec<(&'static str, Value)> {
        let by_obj: HashMap<u32, &View> = views.iter().map(|v| (v.obj, v)).collect();
        let mut out = Vec::new();
        // The first look at a level with both sides: the clock and the line-up, so a run's mission
        // length and each side's size are in its events even when nobody dies.
        let count = |side| views.iter().filter(|v| v.side == side).count();
        if !self.started && count(Side::Rainbow) > 0 && count(Side::Terrorist) > 0 {
            self.started = true;
            out.push(("casualty_start", json!({"rainbow": count(Side::Rainbow), "terrorists": count(Side::Terrorist)})));
        }
        for v in views {
            let st = self.pawns.entry(v.obj).or_insert_with(|| PawnState::new(v, now));
            if !up(v.health) {
                continue;
            }
            // Who it is engaging, and since when.
            if st.enemy != v.enemy {
                st.enemy = v.enemy;
                st.enemy_since = now;
                st.first_seen = None;
                st.shots_at_enemy = 0;
            }
            let seen = v.enemy.is_some() && v.seen_age.is_some_and(|a| a <= SEEN_WITHIN);
            if seen && st.first_seen.is_none() {
                st.first_seen = Some(now - v.seen_age.unwrap_or(0.0));
            }
            let mut fired = 0u32;
            if let Some(b) = v.bullets {
                if let Some(prev) = st.bullets
                    && b < prev
                {
                    fired = u32::from(prev - b);
                    st.shots_total += fired;
                    st.last_shot = Some(now);
                    if v.enemy.is_some() {
                        st.shots_at_enemy += fired;
                    }
                }
                st.bullets = Some(b);
            }
            if let Some((p, t)) = st.last_pos
                && now > t
            {
                st.speed = dist(p, v.pos) / (now - t);
            }
            st.last_pos = Some((v.pos, now));
            if dist(st.anchor.0, v.pos) >= STILL_RADIUS {
                st.anchor = (v.pos, now);
            }
            st.ever_wounded |= v.health == 1;
            st.last = Some((v.clone(), now));

            // The pair this pawn is in with its enemy, when that is the other side.
            if let Some(e) = v.enemy.and_then(|e| by_obj.get(&e).copied())
                && e.side != v.side
                && up(e.health)
            {
                let (r, t, me) = if v.side == Side::Rainbow { (v, e, R) } else { (e, v, T) };
                let p = self.pairs.entry((r.obj, t.obj)).or_insert_with(|| Pair {
                    rainbow: r.name.clone(),
                    terrorist: t.name.clone(),
                    started: now,
                    ..Pair::default()
                });
                p.enemy[me].get_or_insert(now);
                if seen {
                    let at = now - v.seen_age.unwrap_or(0.0);
                    if p.sight[me].is_none() {
                        p.sight[me] = Some(at);
                    }
                }
                if p.dist.is_none() && (p.enemy[me].is_some()) {
                    p.dist = Some(dist(r.pos, t.pos));
                }
                if fired > 0 {
                    p.shots[me] += fired;
                    p.shot[me].get_or_insert(now);
                }
            }
        }

        // Deaths: a Rainbow pawn that is down and not yet reported.
        for v in views.iter().filter(|v| v.side == Side::Rainbow && !up(v.health)) {
            let Some(st) = self.pawns.get(&v.obj) else { continue };
            if st.reported || st.last.is_none() {
                continue;
            }
            let ev = self.death(v, now, &by_obj, ctx);
            out.push(("rainbow_death", ev));
            if let Some(st) = self.pawns.get_mut(&v.obj) {
                st.reported = true;
            }
        }

        // Pairs that are done.
        let keys: Vec<(u32, u32)> = self.pairs.keys().copied().collect();
        for k in keys {
            let Some(p) = self.pairs.get(&k) else { continue };
            if p.emitted {
                continue;
            }
            let alive = |o: u32| by_obj.get(&o).is_some_and(|v| up(v.health));
            let first_shot = p.shot.iter().flatten().copied().fold(f32::INFINITY, f32::min);
            let outcome = if p.shot[R].is_some() && p.shot[T].is_some() {
                Some("both_fired")
            } else if !alive(k.0) || !alive(k.1) {
                Some("ended_down")
            } else if first_shot.is_finite() && now - first_shot >= REPLY_WINDOW {
                Some(if p.shot[R].is_some() { "rainbow_only" } else { "terrorist_only" })
            } else if !first_shot.is_finite() && now - p.started >= NO_SHOT_AFTER {
                Some("no_shot")
            } else {
                None
            };
            if let Some(o) = outcome {
                let mut ev = pair_json(p, now, ctx.get(&k.0));
                ev["outcome"] = o.into();
                out.push(("first_contact", ev));
                if let Some(p) = self.pairs.get_mut(&k) {
                    p.emitted = true;
                }
            }
        }
        // Forget pawns that are gone.
        self.pawns.retain(|o, _| by_obj.contains_key(o));
        self.pairs.retain(|k, _| by_obj.contains_key(&k.0) && by_obj.contains_key(&k.1));
        out
    }

    fn death(&self, v: &View, now: f32, by_obj: &HashMap<u32, &View>, ctx: &HashMap<u32, Value>) -> Value {
        let st = &self.pawns[&v.obj];
        let (last, last_t) = st.last.as_ref().map(|(l, t)| (l, *t)).expect("checked by the caller");
        let me = ctx.get(&v.obj);
        let field = |c: Option<&Value>, k: &str| c.map_or(Value::Null, |c| c[k].clone());
        // The killer: `m_KilledBy`, else the enemy it was engaging.
        let (kobj, source) = match (&v.killer, st.enemy) {
            (Some(k), _) => (Some(k.obj), "killed_by"),
            (None, Some(e)) => (Some(e), "enemy"),
            (None, None) => (None, "none"),
        };
        let kview = kobj.and_then(|o| by_obj.get(&o).copied());
        let kstate = kobj.and_then(|o| self.pawns.get(&o));
        let kctx = kobj.and_then(|o| ctx.get(&o));
        let kpos = kview.map(|k| k.pos);
        let killer = kobj.map(|_| {
            let (name, class) = match (&v.killer, kview) {
                (Some(k), _) => (Some(k.name.clone()), Some(k.class.clone())),
                (None, Some(k)) => (Some(k.name.clone()), Some(k.class.clone())),
                _ => (None, None),
            };
            json!({
                "name": name,
                "class": class,
                "side": kview.map(|k| k.side.name()).unwrap_or("other"),
                "source": source,
                "controller_class": field(kctx, "controller_class"),
                "state": field(kctx, "state"),
                "distance": kpos.map(|p| dist(p, last.pos)),
                "had_victim_as_enemy": kstate.map(|k| k.enemy == Some(v.obj)),
                "enemy_for_s": kstate.filter(|k| k.enemy == Some(v.obj)).map(|k| now - k.enemy_since),
                "saw_victim_for_s": kstate.filter(|k| k.enemy == Some(v.obj)).and_then(|k| k.first_seen).map(|t| now - t),
                "shots_at_victim": kstate.filter(|k| k.enemy == Some(v.obj)).map(|k| k.shots_at_enemy),
            })
        });
        let enemy_is_killer = kobj.is_some() && st.enemy == kobj;
        let enemy_name = st.enemy.and_then(|e| by_obj.get(&e)).map(|e| e.name.clone());
        let pair = match (kview, kobj) {
            (Some(k), Some(o)) if k.side == Side::Terrorist => self.pairs.get(&(v.obj, o)).map(|p| pair_json(p, now, me)),
            _ => None,
        };
        let roe = me.map(|c| {
            let m = c["roe_mode"].as_u64().and_then(|x| u8::try_from(x).ok());
            let s = c["roe_speed"].as_u64().and_then(|x| u8::try_from(x).ok());
            json!({"mode": m, "mode_name": m.map(mode_name), "speed": s, "speed_name": s.map(speed_name)})
        });
        let pace = me.and_then(|c| c["pace"].as_u64()).and_then(|x| u8::try_from(x).ok());
        let class = &last.class;
        let player = me.and_then(|c| c["controller_class"].as_str()).is_some_and(|c| c.to_ascii_lowercase().contains("playercontroller"));
        let alive_after = by_obj.values().filter(|o| o.side == Side::Rainbow && up(o.health)).count();
        json!({
            "victim": v.name,
            "class": class,
            "is_player": player,
            "outcome": if v.health >= 3 { "Dead" } else { "Incapacitated" },
            "health_before": if st.ever_wounded { "Wounded" } else { "Healthy" },
            "wounded_before": st.ever_wounded,
            "level_time": now,
            "since_last_look_s": now - last_t,
            "pos": last.pos,
            "killer": killer,
            "distance": kpos.map(|p| dist(p, last.pos)),
            "hit_part": v.hit_part.map(part_name),
            "controller_class": field(me, "controller_class"),
            "state": field(me, "state"),
            "roe": roe,
            "pace": pace.map(pace_name),
            "speed_uu_s": st.speed,
            "still_s": last_t - st.anchor.1,
            "idle_s": field(me, "ectfix").get("wait_idle_s").cloned().unwrap_or(Value::Null),
            "ect_stuck_s": field(me, "ectfix").get("stuck_s").cloned().unwrap_or(Value::Null),
            "enemy": enemy_name,
            "enemy_is_killer": enemy_is_killer,
            "enemy_for_s": st.enemy.map(|_| last_t - st.enemy_since),
            "saw_enemy_for_s": st.first_seen.map(|t| last_t - t),
            "shots_at_enemy": st.shots_at_enemy,
            "shots_total": st.shots_total,
            "last_shot_ago_s": st.last_shot.map(|t| now - t),
            "view_off_deg": kpos.map(|p| off_axis_deg(last.yaw, last.pos, p)),
            "last_bump": field(me, "last_bump"),
            "contact": pair,
            "rainbow_alive_after": alive_after,
        })
    }
}

/// A pair as the `first_contact` event (and the death's `contact`) says it.
fn pair_json(p: &Pair, now: f32, rainbow_ctx: Option<&Value>) -> Value {
    let gap = |a: Option<f32>, b: Option<f32>| a.zip(b).map(|(a, b)| b - a);
    let first_los = match (p.sight[R], p.sight[T]) {
        (None, None) => "none",
        (Some(_), None) => "rainbow",
        (None, Some(_)) => "terrorist",
        (Some(r), Some(t)) if (r - t).abs() <= SAME_LOOK => "simultaneous",
        (Some(r), Some(t)) => {
            if r < t {
                "rainbow"
            } else {
                "terrorist"
            }
        }
    };
    let first_shot_by = match (p.shot[R], p.shot[T]) {
        (None, None) => "none",
        (Some(_), None) => "rainbow",
        (None, Some(_)) => "terrorist",
        (Some(r), Some(t)) if (r - t).abs() <= SAME_LOOK => "simultaneous",
        (Some(r), Some(t)) => {
            if r < t {
                "rainbow"
            } else {
                "terrorist"
            }
        }
    };
    let roe = rainbow_ctx.map(|c| c["roe_mode"].as_u64().and_then(|x| u8::try_from(x).ok()).map(mode_name));
    json!({
        "rainbow": p.rainbow,
        "terrorist": p.terrorist,
        "level_time": now,
        "distance": p.dist,
        "rainbow_roe": roe.flatten(),
        "first_los": first_los,
        "first_shot": first_shot_by,
        "rainbow_first_sight": p.sight[R],
        "terrorist_first_sight": p.sight[T],
        "rainbow_first_enemy": p.enemy[R],
        "terrorist_first_enemy": p.enemy[T],
        "rainbow_first_shot": p.shot[R],
        "terrorist_first_shot": p.shot[T],
        "rainbow_sight_to_shot_s": gap(p.sight[R], p.shot[R]),
        "terrorist_sight_to_shot_s": gap(p.sight[T], p.shot[T]),
        "rainbow_enemy_to_shot_s": gap(p.enemy[R], p.shot[R]),
        "terrorist_enemy_to_shot_s": gap(p.enemy[T], p.shot[T]),
        "rainbow_shots": p.shots[R],
        "terrorist_shots": p.shots[T],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(obj: u32, side: Side, name: &str, pos: [f32; 3]) -> View {
        View {
            obj,
            side,
            name: name.into(),
            class: if side == Side::Rainbow { "R6RainbowMedium".into() } else { "R6Terrorist".into() },
            pos,
            yaw: 0,
            health: 0,
            enemy: None,
            seen_age: None,
            bullets: Some(30),
            killer: None,
            hit_part: None,
        }
    }

    const NOCTX: fn() -> HashMap<u32, Value> = HashMap::new;

    fn kinds(out: &[(&'static str, Value)], k: &str) -> Vec<Value> {
        out.iter().filter(|(n, _)| *n == k).map(|(_, v)| v.clone()).collect()
    }

    #[test]
    fn a_terrorist_that_sees_and_fires_first_is_the_first_contact() {
        let mut t = Tracker::default();
        let ctx = NOCTX();
        let r = view(1, Side::Rainbow, "R6Rainbow0", [0.0, 0.0, 0.0]);
        let x = view(2, Side::Terrorist, "R6Terrorist0", [1000.0, 0.0, 0.0]);
        t.tick(10.0, &[r.clone(), x.clone()], &ctx);
        // The terrorist sees at 10.5 and fires at 11.0; the rainbow gets its enemy at 11.2 and fires at 11.8.
        let mut xs = x.clone();
        xs.enemy = Some(1);
        xs.seen_age = Some(0.0);
        t.tick(10.5, &[r.clone(), xs.clone()], &ctx);
        xs.bullets = Some(29);
        t.tick(11.0, &[r.clone(), xs.clone()], &ctx);
        let mut rs = r.clone();
        rs.enemy = Some(2);
        rs.seen_age = Some(0.0);
        t.tick(11.2, &[rs.clone(), xs.clone()], &ctx);
        rs.bullets = Some(28);
        let out = t.tick(11.8, &[rs.clone(), xs.clone()], &ctx);
        let ev = kinds(&out, "first_contact");
        assert_eq!(ev.len(), 1, "both fired: {out:?}");
        let e = &ev[0];
        assert_eq!(e["first_los"], "terrorist");
        assert_eq!(e["first_shot"], "terrorist");
        assert_eq!(e["outcome"], "both_fired");
        assert!((e["terrorist_sight_to_shot_s"].as_f64().unwrap() - 0.5).abs() < 1e-3);
        assert!((e["rainbow_sight_to_shot_s"].as_f64().unwrap() - 0.6).abs() < 1e-3);
        assert!((e["distance"].as_f64().unwrap() - 1000.0).abs() < 1.0);
        assert!(kinds(&t.tick(12.0, &[rs, xs], &ctx), "first_contact").is_empty(), "reported once");
    }

    #[test]
    fn a_pair_that_never_fires_is_reported_as_no_shot_and_a_lone_reply_after_the_window() {
        let mut t = Tracker::default();
        let ctx = NOCTX();
        let r = view(1, Side::Rainbow, "R6Rainbow0", [0.0; 3]);
        let mut x = view(2, Side::Terrorist, "R6Terrorist0", [500.0, 0.0, 0.0]);
        x.enemy = Some(1); // heard: engaged without sight
        x.seen_age = Some(40.0);
        t.tick(0.0, &[r.clone(), x.clone()], &ctx);
        assert!(kinds(&t.tick(29.0, &[r.clone(), x.clone()], &ctx), "first_contact").is_empty());
        let out = t.tick(30.5, &[r.clone(), x.clone()], &ctx);
        let ev = kinds(&out, "first_contact");
        assert_eq!(ev[0]["outcome"], "no_shot");
        assert_eq!(ev[0]["first_los"], "none", "engaged by hearing is not sight");
        assert!(ev[0]["terrorist_first_enemy"].is_number());

        // A shot by one side only is reported when the window is over.
        let mut t = Tracker::default();
        let mut xs = x.clone();
        xs.seen_age = Some(0.0);
        t.tick(0.0, &[r.clone(), xs.clone()], &ctx);
        xs.bullets = Some(25);
        t.tick(1.0, &[r.clone(), xs.clone()], &ctx);
        assert!(kinds(&t.tick(3.9, &[r.clone(), xs.clone()], &ctx), "first_contact").is_empty());
        let ev = kinds(&t.tick(4.1, &[r, xs], &ctx), "first_contact");
        assert_eq!(ev[0]["outcome"], "terrorist_only");
        assert_eq!(ev[0]["terrorist_shots"], 5);
    }

    #[test]
    fn the_first_look_with_both_sides_says_the_line_up_once() {
        let mut t = Tracker::default();
        let ctx = NOCTX();
        let r = view(1, Side::Rainbow, "R6Rainbow0", [0.0; 3]);
        let x = view(2, Side::Terrorist, "R6Terrorist0", [500.0, 0.0, 0.0]);
        assert!(kinds(&t.tick(1.0, std::slice::from_ref(&r), &ctx), "casualty_start").is_empty(), "no terrorists yet");
        let s = kinds(&t.tick(2.0, &[r.clone(), x.clone()], &ctx), "casualty_start");
        assert_eq!((s[0]["rainbow"].as_u64(), s[0]["terrorists"].as_u64()), (Some(1), Some(1)));
        assert!(kinds(&t.tick(3.0, &[r, x], &ctx), "casualty_start").is_empty(), "once");
    }

    #[test]
    fn a_reload_is_not_a_shot() {
        let mut t = Tracker::default();
        let ctx = NOCTX();
        let r = view(1, Side::Rainbow, "R6Rainbow0", [0.0; 3]);
        let mut x = view(2, Side::Terrorist, "R6Terrorist0", [500.0, 0.0, 0.0]);
        x.enemy = Some(1);
        x.seen_age = Some(0.0);
        x.bullets = Some(5);
        t.tick(0.0, &[r.clone(), x.clone()], &ctx);
        x.bullets = Some(30);
        t.tick(1.0, &[r.clone(), x.clone()], &ctx);
        assert!(t.pairs[&(1, 2)].shot[T].is_none());
    }

    #[test]
    fn a_death_carries_what_the_victim_was_doing_before_it_went_down() {
        let mut t = Tracker::default();
        let mut ctx = HashMap::new();
        ctx.insert(
            1,
            json!({"controller_class": "ECTFixAI", "state": "FollowLeader", "roe_mode": 2, "roe_speed": 0, "pace": 5,
                   "last_bump": {"by": null, "seconds_ago": null}, "ectfix": {"stuck_s": 0.0, "wait_idle_s": 3.5}}),
        );
        let mut r = view(1, Side::Rainbow, "R6Rainbow0", [0.0; 3]);
        r.yaw = 32768; // facing -X, away from the terrorist at +X
        let mut x = view(2, Side::Terrorist, "R6Terrorist0", [800.0, 0.0, 0.0]);
        x.enemy = Some(1);
        x.seen_age = Some(0.0);
        for k in 0..8 {
            t.tick(k as f32, &[r.clone(), x.clone()], &ctx);
        }
        // The terrorist fires; the victim goes down at 8.1 with a head shot, its controller gone.
        x.bullets = Some(27);
        let mut dead = r.clone();
        dead.health = 3;
        dead.enemy = None;
        dead.killer = Some(Killer { obj: 2, name: "R6Terrorist0".into(), class: "R6Terrorist".into() });
        dead.hit_part = Some(0);
        let out = t.tick(8.1, &[dead.clone(), x.clone()], &ctx);
        let d = kinds(&out, "rainbow_death");
        assert_eq!(d.len(), 1, "{out:?}");
        let d = &d[0];
        assert_eq!(d["victim"], "R6Rainbow0");
        assert_eq!(d["outcome"], "Dead");
        assert_eq!(d["hit_part"], "Head");
        assert_eq!(d["killer"]["side"], "terrorist");
        assert_eq!(d["killer"]["had_victim_as_enemy"], true);
        assert!((d["distance"].as_f64().unwrap() - 800.0).abs() < 1.0);
        assert!((d["view_off_deg"].as_f64().unwrap() - 180.0).abs() < 0.5, "{d}");
        assert_eq!(d["roe"]["mode_name"], "Recon");
        assert_eq!(d["pace"], "Run");
        assert_eq!(d["state"], "FollowLeader");
        assert_eq!(d["enemy"], Value::Null, "it had no enemy");
        assert_eq!(d["enemy_is_killer"], false);
        assert!(d["still_s"].as_f64().unwrap() >= 7.0, "stood still {d}");
        assert_eq!(d["idle_s"], 3.5);
        assert_eq!(d["wounded_before"], false);
        assert_eq!(d["contact"]["first_los"], "terrorist");
        assert_eq!(d["rainbow_alive_after"], 0);
        assert!(kinds(&t.tick(9.0, &[dead, x], &ctx), "rainbow_death").is_empty(), "reported once");
    }

    #[test]
    fn a_victim_that_was_engaging_its_killer_says_for_how_long_and_whether_it_fired() {
        let mut t = Tracker::default();
        let ctx = NOCTX();
        let mut r = view(1, Side::Rainbow, "R6Rainbow0", [0.0; 3]);
        r.enemy = Some(2);
        r.seen_age = Some(0.0);
        r.yaw = 0;
        r.health = 1;
        let mut x = view(2, Side::Terrorist, "R6Terrorist0", [300.0, 300.0, 0.0]);
        x.enemy = Some(1);
        x.seen_age = Some(0.0);
        for k in 0..30 {
            t.tick(k as f32 * 0.1, &[r.clone(), x.clone()], &ctx);
        }
        let mut dead = r.clone();
        dead.health = 2;
        dead.enemy = None;
        let out = t.tick(3.1, &[dead, x], &ctx);
        let d = &kinds(&out, "rainbow_death")[0];
        assert_eq!(d["outcome"], "Incapacitated");
        assert_eq!(d["wounded_before"], true);
        assert_eq!(d["killer"]["source"], "enemy", "no m_KilledBy: the enemy it engaged");
        assert_eq!(d["enemy_is_killer"], true);
        assert!(d["enemy_for_s"].as_f64().unwrap() >= 2.8, "{d}");
        assert_eq!(d["shots_at_enemy"], 0, "it never fired");
        assert!((d["view_off_deg"].as_f64().unwrap() - 45.0).abs() < 0.5);
    }

    #[test]
    fn the_angle_off_the_view_axis_wraps_the_short_way() {
        assert!((off_axis_deg(0, [0.0; 3], [10.0, 0.0, 0.0])).abs() < 1e-3);
        assert!((off_axis_deg(16384, [0.0; 3], [10.0, 0.0, 0.0]) - 90.0).abs() < 1e-3, "facing +Y, target +X");
        assert!((off_axis_deg(65536 - 16384, [0.0; 3], [0.0, 10.0, 0.0]) - 180.0).abs() < 1e-3);
        assert!((off_axis_deg(0, [0.0; 3], [10.0, -10.0, 0.0]) - 45.0).abs() < 1e-3);
    }

    #[test]
    fn the_switch_defaults_on_for_headless_only() {
        // The environment is shared by tests: only the default (no variable) path is judged here.
        if std::env::var_os("RS3_CASUALTY").is_none() {
            assert!(enabled(true));
            assert!(!enabled(false));
        }
    }
}
