//! The feature log: which of a pack's listed features a session really used. This module holds
//! each feature's state; [`recorder`] feeds it during a run and writes what it returns.

pub mod host;
pub mod list;
pub mod pictures;
pub mod player;
pub mod props;
pub mod recorder;

use serde_json::{Value, json};

pub use list::{Feature, Signal, load, parse};

use super::Session;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    NotSeen,
    Seen,
    Problem,
}

impl State {
    /// The name in events and `features.json`.
    fn name(self) -> &'static str {
        match self {
            State::NotSeen => "not_seen",
            State::Seen => "seen",
            State::Problem => "problem",
        }
    }
}

struct Entry {
    state: State,
    count: u64,
    /// `{frame, time, detail}` of the first use, or of the first problem once there is one.
    first: Value,
}

/// A Windows function nothing implements, which some DLL imports.
struct Missing {
    /// `dll!function`.
    name: String,
    /// It was called, which ends the run.
    called: bool,
}

/// The listed features and what was recorded of each.
pub struct Features {
    list: Vec<Feature>,
    /// One per listed feature, in the list's order.
    entries: Vec<Entry>,
    /// Not listed by a pack: each one the run met, in the order it was met.
    missing: Vec<Missing>,
}

impl Features {
    pub fn new(list: Vec<Feature>) -> Features {
        let entries = list
            .iter()
            .map(|_| Entry {
                state: State::NotSeen,
                count: 0,
                first: Value::Null,
            })
            .collect();
        Features {
            list,
            entries,
            missing: Vec::new(),
        }
    }

    pub fn list(&self) -> &[Feature] {
        &self.list
    }

    fn state(&self, id: &str) -> Option<State> {
        let i = self.list.iter().position(|f| f.id == id)?;
        Some(self.entries[i].state)
    }

    /// Records a use. The first one returns the `feature` event's fields; later ones only count.
    /// A feature with a problem stays one. An unlisted id is ignored.
    pub fn seen(&mut self, id: &str, frame: u64, t: f64, detail: Value) -> Option<Value> {
        self.record(State::Seen, id, frame, t, detail)
    }

    /// Keeps `detail` for a feature not seen yet (something short of a use, such as a colour key
    /// tap that changed nothing). It is no event and no count; a use or problem replaces it.
    pub fn note(&mut self, id: &str, frame: u64, t: f64, detail: Value) {
        let Some(i) = self.list.iter().position(|f| f.id == id) else {
            return;
        };
        let entry = &mut self.entries[i];
        if entry.state == State::NotSeen {
            entry.first = json!({"frame": frame, "time": t, "detail": detail});
        }
    }

    /// Records a problem. The first one returns the event's fields, also after a use.
    pub fn problem(&mut self, id: &str, frame: u64, t: f64, detail: Value) -> Option<Value> {
        self.record(State::Problem, id, frame, t, detail)
    }

    fn record(
        &mut self,
        state: State,
        id: &str,
        frame: u64,
        t: f64,
        detail: Value,
    ) -> Option<Value> {
        let i = self.list.iter().position(|f| f.id == id)?;
        let entry = &mut self.entries[i];
        entry.count += 1;
        let news = entry.state == State::NotSeen
            || (state == State::Problem && entry.state == State::Seen);
        if !news {
            return None;
        }
        entry.state = state;
        // `time`, not `t`: the session stamps each event with its own `t`.
        entry.first = json!({"frame": frame, "time": t, "detail": detail});
        let mut event = entry.first.clone();
        event["id"] = id.into();
        event["state"] = state.name().into();
        Some(event)
    }

    fn missing(&mut self, dll: &str, function: &str) -> &mut Missing {
        let name = format!("{dll}!{function}");
        let i = self.missing.iter().position(|e| e.name == name);
        let i = i.unwrap_or_else(|| {
            self.missing.push(Missing {
                name,
                called: false,
            });
            self.missing.len() - 1
        });
        &mut self.missing[i]
    }

    /// Records a function nothing implements that a loaded DLL imports: no problem until called.
    pub fn missing_linked(&mut self, dll: &str, function: &str) {
        self.missing(dll, function);
    }

    /// Records a call of a function nothing implements, a problem. The first one returns the
    /// event's fields: `missing` is the function, in place of a feature's `id`.
    pub fn missing_called(
        &mut self,
        dll: &str,
        function: &str,
        frame: u64,
        t: f64,
    ) -> Option<Value> {
        let entry = self.missing(dll, function);
        if std::mem::replace(&mut entry.called, true) {
            return None;
        }
        let state = State::Problem.name();
        Some(json!({"missing": entry.name, "state": state, "frame": frame, "time": t}))
    }

    /// The content of `features.json`, which is read back and joined across sessions:
    ///
    /// ```text
    /// {"version": 1,
    ///  "features": [{"id": "...", "label": "...",
    ///                "state": "not_seen" | "seen" | "problem",
    ///                "count": 0,
    ///                "first": null | {"frame": 0, "time": 0.0, "detail": <any>}}],
    ///  "missing": [{"name": "<dll>!<function>", "called": false}]}
    /// ```
    ///
    /// `version` goes up when a reader of the old format would misread the new one; the first
    /// files had none. Every listed feature is there, in the list's order. `count` counts uses and problems.
    /// `first` is the first use, or the first problem once there is one; `time` is in seconds.
    /// A feature not seen may still have one: its last [`Features::note`].
    /// `missing` holds the functions nothing implements that a DLL imports; one that was called
    /// is a problem.
    pub fn summary(&self) -> Value {
        let features: Vec<Value> = self
            .list
            .iter()
            .zip(&self.entries)
            .map(|(f, e)| {
                json!({"id": f.id, "label": f.label, "state": e.state.name(), "count": e.count, "first": e.first})
            })
            .collect();
        let missing: Vec<Value> = self
            .missing
            .iter()
            .map(|e| json!({"name": e.name, "called": e.called}))
            .collect();
        json!({"version": 1, "features": features, "missing": missing})
    }

    /// Writes `features.json`. A failed write is the session's to report; it stops nothing.
    pub fn write(&self, session: &Session) {
        session.write_atomic("features.json", self.summary().to_string().as_bytes());
    }

    /// How many are seen (without a problem), and how many are listed.
    pub fn counts(&self) -> (usize, usize) {
        (
            self.entries
                .iter()
                .filter(|e| e.state == State::Seen)
                .count(),
            self.list.len(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn two() -> Features {
        let feature = |id: &str| Feature {
            id: id.into(),
            label: id.to_uppercase(),
            signal: Signal::Log { starts: id.into() },
        };
        Features::new(vec![feature("a"), feature("b")])
    }

    #[test]
    fn the_first_use_is_an_event_and_later_ones_count() {
        let mut f = two();
        let event = f.seen("a", 7, 1.5, json!({"class": "X"})).unwrap();
        assert_eq!(
            event,
            json!({"id": "a", "state": "seen", "frame": 7, "time": 1.5, "detail": {"class": "X"}})
        );
        assert_eq!(f.seen("a", 9, 2.0, json!(null)), None);
        assert_eq!(f.seen("unlisted", 9, 2.0, json!(null)), None);
        assert_eq!(f.counts(), (1, 2));
        assert_eq!(
            f.summary(),
            json!({"version": 1, "features": [
                {"id": "a", "label": "A", "state": "seen", "count": 2,
                 "first": {"frame": 7, "time": 1.5, "detail": {"class": "X"}}},
                {"id": "b", "label": "B", "state": "not_seen", "count": 0, "first": null},
            ], "missing": []})
        );
    }

    #[test]
    fn a_problem_is_not_overwritten_by_seen() {
        let mut f = two();
        assert!(f.problem("a", 3, 0.5, json!("broken")).is_some());
        assert_eq!(f.seen("a", 4, 0.6, json!("fine")), None);
        assert_eq!(f.problem("a", 5, 0.7, json!("again")), None);
        let a = &f.summary()["features"][0];
        assert_eq!(a["state"], "problem");
        assert_eq!(a["count"], 3);
        assert_eq!(a["first"]["detail"], "broken");
        assert_eq!(f.counts(), (0, 2));
    }

    #[test]
    fn a_later_problem_is_reported_with_its_own_evidence() {
        let mut f = two();
        f.seen("a", 1, 0.1, json!("fine"));
        let event = f.problem("a", 8, 0.8, json!("broken")).unwrap();
        assert_eq!(event["state"], "problem");
        assert_eq!(f.summary()["features"][0]["first"]["frame"], 8);
    }
}
