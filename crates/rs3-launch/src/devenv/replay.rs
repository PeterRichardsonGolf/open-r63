//! Replaying a recorded session from launch. A session folder keeps, besides `input.txt`:
//! - `replay.json`: what the run was started with (layers, mod, arguments, window);
//! - `start-overlay/`: the player's saves and ini files as they were at launch (the menus the
//!   input clicks through depend on them: the profile, the last map and mode chosen);
//! - `dt.txt`: the seconds each frame told the engine (`Tick`'s delta), one line per frame;
//! - `wall.txt`: the first wall-clock time the game read;
//! - `seed.txt`: the engine's random seed (`appRandInit(rdtsc)` in `UEngine::Init`; see
//!   [`crate::seed`]).
//!
//! `rs3 play --replay <session>` puts them back. See `docs/devenv.md` (Replay).

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What a run was started with, in `replay.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    /// The layers' folder names, lowest first (the recording machine's paths are in the
    /// session's `start` event; a replay finds the same names under its own layers folder).
    pub layers: Vec<String>,
    pub start_mod: Option<String>,
    /// The profile's choice of the original HUD.
    #[serde(default)]
    pub original_hud: bool,
    pub args: Vec<String>,
    /// The recorded host window, for the game's size.
    pub window: Option<(u32, u32)>,
    pub build: String,
    /// The keys of the window's functions, by their names (`None`: no key). Not there: a recording from
    /// before they could be chosen, which also has the keys of our functions from an older rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_keys: Option<BTreeMap<String, Option<String>>>,
}

pub const MANIFEST: &str = "replay.json";
pub const START_OVERLAY: &str = "start-overlay";
pub const DT: &str = "dt.txt";
pub const WALL: &str = "wall.txt";
pub const SEED: &str = "seed.txt";

impl Manifest {
    pub fn new(layers: &[PathBuf], start_mod: Option<&str>, args: &[String], window: Option<(u32, u32)>, build: &str) -> Self {
        Self {
            version: 1,
            layers: layers
                .iter()
                .filter_map(|l| l.file_name().map(|n| n.to_string_lossy().into_owned()))
                .collect(),
            start_mod: start_mod.map(str::to_owned),
            original_hud: false,
            args: args.to_vec(),
            window,
            build: build.to_owned(),
            window_keys: None,
        }
    }
}

/// Largest file kept in a start-overlay snapshot, and the snapshot's total.
const FILE_MAX: u64 = 4 << 20;
const TOTAL_MAX: u64 = 32 << 20;

/// What of the overlay the game's start depends on: `Save/` and `Mods/` whole, and the ini files
/// of `system/` with our notes about them (`RavenShield.ini.rs3-console`, say). Logs, screenshots and the like are left out.
fn wanted(rel: &Path) -> bool {
    let mut parts = rel.components().map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase());
    match parts.next().as_deref() {
        Some("save" | "mods") => true,
        Some("system") => {
            rel.components().count() == 2
                && parts.next().is_some_and(|f| f.ends_with(".ini") || f.contains(".ini.rs3-"))
        }
        _ => false,
    }
}

/// Copies the start-relevant part of `overlay` to `dest`; returns the bytes copied.
pub fn snapshot_overlay(overlay: &Path, dest: &Path) -> io::Result<u64> {
    let mut total = 0;
    copy_tree(overlay, overlay, dest, &mut total)?;
    Ok(total)
}

fn copy_tree(root: &Path, dir: &Path, dest: &Path, total: &mut u64) -> io::Result<()> {
    let Ok(rd) = fs::read_dir(dir) else { return Ok(()) };
    for e in rd.flatten() {
        let path = e.path();
        let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
        let Ok(ty) = e.file_type() else { continue };
        if ty.is_dir() {
            // Only descend where something wanted can be.
            let top = rel.components().next().map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase());
            if matches!(top.as_deref(), Some("save" | "mods" | "system")) {
                copy_tree(root, &path, dest, total)?;
            }
        } else if ty.is_file() && wanted(&rel) {
            let len = e.metadata().map_or(0, |m| m.len());
            if len > FILE_MAX || *total + len > TOTAL_MAX {
                continue;
            }
            let to = dest.join(&rel);
            if let Some(p) = to.parent() {
                fs::create_dir_all(p)?;
            }
            fs::copy(&path, &to)?;
            *total += len;
        }
    }
    Ok(())
}

/// Copies the overlay's `user.ini` and its note into the snapshot at `dest`, over what is there: a start gives
/// our functions their keys after the snapshot.
pub fn snapshot_keys(overlay: &Path, dest: &Path) -> io::Result<()> {
    let ini = crate::keys::start::user_ini(overlay)?;
    for from in [ini.with_file_name(crate::keys::NOTE), ini] {
        let rel = from.strip_prefix(overlay).expect("a file in the overlay");
        if from.is_file() {
            let to = dest.join(rel);
            fs::create_dir_all(to.parent().expect("a file in a folder"))?;
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// Puts a snapshot into a (fresh) overlay.
pub fn restore_overlay(snapshot: &Path, overlay: &Path) -> io::Result<()> {
    fn walk(from: &Path, to: &Path) -> io::Result<()> {
        fs::create_dir_all(to)?;
        for e in fs::read_dir(from)?.flatten() {
            let (f, t) = (e.path(), to.join(e.file_name()));
            if e.file_type()?.is_dir() {
                walk(&f, &t)?;
            } else {
                fs::copy(&f, &t)?;
            }
        }
        Ok(())
    }
    walk(snapshot, overlay)
}

/// One `dt.txt` line for a frame: the delta the engine was given, in seconds. Rust's float
/// printing round-trips, so the replay hands the engine the same bits.
pub fn dt_line(dt: f32) -> String {
    format!("{dt}")
}

/// The per-frame deltas of a `dt.txt`, frame 0 first. A line that is not a number is a frame
/// without a recording (`None`: the replay measures it).
pub fn parse_dt(text: &str) -> Vec<Option<f32>> {
    text.lines().map(|l| l.trim().parse::<f32>().ok().filter(|d| d.is_finite() && *d > 0.0)).collect()
}

/// The first wall-clock FILETIME in `wall.txt`.
pub fn parse_wall(text: &str) -> Option<u64> {
    text.lines().next()?.trim().parse().ok().filter(|&v| v != 0)
}

/// A recorded session, read for replay.
#[derive(Debug, Clone)]
pub struct Recording {
    pub dir: PathBuf,
    pub manifest: Manifest,
    /// The session predates replay recording: the manifest was rebuilt from its `start` event
    /// and `input.txt` header, the deltas were estimated from its events' times, and it has no
    /// wall clock or start overlay.
    pub legacy: bool,
    pub dt: Vec<Option<f32>>,
    pub wall: Option<u64>,
    pub seed: Option<u32>,
}

impl Recording {
    pub fn load(dir: &Path) -> Result<Self, String> {
        let read = |n: &str| fs::read_to_string(dir.join(n));
        if !dir.join("input.txt").is_file() {
            return Err(format!("{}: no input.txt", dir.display()));
        }
        let (manifest, legacy) = match read(MANIFEST) {
            Ok(t) => (
                serde_json::from_str(&t).map_err(|e| format!("{}: {e}", dir.join(MANIFEST).display()))?,
                false,
            ),
            Err(_) => (
                legacy_manifest(dir).ok_or_else(|| {
                    format!("{}: no replay.json and no `start` event in events.jsonl", dir.display())
                })?,
                true,
            ),
        };
        Ok(Self {
            dir: dir.to_path_buf(),
            manifest,
            legacy,
            dt: match read(DT) {
                Ok(t) => parse_dt(&t),
                Err(_) if legacy => legacy_dt(dir),
                Err(_) => Vec::new(),
            },
            wall: read(WALL).ok().and_then(|t| parse_wall(&t)),
            seed: read(SEED).ok().and_then(|t| t.trim().parse().ok()),
        })
    }

    /// The layer folders under `layers_dir`; an error names those missing.
    pub fn layers(&self, layers_dir: &Path) -> Result<Vec<PathBuf>, String> {
        let all: Vec<PathBuf> = self.manifest.layers.iter().map(|n| layers_dir.join(n)).collect();
        let missing: Vec<String> = all.iter().filter(|p| !p.is_dir()).map(|p| p.display().to_string()).collect();
        if missing.is_empty() {
            Ok(all)
        } else {
            Err(format!("layers missing for this recording: {}", missing.join(", ")))
        }
    }
}

/// A manifest for a session recorded before `replay.json`: the layers, mod and arguments of its
/// `start` event, and the window of `input.txt`'s `# window WxH` header.
fn legacy_manifest(dir: &Path) -> Option<Manifest> {
    let events = fs::read_to_string(dir.join("events.jsonl")).ok()?;
    let start: serde_json::Value = events
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|e| e["kind"] == "start")?;
    let layers = start["layers"]
        .as_array()?
        .iter()
        .filter_map(|l| Path::new(l.as_str()?).file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    let window = fs::read_to_string(dir.join("input.txt")).ok().and_then(|t| {
        let size = t.lines().find_map(|l| l.trim().strip_prefix("# window "))?.trim().to_owned();
        let (w, h) = size.split_once('x')?;
        Some((w.parse().ok()?, h.parse().ok()?))
    });
    Some(Manifest {
        version: 0,
        layers,
        start_mod: start["start_mod"].as_str().map(str::to_owned),
        original_hud: start["original_hud"].as_bool().unwrap_or(false),
        args: start["args"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
            .unwrap_or_default(),
        window,
        build: String::new(),
        window_keys: None,
    })
}

/// Frame deltas estimated for a session recorded before `dt.txt`: every event with a `frame` and
/// a `t` anchors a frame to a time; between two anchors the frames share the elapsed time evenly,
/// except the frames a `slow_frame` event names, which keep their own length (the engine's delta
/// is clamped to 0.25 s, as in a live run). A menu runs at hundreds of frames a second and its
/// cursor smoothing depends on that, so even this mean is far closer than a replay's own speed.
pub fn legacy_dt(dir: &Path) -> Vec<Option<f32>> {
    let Ok(text) = fs::read_to_string(dir.join("events.jsonl")) else {
        return Vec::new();
    };
    let mut anchors: std::collections::BTreeMap<u64, f64> = std::collections::BTreeMap::new();
    let mut slow: std::collections::BTreeMap<u64, f64> = std::collections::BTreeMap::new();
    for e in text.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()) {
        let (Some(f), Some(t)) = (e["frame"].as_u64(), e["t"].as_f64()) else { continue };
        let t = anchors.get(&f).map_or(t, |&old: &f64| old.max(t));
        anchors.insert(f, t);
        if e["kind"] == "slow_frame"
            && let Some(ms) = e["ms"].as_f64()
        {
            slow.insert(f, ms / 1000.0);
        }
    }
    // Monotone in time, or the shares would go negative.
    let mut pts: Vec<(u64, f64)> = Vec::new();
    for (f, t) in anchors {
        if pts.last().is_none_or(|&(_, lt)| t >= lt) {
            pts.push((f, t));
        }
    }
    let Some(&(last, _)) = pts.last() else { return Vec::new() };
    let mut out: Vec<Option<f32>> = vec![None; last as usize + 1];
    let mut mean = 0.01_f64;
    for w in pts.windows(2) {
        let ((f0, t0), (f1, t1)) = (w[0], w[1]);
        let n = f1 - f0;
        if n == 0 {
            continue;
        }
        // Frames f0 .. f1 - 1 ran in this span; the delta of frame i is frame i - 1's length.
        let slow_in: Vec<(u64, f64)> = slow.range(f0..f1).map(|(&f, &s)| (f, s)).collect();
        let slow_total: f64 = slow_in.iter().map(|&(_, s)| s).sum();
        let plain = n - slow_in.len() as u64;
        if plain > 0 {
            mean = ((t1 - t0 - slow_total) / plain as f64).clamp(0.0001, 0.25);
        }
        for i in f0 + 1..=f1 {
            out[i as usize] = Some(mean as f32);
        }
        for (f, s) in slow_in {
            out[f as usize + 1] = Some(s.clamp(0.0001, 0.25) as f32);
        }
    }
    out
}
