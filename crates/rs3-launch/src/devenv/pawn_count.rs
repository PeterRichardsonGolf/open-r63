//! Pawns alive, by side: the host counts the terrorists, the Rainbow operatives and the hostages
//! of the running level and their health (`Pawn.m_eHealth`), so a frame-time series can be laid
//! against how many AI controllers still run (`pawns` event and `live.json` `pawns`, once a
//! second). Read-only on the guest.
//!
//! The object table is scanned for the three classes (subclasses included) only every
//! [`RESCAN`] (or every [`RESCAN_EMPTY`] while none is found yet, as in the menus); between
//! scans only each known pawn's health byte is read, which is about a hundred small reads.
//!
//! In the game a scan is spread over frames ([`PawnCount::step`], [`SLOTS_PER_FRAME`]): in one go
//! it held up a frame by 5 to 13 ms.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use x86_jit::Machine;

use super::guest_reflect::{Prop, PropKind, Reflect, Walk};
use super::rainbow_hit::{self, Tracker};
use super::rainbow_stuck::{self, StuckTracker};
use super::casualty::{self, Killer, Side as CSide, View};
use super::team_trace;

/// The classes counted, in the order of [`Counts::sides`]. A mod's subclass counts as its base.
pub const CLASSES: [&str; 3] = ["R6Terrorist", "R6Rainbow", "R6Hostage"];
const NAMES: [&str; 3] = ["terrorists", "rainbow", "hostages"];
/// The Rainbow side's index in [`CLASSES`].
const RAINBOW: usize = 1;
/// `Pawn.eHealth`: `HEALTH_Healthy`, `Wounded`, `Incapacitated`, `Dead`.
const HEALTH_DEAD: u8 = 3;
/// `v` with its numeric strings as numbers (the guest reader gives every value as text).
fn numbers(v: &Value) -> Value {
    match v {
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), numbers(x))).collect()),
        Value::String(t) => t.parse::<f64>().map_or_else(|_| v.clone(), |n| json!(n)),
        _ => v.clone(),
    }
}

/// Healthy or wounded: still in the fight.
fn up_health(h: u8) -> bool {
    h <= 1
}
/// Between scans of the object table while pawns are known, and while none are.
const RESCAN: Duration = Duration::from_secs(10);
const RESCAN_EMPTY: Duration = Duration::from_secs(2);
/// The slots of the object table a spread scan looks at in one frame. A mission has 100,000 to
/// 200,000 of them, so a scan is done within a second or two.
pub const SLOTS_PER_FRAME: u32 = 2048;

/// One side's pawns by health.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Side {
    pub healthy: u32,
    pub wounded: u32,
    pub incapacitated: u32,
    /// `HEALTH_Dead`, and pawns destroyed since the last scan.
    pub dead: u32,
}

impl Side {
    /// Healthy and wounded: the pawns whose AI still runs.
    pub fn alive(&self) -> u32 {
        self.healthy + self.wounded
    }
    pub fn total(&self) -> u32 {
        self.healthy + self.wounded + self.incapacitated + self.dead
    }
}

/// Terrorists, Rainbow operatives, hostages.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub sides: [Side; 3],
}

impl Counts {
    pub fn terrorists(&self) -> &Side {
        &self.sides[0]
    }

    pub fn to_json(&self) -> Value {
        let mut v = serde_json::Map::new();
        for (name, s) in NAMES.iter().zip(&self.sides) {
            v.insert(
                (*name).into(),
                json!({"alive": s.alive(), "wounded": s.wounded, "incapacitated": s.incapacitated,
                       "dead": s.dead, "total": s.total()}),
            );
        }
        Value::Object(v)
    }

    pub fn is_empty(&self) -> bool {
        self.sides.iter().all(|s| s.total() == 0)
    }
}

struct Pawn {
    side: usize,
    obj: u32,
    class: u32,
    health: Prop,
}

/// Rounds the terrorists' weapons lost, seen once a second: the sum of the drops of each live
/// terrorist's `R6EngineWeapon.m_iNbBulletsInWeapon` (a rise is a reload and is not counted, and a
/// reload inside one second hides the rounds fired before it), by the class of its controller.
/// Divided into the hits on operators it is the terrorists' hit rate, which is how a change in
/// their aim (Tango's controller, say) is measured.
#[derive(Default)]
pub struct Fire {
    last: HashMap<u32, u8>,
    pub shots: u64,
    pub by_controller: BTreeMap<String, u64>,
}

pub struct PawnCount {
    reflect: Reflect,
    fire: Fire,
    pawns: Vec<Pawn>,
    /// The game's player (its viewport), as of the last scan, and the level it was in.
    player: Option<(u32, u32)>,
    level: Option<u32>,
    scanned: Option<Instant>,
    /// Rainbow health as of the last [`PawnCount::hits`].
    rainbow: Tracker,
    /// Operators' positions for `rainbow_stuck`.
    stuck: StuckTracker,
    /// `team_trace` events on (see [`team_trace`]); off costs one test per call.
    pub trace_on: bool,
    traced: Option<Instant>,
    /// Door frames for `team_trace`, read again every [`TRACE_FRAMES`].
    trace_frames: Option<(Instant, Vec<u32>, Vec<team_trace::Frame>)>,
    /// `rainbow_death` and `first_contact` events on (see [`casualty`]); the host sets it from
    /// [`casualty::enabled`].
    pub casualty_on: bool,
    casualty: casualty::Tracker,
    /// What was read of each pawn once a second while it was up, for the death event.
    casualty_ctx: HashMap<u32, Value>,
    casualty_ctx_at: Option<Instant>,
    casualty_last_level: Option<f32>,
    props: HashMap<(u32, &'static str), Option<Prop>>,
    structs: HashMap<(u32, &'static str), Option<u32>>,
    names: HashMap<u32, (String, String)>,
    /// The collections so far when `props`, `structs` and `names` were last found right.
    known_at: u64,
    /// What the last scan cost, ms: all of it, and its longest part (one frame's).
    pub scan_ms: f64,
    pub scan_part_ms: f64,
    /// Scans are spread over frames, this many slots in each ([`PawnCount::step`]); `None`: a scan
    /// is done at once.
    pub spread: Option<u32>,
    /// The scan under way.
    walk: Option<Scan>,
    /// Classes found for others in the same scan, and what it found of them.
    extra: Vec<String>,
    found: Vec<(usize, u32, u32)>,
    /// The doors (object, class) the last scan found, for `rainbow_stuck` and `team_trace`.
    doors: Vec<(u32, u32)>,
}

/// A scan under way: the collections at its start, how often it began anew, and its cost so far (ms:
/// all of it, its longest part).
struct Scan {
    walk: Walk,
    gcs: u64,
    again: u32,
    ms: f64,
    part_ms: f64,
}

/// How often a scan begins anew before it is done in one go.
const RESTARTS: u32 = 3;

/// `team_trace` is written this often, and the level's doors read again this often.
const TRACE_EVERY: Duration = Duration::from_secs(1);
const TRACE_FRAMES: Duration = Duration::from_secs(10);

impl PawnCount {
    /// The counter, or `None` while `Core.dll`'s data is not ready (try again later).
    pub fn new(m: &mut Machine) -> Option<PawnCount> {
        Reflect::new(m).map(PawnCount::with_reflect)
    }

    pub fn with_reflect(reflect: Reflect) -> PawnCount {
        PawnCount { reflect, fire: Fire::default(), pawns: Vec::new(), player: None, level: None, scanned: None, rainbow: Tracker::default(), stuck: StuckTracker::default(), trace_on: std::env::var("RS3_TEAM_TRACE").as_deref() == Ok("1"), traced: None, trace_frames: None, casualty_on: false, casualty: casualty::Tracker::default(), casualty_ctx: HashMap::new(), casualty_ctx_at: None, casualty_last_level: None, props: HashMap::new(), structs: HashMap::new(), names: HashMap::new(), known_at: 0, scan_ms: 0.0, scan_part_ms: 0.0, spread: None, walk: None, extra: Vec::new(), found: Vec::new(), doors: Vec::new() }
    }

    /// Has the scan look for these classes too (subclasses included; `Default__X` finds the class
    /// object X, see [`Reflect::objects_of_classes`]). It neither starts a scan nor changes how
    /// often one runs, so an object that lives less than the scan's interval can be missed.
    pub fn also_find(&mut self, classes: Vec<String>) {
        self.extra = classes;
        self.found.clear();
        // The names' numbers changed: a scan under way counts by the old ones.
        self.walk = None;
    }

    /// What the last scan found of them: (class number, object, its class). Objects may have
    /// gone since: check each with [`Reflect::is_alive`] before reading it.
    pub fn found(&self) -> &[(usize, u32, u32)] {
        &self.found
    }

    /// The reader, for what [`PawnCount::found`] gives.
    pub fn reflect(&self) -> &Reflect {
        &self.reflect
    }

    /// The counts now: rescans the object table when due, then reads each pawn's health.
    pub fn counts(&mut self, m: &mut Machine, now: Instant) -> Counts {
        let due = if self.pawns.is_empty() { RESCAN_EMPTY } else { RESCAN };
        // Another level, or one that was not known at the last scan: the pawns known are not its.
        let moved = self.running_level(m).is_some_and(|l| Some(l) != self.level);
        // The first scan too: a run may start in a mission.
        let at_once = moved || self.spread.is_none() || self.scanned.is_none();
        if moved || (self.walk.is_none() && self.scanned.is_none_or(|t| now.saturating_duration_since(t) >= due)) {
            self.scanned = Some(now);
            self.start_scan(crate::staticbatch::collections(m));
            // Another level is known at once (the frame it began in is a long one anyway); what is
            // only due may take its time.
            if at_once {
                self.scan_part(m, crate::staticbatch::collections(m), u32::MAX);
            }
        }
        let mut c = Counts::default();
        let mut kept = Vec::with_capacity(self.pawns.len());
        for p in std::mem::take(&mut self.pawns) {
            if !self.reflect.is_alive(m, p.obj, p.class) {
                // Destroyed or freed since the scan: it is gone, not a corpse.
                continue;
            }
            let side = &mut c.sides[p.side];
            match self.reflect.read(m, p.obj, &p.health).and_then(|s| s.parse::<u8>().ok()) {
                Some(0) => side.healthy += 1,
                Some(1) => side.wounded += 1,
                Some(2) => side.incapacitated += 1,
                Some(HEALTH_DEAD) => side.dead += 1,
                _ => {}
            }
            kept.push(p);
        }
        self.pawns = kept;
        c
    }

    /// One frame's part of the scan under way, when scans are spread. Call every frame.
    pub fn step(&mut self, m: &mut Machine) {
        if let Some(slots) = self.spread {
            self.scan_part(m, crate::staticbatch::collections(m), slots);
        }
    }

    /// `rainbow_hit` events: one for each Rainbow pawn whose health got worse since the last call
    /// (see [`rainbow_hit`]). Call right after [`PawnCount::counts`], which drops the pawns that
    /// are gone.
    pub fn hits(&mut self, m: &mut Machine) -> Vec<Value> {
        let mut out = Vec::new();
        let mut live = Vec::new();
        for p in self.pawns.iter().filter(|p| p.side == RAINBOW) {
            live.push(p.obj);
            let Some(health) = self.reflect.read(m, p.obj, &p.health).and_then(|s| s.parse::<u8>().ok()) else { continue };
            if let Some((before, after)) = self.rainbow.observe(p.obj, health) {
                let prior = self.rainbow.recall(p.obj).cloned();
                let mut ev = rainbow_hit::describe(&self.reflect, m, p.obj, p.class, before, after, prior.as_ref());
                // A killer's visibility is the team's: did a surviving operator, engaged with it,
                // see it within the last second?
                if ev["instigator"]["source"] == "killed_by"
                    && let Some(killer) = rainbow_hit::killed_by(&self.reflect, m, p.obj)
                {
                    let mut seen: Option<bool> = None;
                    for w in self.pawns.iter().filter(|w| w.side == RAINBOW && w.obj != p.obj) {
                        match rainbow_hit::saw_recently(&self.reflect, m, w.obj, killer) {
                            Some(true) => {
                                seen = Some(true);
                                break;
                            }
                            Some(false) => seen = Some(false),
                            None => {}
                        }
                    }
                    ev["instigator"]["visible"] = seen.map_or(serde_json::Value::Null, Into::into);
                }
                out.push(ev);
            }
            // While the pawn is up its controller and enemy are intact: keep them for the hit.
            if health <= 1 {
                let now = rainbow_hit::read(&self.reflect, m, p.obj, p.class, health, health);
                self.rainbow.remember(p.obj, now);
            }
        }
        self.rainbow.retain(&live);
        out
    }

    /// `rainbow_stuck` events: operators whose controller is in a moving state but who have not
    /// left a 50 unit circle for 4 s (see [`rainbow_stuck`]). Call with [`PawnCount::hits`].
    pub fn stuck(&mut self, m: &mut Machine, now: Instant) -> Vec<Value> {
        let mut out = Vec::new();
        let mut live = Vec::new();
        let rainbow: Vec<(u32, u32)> = self.pawns.iter().filter(|p| p.side == RAINBOW).map(|p| (p.obj, p.class)).collect();
        for &(obj, class) in &rainbow {
            live.push(obj);
            let Some(v) = rainbow_hit::stuck_fields(&self.reflect, m, obj, class, &[], &[]).as_object().cloned() else { continue };
            let (Some(pos), Some(state)) = (v.get("pos").and_then(|p| serde_json::from_value::<[f32; 3]>(p.clone()).ok()), v.get("state").and_then(|s| s.as_str()))
            else {
                continue;
            };
            let moving = rainbow_stuck::is_moving_state(state);
            let Some(secs) = self.stuck.observe(obj, pos, moving, now) else { continue };
            if out.len() >= rainbow_stuck::MAX_PER_CALL {
                break;
            }
            let doors = self.doors(m);
            let mates: Vec<u32> = rainbow.iter().map(|&(o, _)| o).collect();
            let mut ev = rainbow_hit::stuck_fields(&self.reflect, m, obj, class, &doors, &mates);
            ev["stuck_s"] = json!(secs);
            out.push(ev);
        }
        self.stuck.retain(&live);
        out
    }

    /// `team_trace` events: one per Rainbow operator, once a second while [`PawnCount::trace_on`]
    /// (see [`team_trace`]). Call with [`PawnCount::hits`].
    pub fn trace(&mut self, m: &mut Machine, now: Instant) -> Vec<Value> {
        if !self.trace_on || self.traced.is_some_and(|t| now.saturating_duration_since(t) < TRACE_EVERY) {
            return Vec::new();
        }
        self.traced = Some(now);
        let rainbow: Vec<(u32, u32)> = self.pawns.iter().filter(|p| p.side == RAINBOW).map(|p| (p.obj, p.class)).collect();
        if rainbow.is_empty() {
            return Vec::new();
        }
        if self.trace_frames.as_ref().is_none_or(|(t, ..)| now.saturating_duration_since(*t) >= TRACE_FRAMES) {
            let doors = self.doors(m);
            let frames = team_trace::frames(&self.reflect, m, &doors);
            self.trace_frames = Some((now, doors, frames));
        }
        let Some((_, doors, frames)) = self.trace_frames.clone() else { return Vec::new() };
        let mates: Vec<u32> = rainbow.iter().map(|&(o, _)| o).collect();
        rainbow.iter().map(|&(o, c)| team_trace::describe(&self.reflect, m, o, c, &doors, &frames, &mates)).collect()
    }

    /// The rotating doors of the last scan that are still there. A pass over the object table for
    /// them alone was several ms on the frame of each operator held up.
    fn doors(&self, m: &mut Machine) -> Vec<u32> {
        self.doors.iter().filter(|&&(o, c)| self.reflect.is_alive(m, o, c)).map(|&(o, _)| o).collect()
    }

    /// Drops what is known of classes and objects by their address when the garbage was collected
    /// since: another may be in that place.
    fn fresh(&mut self, m: &Machine) {
        let now = crate::staticbatch::collections(m);
        if std::mem::replace(&mut self.known_at, now) != now {
            self.forget();
        }
    }

    fn forget(&mut self) {
        self.props.clear();
        self.structs.clear();
        self.names.clear();
    }

    /// The names of `obj` and of its class.
    fn names_of(&mut self, m: &mut Machine, obj: u32, class: u32) -> (String, String) {
        self.fresh(m);
        if let Some(n) = self.names.get(&obj) {
            return n.clone();
        }
        let n = (self.reflect.object_name(m, obj).unwrap_or_default(), self.reflect.object_name(m, class).unwrap_or_default());
        self.names.insert(obj, n.clone());
        n
    }

    fn cprop(&mut self, m: &mut Machine, class: u32, name: &'static str, kind: PropKind) -> Option<Prop> {
        self.fresh(m);
        if let Some(p) = self.props.get(&(class, name)) {
            return *p;
        }
        let p = self.reflect.find_property(m, class, name).filter(|p| p.kind == kind);
        self.props.insert((class, name), p);
        p
    }

    fn cstruct(&mut self, m: &mut Machine, class: u32, name: &'static str) -> Option<u32> {
        self.fresh(m);
        if let Some(p) = self.structs.get(&(class, name)) {
            return *p;
        }
        let p = self.reflect.find_struct(m, class, name);
        self.structs.insert((class, name), p);
        p
    }

    /// An object property of `obj`.
    fn cref(&mut self, m: &mut Machine, obj: u32, name: &'static str) -> Option<u32> {
        let c = self.reflect.class_of(m, obj)?;
        let p = self.cprop(m, c, name, PropKind::Object)?;
        self.reflect.read_ref(m, obj, &p)
    }

    fn cbyte(&mut self, m: &mut Machine, obj: u32, name: &'static str) -> Option<u8> {
        let c = self.reflect.class_of(m, obj)?;
        let p = self.cprop(m, c, name, PropKind::Byte)?;
        self.reflect.read(m, obj, &p).and_then(|s| s.parse().ok())
    }

    fn cfloat(&mut self, m: &mut Machine, obj: u32, name: &'static str) -> Option<f32> {
        let c = self.reflect.class_of(m, obj)?;
        let p = self.cprop(m, c, name, PropKind::Float)?;
        self.reflect.read_f32(m, obj, &p)
    }

    /// The level clock, from `pawn`'s `Level`.
    fn level_time(&mut self, m: &mut Machine, pawn: u32) -> Option<f32> {
        let level = self.cref(m, pawn, "Level")?;
        self.cfloat(m, level, "TimeSeconds")
    }

    /// What the death event wants of a pawn that is up, read once a second: its controller's class
    /// and state and, for an operator, the team's rules of engagement, its pace, last bump and ECT
    /// patch counters.
    fn casualty_context(&mut self, m: &mut Machine, side: usize, obj: u32, class: u32) -> Value {
        if side != RAINBOW {
            let c = self.cref(m, obj, "Controller");
            return json!({
                "controller_class": c.and_then(|c| self.reflect.class_name(m, c)),
                "state": c.and_then(|c| self.reflect.state_name(m, c)),
            });
        }
        let sf = rainbow_hit::stuck_fields(&self.reflect, m, obj, class, &[], &[]);
        let rd = rainbow_hit::read(&self.reflect, m, obj, class, 0, 0);
        json!({
            "controller_class": sf["controller_class"],
            "state": sf["state"],
            "roe_mode": rd["team_state"]["movement_mode"],
            "roe_speed": rd["team_state"]["movement_speed"],
            "pace": self.cbyte(m, obj, "m_eMovementPace"),
            "last_bump": sf["last_bump"],
            "ectfix": numbers(&sf["ectfix"]),
        })
    }

    /// `rainbow_death` and `first_contact` events (see [`casualty`]): a look at every Rainbow and
    /// terrorist pawn every [`casualty::STEP`] level seconds, none while the level clock stands
    /// still. Call every frame after [`PawnCount::counts`].
    pub fn casualty(&mut self, m: &mut Machine, now: Instant) -> Vec<(&'static str, Value)> {
        if !self.casualty_on || self.pawns.is_empty() {
            return Vec::new();
        }
        let pawns: Vec<(usize, u32, u32, Prop)> = self.pawns.iter().filter(|p| p.side != 2).map(|p| (p.side, p.obj, p.class, p.health)).collect();
        let Some(level) = pawns.first().and_then(|p| self.level_time(m, p.1)) else { return Vec::new() };
        // A look every `casualty::STEP` level seconds (so a fixed-rate run has the same looks on any
        // machine); a level clock that went back (a new level) starts again.
        if self.casualty_last_level.is_some_and(|l| level >= l && level - l < casualty::STEP) {
            return Vec::new();
        }
        self.casualty_last_level = Some(level);
        let ctx_due = self.casualty_ctx_at.is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(1));
        if ctx_due {
            self.casualty_ctx_at = Some(now);
        }
        let mut views = Vec::with_capacity(pawns.len());
        for (side, obj, class, health_p) in pawns {
            if !self.reflect.is_alive(m, obj, class) {
                continue;
            }
            let Some(health) = self.reflect.read(m, obj, &health_p).and_then(|s| s.parse::<u8>().ok()) else { continue };
            let (name, cname) = self.names_of(m, obj, class);
            let pos = self.cstruct(m, class, "Location").and_then(|o| self.reflect.read_vec3(m, obj, o));
            let rot = self.cstruct(m, class, "Rotation").and_then(|o| self.reflect.read_rot(m, obj, o));
            let ctl = self.cref(m, obj, "Controller");
            let enemy = ctl.and_then(|c| self.cref(m, c, "Enemy"));
            let seen_age = ctl.and_then(|c| self.cfloat(m, c, "LastSeenTime")).map(|t| level - t);
            let bullets = self.cref(m, obj, "EngineWeapon").and_then(|w| self.cbyte(m, w, "m_iNbBulletsInWeapon"));
            let (killer, hit_part) = if up_health(health) {
                (None, None)
            } else {
                let k = self.cref(m, obj, "m_KilledBy").map(|k| Killer {
                    obj: k,
                    name: self.reflect.object_name(m, k).unwrap_or_default(),
                    class: self.reflect.class_name(m, k).unwrap_or_default(),
                });
                (k, self.cbyte(m, obj, "m_eLastHitPart"))
            };
            if ctx_due && up_health(health) {
                let c = self.casualty_context(m, side, obj, class);
                self.casualty_ctx.insert(obj, c);
            }
            let Some(pos) = pos else { continue };
            views.push(View {
                obj,
                side: if side == RAINBOW { CSide::Rainbow } else { CSide::Terrorist },
                name,
                class: cname,
                pos,
                yaw: rot.map_or(0, |r| r[1]),
                health,
                enemy,
                seen_age,
                bullets,
                killer,
                hit_part,
            });
        }
        let live: Vec<u32> = views.iter().map(|v| v.obj).collect();
        self.casualty_ctx.retain(|o, _| live.contains(o));
        self.casualty.tick(level, &views, &self.casualty_ctx).into_iter().map(|(k, mut v)| {
            v["level_time"] = level.into();
            (k, v)
        }).collect()
    }

    /// Updates and returns the terrorists' fire count (see [`Fire`]). Call right after
    /// [`PawnCount::counts`].
    pub fn fire(&mut self, m: &mut Machine) -> &Fire {
        let mut live = Vec::new();
        let terrorists: Vec<(u32, u32, Prop)> =
            self.pawns.iter().filter(|p| p.side == 0).map(|p| (p.obj, p.class, p.health)).collect();
        for (obj, class, health) in terrorists {
            if self.reflect.read(m, obj, &health).and_then(|s| s.parse::<u8>().ok()).is_none_or(|h| h > 1) {
                continue;
            }
            live.push(obj);
            let Some(ew) = self.reflect.find_property(m, class, "EngineWeapon").filter(|p| p.kind == PropKind::Object) else { continue };
            let Some(weapon) = self.reflect.read_ref(m, obj, &ew) else { continue };
            let Some(wclass) = self.reflect.class_of(m, weapon) else { continue };
            let Some(bp) = self.reflect.find_property(m, wclass, "m_iNbBulletsInWeapon").filter(|p| p.kind == PropKind::Byte) else { continue };
            let Some(now) = self.reflect.read(m, weapon, &bp).and_then(|s| s.parse::<u8>().ok()) else { continue };
            if let Some(&before) = self.fire.last.get(&obj)
                && now < before
            {
                let n = u64::from(before - now);
                self.fire.shots += n;
                let ctl = self
                    .reflect
                    .find_property(m, class, "Controller")
                    .and_then(|cp| self.reflect.read_ref(m, obj, &cp))
                    .and_then(|c| self.reflect.class_name(m, c))
                    .unwrap_or_else(|| "none".into());
                *self.fire.by_controller.entry(ctl).or_default() += n;
            }
            self.fire.last.insert(obj, now);
        }
        self.fire.last.retain(|k, _| live.contains(k));
        &self.fire
    }

    /// The `LevelInfo` of the level the player is in: `Viewport.Actor.Level`. `None` while there
    /// is no viewport or it has no live controller in a live level (a level change, a failed start).
    fn running_level(&mut self, m: &mut Machine) -> Option<u32> {
        let player = self.player.filter(|&(o, c)| self.reflect.is_live(m, o, c))?;
        self.level_of(m, player)
    }

    /// The `LevelInfo` of this viewport's controller, both alive.
    fn level_of(&mut self, m: &mut Machine, (player, class): (u32, u32)) -> Option<u32> {
        let p = self.cprop(m, class, "Actor", PropKind::Object)?;
        let actor = self.reflect.read_ref(m, player, &p)?;
        let class = self.reflect.class_of(m, actor)?;
        if !self.reflect.is_alive(m, actor, class) {
            return None;
        }
        let level = self.cref(m, actor, "Level")?;
        let class = self.reflect.class_of(m, level)?;
        self.reflect.is_alive(m, level, class).then_some(level)
    }

    /// Whether this viewport has a controller.
    fn has_actor(&mut self, m: &mut Machine, (player, class): (u32, u32)) -> bool {
        self.cprop(m, class, "Actor", PropKind::Object).is_some_and(|p| self.reflect.read_ref(m, player, &p).is_some())
    }

    /// The classes a scan looks for: the pawns' ([`CLASSES`]), the ones asked for with
    /// [`PawnCount::also_find`], the doors and the player.
    fn scan_names(&self) -> Vec<&str> {
        CLASSES.into_iter().chain(self.extra.iter().map(String::as_str)).chain(["R6IORotatingDoor", "Viewport"]).collect()
    }

    /// `gcs`: the collections so far.
    fn start_scan(&mut self, gcs: u64) {
        // Names and classes may have been freed and reused since the last scan.
        self.reflect.forget();
        self.forget();
        self.walk = Some(Scan { walk: self.reflect.walk(&self.scan_names()), gcs, again: 0, ms: 0.0, part_ms: 0.0 });
    }

    /// Goes on with the scan under way; at its end what it found takes the last one's place.
    fn scan_part(&mut self, m: &mut Machine, gcs: u64, slots: u32) {
        // A collection ran: a class it knows by its address may be another now.
        if let Some(again) = self.walk.as_ref().filter(|s| s.gcs != gcs).map(|s| s.again + 1) {
            self.start_scan(gcs);
            self.walk.iter_mut().for_each(|s| s.again = again);
        }
        let Some(mut scan) = self.walk.take() else { return };
        let started = Instant::now();
        let slots = if scan.again >= RESTARTS { u32::MAX } else { slots };
        let done = self.reflect.step(m, &mut scan.walk, slots);
        if done {
            self.finish_scan(m, std::mem::take(&mut scan.walk.out));
        }
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        scan.ms += ms;
        scan.part_ms = scan.part_ms.max(ms);
        if done {
            (self.scan_ms, self.scan_part_ms) = (scan.ms, scan.part_ms);
        } else {
            self.walk = Some(scan);
        }
    }

    /// Keeps the pawns of the level the player is in (all of them while that is not known): a
    /// map can stay in memory after the next one has loaded, and its pawns are not in play.
    fn finish_scan(&mut self, m: &mut Machine, found: Vec<(usize, u32, u32)>) {
        let mut pawns = Vec::new();
        self.found.clear();
        self.doors.clear();
        let (door, player) = (CLASSES.len() + self.extra.len(), CLASSES.len() + self.extra.len() + 1);
        let mut viewports = Vec::new();
        for (side, obj, class) in found {
            // The game ran since a spread scan came by here.
            if self.spread.is_some() && !self.reflect.is_alive(m, obj, class) {
                continue;
            }
            if side == player {
                viewports.push((obj, class));
                continue;
            }
            if side == door {
                self.doors.push((obj, class));
                continue;
            }
            if let Some(k) = side.checked_sub(CLASSES.len()) {
                self.found.push((k, obj, class));
                continue;
            }
            if let Some(health) = self.reflect.find_property(m, class, "m_eHealth").filter(|p| p.kind == PropKind::Byte) {
                pawns.push(Pawn { side, obj, class, health });
            }
        }
        self.forget();
        // A network connection is a `Player` too, with the controller of the client at its other
        // end or none: only a viewport is the player at this machine. One whose controller is
        // dead counts only when no other has a live one.
        let live = viewports.iter().copied().find(|&v| self.level_of(m, v).is_some());
        let any = live.or_else(|| viewports.iter().copied().find(|&v| self.has_actor(m, v)));
        self.player = any.or(viewports.first().copied());
        self.level = self.running_level(m);
        if let Some(level) = self.level {
            pawns.retain(|p| self.cref(m, p.obj, "Level").is_none_or(|l| l == level));
        }
        self.pawns = pawns;
    }

    /// One line for the F10 overlay.
    pub fn line(c: &Counts) -> String {
        let t = c.terrorists();
        let r = &c.sides[1];
        format!("pawns: terrorists {}/{}  rainbow {}/{}", t.alive(), t.total(), r.alive(), r.total())
    }
}

#[cfg(test)]
mod tests {
    use super::super::guest_reflect::{layout, world};
    use super::*;

    const HEALTH_AT: u32 = 0x60;

    /// A world with pawn classes under `Actor`, `m_eHealth` a byte at 0x60.
    struct Pawns {
        w: world::World,
        terrorist: u32,
        rainbow: u32,
        ect: u32,
    }

    fn pawns() -> Pawns {
        let mut w = world::World::new();
        let class_class = w.m.mem().read_u32(w.actor_class + layout::OBJ_CLASS).unwrap();
        let byte = {
            // A ByteProperty class exists from `World::new`: take it from `eMode`'s property.
            let base = w.base;
            let child = w.m.mem().read_u32(base + layout::STRUCT_CHILDREN).unwrap();
            let mut f = child;
            let mut found = 0;
            while f != 0 {
                let name = w.m.mem().read_u32(f + layout::OBJ_NAME).unwrap();
                if w.name("eMode") == name {
                    found = w.m.mem().read_u32(f + layout::OBJ_CLASS).unwrap();
                }
                f = w.m.mem().read_u32(f + layout::FIELD_NEXT).unwrap();
            }
            found
        };
        let actor = w.actor_class;
        let pawn = w.class("Pawn", actor);
        w.set(pawn + layout::OBJ_CLASS, class_class);
        w.prop(pawn, "m_eHealth", byte, HEALTH_AT, 0);
        let sub = |w: &mut world::World, n: &str, sup: u32| {
            let c = w.class(n, sup);
            w.set(c + layout::OBJ_CLASS, class_class);
            c
        };
        let terrorist = sub(&mut w, "R6Terrorist", pawn);
        let rainbow = sub(&mut w, "R6Rainbow", pawn);
        let ect = sub(&mut w, "ECT_Terrorist", terrorist);
        Pawns { w, terrorist, rainbow, ect }
    }

    fn counter(p: &mut Pawns) -> PawnCount {
        let ge = p.w.get_entry;
        PawnCount::with_reflect(Reflect::probe_at(&mut p.w.m, world::OBJECTS, ge).unwrap())
    }

    #[test]
    fn numeric_strings_become_numbers_and_other_text_stays() {
        let v = numbers(&json!({"stuck_s": "1.5", "enabled": true, "name": "ECTFixAI", "n": {"k": "3"}}));
        assert_eq!(v["stuck_s"], 1.5);
        assert_eq!(v["enabled"], true);
        assert_eq!(v["name"], "ECTFixAI");
        assert_eq!(v["n"]["k"], 3.0);
    }

    #[test]
    fn counts_each_side_by_health_with_subclasses() {
        let mut p = pawns();
        let (t, r, e) = (p.terrorist, p.rainbow, p.ect);
        let t0 = p.w.object("T0", t);
        let t1 = p.w.object("T1", t);
        let t2 = p.w.object("T2", e);
        let t3 = p.w.object("T3", t);
        let r0 = p.w.object("R0", r);
        p.w.m.mem_mut().write_u8(t1 + HEALTH_AT, 1).unwrap();
        p.w.m.mem_mut().write_u8(t2 + HEALTH_AT, 3).unwrap();
        p.w.m.mem_mut().write_u8(t3 + HEALTH_AT, 2).unwrap();
        let _ = (t0, r0);
        let mut c = counter(&mut p);
        let counts = c.counts(&mut p.w.m, Instant::now());
        let t = counts.terrorists();
        assert_eq!((t.healthy, t.wounded, t.incapacitated, t.dead), (1, 1, 1, 1), "{counts:?}");
        assert_eq!(t.alive(), 2);
        assert_eq!(t.total(), 4);
        assert_eq!(counts.sides[1].healthy, 1, "one operative");
        assert_eq!(counts.sides[2].total(), 0, "no hostages");
        assert_eq!(counts.to_json()["terrorists"]["alive"], 2);
    }

    #[test]
    fn the_doors_come_from_the_pawns_scan_and_a_destroyed_one_is_left_out() {
        let mut p = pawns();
        let class_class = p.w.m.mem().read_u32(p.terrorist + layout::OBJ_CLASS).unwrap();
        let actor = p.w.actor_class;
        let class = p.w.class("R6IORotatingDoor", actor);
        p.w.set(class + layout::OBJ_CLASS, class_class);
        let (a, b) = (p.w.object("Door0", class), p.w.object("Door1", class));
        let t = p.terrorist;
        p.w.object("T0", t);
        let mut c = counter(&mut p);
        assert_eq!(c.counts(&mut p.w.m, Instant::now()).terrorists().total(), 1, "a door is no pawn");
        let scans = c.reflect().scans.get();
        assert_eq!(c.doors(&mut p.w.m), [a, b]);
        // `Destroy` sets `bDeleteMe` (mask 2 at 0x58).
        p.w.set(a + 0x58, 2);
        assert_eq!(c.doors(&mut p.w.m), [b]);
        assert_eq!(c.reflect().scans.get(), scans, "the object table was walked again");
    }

    /// Two levels with a terrorist each (`a` in `old`, `b` in `new`), and the `Player` classes.
    struct Levels {
        p: Pawns,
        old: u32,
        new: u32,
        a: u32,
        b: u32,
        viewport: u32,
        connection: u32,
    }

    fn levels() -> Levels {
        let mut p = pawns();
        let (t, objp, actor_class, object) = (p.terrorist, p.w.obj_prop, p.w.actor_class, p.w.base);
        let class_class = p.w.m.mem().read_u32(actor_class + layout::OBJ_CLASS).unwrap();
        p.w.prop(actor_class, "Level", objp, 0x64, 0);
        let mut class = |name: &str, sup: u32| {
            let c = p.w.class(name, sup);
            p.w.set(c + layout::OBJ_CLASS, class_class);
            c
        };
        let player = class("Player", object);
        let viewport = class("Viewport", player);
        let viewport = class("WindowsViewport", viewport);
        let connection = class("NetConnection", player);
        p.w.prop(player, "Actor", objp, 0x60, 0);
        let (old, new) = (p.w.object("LevelInfo0", actor_class), p.w.object("LevelInfo1", actor_class));
        let (a, b) = (p.w.object("T0", t), p.w.object("T1", t));
        p.w.set(a + 0x64, old);
        p.w.set(b + 0x64, new);
        Levels { p, old, new, a, b, viewport, connection }
    }

    impl Levels {
        /// A controller in `level`, held by a new `Player` of `class`.
        fn player(&mut self, name: &str, class: u32, level: u32) -> (u32, u32) {
            let actor_class = self.p.w.actor_class;
            let controller = self.p.w.object(&format!("{name}C"), actor_class);
            self.p.w.set(controller + 0x64, level);
            let player = self.p.w.object(name, class);
            self.p.w.set(player + 0x60, controller);
            (player, controller)
        }
    }

    fn objs(c: &PawnCount) -> Vec<u32> {
        c.pawns.iter().map(|p| p.obj).collect()
    }

    #[test]
    fn only_the_pawns_of_the_players_level_count() {
        let mut l = levels();
        let (viewport, new) = (l.viewport, l.new);
        let (player, controller) = l.player("Viewport0", viewport, new);
        l.p.w.set(player + 0x60, 0);
        let mut c = counter(&mut l.p);
        let now = Instant::now();
        assert_eq!(c.counts(&mut l.p.w.m, now).terrorists().total(), 2, "no controller: the level is not known");
        // The level becomes known: at once, not at the next scan.
        l.p.w.set(player + 0x60, controller);
        assert_eq!(c.counts(&mut l.p.w.m, now + Duration::from_secs(1)).terrorists().total(), 1);
        assert_eq!(objs(&c), [l.b]);
        // The player goes to the other level: its pawns at once too.
        l.p.w.set(controller + 0x64, l.old);
        assert_eq!(c.counts(&mut l.p.w.m, now + Duration::from_secs(2)).terrorists().total(), 1);
        assert_eq!(objs(&c), [l.a]);
        // No change, no scan.
        let scans = c.reflect().scans.get();
        c.counts(&mut l.p.w.m, now + Duration::from_secs(3));
        assert_eq!(c.reflect().scans.get(), scans);
    }

    #[test]
    fn a_network_connection_is_not_the_player_here() {
        let mut l = levels();
        let (viewport, connection, old, new) = (l.viewport, l.connection, l.old, l.new);
        l.player("Viewport0", viewport, new);
        // Made later, so later in the table: a client's controller, and a connection with none.
        l.player("Connection0", connection, old);
        l.p.w.object("Connection1", connection);
        let mut c = counter(&mut l.p);
        c.counts(&mut l.p.w.m, Instant::now());
        assert_eq!(objs(&c), [l.b]);
    }

    #[test]
    fn of_two_viewports_the_one_with_a_controller_counts() {
        for empty_first in [true, false] {
            let mut l = levels();
            let (viewport, new) = (l.viewport, l.new);
            if empty_first {
                l.p.w.object("Viewport0", viewport);
            }
            l.player("Viewport1", viewport, new);
            if !empty_first {
                l.p.w.object("Viewport2", viewport);
            }
            let mut c = counter(&mut l.p);
            c.counts(&mut l.p.w.m, Instant::now());
            assert_eq!(objs(&c), [l.b], "empty first: {empty_first}");
        }
    }

    #[test]
    fn of_two_viewports_the_one_with_a_live_controller_counts() {
        for dead_first in [true, false] {
            let mut l = levels();
            let (viewport, old, new) = (l.viewport, l.old, l.new);
            let mut dead = 0;
            for (name, is_dead) in [("Viewport0", dead_first), ("Viewport1", !dead_first)] {
                let (_, controller) = l.player(name, viewport, if is_dead { old } else { new });
                if is_dead {
                    dead = controller;
                }
            }
            // `Destroy` has marked it (`bDeleteMe`).
            l.p.w.set(dead + 0x58, 2);
            let mut c = counter(&mut l.p);
            c.counts(&mut l.p.w.m, Instant::now());
            assert_eq!(objs(&c), [l.b], "dead first: {dead_first}");
        }
    }

    #[test]
    fn a_destroyed_controller_or_a_dead_level_names_no_level() {
        let mut l = levels();
        let (viewport, old, new) = (l.viewport, l.old, l.new);
        let (_, controller) = l.player("Viewport0", viewport, old);
        // `Destroy` has marked the controller (`bDeleteMe`): its level is not the running one.
        l.p.w.set(controller + 0x58, 2);
        let mut c = counter(&mut l.p);
        let now = Instant::now();
        assert_eq!(c.counts(&mut l.p.w.m, now).terrorists().total(), 2, "not known: all of them");
        // A live controller whose level a collection has marked unreachable.
        l.p.w.set(controller + 0x58, 0);
        let flags = l.p.w.m.mem().read_u32(old + layout::OBJ_FLAGS).unwrap();
        l.p.w.set(old + layout::OBJ_FLAGS, flags | layout::RF_UNREACHABLE);
        assert_eq!(c.counts(&mut l.p.w.m, now + Duration::from_secs(10)).terrorists().total(), 2);
        // Its memory reused: what stands where `Level` was is not an object.
        l.p.w.set(controller + 0x64, 0x1234);
        assert_eq!(c.counts(&mut l.p.w.m, now + Duration::from_secs(20)).terrorists().total(), 2);
        l.p.w.set(controller + 0x64, new);
        c.counts(&mut l.p.w.m, now + Duration::from_secs(21));
        assert_eq!(objs(&c), [l.b]);
    }

    #[test]
    fn extra_classes_share_one_scan() {
        let mut p = pawns();
        let (t, base) = (p.terrorist, p.w.base);
        p.w.object("T0", t);
        let (a, b, derived) = (p.w.a, p.w.b, p.w.derived);
        let now = Instant::now();
        let plain = counter(&mut p).counts(&mut p.w.m, now);
        let mut c = counter(&mut p);
        c.also_find(vec!["Base".into(), "R6Terrorist".into()]);
        assert_eq!(c.counts(&mut p.w.m, now), plain, "the same pawns");
        assert_eq!(c.reflect().scans.get(), 1);
        let found = c.found().to_vec();
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found.contains(&(0, a, derived)) && found.contains(&(0, b, base)), "{found:?}");
        assert!(found.iter().any(|&(k, _, class)| (k, class) == (1, t)), "a pawn class can be asked for too");
        // Between scans nothing is looked for.
        p.w.object("Base1", base);
        c.counts(&mut p.w.m, now + Duration::from_secs(5));
        assert_eq!((c.reflect().scans.get(), c.found().len()), (1, 3));
        c.counts(&mut p.w.m, now + Duration::from_secs(10));
        assert_eq!((c.reflect().scans.get(), c.found().len()), (2, 4));
    }

    #[test]
    fn a_death_shows_between_scans_and_a_destroyed_pawn_leaves() {
        let mut p = pawns();
        let t = p.terrorist;
        let a = p.w.object("T0", t);
        let b = p.w.object("T1", t);
        let mut c = counter(&mut p);
        let now = Instant::now();
        assert_eq!(c.counts(&mut p.w.m, now).terrorists().alive(), 2);
        // No rescan within RESCAN: the health bytes are re-read.
        p.w.m.mem_mut().write_u8(a + HEALTH_AT, 3).unwrap();
        let later = now + Duration::from_secs(1);
        let counts = c.counts(&mut p.w.m, later);
        assert_eq!((counts.terrorists().alive(), counts.terrorists().dead), (1, 1));
        // `Destroy` sets RF_DESTROYED-like state; here the object table slot is cleared.
        let flags = p.w.m.mem().read_u32(b + layout::OBJ_FLAGS).unwrap();
        p.w.set(b + layout::OBJ_FLAGS, flags | layout::RF_DESTROYED);
        let counts = c.counts(&mut p.w.m, later + Duration::from_secs(1));
        assert_eq!(counts.terrorists().total(), 1, "the destroyed pawn left: {counts:?}");
    }

    #[test]
    fn a_spread_scan_does_a_part_each_frame_and_ends_with_the_same_pawns() {
        let mut p = pawns();
        let (t, r) = (p.terrorist, p.rainbow);
        p.w.object("T0", t);
        let mut c = counter(&mut p);
        c.spread = Some(10);
        let now = Instant::now();
        let frames = |c: &mut PawnCount, p: &mut Pawns| {
            let mut n = 0;
            while c.walk.is_some() {
                c.step(&mut p.w.m);
                n += 1;
            }
            n
        };
        assert_eq!(c.counts(&mut p.w.m, now).terrorists().total(), 1, "the run's first scan is done at once");
        assert_eq!(c.counts(&mut p.w.m, now + Duration::from_secs(1)).terrorists().total(), 1);
        c.step(&mut p.w.m);
        assert_eq!(c.reflect().scans.get(), 1, "none is due");
        // The next one: until it ends the pawns of the last one are counted.
        p.w.object("R0", r);
        let gone = p.w.object("T1", t);
        for k in 0..30 {
            p.w.object(&format!("Filler{k}"), 0);
        }
        assert_eq!(c.counts(&mut p.w.m, now + Duration::from_secs(10)).terrorists().total(), 1);
        let slots = c.reflect().object_count(&p.w.m);
        let mut before = 0;
        while !c.walk.as_ref().expect("still under way").walk.out.iter().any(|f| f.1 == gone) {
            c.step(&mut p.w.m);
            before += 1;
        }
        // Destroyed after the scan came by (`bDeleteMe`, mask 2 at 0x58).
        p.w.set(gone + 0x58, 2);
        assert_eq!(before + frames(&mut c, &mut p), slots.div_ceil(10));
        assert_eq!(objs(&c).len(), 2, "one terrorist and one operative");
        assert!(!objs(&c).contains(&gone));
        assert!(c.scan_ms >= c.scan_part_ms && c.scan_part_ms > 0.0);
    }

    #[test]
    fn what_is_known_by_address_goes_with_a_collection_between_two_scans() {
        let mut p = pawns();
        let (t, actor) = (p.terrorist, p.w.actor_class);
        let obj = p.w.object("T0", t);
        crate::staticbatch::set_counted(&mut p.w.m, Some(1));
        let mut c = counter(&mut p);
        c.counts(&mut p.w.m, Instant::now());
        let at = |c: &mut PawnCount, p: &mut Pawns| {
            let health = c.cprop(&mut p.w.m, t, "iHealth", PropKind::Int).map(|x| x.offset);
            (health, c.cstruct(&mut p.w.m, t, "Late"), c.names_of(&mut p.w.m, obj, t).0)
        };
        assert_eq!(at(&mut c, &mut p), (Some(0x5c), None, "T0".into()));
        // Other things in the same places.
        let mut f = p.w.m.mem().read_u32(actor + layout::STRUCT_CHILDREN).unwrap();
        while p.w.m.mem().read_u32(f + layout::PROP_OFFSET).unwrap() != 0x5c {
            f = p.w.m.mem().read_u32(f + layout::FIELD_NEXT).unwrap();
        }
        p.w.set(f + layout::PROP_OFFSET, 0x70);
        let other = p.w.name("Other");
        p.w.set(obj + layout::OBJ_NAME, other);
        c.structs.insert((t, "Late"), Some(0x99));
        assert_eq!(at(&mut c, &mut p), (Some(0x5c), Some(0x99), "T0".into()), "kept in play");
        crate::staticbatch::set_counted(&mut p.w.m, Some(2));
        assert_eq!(at(&mut c, &mut p), (Some(0x70), None, "Other".into()));
        // The start of a scan drops it as well.
        p.w.set(f + layout::PROP_OFFSET, 0x74);
        c.start_scan(2);
        assert!(c.props.is_empty() && c.structs.is_empty() && c.names.is_empty());
    }

    #[test]
    fn a_spread_scan_begins_anew_when_the_garbage_was_collected() {
        let mut p = pawns();
        let t = p.terrorist;
        let seen = p.w.object("T0", t);
        for k in 0..30 {
            p.w.object(&format!("Filler{k}"), 0);
        }
        let mut c = counter(&mut p);
        c.spread = Some(10);
        let now = Instant::now();
        assert_eq!(c.counts(&mut p.w.m, now).terrorists().total(), 1);
        c.counts(&mut p.w.m, now + Duration::from_secs(10));
        while !c.walk.as_ref().expect("still under way").walk.out.iter().any(|f| f.1 == seen) {
            c.step(&mut p.w.m);
        }
        // Its class went, and one of another name is in the same place now.
        let other = p.w.name("Other");
        p.w.set(t + layout::OBJ_NAME, other);
        crate::staticbatch::set_counted(&mut p.w.m, Some(1));
        c.step(&mut p.w.m);
        assert_eq!(c.walk.as_ref().map(|s| s.again), Some(1));
        while c.walk.is_some() {
            c.step(&mut p.w.m);
        }
        assert!(objs(&c).is_empty(), "taken for what was there before");
        // One collection after another: it is done in one go in the end.
        c.counts(&mut p.w.m, now + Duration::from_secs(20));
        let done = (2..20).find(|&n| {
            crate::staticbatch::set_counted(&mut p.w.m, Some(n));
            c.step(&mut p.w.m);
            c.walk.is_none()
        });
        assert_eq!(done, Some(1 + u64::from(RESTARTS)));
    }

    #[test]
    fn the_players_new_level_is_scanned_at_once_even_when_scans_are_spread() {
        let mut l = levels();
        let (viewport, old, new) = (l.viewport, l.old, l.new);
        let (_, controller) = l.player("Viewport0", viewport, old);
        let mut c = counter(&mut l.p);
        c.spread = Some(5);
        let now = Instant::now();
        c.counts(&mut l.p.w.m, now);
        while c.walk.is_some() {
            c.step(&mut l.p.w.m);
        }
        assert_eq!(objs(&c), [l.a]);
        l.p.w.set(controller + 0x64, new);
        c.counts(&mut l.p.w.m, now + Duration::from_secs(1));
        assert_eq!(objs(&c), [l.b]);
    }

    #[test]
    fn a_new_pawn_is_found_at_the_next_scan_and_an_empty_world_scans_sooner() {
        let mut p = pawns();
        let t = p.terrorist;
        let mut c = counter(&mut p);
        let now = Instant::now();
        assert!(c.counts(&mut p.w.m, now).is_empty());
        p.w.object("T0", t);
        // Nothing known: the retry is RESCAN_EMPTY, not RESCAN.
        assert!(c.counts(&mut p.w.m, now + Duration::from_secs(1)).is_empty());
        assert_eq!(c.counts(&mut p.w.m, now + Duration::from_secs(2)).terrorists().alive(), 1);
        p.w.object("T1", t);
        assert_eq!(c.counts(&mut p.w.m, now + Duration::from_secs(5)).terrorists().alive(), 1, "not rescanned yet");
        assert_eq!(c.counts(&mut p.w.m, now + Duration::from_secs(13)).terrorists().alive(), 2);
    }

    #[test]
    fn a_rainbow_health_drop_is_one_hit_and_a_terrorists_is_none() {
        let mut p = pawns();
        let (r, t) = (p.rainbow, p.terrorist);
        let op = p.w.object("R6Rainbow0", r);
        let foe = p.w.object("T0", t);
        let mut c = counter(&mut p);
        let now = Instant::now();
        c.counts(&mut p.w.m, now);
        assert!(c.hits(&mut p.w.m).is_empty(), "the first look is the baseline");
        p.w.m.mem_mut().write_u8(op + HEALTH_AT, 1).unwrap();
        p.w.m.mem_mut().write_u8(foe + HEALTH_AT, 3).unwrap();
        c.counts(&mut p.w.m, now + Duration::from_secs(1));
        let hits = c.hits(&mut p.w.m);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0]["pawn"], "R6Rainbow0");
        assert_eq!(hits[0]["health_before"], "Healthy");
        assert_eq!(hits[0]["health_after"], "Wounded");
        c.counts(&mut p.w.m, now + Duration::from_secs(2));
        assert!(c.hits(&mut p.w.m).is_empty(), "reported once");
        p.w.m.mem_mut().write_u8(op + HEALTH_AT, 3).unwrap();
        c.counts(&mut p.w.m, now + Duration::from_secs(3));
        assert_eq!(c.hits(&mut p.w.m)[0]["health_after"], "Dead");
    }

    #[test]
    fn terrorist_fire_is_the_drop_of_clip_rounds_by_controller_class_and_a_reload_is_not_fire() {
        let mut p = pawns();
        let t = p.terrorist;
        // An object property class (from `Derived.Target`), a weapon class and a controller class.
        let derived = p.w.derived;
        let child = p.w.m.mem().read_u32(derived + layout::STRUCT_CHILDREN).unwrap();
        let objp = p.w.m.mem().read_u32(child + layout::OBJ_CLASS).unwrap();
        let class_class = p.w.m.mem().read_u32(p.w.actor_class + layout::OBJ_CLASS).unwrap();
        let byte = {
            let eh = p.w.m.mem().read_u32(t + layout::OBJ_CLASS).unwrap();
            let _ = eh;
            let base = p.w.base;
            let mut f = p.w.m.mem().read_u32(base + layout::STRUCT_CHILDREN).unwrap();
            let mut found = 0;
            while f != 0 {
                let name = p.w.m.mem().read_u32(f + layout::OBJ_NAME).unwrap();
                if p.w.name("eMode") == name {
                    found = p.w.m.mem().read_u32(f + layout::OBJ_CLASS).unwrap();
                }
                f = p.w.m.mem().read_u32(f + layout::FIELD_NEXT).unwrap();
            }
            found
        };
        let actor = p.w.actor_class;
        let weapon_class = p.w.class("R6EngineWeapon", actor);
        p.w.set(weapon_class + layout::OBJ_CLASS, class_class);
        p.w.prop(weapon_class, "m_iNbBulletsInWeapon", byte, 0x40, 0);
        let ctl_class = p.w.class("UpgradeTangoAI", actor);
        p.w.set(ctl_class + layout::OBJ_CLASS, class_class);
        p.w.prop(t, "EngineWeapon", objp, 0x70, 0);
        p.w.prop(t, "Controller", objp, 0x74, 0);
        let foe = p.w.object("T0", t);
        let gun = p.w.object("Gun0", weapon_class);
        let ctl = p.w.object("Ctl0", ctl_class);
        p.w.set(foe + 0x70, gun);
        p.w.set(foe + 0x74, ctl);
        p.w.m.mem_mut().write_u8(gun + 0x40, 30).unwrap();
        let mut c = counter(&mut p);
        let now = Instant::now();
        c.counts(&mut p.w.m, now);
        assert_eq!(c.fire(&mut p.w.m).shots, 0, "the first look is the baseline");
        p.w.m.mem_mut().write_u8(gun + 0x40, 27).unwrap();
        c.counts(&mut p.w.m, now + Duration::from_secs(1));
        assert_eq!(c.fire(&mut p.w.m).shots, 3);
        p.w.m.mem_mut().write_u8(gun + 0x40, 30).unwrap(); // reload
        c.counts(&mut p.w.m, now + Duration::from_secs(2));
        assert_eq!(c.fire(&mut p.w.m).shots, 3, "a reload is not fire");
        p.w.m.mem_mut().write_u8(gun + 0x40, 25).unwrap();
        c.counts(&mut p.w.m, now + Duration::from_secs(3));
        let f = c.fire(&mut p.w.m);
        assert_eq!(f.shots, 8);
        assert_eq!(f.by_controller.get("UpgradeTangoAI"), Some(&8), "{:?}", f.by_controller);
        // A dead terrorist's weapon is not read any more.
        p.w.m.mem_mut().write_u8(foe + HEALTH_AT, 3).unwrap();
        p.w.m.mem_mut().write_u8(gun + 0x40, 10).unwrap();
        c.counts(&mut p.w.m, now + Duration::from_secs(4));
        assert_eq!(c.fire(&mut p.w.m).shots, 8);
    }
}
