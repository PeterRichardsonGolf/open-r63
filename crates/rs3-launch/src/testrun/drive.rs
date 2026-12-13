//! The TEST RUN in the frame loop: feeds the runner what happened each frame (claimed keys, the
//! mission coming up, scene steps finishing, game time) and carries out what it answers (mission
//! starts, steps, marks, records, the card). `lib.rs::run` makes one only when the run was started
//! as a TEST RUN; with none, none of this runs.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde_json::json;
use win_api::window::HostEvent;
use x86_jit::Machine;

use super::card::{self, CardText};
use super::list::{Corner, Step, TestList};
use super::results::{Record, Results, Verdict, results_path};
use super::runner::{Action, Input, NOTE_TAGS, PadVerdict, Runner, State, key_char};
use crate::devenv::Session;
use crate::{mapstart, script};

/// The lists to play, in order, and the launch profile they run on (for the records).
#[derive(Debug, Clone)]
pub struct TestRunConfig {
    pub lists: Vec<TestList>,
    pub profile: String,
}

/// What a TEST RUN did, for tests.
#[derive(Debug, Clone, Default)]
pub struct TestRunOutcome {
    /// Every record written, in order.
    pub records: Vec<Record>,
    /// Cards shown (each test card and each summary).
    pub cards: u32,
    /// The head line of each card shown (`TEST 2 / 2`; `SUMMARY` for a summary), in order.
    pub heads: Vec<String>,
    /// The missions started: (list id, test id), in order.
    pub starts: Vec<(String, String)>,
    /// The last list's summary was dismissed.
    pub finished: bool,
}

/// The runner's state as the frame loop last saw it (telemetry, and the game tests' key timing).
#[derive(Debug, Clone, PartialEq)]
pub struct Live {
    /// The list being played (index into the run's lists).
    pub list: usize,
    /// The test being played (index into the list's tests).
    pub test: Option<usize>,
    pub state: State,
    /// How many times `test` or `state` changed.
    pub changes: u64,
    pub finished: bool,
}

thread_local! {
    static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
}

/// The TEST RUN state of the run on this thread (None when no TEST RUN runs here).
pub fn live() -> Option<Live> {
    LIVE.with(|l| l.borrow().clone())
}

/// A mission start must have the mission in play within this much wall time.
const START_TIMEOUT: Duration = Duration::from_secs(120);
/// After a leave, the menus need this many frames before a start (as the script's `leave`).
const LEAVE_FRAMES: u64 = 600;
/// The mission is in play once the start is over and no menu has been up for this many frames.
const READY_FRAMES: u64 = 60;
/// `R6Console.LeaveR6Game`: back to the custom mission menu.
const LEAVE_TO_MENU: u8 = 5;

const VK_SHIFT: u8 = 0x10;
const VK_LSHIFT: u8 = 0xA0;
const VK_RSHIFT: u8 = 0xA1;
const VK_ENTER: u8 = 0x0D;
const VK_ESCAPE: u8 = 0x1B;
const VK_BACKSPACE: u8 = 0x08;

/// One mission start in progress.
struct Start {
    began: Instant,
    ms: mapstart::MapStart,
    /// The frame from which no menu has been up, once the start is over.
    calm_since: Option<u64>,
}

/// What the frame loop must do this frame for the run.
#[derive(Debug, Default)]
pub struct FrameOut {
    /// Window events to deliver, by frame (scene steps).
    pub events: Vec<(u64, HostEvent)>,
    /// Write a mark of this frame and tell [`Driver::mark_written`] where it went.
    pub mark: bool,
}

/// Where a run writes and what its records say about the build.
pub struct Ctx {
    /// The player's data folder (results go under it); `None`: the overlay.
    pub data: Option<PathBuf>,
    pub build: String,
    /// The trees plans are looked up in, highest first (overlay, layers, game).
    pub roots: Vec<PathBuf>,
    pub overlay: PathBuf,
}

pub struct Driver {
    lists: Vec<TestList>,
    profile: String,
    ctx: Ctx,
    list: usize,
    runner: Option<Runner>,
    results: Results,
    results_file: PathBuf,
    /// Actions not yet carried out (the first ones wait for the window).
    queued: VecDeque<Action>,
    start: Option<Start>,
    /// A mission start went past the main menu since the last leave: the next start leaves first.
    away: bool,
    /// The running scene step is done after this frame.
    step_until: Option<u64>,
    shift: bool,
    note_open: bool,
    /// The mark of the verdict being given, for its record (and a fail's note record).
    mark: Option<String>,
    mark_asked: bool,
    /// Fail and note records given in a frame that asked for a mark: written as soon as the frame
    /// loop has written the mark (the same frame, [`Driver::mark_written`]), naming it.
    held: Vec<Record>,
    card: Option<(CardText, Corner)>,
    note: Option<(String, Option<usize>)>,
    summary: Option<[u32; 4]>,
    dirty: bool,
    game_seconds: f32,
    out: TestRunOutcome,
    live: Live,
}

impl Driver {
    pub fn new(cfg: &TestRunConfig, ctx: Ctx) -> Driver {
        let mut d = Driver {
            lists: cfg.lists.clone(),
            profile: cfg.profile.clone(),
            ctx,
            list: 0,
            runner: None,
            results: Results::default(),
            results_file: PathBuf::new(),
            queued: VecDeque::new(),
            start: None,
            away: false,
            step_until: None,
            shift: false,
            note_open: false,
            mark: None,
            mark_asked: false,
            held: Vec::new(),
            card: None,
            note: None,
            summary: None,
            dirty: false,
            game_seconds: 0.0,
            out: TestRunOutcome::default(),
            live: Live { list: 0, test: None, state: State::Loading, changes: 0, finished: false },
        };
        d.begin_list();
        d.publish();
        d
    }

    fn data(&self) -> &Path {
        self.ctx.data.as_deref().unwrap_or(&self.ctx.overlay)
    }

    /// Starts list `self.list` (or ends the run after the last one).
    fn begin_list(&mut self) {
        let Some(l) = self.lists.get(self.list).cloned() else {
            self.runner = None;
            self.out.finished = true;
            self.live.finished = true;
            return;
        };
        self.results_file = results_path(self.data(), &l.id);
        self.results = Results::load(&self.results_file);
        let pending: Vec<usize> = l.tests.iter().enumerate().filter(|(_, t)| !self.results.done(t)).map(|(i, _)| i).collect();
        let (r, actions) = Runner::new(l, pending);
        self.runner = Some(r);
        self.queued.extend(actions);
    }

    /// The results file of the list being played.
    pub fn results_file(&self) -> &Path {
        &self.results_file
    }

    /// Call once per frame, after the engine frame. `menu_up`: the menu signal (`None`: unknown);
    /// `mod_ready`: a profile's mod switch is over.
    pub fn after_frame(
        &mut self,
        m: &mut Machine,
        frame: u64,
        dt: f32,
        menu_up: Option<bool>,
        mod_ready: bool,
        session: Option<&Session>,
    ) -> FrameOut {
        let mut fo = FrameOut::default();
        let mut inputs: VecDeque<Input> = VecDeque::new();
        // A mark asked for last frame was never written (no mark taken): the records go without it.
        if !self.held.is_empty() {
            self.mark_written(None, session);
        }
        for e in win_api::window::take_claimed(m) {
            self.claimed(e, &mut inputs);
        }
        self.game_seconds += dt;
        inputs.push_back(Input::Tick { game_seconds: self.game_seconds });
        self.watch_start(m, frame, menu_up, mod_ready, session, &mut inputs);
        if self.step_until.is_some_and(|f| frame >= f) {
            self.step_until = None;
            inputs.push_back(Input::StepDone);
        }
        loop {
            if let Some(a) = self.queued.pop_front() {
                self.apply(m, frame, a, session, &mut fo, &mut inputs);
                continue;
            }
            let Some(i) = inputs.pop_front() else { break };
            if let Some(r) = self.runner.as_mut() {
                self.queued.extend(r.step(i));
            }
        }
        if self.dirty {
            self.dirty = false;
            self.draw(m);
        }
        if std::mem::take(&mut self.mark_asked) {
            fo.mark = true;
        }
        self.publish();
        fo
    }

    /// The mark asked for this frame was written to `dir` (`None`: no session, no mark). The fail
    /// and note records given this frame are written now, naming it.
    pub fn mark_written(&mut self, dir: Option<&Path>, session: Option<&Session>) {
        self.mark = dir.map(|d| d.display().to_string());
        for mut r in std::mem::take(&mut self.held) {
            r.mark = self.mark.clone();
            self.write(r, session);
        }
        if !self.note_open {
            self.mark = None;
        }
    }

    /// A pad chord (from the pad mapper) as runner input.
    pub fn pad(&mut self, p: PadVerdict) {
        if let Some(r) = self.runner.as_mut() {
            self.queued.extend(r.step(Input::Pad(p)));
        }
    }

    /// A list is being played (the pad's chords are on).
    pub fn active(&self) -> bool {
        self.runner.is_some()
    }

    /// The note box is open.
    pub fn note_open(&self) -> bool {
        self.note_open
    }

    pub fn outcome(mut self) -> TestRunOutcome {
        std::mem::take(&mut self.out)
    }

    /// A key or character the window layer took for the run.
    fn claimed(&mut self, e: HostEvent, inputs: &mut VecDeque<Input>) {
        match e {
            HostEvent::Key { vk, down: true, .. } => {
                if matches!(vk, VK_SHIFT | VK_LSHIFT | VK_RSHIFT) {
                    self.shift = true;
                }
                inputs.push_back(Input::Key(vk));
                // The window sends keys, not text: the note box types what the key would type.
                if self.note_open
                    && !matches!(vk, VK_ENTER | VK_ESCAPE | VK_BACKSPACE)
                    && let Some(c) = key_char(vk, self.shift)
                {
                    inputs.push_back(Input::Char(c));
                }
            }
            HostEvent::Key { vk, down: false, .. } => {
                if matches!(vk, VK_SHIFT | VK_LSHIFT | VK_RSHIFT) {
                    self.shift = false;
                }
                inputs.push_back(Input::KeyUp(vk));
            }
            HostEvent::Char(c) => inputs.push_back(Input::Char(c)),
            _ => {}
        }
    }

    /// The mission start in progress: its menu steps, then "in play" once no menu has been up for
    /// a while; a start that fails or takes too long is a failed mission.
    fn watch_start(
        &mut self,
        m: &mut Machine,
        frame: u64,
        menu_up: Option<bool>,
        mod_ready: bool,
        session: Option<&Session>,
        inputs: &mut VecDeque<Input>,
    ) {
        let Some(st) = self.start.as_mut() else { return };
        let failed = |why: String, d: &mut Driver, inputs: &mut VecDeque<Input>| {
            event(session, "test_run_start", json!({"frame": frame, "ok": false, "error": why}));
            eprintln!("[testrun] frame {frame}: the mission did not start: {why}");
            d.start = None;
            inputs.push_back(Input::MissionFailed(why));
        };
        if st.began.elapsed() > START_TIMEOUT {
            return failed(format!("the mission was not in play within {} s", START_TIMEOUT.as_secs()), self, inputs);
        }
        if !st.ms.done() {
            if let Some(r) = st.ms.after_frame(m, frame, mod_ready) {
                match r {
                    Ok(msg) => {
                        eprintln!("[testrun] {msg}");
                        self.away = true;
                    }
                    Err(e) => return failed(format!("the start failed: {e}"), self, inputs),
                }
            }
            return;
        }
        if menu_up == Some(false) {
            let since = *st.calm_since.get_or_insert(frame);
            if frame >= since + READY_FRAMES {
                self.start = None;
                event(session, "test_run_start", json!({"frame": frame, "ok": true}));
                inputs.push_back(Input::MissionReady);
            }
        } else {
            st.calm_since = None;
        }
    }

    fn apply(&mut self, m: &mut Machine, frame: u64, a: Action, session: Option<&Session>, fo: &mut FrameOut, inputs: &mut VecDeque<Input>) {
        match a {
            Action::StartMission { test, .. } => self.start_mission(m, frame, test, session, inputs),
            Action::RunStep(step) => self.run_step(m, frame, step, session, fo, inputs),
            Action::Mark => {
                self.mark = None;
                self.mark_asked = true;
            }
            Action::Append { test, verdict, note } => {
                if let Some(r) = self.record(test, verdict, note, session) {
                    if self.mark_asked && matches!(verdict, Verdict::Fail | Verdict::Note) {
                        self.held.push(r);
                    } else {
                        self.write(r, session);
                    }
                }
            }
            Action::Card(c, corner) => {
                self.card = c.map(|c| {
                    self.out.cards += 1;
                    self.out.heads.push(c.head.clone());
                    (c, corner)
                });
                self.dirty = true;
            }
            Action::NoteBox(n, tag) => {
                self.note_open = n.is_some();
                if n.is_none() {
                    // A note dropped with Escape leaves its mark on disk but names it in no record.
                    self.mark = None;
                }
                self.note = n.map(|t| (t, tag));
                self.dirty = true;
            }
            Action::Summary { pass, fail, skip, note } => {
                self.summary = Some([pass, fail, skip, note]);
                self.out.cards += 1;
                self.out.heads.push("SUMMARY".into());
                event(session, "test_run_summary", json!({"frame": frame, "pass": pass, "fail": fail, "skip": skip, "note": note, "results": self.results_file.display().to_string()}));
                self.dirty = true;
            }
            Action::ClaimKeys(keys) => win_api::window::set_claimed_keys(m, &keys),
            Action::TextCapture(on) => win_api::window::set_text_capture(m, on),
            Action::Finished => {
                if !self.held.is_empty() {
                    self.mark_written(None, session);
                }
                self.summary = None;
                self.card = None;
                self.note = None;
                self.dirty = true;
                event(session, "test_run_list_done", json!({"frame": frame, "list": self.lists.get(self.list).map(|l| l.id.clone())}));
                self.list += 1;
                self.begin_list();
                if self.runner.is_none() && self.away {
                    // The last list is over: back to the menus.
                    let r = mapstart::leave(m, LEAVE_TO_MENU);
                    eprintln!("[testrun] frame {frame}: the run is over; leave {r:?}");
                    self.away = false;
                }
            }
        }
    }

    fn start_mission(&mut self, m: &mut Machine, frame: u64, test: usize, session: Option<&Session>, inputs: &mut VecDeque<Input>) {
        let Some(list) = self.lists.get(self.list) else { return };
        let t = &list.tests[test];
        self.out.starts.push((list.id.clone(), t.id.clone()));
        let mut at = frame + 1;
        // A start that went past the main menu (a mission in play, or one that failed on the
        // way) is left first, as the menus leave a mission.
        if std::mem::take(&mut self.away) {
            let r = mapstart::leave(m, LEAVE_TO_MENU);
            eprintln!("[testrun] frame {frame}: leave {r:?}");
            at = frame + LEAVE_FRAMES;
        }
        let step = mapstart::MapStep { frame: at, map: t.map.clone(), game: t.game.clone(), plan: t.plan.clone(), observer: t.observer, stay: false };
        event(session, "test_run_start", json!({"frame": frame, "list": list.id, "test": t.id, "map": t.map, "from": at}));
        match mapstart::prepare(&step, &self.ctx.roots, &self.ctx.overlay) {
            Ok(prep) => {
                eprintln!("[testrun] frame {frame}: test {}: {} as {}", t.id, prep.map, prep.game_class);
                self.start = Some(Start { began: Instant::now(), ms: mapstart::MapStart::new(&step, prep), calm_since: None });
            }
            Err(e) => {
                let why = format!("map {}: {e}", t.map);
                eprintln!("[testrun] frame {frame}: {why}");
                event(session, "test_run_start", json!({"frame": frame, "ok": false, "error": why}));
                inputs.push_back(Input::MissionFailed(why));
            }
        }
    }

    fn run_step(&mut self, m: &mut Machine, frame: u64, step: Step, session: Option<&Session>, fo: &mut FrameOut, inputs: &mut VecDeque<Input>) {
        event(session, "test_run_step", json!({"frame": frame, "step": format!("{step:?}")}));
        let events: Vec<(u64, HostEvent)> = match step {
            Step::Wait(_) => Vec::new(),
            Step::Aid(name) => {
                match super::aid::run_aid(m, &name) {
                    // An aid reads state that is fresh only after a frame is drawn (a pawn's eye):
                    // the next step waits two drawn frames, as after every other step kind.
                    Ok(()) => self.step_until = Some(frame + 2),
                    Err(e) => {
                        eprintln!("[testrun] frame {frame}: {e}");
                        inputs.push_back(Input::MissionFailed(e));
                    }
                }
                return;
            }
            Step::Console(text) => script::console_events(frame + 1, &text),
            Step::Key { vk, down } => script_events(&format!("{} key {vk} {}", frame + 1, if down { "down" } else { "up" })),
            Step::Click { x, y } => script_events(&format!("{} click {x} {y}", frame + 1)),
        };
        let last = events.iter().map(|(f, _)| *f).max().unwrap_or(frame);
        fo.events.extend(events);
        self.step_until = Some(last + 2);
    }

    /// The record of a verdict (or a fail's note) on test `test` of the list being played; a fail
    /// or a note names the mark of the verdict being given.
    fn record(&self, test: usize, verdict: Verdict, note: String, session: Option<&Session>) -> Option<Record> {
        let list = self.lists.get(self.list)?;
        let t = &list.tests[test];
        Some(Record {
            list: list.id.clone(),
            test: t.id.clone(),
            rev: t.rev,
            verdict,
            note,
            mark: if matches!(verdict, Verdict::Fail | Verdict::Note) { self.mark.clone() } else { None },
            session: session.map(|s| s.dir.display().to_string()),
            build: self.ctx.build.clone(),
            profile: self.profile.clone(),
            time: crate::devenv::stamp(SystemTime::now()),
        })
    }

    /// Appends `r` to the results file (synced to disk) and to the telemetry.
    fn write(&mut self, r: Record, session: Option<&Session>) {
        if let Err(e) = self.results.append(&self.results_file, &r) {
            eprintln!("[testrun] the record could not be written to {}: {e}", self.results_file.display());
        }
        event(session, "test_run_record", serde_json::to_value(&r).unwrap_or_default());
        self.out.records.push(r);
    }

    /// The card, the note box under it, or the summary, as one host panel.
    fn draw(&self, m: &mut Machine) {
        let host = win_api::window::host_size(m);
        let scale = card::scale_for(host);
        let (img, corner) = if let Some([p, f, s, n]) = self.summary {
            (Some(card::summary(p, f, s, n, &self.results_file.display().to_string(), scale)), Corner::default())
        } else {
            let corner = self.card.as_ref().map(|(_, c)| *c).unwrap_or_default();
            let c = self.card.as_ref().map(|(t, _)| card::card(t, scale));
            // A FAIL's box (the fail is on record) and a NOTE's say different things about Escape.
            let fail = matches!(self.runner.as_ref().map(Runner::state), Some(State::NoteFor(Verdict::Fail)));
            let n = self.note.as_ref().map(|(t, tag)| card::note_box(t, tag.map(|i| (&NOTE_TAGS[..], i)), fail, scale));
            (stack(c, n, 4 * scale), corner)
        };
        match img {
            Some(img) => {
                let (x, y) = card::place(corner, host, (img.w, img.h));
                d3d8::set_card(m, Some(&img), x, y);
            }
            None => d3d8::set_card(m, None, 0, 0),
        }
    }

    fn publish(&mut self) {
        let (test, state) = match &self.runner {
            Some(r) => (r.current_index(), r.state()),
            None => (None, State::Done),
        };
        if test != self.live.test || state != self.live.state {
            self.live.changes += 1;
        }
        self.live.list = self.list;
        self.live.test = test;
        self.live.state = state;
        LIVE.with(|l| *l.borrow_mut() = Some(self.live.clone()));
    }

    /// The run's state for `live.json`.
    pub fn live_json(&self) -> serde_json::Value {
        json!({
            "list": self.lists.get(self.list).map(|l| l.id.clone()),
            "test": self.live.test.and_then(|i| self.lists.get(self.list).map(|l| l.tests[i].id.clone())),
            "state": format!("{:?}", self.live.state),
            "records": self.out.records.len(),
            "finished": self.live.finished,
        })
    }
}

impl Drop for Driver {
    /// The run is over (or ended in an error): no TEST RUN state is left for the next run on this thread.
    fn drop(&mut self) {
        LIVE.with(|l| *l.borrow_mut() = None);
    }
}

/// The pad mapper's TEST RUN chord as the runner's input.
pub fn pad_verdict(p: rs3_pad::mapper::TestPad) -> PadVerdict {
    use rs3_pad::mapper::TestPad as T;
    match p {
        T::Pass => PadVerdict::Pass,
        T::Fail => PadVerdict::Fail,
        T::Note => PadVerdict::Note,
        T::Skip => PadVerdict::Skip,
        T::Again => PadVerdict::Again,
        T::Back => PadVerdict::Back,
        T::TagLeft => PadVerdict::TagLeft,
        T::TagRight => PadVerdict::TagRight,
        T::TagPick => PadVerdict::TagPick,
    }
}

/// The window events of one script line.
fn script_events(line: &str) -> Vec<(u64, HostEvent)> {
    match script::Script::parse(line) {
        Ok(s) => {
            let mut e = s.host_events(crate::MENU_CENTRE, crate::MENU_CURSOR_GAIN);
            e.extend(s.raw.iter().copied());
            e
        }
        Err(_) => Vec::new(),
    }
}

fn event(session: Option<&Session>, kind: &str, fields: serde_json::Value) {
    if let Some(s) = session {
        s.event(kind, fields);
    }
}

/// `top` over `bottom`, `gap` pixels apart, left-aligned; the rest is clear.
fn stack(top: Option<d3d8::Image>, bottom: Option<d3d8::Image>, gap: u32) -> Option<d3d8::Image> {
    let (a, b) = match (top, bottom) {
        (Some(a), Some(b)) => (a, b),
        (a, b) => return a.or(b),
    };
    let w = a.w.max(b.w);
    let h = a.h + gap + b.h;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for (img, y0) in [(&a, 0), (&b, a.h + gap)] {
        for y in 0..img.h {
            let src = (y * img.w * 4) as usize;
            let dst = ((y0 + y) * w * 4) as usize;
            rgba[dst..dst + (img.w * 4) as usize].copy_from_slice(&img.rgba[src..src + (img.w * 4) as usize]);
        }
    }
    Some(d3d8::Image { w, h, rgba })
}

#[cfg(test)]
mod tests {
    use super::super::runner::{CLAIMED, KEY_AGAIN, KEY_BACK, KEY_FAIL, KEY_HIDE, KEY_NOTE, KEY_PASS, KEY_SKIP};
    use super::*;

    fn img(w: u32, h: u32, v: u8) -> d3d8::Image {
        d3d8::Image { w, h, rgba: vec![v; (w * h * 4) as usize] }
    }

    /// A driver on a two-test list (no steps), its runner ready on the second test.
    fn ready_on_second(data: &Path) -> Driver {
        let text = "id = \"keys\"\nfeature = \"Keys\"\n\
                    [[test]]\nid = \"a\"\ntitle = \"A\"\ncheck = [\"C\"]\nmap = \"Bank\"\n\
                    [[test]]\nid = \"b\"\ntitle = \"B\"\ncheck = [\"C\"]\nmap = \"Bank\"\n";
        let cfg = TestRunConfig { lists: vec![TestList::parse(text).unwrap()], profile: "test".into() };
        let ctx = Ctx { data: Some(data.to_path_buf()), build: String::new(), roots: Vec::new(), overlay: data.to_path_buf() };
        let mut d = Driver::new(&cfg, ctx);
        let r = d.runner.as_mut().unwrap();
        r.step(Input::MissionReady);
        r.step(Input::Key(KEY_PASS));
        r.step(Input::KeyUp(KEY_PASS));
        r.step(Input::MissionReady);
        assert_eq!((r.state(), r.current_index()), (State::Ready, Some(1)));
        d
    }

    /// What one tap of `(vk, scan)` does on the second test's ready card, through the window
    /// layer's claim and the driver: the runner's answer, and the events the game was given.
    fn tap(m: &mut Machine, data: &Path, vk: u8, scan: u16) -> (Vec<Action>, Vec<HostEvent>) {
        let mut d = ready_on_second(data);
        win_api::window::set_claimed_keys(m, &CLAIMED);
        win_api::window::set_input_log(m, true);
        for down in [true, false] {
            win_api::window::push_event(m, HostEvent::Key { vk, scan, down });
        }
        win_api::window::pump_input(m);
        let mut inputs = VecDeque::new();
        for e in win_api::window::take_claimed(m) {
            d.claimed(e, &mut inputs);
        }
        let r = d.runner.as_mut().unwrap();
        let out = inputs.into_iter().flat_map(|i| r.step(i)).collect();
        (out, win_api::window::take_input_log(m))
    }

    /// The verdict keys do the same with Num Lock on and off. With it off the window gives a numpad
    /// key as the navigation key it types, with the numpad's scan code (NumPad8 as Up): the claim
    /// takes it as the numpad key, and the game is given none of it. The real Delete is still BACK.
    #[test]
    fn the_verdict_keys_give_the_same_verdicts_with_num_lock_off() {
        let dir = tempfile::tempdir().unwrap();
        let mut m = Machine::new(guest_mem::GuestMemory::new().unwrap()).unwrap();
        win_api::install(&mut m, win_api::ProcessConfig::new(dir.path(), dir.path()));
        win_api::install_window(&mut m, Box::new(win_api::window::HeadlessBackend::new(640, 480)));
        // (the numpad key, what Num Lock off sends instead, the scan code of both).
        let forms = [(KEY_PASS, 0x24, 0x47), (KEY_FAIL, 0x26, 0x48), (KEY_NOTE, 0x21, 0x49), (KEY_SKIP, 0x0C, 0x4C), (KEY_AGAIN, 0x27, 0x4D), (KEY_HIDE, 0x2E, 0x53)];
        for (pad, nav, scan) in forms {
            let (on, on_game) = tap(&mut m, dir.path(), pad, scan);
            let (off, off_game) = tap(&mut m, dir.path(), nav, scan);
            assert!(!on.is_empty(), "{pad:#x} does something");
            assert_eq!(on, off, "{pad:#x} with Num Lock on and off ({nav:#x} {scan:#x})");
            assert!(on_game.is_empty() && off_game.is_empty(), "the game was given {on_game:?} {off_game:?}");
        }
        let (back, game) = tap(&mut m, dir.path(), KEY_BACK, 0x153);
        assert_eq!(back.first(), Some(&Action::StartMission { test: 0, leave_first: true }), "the real Delete is BACK: {back:?}");
        assert!(game.is_empty());
        let (hide, _) = tap(&mut m, dir.path(), KEY_BACK, 0x53);
        assert_eq!(hide.first(), Some(&Action::Card(None, Corner::TopRight)), "NumPad . with Num Lock off hides the card: {hide:?}");
    }

    /// A FAIL's record is written in the frame of the key press, naming the mark taken in that
    /// frame; a note typed after it is a second record with the same mark.
    #[test]
    fn a_fail_is_written_with_its_mark_and_its_note_names_the_same_mark() {
        let dir = tempfile::tempdir().unwrap();
        let mut m = Machine::new(guest_mem::GuestMemory::new().unwrap()).unwrap();
        win_api::install(&mut m, win_api::ProcessConfig::new(dir.path(), dir.path()));
        let mut d = ready_on_second(dir.path());
        let (mut fo, mut inputs) = (FrameOut::default(), VecDeque::new());
        let mut feed = |d: &mut Driver, m: &mut Machine, i: Input| {
            let acts = d.runner.as_mut().unwrap().step(i);
            for a in acts {
                d.apply(m, 1, a, None, &mut fo, &mut inputs);
            }
        };
        feed(&mut d, &mut m, Input::Key(KEY_FAIL));
        // The frame ends: the frame loop takes the mark request, writes the mark and says where.
        assert!(std::mem::take(&mut d.mark_asked), "a mark is asked for");
        d.mark_written(Some(Path::new("marks/0001")), None);
        let on_disk = |d: &Driver| Results::load(d.results_file()).records().iter().map(|r| (r.test.clone(), r.verdict, r.note.clone(), r.mark.clone())).collect::<Vec<_>>();
        let mark = Some("marks/0001".to_string());
        assert_eq!(on_disk(&d), [("b".to_string(), Verdict::Fail, String::new(), mark.clone())], "the fail is on disk with the box open");
        feed(&mut d, &mut m, Input::Char('x'));
        feed(&mut d, &mut m, Input::Key(0x0D));
        assert_eq!(on_disk(&d)[1], ("b".to_string(), Verdict::Note, "x".to_string(), mark));
        assert_eq!(on_disk(&d).len(), 2);
    }

    #[test]
    fn the_note_box_goes_under_the_card() {
        let s = stack(Some(img(4, 2, 9)), Some(img(2, 1, 7)), 1).unwrap();
        assert_eq!((s.w, s.h), (4, 4));
        assert_eq!(&s.rgba[0..4], &[9; 4]);
        assert_eq!(&s.rgba[(2 * 4 * 4) as usize..(2 * 4 * 4 + 4) as usize], &[0; 4], "the gap is clear");
        assert_eq!(&s.rgba[(3 * 4 * 4) as usize..(3 * 4 * 4 + 4) as usize], &[7; 4]);
        assert_eq!(&s.rgba[(3 * 4 * 4 + 8) as usize..(3 * 4 * 4 + 12) as usize], &[0; 4], "right of the narrower box is clear");
        assert_eq!(stack(None, Some(img(1, 1, 3)), 1).map(|i| i.w), Some(1));
        assert!(stack(None, None, 1).is_none());
    }
}
