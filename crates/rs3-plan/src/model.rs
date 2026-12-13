//! The plan as data, and its binary form.

use serde::Serialize;

use crate::PlanError;
use crate::enums::{ActionType, MovementMode, MovementSpeed, PlanAction};
use crate::wire::{Reader, Writer};

/// The only version the 1.60 game writes (and the only one read here).
pub const VERSION: i32 = 7;

/// The three Rainbow teams, in file order.
pub const TEAM_NAMES: [&str; 3] = ["red", "green", "gold"];

#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub fn distance(self, o: Vec3) -> f64 {
        let (dx, dy, dz) = (
            f64::from(self.x) - f64::from(o.x),
            f64::from(self.y) - f64::from(o.y),
            f64::from(self.z) - f64::from(o.z),
        );
        (dx * dx + dy * dy + dz * dz).sqrt()
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

/// An Unreal rotator (65536 units per turn).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize)]
pub struct Rotator {
    pub pitch: i32,
    pub yaw: i32,
    pub roll: i32,
}

/// One action point (waypoint) of a team's path.
#[derive(Clone, PartialEq, Debug)]
pub struct Waypoint {
    pub position: Vec3,
    pub mode: MovementMode,
    pub speed: MovementSpeed,
    pub action: PlanAction,
    pub action_type: ActionType,
    /// `m_iMileStoneNum`: 1, 2, 3.. in path order on milestone waypoints; 0 elsewhere. (The
    /// serialised int sits at the offset of this field, not at `m_iRainbowTeamName`; the
    /// plan data confirms it: the values on milestone waypoints count 1..n.)
    pub milestone: i32,
    /// Where a grenade is thrown (`m_vActionDirection`).
    pub action_direction: Vec3,
    /// Where a sniper looks (`m_rActionRotation`).
    pub action_rotation: Rotator,
    /// `m_iPlanningFloor_0` and `_1`: the floors the point shows on in the planning view.
    pub floors: [i32; 2],
    /// Marker colour, R G B A (the team colour).
    pub color: [u8; 4],
}

impl Waypoint {
    /// The go code this waypoint waits for, if it is one.
    pub fn go_code(&self) -> Option<&'static str> {
        self.action_type.go_code()
    }
}

/// One operative's kit (`AR6RainbowStartInfo`).
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Operative {
    /// Serialised int at the head of the record; holds the roster id (the id of the
    /// operative in `R6Operative`, e.g. 25).
    pub id: i32,
    pub armor: String,
    pub weapons: [String; 2],
    pub bullets: [String; 2],
    pub weapon_gadgets: [String; 2],
    pub gadgets: [String; 2],
    pub speciality: String,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Team {
    pub operatives: Vec<Operative>,
    /// `m_iStartingPointNumber`: the insertion point the team starts at.
    pub start_point: i32,
    /// `m_iCurrentNode`: -1 when there are no waypoints.
    pub current_node: i32,
    pub waypoints: Vec<Waypoint>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Plan {
    pub version: i32,
    /// First header string: the map name as the planning screen stores it.
    pub map: String,
    /// Second header string: the English game type name.
    pub game_type: String,
    /// `m_iCurrentTeam`: the team the player had selected.
    pub current_team: i32,
    /// Always three.
    pub teams: Vec<Team>,
}

impl Plan {
    pub fn parse(data: &[u8]) -> Result<Plan, PlanError> {
        let mut r = Reader::new(data);
        let version = r.i32("version")?;
        if version != VERSION {
            return Err(PlanError::UnsupportedVersion(version));
        }
        let map = r.string("map name")?;
        let game_type = r.string("game type")?;
        let current_team = r.i32("current team")?;
        let mut teams = Vec::with_capacity(3);
        for _ in 0..3 {
            teams.push(read_team(&mut r)?);
        }
        if r.remaining() != 0 {
            return Err(PlanError::TrailingBytes {
                offset: r.pos(),
                extra: r.remaining(),
            });
        }
        Ok(Plan {
            version,
            map,
            game_type,
            current_team,
            teams,
        })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, PlanError> {
        if self.version != VERSION {
            return Err(PlanError::UnsupportedVersion(self.version));
        }
        if self.teams.len() != 3 {
            return Err(PlanError::Unwritable(format!(
                "a plan has 3 teams, this has {}",
                self.teams.len()
            )));
        }
        let mut w = Writer::default();
        w.i32(self.version);
        w.string(&self.map);
        w.string(&self.game_type);
        w.i32(self.current_team);
        for t in &self.teams {
            write_team(&mut w, t)?;
        }
        Ok(w.buf)
    }

    /// Waypoint count over all teams.
    pub fn waypoint_count(&self) -> usize {
        self.teams.iter().map(|t| t.waypoints.len()).sum()
    }
}

fn count(n: i32, what: &'static str, r: &Reader) -> Result<usize, PlanError> {
    // Every record is at least 4 bytes, so a count beyond the remaining bytes is corrupt.
    if n < 0 || n as usize > r.remaining() {
        return Err(PlanError::Malformed {
            offset: r.pos(),
            what,
        });
    }
    Ok(n as usize)
}

fn read_team(r: &mut Reader) -> Result<Team, PlanError> {
    let n = r.i32("operative count")?;
    let n = count(n, "operative count", r)?;
    let mut operatives = Vec::with_capacity(n);
    for _ in 0..n {
        operatives.push(read_operative(r)?);
    }
    let start_point = r.i32("start point")?;
    let nodes = r.i32("waypoint count")?;
    let nodes = count(nodes, "waypoint count", r)?;
    let current_node = r.i32("current node")?;
    let mut waypoints = Vec::with_capacity(nodes);
    for _ in 0..nodes {
        waypoints.push(read_waypoint(r)?);
    }
    Ok(Team {
        operatives,
        start_point,
        current_node,
        waypoints,
    })
}

fn read_operative(r: &mut Reader) -> Result<Operative, PlanError> {
    let id = r.i32("operative id")?;
    // File order: armor, weapons[2], bullets[2], weapon gadgets[2], gadgets[2], speciality.
    let armor = r.string("armor")?;
    let mut two =
        |what| -> Result<[String; 2], PlanError> { Ok([r.string(what)?, r.string(what)?]) };
    let weapons = two("weapon")?;
    let bullets = two("bullet type")?;
    let weapon_gadgets = two("weapon gadget")?;
    let gadgets = two("gadget")?;
    let speciality = r.string("speciality")?;
    Ok(Operative {
        id,
        armor,
        weapons,
        bullets,
        weapon_gadgets,
        gadgets,
        speciality,
    })
}

fn read_vec(r: &mut Reader, what: &'static str) -> Result<Vec3, PlanError> {
    Ok(Vec3 {
        x: r.f32(what)?,
        y: r.f32(what)?,
        z: r.f32(what)?,
    })
}

fn read_waypoint(r: &mut Reader) -> Result<Waypoint, PlanError> {
    let position = read_vec(r, "waypoint position")?;
    let mode = MovementMode(r.u8("movement mode")?);
    let speed = MovementSpeed(r.u8("movement speed")?);
    let action = PlanAction(r.u8("action")?);
    let action_type = ActionType(r.u8("action type")?);
    let milestone = r.i32("milestone number")?;
    let action_direction = read_vec(r, "action direction")?;
    let action_rotation = Rotator {
        pitch: r.i32("action rotation")?,
        yaw: r.i32("action rotation")?,
        roll: r.i32("action rotation")?,
    };
    let floors = [r.i32("planning floor")?, r.i32("planning floor")?];
    let color = [
        r.u8("colour")?,
        r.u8("colour")?,
        r.u8("colour")?,
        r.u8("colour")?,
    ];
    Ok(Waypoint {
        position,
        mode,
        speed,
        action,
        action_type,
        milestone,
        action_direction,
        action_rotation,
        floors,
        color,
    })
}

fn len_i32(n: usize, what: &str) -> Result<i32, PlanError> {
    i32::try_from(n).map_err(|_| PlanError::Unwritable(format!("too many {what}")))
}

fn write_team(w: &mut Writer, t: &Team) -> Result<(), PlanError> {
    w.i32(len_i32(t.operatives.len(), "operatives")?);
    for o in &t.operatives {
        w.i32(o.id);
        w.string(&o.armor);
        for s in o
            .weapons
            .iter()
            .chain(&o.bullets)
            .chain(&o.weapon_gadgets)
            .chain(&o.gadgets)
        {
            w.string(s);
        }
        w.string(&o.speciality);
    }
    w.i32(t.start_point);
    w.i32(len_i32(t.waypoints.len(), "waypoints")?);
    w.i32(t.current_node);
    for p in &t.waypoints {
        for v in [p.position.x, p.position.y, p.position.z] {
            w.f32(v);
        }
        for b in [p.mode.0, p.speed.0, p.action.0, p.action_type.0] {
            w.u8(b);
        }
        w.i32(p.milestone);
        for v in [
            p.action_direction.x,
            p.action_direction.y,
            p.action_direction.z,
        ] {
            w.f32(v);
        }
        for v in [
            p.action_rotation.pitch,
            p.action_rotation.yaw,
            p.action_rotation.roll,
        ] {
            w.i32(v);
        }
        w.i32(p.floors[0]);
        w.i32(p.floors[1]);
        for b in p.color {
            w.u8(b);
        }
    }
    Ok(())
}

// JSON form. Output is the documented schema; input goes through `spec.rs`.

#[derive(Serialize)]
struct WaypointJson {
    index: usize,
    position: Vec3,
    mode: MovementMode,
    speed: MovementSpeed,
    action: PlanAction,
    action_type: ActionType,
    go_code: Option<&'static str>,
    milestone: i32,
    action_direction: Vec3,
    action_rotation: Rotator,
    floors: [i32; 2],
    color: [u8; 4],
}

impl Waypoint {
    pub(crate) fn json(&self, index: usize) -> impl Serialize + '_ {
        WaypointJson {
            index,
            position: self.position,
            mode: self.mode,
            speed: self.speed,
            action: self.action,
            action_type: self.action_type,
            go_code: self.go_code(),
            milestone: self.milestone,
            action_direction: self.action_direction,
            action_rotation: self.action_rotation,
            floors: self.floors,
            color: self.color,
        }
    }
}

impl Serialize for Operative {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("Operative", 7)?;
        st.serialize_field("id", &self.id)?;
        st.serialize_field("armor", &self.armor)?;
        st.serialize_field("weapons", &self.weapons)?;
        st.serialize_field("bullets", &self.bullets)?;
        st.serialize_field("weapon_gadgets", &self.weapon_gadgets)?;
        st.serialize_field("gadgets", &self.gadgets)?;
        st.serialize_field("speciality", &self.speciality)?;
        st.end()
    }
}

impl Serialize for Team {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let wps: Vec<_> = self
            .waypoints
            .iter()
            .enumerate()
            .map(|(i, w)| w.json(i))
            .collect();
        let mut st = s.serialize_struct("Team", 4)?;
        st.serialize_field("start_point", &self.start_point)?;
        st.serialize_field("current_node", &self.current_node)?;
        st.serialize_field("operatives", &self.operatives)?;
        st.serialize_field("waypoints", &wps)?;
        st.end()
    }
}

impl Serialize for Plan {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        #[derive(Serialize)]
        struct Named<'a> {
            name: &'static str,
            #[serde(flatten)]
            team: &'a Team,
        }
        let teams: Vec<_> = self
            .teams
            .iter()
            .enumerate()
            .map(|(i, team)| Named {
                name: TEAM_NAMES.get(i).copied().unwrap_or("?"),
                team,
            })
            .collect();
        let mut st = s.serialize_struct("Plan", 5)?;
        st.serialize_field("version", &self.version)?;
        st.serialize_field("map", &self.map)?;
        st.serialize_field("game_type", &self.game_type)?;
        st.serialize_field("current_team", &self.current_team)?;
        st.serialize_field("teams", &teams)?;
        st.end()
    }
}

impl<'de> serde::Deserialize<'de> for Plan {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        Plan::from_value(&v).map_err(serde::de::Error::custom)
    }
}
