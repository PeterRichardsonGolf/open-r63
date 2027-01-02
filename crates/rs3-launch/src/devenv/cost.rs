//! What the session's own telemetry costs the game thread, part by part.
//!
//! The once-a-second work (reading the pawns, the memory counters, `live.json`) runs between two
//! frames, so all of it lands on one frame. [`Cost`] times each part; `live.json` carries the
//! result as `telemetry_ms`.

use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// The parts of the once-a-second work, timed one after another.
#[derive(Default)]
pub struct Cost {
    parts: Vec<Part>,
    seconds: u32,
    since: Option<Instant>,
}

struct Part {
    name: &'static str,
    /// This second so far, and the second before.
    now: Duration,
    last: Duration,
    max: Duration,
    total: Duration,
}

impl Cost {
    /// A second's work starts.
    pub fn start(&mut self, now: Instant) {
        self.seconds += 1;
        self.since = Some(now);
        for p in &mut self.parts {
            p.last = std::mem::take(&mut p.now);
        }
    }

    /// The part `name` ends: it took the time since the part before it.
    pub fn end(&mut self, name: &'static str, now: Instant) {
        let Some(since) = self.since.replace(now) else { return };
        self.add(name, now.saturating_duration_since(since));
    }

    /// `took` more spent on the part `name` this second, for work that runs on other frames too.
    pub fn add(&mut self, name: &'static str, took: Duration) {
        let i = self.parts.iter().position(|p| p.name == name).unwrap_or_else(|| {
            self.parts.push(Part { name, now: Duration::ZERO, last: Duration::ZERO, max: Duration::ZERO, total: Duration::ZERO });
            self.parts.len() - 1
        });
        let p = &mut self.parts[i];
        p.now += took;
        p.max = p.max.max(p.now);
        p.total += took;
    }

    /// `{part: {last, mean, max}}` in ms. `last` is the second before this one: the writer is a part
    /// itself, and others come after it.
    pub fn json(&self) -> Value {
        let ms = |d: Duration| (d.as_secs_f64() * 1e5).round() / 100.0;
        let mut v = json!({"seconds": self.seconds});
        for p in &self.parts {
            v[p.name] = json!({"last": ms(p.last), "mean": ms(p.total / self.seconds.max(1)), "max": ms(p.max)});
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_part_has_its_own_time_last_mean_and_longest() {
        let t = Instant::now();
        let at = |ms: u64| t + Duration::from_millis(ms);
        let mut c = Cost::default();
        c.end("early", at(5));
        c.start(at(10));
        c.end("pawns", at(14));
        c.end("live", at(15));
        c.start(at(1000));
        c.end("pawns", at(1002));
        c.add("casualty", Duration::from_millis(1));
        c.add("casualty", Duration::from_millis(3));
        let v = c.json();
        assert_eq!(v["seconds"], 2);
        assert_eq!(v["early"], Value::Null, "nothing was started");
        assert_eq!(v["pawns"], json!({"last": 4.0, "mean": 3.0, "max": 4.0}));
        assert_eq!(v["casualty"], json!({"last": 0.0, "mean": 2.0, "max": 4.0}), "not in the second before");
        assert_eq!(v["live"], json!({"last": 1.0, "mean": 0.5, "max": 1.0}), "not run yet this second");
        c.start(at(2000));
        assert_eq!(c.json()["casualty"]["last"], 4.0, "all that one second took");
    }
}
