//! What the start asked the disk (`start_disk` events, `live.json`'s `start_disk`, a line in the
//! log): on Windows each question opens a file, and thousands of them were most of the start.

use std::sync::Mutex;

use serde_json::{Value, json};

/// The frames reported at: the first one ends the engine's start, by the last one the menu is up.
const AT: [u64; 2] = [1, 30];

static SEEN: Mutex<Value> = Mutex::new(Value::Null);

/// Counts since the start of the program; `t` is the session's time.
fn report(frame: u64, t: f64, counts: &[(&'static str, u64, u64)]) -> Value {
    let mut v = json!({"frame": frame, "start_s": (t * 1000.0).round() / 1000.0});
    for (name, n, ns) in counts {
        v[*name] = json!({"n": n, "ms": (*ns as f64 / 1e4).round() / 100.0});
    }
    v
}

fn line(v: &Value) -> String {
    let part = |(k, x): (&String, &Value)| Some(format!("{k} {} ({:.0} ms)", x["n"].as_u64()?, x["ms"].as_f64()?));
    let parts: Vec<String> = v.as_object().into_iter().flatten().filter_map(part).collect();
    format!("[start] frame {} after {:.1} s; files: {}", v["frame"], v["start_s"].as_f64().unwrap_or(0.0), parts.join(", "))
}

/// Called after each frame, with the number of frames done: the event to write, at two of them.
pub fn after_frame(frame: u64, t: impl FnOnce() -> f64) -> Option<Value> {
    if !AT.contains(&frame) {
        return None;
    }
    let v = report(frame, t(), &win_api::disk_questions());
    eprintln!("{}", line(&v));
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if !seen.is_object() {
        *seen = json!({});
    }
    seen[format!("frame_{frame}")] = v.clone();
    Some(v)
}

/// What was reported so far; null before the first frame.
pub fn json() -> Value {
    SEEN.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_has_each_kind_with_its_count_and_time() {
        let v = report(30, 12.3456, &[("exists", 7, 2_500_000), ("list", 0, 0)]);
        assert_eq!(v, json!({"frame": 30, "start_s": 12.346, "exists": {"n": 7, "ms": 2.5}, "list": {"n": 0, "ms": 0.0}}));
        assert_eq!(line(&v), "[start] frame 30 after 12.3 s; files: exists 7 (2 ms), list 0 (0 ms)");
    }

    #[test]
    fn it_is_made_at_two_frames_only() {
        assert!(after_frame(2, || 0.0).is_none());
        assert_eq!(after_frame(30, || 2.0).unwrap()["frame"], 30);
        assert_eq!(json()["frame_30"]["start_s"], 2.0);
    }
}
