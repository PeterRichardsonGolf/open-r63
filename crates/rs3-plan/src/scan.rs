//! Finding plan files on disk and summarising them.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::PlanError;
use crate::model::Plan;

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Vanilla,
    Pack,
    Other,
}

/// A plan file with the map and mode taken from its folder (`<root>/<Map>/<Mode>/<name>.pln`).
#[derive(Clone, Debug)]
pub struct PlanFile {
    pub path: PathBuf,
    pub source: Source,
    pub map: Option<String>,
    pub mode: Option<String>,
}

/// Every `.pln` under `root`, sorted by path.
pub fn scan_dir(root: &Path, source: Source) -> Result<Vec<PlanFile>, PlanError> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), PlanError> {
        let io = |e| PlanError::Io {
            path: dir.display().to_string(),
            source: e,
        };
        for e in std::fs::read_dir(dir).map_err(io)? {
            let p = e.map_err(io)?.path();
            if p.is_dir() {
                walk(&p, out)?;
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("pln")) {
                out.push(p);
            }
        }
        Ok(())
    }
    let mut paths = vec![];
    walk(root, &mut paths)?;
    paths.sort();
    Ok(paths
        .into_iter()
        .map(|path| {
            let rel: Vec<String> = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            let (map, mode) = if rel.len() >= 3 {
                (Some(rel[0].clone()), Some(rel[1].clone()))
            } else {
                (None, None)
            };
            PlanFile {
                path,
                source,
                map,
                mode,
            }
        })
        .collect())
}

#[derive(Clone, Debug, Serialize)]
pub struct PlanSummary {
    pub path: String,
    pub source: Source,
    /// Map folder name (what the menus use), else the header's.
    pub map: String,
    /// Mode folder name, else the header's game type.
    pub mode: String,
    pub header_map: String,
    pub header_game_type: String,
    /// Teams that have at least one waypoint.
    pub teams: usize,
    pub operatives: usize,
    pub waypoints: usize,
    pub waypoints_per_team: [usize; 3],
    pub go_codes: usize,
    /// Sum of straight 3D distances between consecutive waypoints, all teams (Unreal units).
    pub path_length: f64,
    pub path_length_per_team: [f64; 3],
}

pub fn summarise(file: &PlanFile, plan: &Plan) -> PlanSummary {
    let mut per_wp = [0; 3];
    let mut per_len = [0.0; 3];
    for (i, t) in plan.teams.iter().enumerate().take(3) {
        per_wp[i] = t.waypoints.len();
        per_len[i] = round1(
            t.waypoints
                .windows(2)
                .map(|w| w[0].position.distance(w[1].position))
                .sum::<f64>(),
        );
    }
    PlanSummary {
        path: file.path.display().to_string(),
        source: file.source,
        map: file.map.clone().unwrap_or_else(|| plan.map.clone()),
        mode: file.mode.clone().unwrap_or_else(|| plan.game_type.clone()),
        header_map: plan.map.clone(),
        header_game_type: plan.game_type.clone(),
        teams: per_wp.iter().filter(|n| **n > 0).count(),
        operatives: plan.teams.iter().map(|t| t.operatives.len()).sum(),
        waypoints: per_wp.iter().sum(),
        waypoints_per_team: per_wp,
        go_codes: plan.check().go_codes.total(),
        path_length: round1(per_len.iter().sum::<f64>()),
        path_length_per_team: per_len,
    }
}

/// One decimal, and never negative zero.
fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0 + 0.0
}
