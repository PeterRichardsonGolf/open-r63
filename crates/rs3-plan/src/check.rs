//! Structural checks. Errors mean the game would misread or reject the plan; warnings mean it
//! loads but is probably not what was meant.

use serde::Serialize;

use crate::model::{Plan, TEAM_NAMES};

#[derive(Clone, Debug, Serialize)]
pub struct Diagnostic {
    pub code: String,
    pub message: String,
    /// 0 Red, 1 Green, 2 Gold.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waypoint: Option<usize>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq, Eq)]
pub struct GoCodeCounts {
    pub alpha: usize,
    pub bravo: usize,
    pub charlie: usize,
}

impl GoCodeCounts {
    pub fn total(&self) -> usize {
        self.alpha + self.bravo + self.charlie
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub errors: Vec<Diagnostic>,
    pub warnings: Vec<Diagnostic>,
    /// Waypoints that wait for each go code (the game has Alpha, Bravo and Charlie only).
    pub go_codes: GoCodeCounts,
    /// What `check` could not verify.
    pub not_checked: Vec<&'static str>,
}

impl Report {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

const FAR: f32 = 200_000.0;

impl Plan {
    pub fn check(&self) -> Report {
        let mut r = Report {
            errors: vec![],
            warnings: vec![],
            go_codes: GoCodeCounts::default(),
            not_checked: vec![
                "reachability: waypoints are not tested against the map's navigation network",
                "positions are not tested against map geometry or insertion zones",
                "operative and equipment names are not tested against the game's roster",
            ],
        };
        let mut err = |code: &str, msg: String, team, waypoint| {
            r.errors.push(Diagnostic {
                code: code.into(),
                message: msg,
                team,
                waypoint,
            });
        };
        if self.map.is_empty() {
            err("empty_map", "map name is empty".into(), None, None);
        }
        if self.game_type.is_empty() {
            err("empty_game_type", "game type is empty".into(), None, None);
        }
        if !(0..3).contains(&self.current_team) {
            err(
                "current_team_out_of_range",
                format!("current_team {} is not 0..2", self.current_team),
                None,
                None,
            );
        }
        let mut warns: Vec<Diagnostic> = vec![];
        let mut warn = |code: &str, msg: String, team, waypoint| {
            warns.push(Diagnostic {
                code: code.into(),
                message: msg,
                team,
                waypoint,
            });
        };
        let mut go = GoCodeCounts::default();
        for (ti, t) in self.teams.iter().enumerate() {
            let tn = TEAM_NAMES.get(ti).copied().unwrap_or("?");
            let n = t.waypoints.len() as i32;
            if t.operatives.len() > 4 {
                err(
                    "too_many_operatives",
                    format!("{tn} has {} operatives (max 4)", t.operatives.len()),
                    Some(ti),
                    None,
                );
            }
            if !t.waypoints.is_empty() && t.operatives.is_empty() {
                warn(
                    "team_without_operatives",
                    format!("{tn} has waypoints but no operatives"),
                    Some(ti),
                    None,
                );
            }
            for (oi, o) in t.operatives.iter().enumerate() {
                if o.armor.is_empty() || o.weapons[0].is_empty() {
                    warn(
                        "operative_incomplete",
                        format!("{tn} operative {oi} has no armor or primary weapon"),
                        Some(ti),
                        None,
                    );
                }
                if t.operatives[..oi].iter().any(|p| p.id == o.id) {
                    warn(
                        "duplicate_operative_id",
                        format!("{tn} operative {oi} repeats id {}", o.id),
                        Some(ti),
                        None,
                    );
                }
            }
            if t.start_point < 0 {
                err(
                    "negative_start_point",
                    format!("{tn} start_point {} is negative", t.start_point),
                    Some(ti),
                    None,
                );
            }
            if t.current_node < -1 || t.current_node >= n {
                err(
                    "current_node_out_of_range",
                    format!(
                        "{tn} current_node {} with {n} waypoints (use -1 for none)",
                        t.current_node
                    ),
                    Some(ti),
                    None,
                );
            }
            for (wi, w) in t.waypoints.iter().enumerate() {
                let (tw, ww) = (Some(ti), Some(wi));
                if !w.position.is_finite() {
                    err(
                        "position_not_finite",
                        format!("{tn} waypoint {wi} has a NaN or infinite position"),
                        tw,
                        ww,
                    );
                } else if [w.position.x, w.position.y, w.position.z]
                    .iter()
                    .any(|c| c.abs() > FAR)
                {
                    warn(
                        "position_far",
                        format!("{tn} waypoint {wi} is beyond {FAR} units from the origin"),
                        tw,
                        ww,
                    );
                }
                if !w.action_direction.is_finite() {
                    err(
                        "direction_not_finite",
                        format!("{tn} waypoint {wi} has a non-finite action_direction"),
                        tw,
                        ww,
                    );
                }
                for (what, known, raw) in [
                    ("mode", w.mode.is_known(), w.mode.0),
                    ("speed", w.speed.is_known(), w.speed.0),
                    ("action", w.action.is_known(), w.action.0),
                    ("action_type", w.action_type.is_known(), w.action_type.0),
                ] {
                    if !known {
                        err(
                            "unknown_enum_value",
                            format!("{tn} waypoint {wi} has unknown {what} value {raw}"),
                            tw,
                            ww,
                        );
                    }
                }
                if w.action_type.0 == 5 {
                    warn(
                        "delete_marker",
                        format!("{tn} waypoint {wi} has action_type delete (transient in game)"),
                        tw,
                        ww,
                    );
                }
                match w.go_code() {
                    Some("alpha") => go.alpha += 1,
                    Some("bravo") => go.bravo += 1,
                    Some("charlie") => go.charlie += 1,
                    _ => {}
                }
                if w.milestone != 0 && w.action_type.0 != 1 {
                    warn(
                        "stray_milestone_number",
                        format!(
                            "{tn} waypoint {wi} has milestone {} but is not a milestone",
                            w.milestone
                        ),
                        tw,
                        ww,
                    );
                }
                if w.action.0 == 5 && w.action_rotation == Default::default() {
                    warn(
                        "snipe_without_rotation",
                        format!("{tn} waypoint {wi} snipes but action_rotation is zero"),
                        tw,
                        ww,
                    );
                }
                if (1..=4).contains(&w.action.0) && w.action_direction == Default::default() {
                    warn(
                        "grenade_without_direction",
                        format!(
                            "{tn} waypoint {wi} throws a grenade but action_direction is the origin"
                        ),
                        tw,
                        ww,
                    );
                }
                if wi > 0 && t.waypoints[wi - 1].position == w.position {
                    warn(
                        "duplicate_position",
                        format!("{tn} waypoint {wi} repeats the previous position"),
                        tw,
                        ww,
                    );
                }
            }
        }
        r.go_codes = go;
        r.warnings = warns;
        r
    }
}
