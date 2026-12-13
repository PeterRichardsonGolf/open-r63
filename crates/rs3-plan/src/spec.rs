//! Building a plan from a JSON spec. Everything but the map, game type and waypoint positions
//! has a default, and errors name the field (`teams[0].waypoints[2].mode`).

use serde_json::{Map, Value};

use crate::PlanError;
use crate::enums::{ActionType, MovementMode, MovementSpeed, PlanAction};
use crate::model::{Operative, Plan, Rotator, TEAM_NAMES, Team, VERSION, Vec3, Waypoint};

/// Marker colour per team (what the game stores in each waypoint): Red, Green, Gold.
pub const TEAM_COLORS: [[u8; 4]; 3] = [
    [0xd7, 0x40, 0x33, 0xff],
    [0x5e, 0xd7, 0x33, 0xff],
    [0xd7, 0xb8, 0x33, 0xff],
];

type R<T> = Result<T, PlanError>;

fn err<T>(path: &str, msg: impl std::fmt::Display) -> R<T> {
    Err(PlanError::Spec(format!("{path}: {msg}")))
}

fn object<'a>(v: &'a Value, path: &str) -> R<&'a Map<String, Value>> {
    match v {
        Value::Object(m) => Ok(m),
        _ => err(path, "must be an object"),
    }
}

/// Rejects keys outside `allowed` so a typo is an error, not a silent default.
fn only(m: &Map<String, Value>, path: &str, allowed: &[&str]) -> R<()> {
    for k in m.keys() {
        if !allowed.contains(&k.as_str()) {
            return err(
                path,
                format!("unknown field {k:?} (allowed: {})", allowed.join(", ")),
            );
        }
    }
    Ok(())
}

fn int(v: &Value, path: &str) -> R<i32> {
    match v.as_i64().and_then(|n| i32::try_from(n).ok()) {
        Some(n) => Ok(n),
        None => err(path, "must be an integer"),
    }
}

fn opt_int(m: &Map<String, Value>, key: &str, path: &str, default: i32) -> R<i32> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => int(v, &format!("{path}.{key}")),
    }
}

fn text(v: &Value, path: &str) -> R<String> {
    match v.as_str() {
        Some(s) => Ok(s.to_string()),
        None => err(path, "must be a string"),
    }
}

fn float(v: &Value, path: &str) -> R<f32> {
    match v.as_f64() {
        Some(n) if n.is_finite() => Ok(n as f32),
        _ => err(path, "must be a number"),
    }
}

fn vec3(v: &Value, path: &str) -> R<Vec3> {
    match v {
        Value::Array(a) if a.len() == 3 => Ok(Vec3 {
            x: float(&a[0], &format!("{path}[0]"))?,
            y: float(&a[1], &format!("{path}[1]"))?,
            z: float(&a[2], &format!("{path}[2]"))?,
        }),
        Value::Object(m) => {
            only(m, path, &["x", "y", "z"])?;
            let get = |k: &str| match m.get(k) {
                Some(v) => float(v, &format!("{path}.{k}")),
                None => err(path, format!("missing {k}")),
            };
            Ok(Vec3 {
                x: get("x")?,
                y: get("y")?,
                z: get("z")?,
            })
        }
        _ => err(path, "must be [x, y, z] or {\"x\":..,\"y\":..,\"z\":..}"),
    }
}

fn rotator(v: &Value, path: &str) -> R<Rotator> {
    match v {
        Value::Array(a) if a.len() == 3 => Ok(Rotator {
            pitch: int(&a[0], &format!("{path}[0]"))?,
            yaw: int(&a[1], &format!("{path}[1]"))?,
            roll: int(&a[2], &format!("{path}[2]"))?,
        }),
        Value::Object(m) => {
            only(m, path, &["pitch", "yaw", "roll"])?;
            Ok(Rotator {
                pitch: opt_int(m, "pitch", path, 0)?,
                yaw: opt_int(m, "yaw", path, 0)?,
                roll: opt_int(m, "roll", path, 0)?,
            })
        }
        _ => err(
            path,
            "must be [pitch, yaw, roll] or an object with those keys",
        ),
    }
}

fn enum_field<T>(
    m: &Map<String, Value>,
    key: &str,
    path: &str,
    parse: fn(&Value) -> Result<T, String>,
    default: T,
) -> R<T> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => parse(v).or_else(|e| err(&format!("{path}.{key}"), e)),
    }
}

fn pair(v: Option<&Value>, path: &str) -> R<[String; 2]> {
    match v {
        None | Some(Value::Null) => Ok([String::new(), String::new()]),
        Some(Value::Array(a)) if a.len() <= 2 => {
            let get = |i: usize| match a.get(i) {
                Some(v) => text(v, &format!("{path}[{i}]")),
                None => Ok(String::new()),
            };
            Ok([get(0)?, get(1)?])
        }
        Some(_) => err(path, "must be an array of up to 2 strings"),
    }
}

fn operative(v: &Value, path: &str) -> R<Operative> {
    let m = object(v, path)?;
    only(
        m,
        path,
        &[
            "id",
            "armor",
            "weapons",
            "bullets",
            "weapon_gadgets",
            "gadgets",
            "speciality",
        ],
    )?;
    let s = |k: &str, d: &str| match m.get(k) {
        None | Some(Value::Null) => Ok(d.to_string()),
        Some(v) => text(v, &format!("{path}.{k}")),
    };
    Ok(Operative {
        id: opt_int(m, "id", path, 0)?,
        armor: s("armor", "")?,
        weapons: pair(m.get("weapons"), &format!("{path}.weapons"))?,
        bullets: pair(m.get("bullets"), &format!("{path}.bullets"))?,
        weapon_gadgets: pair(m.get("weapon_gadgets"), &format!("{path}.weapon_gadgets"))?,
        gadgets: pair(m.get("gadgets"), &format!("{path}.gadgets"))?,
        speciality: s("speciality", "ID_ASSAULT")?,
    })
}

fn waypoint(v: &Value, path: &str, team: usize) -> R<Waypoint> {
    let m = object(v, path)?;
    only(
        m,
        path,
        &[
            "index",
            "position",
            "mode",
            "speed",
            "action",
            "action_type",
            "go_code",
            "milestone",
            "action_direction",
            "action_rotation",
            "floors",
            "color",
        ],
    )?;
    let Some(pos) = m.get("position") else {
        return err(path, "missing position");
    };
    let position = vec3(pos, &format!("{path}.position"))?;
    let mut action_type = enum_field(m, "action_type", path, ActionType::from_json, ActionType(0))?;
    match m.get("go_code") {
        None | Some(Value::Null) => {}
        Some(Value::String(name)) => {
            let code = match name.to_ascii_lowercase().as_str() {
                "alpha" => ActionType(2),
                "bravo" => ActionType(3),
                "charlie" => ActionType(4),
                other => {
                    return err(
                        &format!("{path}.go_code"),
                        format!(
                            "unknown go code {other:?} (alpha, bravo or charlie; the game has no others)"
                        ),
                    );
                }
            };
            match m.get("action_type") {
                None | Some(Value::Null) => action_type = code,
                Some(_) if action_type == code => {}
                Some(_) => {
                    return err(path, "go_code and action_type disagree; give only go_code");
                }
            }
        }
        Some(_) => return err(&format!("{path}.go_code"), "must be a string or null"),
    }
    let floors = match m.get("floors") {
        None | Some(Value::Null) => [100, 100],
        Some(Value::Array(a)) if a.len() == 2 => [
            int(&a[0], &format!("{path}.floors[0]"))?,
            int(&a[1], &format!("{path}.floors[1]"))?,
        ],
        Some(_) => return err(&format!("{path}.floors"), "must be [floor0, floor1]"),
    };
    let color = match m.get("color") {
        None | Some(Value::Null) => TEAM_COLORS.get(team).copied().unwrap_or([255; 4]),
        Some(Value::Array(a)) if a.len() == 4 => {
            let mut c = [0u8; 4];
            for (i, v) in a.iter().enumerate() {
                c[i] = match v.as_u64().and_then(|n| u8::try_from(n).ok()) {
                    Some(n) => n,
                    None => return err(&format!("{path}.color[{i}]"), "must be 0..255"),
                };
            }
            c
        }
        Some(_) => return err(&format!("{path}.color"), "must be [r, g, b, a]"),
    };
    Ok(Waypoint {
        position,
        mode: enum_field(m, "mode", path, MovementMode::from_json, MovementMode(0))?,
        speed: enum_field(m, "speed", path, MovementSpeed::from_json, MovementSpeed(1))?,
        action: enum_field(m, "action", path, PlanAction::from_json, PlanAction(0))?,
        action_type,
        milestone: opt_int(m, "milestone", path, -1)?,
        action_direction: match m.get("action_direction") {
            None | Some(Value::Null) => Vec3::default(),
            Some(v) => vec3(v, &format!("{path}.action_direction"))?,
        },
        action_rotation: match m.get("action_rotation") {
            None | Some(Value::Null) => Rotator::default(),
            Some(v) => rotator(v, &format!("{path}.action_rotation"))?,
        },
        floors,
        color,
    })
}

fn team(v: &Value, path: &str, index: usize) -> R<Team> {
    let m = object(v, path)?;
    only(
        m,
        path,
        &[
            "name",
            "start_point",
            "current_node",
            "operatives",
            "waypoints",
        ],
    )?;
    if let Some(name) = m.get("name")
        && name.as_str().map(str::to_ascii_lowercase).as_deref() != Some(TEAM_NAMES[index])
    {
        return err(
            path,
            format!(
                "name must be {:?} for team {index} (or omitted)",
                TEAM_NAMES[index]
            ),
        );
    }
    let list = |key: &str| -> R<&[Value]> {
        match m.get(key) {
            None | Some(Value::Null) => Ok(&[]),
            Some(Value::Array(a)) => Ok(a),
            Some(_) => err(&format!("{path}.{key}"), "must be an array"),
        }
    };
    let mut operatives = Vec::new();
    for (i, o) in list("operatives")?.iter().enumerate() {
        operatives.push(operative(o, &format!("{path}.operatives[{i}]"))?);
    }
    let mut waypoints = Vec::new();
    for (i, w) in list("waypoints")?.iter().enumerate() {
        waypoints.push(waypoint(w, &format!("{path}.waypoints[{i}]"), index)?);
    }
    // Milestones count 1, 2, 3.. in path order unless given.
    let mut next = 1;
    for w in &mut waypoints {
        if w.action_type.0 == 1 {
            if w.milestone < 0 {
                w.milestone = next;
            }
            next = w.milestone + 1;
        } else if w.milestone < 0 {
            w.milestone = 0;
        }
    }
    let default_current = if waypoints.is_empty() { -1 } else { 0 };
    Ok(Team {
        operatives,
        start_point: opt_int(m, "start_point", path, 0)?,
        current_node: opt_int(m, "current_node", path, default_current)?,
        waypoints,
    })
}

impl Plan {
    /// Builds a plan from a JSON spec (also accepts what `rs3 plan show --json` prints).
    pub fn from_spec(json: &str) -> R<Plan> {
        let v: Value = serde_json::from_str(json)
            .map_err(|e| PlanError::Spec(format!("not valid JSON: {e}")))?;
        Plan::from_value(&v)
    }

    pub fn from_value(v: &Value) -> R<Plan> {
        let m = object(v, "spec")?;
        only(
            m,
            "spec",
            &["version", "map", "game_type", "current_team", "teams"],
        )?;
        let version = opt_int(m, "version", "spec", VERSION)?;
        if version != VERSION {
            return Err(PlanError::UnsupportedVersion(version));
        }
        let req = |k: &str| match m.get(k) {
            Some(v) => text(v, &format!("spec.{k}")),
            None => err("spec", format!("missing {k}")),
        };
        let map = req("map")?;
        let game_type = req("game_type")?;
        let given: &[Value] = match m.get("teams") {
            None | Some(Value::Null) => &[],
            Some(Value::Array(a)) if a.len() <= 3 => a,
            Some(_) => {
                return err(
                    "spec.teams",
                    "must be an array of at most 3 teams (red, green, gold)",
                );
            }
        };
        let mut teams = Vec::new();
        for i in 0..3 {
            teams.push(match given.get(i) {
                Some(t) => team(t, &format!("teams[{i}]"), i)?,
                None => Team {
                    operatives: vec![],
                    start_point: 0,
                    current_node: -1,
                    waypoints: vec![],
                },
            });
        }
        Ok(Plan {
            version,
            map,
            game_type,
            current_team: opt_int(m, "current_team", "spec", 0)?,
            teams,
        })
    }
}
