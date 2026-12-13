//! Marks: F12 (or a `mark` line in the session's `control` file) saves the moment: the frame,
//! the last 10 s of audio and frame times, the telemetry and the game log's tail.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::Session;
use crate::Image;

/// Writes `marks/NNNN/` (`shot.png` when there is a frame, `audio.wav`, `frames.csv`,
/// `live.json`, `log.txt`, `draws.jsonl`) and a `mark` event; returns the folder.
#[allow(clippy::too_many_arguments)]
pub fn write_mark(
    s: &Session,
    n: u32,
    frame: u64,
    shot: Option<&Image>,
    audio: &[f32],
    frames_csv: &str,
    live: &serde_json::Value,
    log_tail: &str,
    draws: &str,
) -> PathBuf {
    let rel = format!("marks/{n:04}");
    let dir = s.path(&rel);
    if s.is_off() {
        return dir;
    }
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("[rs3] mark {n}: {e}");
        return dir;
    }
    let mut errors = Vec::new();
    if let Some(img) = shot
        && let Err(e) = crate::save_png(&dir.join("shot.png"), img)
    {
        errors.push(format!("shot.png: {e}"));
    }
    if let Err(e) = dsound::write_wav(&dir.join("audio.wav"), audio) {
        errors.push(format!("audio.wav: {e}"));
    }
    for (name, bytes) in [
        ("frames.csv", frames_csv.as_bytes().to_vec()),
        ("live.json", live.to_string().into_bytes()),
        ("log.txt", log_tail.as_bytes().to_vec()),
        // The frame's draw list (see `d3d8::draw_list_jsonl`); none without a renderer.
        ("draws.jsonl", draws.as_bytes().to_vec()),
    ] {
        if name == "draws.jsonl" && bytes.is_empty() {
            continue;
        }
        if let Err(e) = std::fs::write(dir.join(name), bytes) {
            errors.push(format!("{name}: {e}"));
        }
    }
    s.event(
        "mark",
        serde_json::json!({"n": n, "frame": frame, "dir": rel, "errors": errors}),
    );
    dir
}

/// At most one action per `min` (a held or hammered key makes one mark).
#[derive(Debug, Clone)]
pub struct Debounce {
    min: Duration,
    last: Option<Instant>,
}

impl Debounce {
    pub fn new(min: Duration) -> Self {
        Self { min, last: None }
    }

    pub fn allow(&mut self, now: Instant) -> bool {
        if self.last.is_some_and(|t| now.saturating_duration_since(t) < self.min) {
            return false;
        }
        self.last = Some(now);
        true
    }
}

/// Commands left in the session's `control` file (one per line), each taken once.
/// The file is moved aside before reading, so a line written meanwhile waits for next time.
pub fn take_control(s: &Session) -> Vec<String> {
    let path = s.path("control");
    let taken = s.path(".control.taken");
    if std::fs::rename(&path, &taken).is_err() {
        return Vec::new();
    }
    let text = std::fs::read_to_string(&taken).unwrap_or_default();
    let _ = std::fs::remove_file(&taken);
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}
