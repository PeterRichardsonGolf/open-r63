//! The feature log of one run: what `play` owns and the frame loop steps. It gathers the signals,
//! writes the `feature` events, `features.json` and the pictures, and never writes to the guest.
//!
//! Limit: the game writes its log 4 KB at a time, so a [`Signal::Log`] feature's event, and its
//! picture, can come well after the line was logged.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use x86_jit::{ExecError, Machine};

use super::host::HostWatch;
use super::pictures::Pictures;
use super::props::PropWatch;
use super::{Features, Signal, State, load, player};
use crate::devenv::pawn_count::PawnCount;
use crate::devenv::{Session, logtap};
use crate::reticle_watch;

/// How often `features.json` is written during a run.
const WRITE_EVERY: Duration = Duration::from_secs(60);

pub struct Recorder {
    features: Features,
    /// None until [`Recorder::start`].
    host: Option<HostWatch>,
    props: PropWatch,
    /// The [`Signal::Log`] features, in the order of the texts given to the log tap.
    logs: Vec<usize>,
    pictures: Pictures,
    written: Instant,
}

fn warn(session: &Session, frame: u64, error: &str) {
    eprintln!("[features] {error}");
    let what = "features";
    session.event(
        "warn",
        json!({"frame": frame, "what": what, "error": error}),
    );
}

impl Recorder {
    /// The log of the list `name` (see [`load`]); None, with nothing read, without a name or a
    /// session or with `RS3_FEATURES=0`. Bad entries are `warn` events; a list with no good one
    /// makes no log.
    pub fn open(
        name: Option<&str>,
        data: Option<&Path>,
        session: Option<&Session>,
    ) -> Option<Self> {
        let (name, data, session) = (name?, data?, session?);
        if std::env::var("RS3_FEATURES").as_deref() == Ok("0") {
            return None;
        }
        let (list, errors) = load(data, name);
        for e in errors {
            warn(session, 0, &e);
        }
        if list.is_empty() {
            return None;
        }
        eprintln!("[features] {} listed in {name}", list.len());
        Some(Recorder {
            props: PropWatch::new(&list),
            features: Features::new(list),
            host: None,
            logs: Vec::new(),
            pictures: Pictures::new(session.path("features")),
            written: Instant::now(),
        })
    }

    /// Starts every watch. Call it after `win_api::install` and `logtap::install` and before the
    /// game boots, which already opens packages, loads DLLs and logs.
    pub fn start(&mut self, m: &mut Machine, layers: &[PathBuf], overlay: &Path) {
        self.host = Some(HostWatch::new(m, &self.features, layers, overlay));
        let mut texts = Vec::new();
        for (i, f) in self.features.list().iter().enumerate() {
            if let Signal::Log { starts } = &f.signal {
                self.logs.push(i);
                texts.push(starts.clone());
            }
        }
        logtap::set_log_starts(texts);
        // Uses left by an earlier run in this process are not this one's.
        drop(reticle_watch::take_uses());
        reticle_watch::watch_colours(None);
        reticle_watch::watch_player(true);
    }

    /// The classes for the shared scan ([`PawnCount::also_find`]): the listed ones, then the
    /// reticle colours.
    pub fn scan_classes(&self) -> Vec<String> {
        let mut classes = self.props.classes().to_vec();
        classes.push(player::COLOURS.into());
        classes
    }

    /// The controller hook could not be installed, so no weapon or sight can be seen.
    pub fn no_player(&self, session: Option<&Session>, frame: u64) {
        if let Some(s) = session {
            warn(
                s,
                frame,
                "no controller hook: weapons and sights are not seen",
            );
        }
    }

    /// After each engine frame: records what was used in it. While nothing is, it only compares
    /// values.
    pub fn step(
        &mut self,
        m: &mut Machine,
        pawns: Option<&PawnCount>,
        session: &Session,
        frame: u64,
    ) {
        let t = session.elapsed();
        let mut events = self.signals(frame, t);
        if let Some(host) = &mut self.host {
            events.extend(host.step(m, &mut self.features, frame, t));
        }
        if let Some(pc) = pawns {
            // The colours' class comes after the listed ones (see `scan_classes`).
            let number = self.props.classes().len();
            let colours = pc.found().iter().find(|f| f.0 == number);
            reticle_watch::watch_colours(colours.map(|&(_, obj, class)| (obj, class)));
            for i in self.props.step(pc.reflect(), m, pc.found()) {
                events.extend(self.seen(i, frame, t));
            }
            for e in self.props.take_warnings() {
                warn(session, frame, &e);
            }
        }
        for event in events {
            if event["state"] == State::Seen.name()
                && let Some(id) = event["id"].as_str()
            {
                self.pictures.want(id);
            }
            session.event("feature", event);
        }
        let now = Instant::now();
        // Before the first drawn frame a picture would be black: the features wait.
        let (presents, draws) = d3d8::counters(m);
        if presents > 0 && draws > 0 {
            self.pictures.step(now, || d3d8::read_back_later(m));
        }
        if let Some(e) = self.pictures.take_failure() {
            warn(session, frame, &e);
        }
        if now.saturating_duration_since(self.written) >= WRITE_EVERY {
            self.written = now;
            self.features.write(session);
        }
    }

    /// What the controller hook and the log tap kept since the last call.
    fn signals(&mut self, frame: u64, t: f64) -> Vec<Value> {
        let mut events = Vec::new();
        for used in reticle_watch::take_uses() {
            events.extend(player::record(&used, &mut self.features, frame, t));
        }
        for hit in logtap::take_log_hits() {
            if let Some(&i) = self.logs.get(hit) {
                events.extend(self.seen(i, frame, t));
            }
        }
        events
    }

    /// Records a use of the listed feature `i`, a property or a log line.
    fn seen(&mut self, i: usize, frame: u64, t: f64) -> Option<Value> {
        let f = &self.features.list()[i];
        let detail = match &f.signal {
            Signal::Prop {
                class, prop, value, ..
            } => json!({"class": class, "prop": prop, "value": value}),
            Signal::Log { starts } => json!({"starts": starts}),
            _ => Value::Null,
        };
        let id = f.id.clone();
        self.features.seen(&id, frame, t, detail)
    }

    /// The log lines the game still held when it stopped (a crash gives it no chance to write
    /// them). Call it before `win_api::flush_unflushed`, which empties that buffer.
    pub fn log_tail(&self, m: &Machine) {
        if self.logs.is_empty() {
            return;
        }
        for (path, bytes) in win_api::unflushed_writes(m) {
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("log"))
            {
                logtap::feed_tail(&bytes);
            }
        }
    }

    /// The end of the run, however it ended: the last uses, `features.json` and the pictures
    /// still being written. After an error call it once the crash bundle is written (see
    /// [`HostWatch::finish`]).
    pub fn finish(
        &mut self,
        m: &mut Machine,
        error: Option<&ExecError>,
        session: &Session,
        frame: u64,
    ) {
        if let Some(mut host) = self.host.take() {
            self.stop();
            for event in self.signals(frame, session.elapsed()) {
                session.event("feature", event);
            }
            logtap::set_log_starts(Vec::new());
            host.finish(m, &mut self.features, error, session, frame);
        } else {
            self.features.write(session);
        }
        self.pictures.finish();
        if let Some(e) = self.pictures.take_failure() {
            warn(session, frame, &e);
        }
    }

    /// Turns the process-wide watches off: the next run may have no list.
    fn stop(&self) {
        reticle_watch::watch_player(false);
        reticle_watch::watch_colours(None);
    }

    /// How many features are seen, and how many are listed.
    pub fn counts(&self) -> (usize, usize) {
        self.features.counts()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_picture_is_asked_for_before_the_first_drawn_frame() {
        let d = tempfile::tempdir().unwrap();
        let session = Session::create(d.path(), 5);
        let mut m = Machine::new(guest_mem::GuestMemory::new().unwrap()).unwrap();
        let mut log = Recorder::open(Some("ce-2.6"), Some(d.path()), Some(&session)).unwrap();
        log.pictures.want("hands-base");
        // Nothing has set up a renderer yet: asked, it could give no frame, which would be told.
        log.step(&mut m, None, &session, 1);
        let events = std::fs::read_to_string(session.path("events.jsonl")).unwrap_or_default();
        assert_eq!(events, "");
    }
}
