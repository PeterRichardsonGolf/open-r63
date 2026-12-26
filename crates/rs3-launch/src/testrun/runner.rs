//! The runner of a TEST RUN: a pure state machine. The frame loop feeds it what happened (a key, a
//! pad chord, the mission came up, a scene step finished, game time passed) and carries out the
//! actions it answers with. It touches no machine and no file.

use super::card::{CardState, CardText, KEY_HINTS, PAD_HINTS};
use super::list::{Corner, Step, Test, TestList};
use super::results::Verdict;

pub const KEY_PASS: u8 = 0x67; // NumPad7
pub const KEY_FAIL: u8 = 0x68; // NumPad8
pub const KEY_NOTE: u8 = 0x69; // NumPad9
pub const KEY_SKIP: u8 = 0x65; // NumPad5
pub const KEY_AGAIN: u8 = 0x66; // NumPad6
pub const KEY_BACK: u8 = 0x2E; // Delete
/// Held: the card is hidden.
pub const KEY_HIDE: u8 = 0x6E; // NumPad . (Decimal); Minus is a pack key (see the test)
/// The keys a run takes before the game sees them.
pub const CLAIMED: [u8; 7] = [KEY_PASS, KEY_FAIL, KEY_NOTE, KEY_SKIP, KEY_AGAIN, KEY_BACK, KEY_HIDE];

const VK_BACKSPACE: u8 = 0x08;
const VK_ENTER: u8 = 0x0D;
const VK_ESCAPE: u8 = 0x1B;

/// The pad's one-press notes. The last one saves the verdict with no note.
pub const NOTE_TAGS: [&str; 5] = ["LOOKS WRONG", "WRONG NUMBER", "CRASH / FREEZE", "SOUND", "NO NOTE"];
/// The longest note, in characters.
pub const NOTE_MAX: usize = 200;
/// How long a LIST ERROR card stays without a key, in game seconds.
pub const ERROR_HOLD: f32 = 5.0;

#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// A claimed key went down (auto-repeat included).
    Key(u8),
    KeyUp(u8),
    /// A typed character, while the note box is open.
    Char(char),
    Pad(PadVerdict),
    /// The mission asked for by `StartMission` is in play.
    MissionReady,
    /// The mission did not start, or a scene step cannot run; the reason is for the card and the record.
    MissionFailed(String),
    /// The step given by the last `RunStep` is done.
    StepDone,
    /// Game time now, in seconds; sent every frame.
    Tick { game_seconds: f32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadVerdict {
    Pass,
    Fail,
    Note,
    Skip,
    Again,
    Back,
    TagLeft,
    TagRight,
    TagPick,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Start the mission of test `test` (an index into the list's tests); leave the running one first.
    StartMission { test: usize, leave_first: bool },
    /// Run this step, then answer `StepDone`. `Wait` steps are never sent: the runner times them.
    RunStep(Step),
    /// Save a mark of this moment; the next `Append` names it.
    Mark,
    /// Write a record for test `test`.
    Append { test: usize, verdict: Verdict, note: String },
    /// Show this card in this corner; `None` hides it.
    Card(Option<CardText>, Corner),
    /// Show the note box with this text and, on the pad, this selected tag; `None` closes it.
    NoteBox(Option<String>, Option<usize>),
    Summary { pass: u32, fail: u32, skip: u32, note: u32 },
    ClaimKeys(Vec<u8>),
    TextCapture(bool),
    /// The list is over.
    Finished,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// The mission is starting.
    Loading,
    /// The scene steps are running.
    Steps,
    Ready,
    /// The note box is open for this verdict (fail or note).
    NoteFor(Verdict),
    /// The test cannot run: the card shows why until a key, a pad chord or [`ERROR_HOLD`] seconds.
    Error,
    Summary,
    Done,
}

pub struct Runner {
    list: TestList,
    /// The tests to play, as indices into the list, in order.
    pending: Vec<usize>,
    pos: usize,
    state: State,
    /// The scene step that is running, in `Steps`.
    step: usize,
    /// The running step is a `Wait`, begun at this game time (`None` until a tick says what time it is).
    waiting: Option<Option<f32>>,
    now: Option<f32>,
    /// A mission is in play.
    in_mission: bool,
    /// The test whose mission is in play.
    loaded: Option<usize>,
    hidden: bool,
    pad_last: bool,
    down: [bool; 256],
    note: String,
    tag: Option<usize>,
    counts: [u32; 4],
    /// Why the test cannot run, in `Error`.
    why: String,
    /// The game time the error card goes away (`None` until a tick says what time it is).
    error_until: Option<f32>,
}

fn same_mission(a: &Test, b: &Test) -> bool {
    a.map.eq_ignore_ascii_case(&b.map) && a.plan == b.plan && a.game == b.game && a.observer == b.observer
}

/// The character a key types on a US keyboard, for the note box (the window sends keys, not text).
pub fn key_char(vk: u8, shift: bool) -> Option<char> {
    let pick = |plain: char, shifted: char| Some(if shift { shifted } else { plain });
    match vk {
        0x20 => Some(' '),
        0x41..=0x5A => pick((vk + 0x20) as char, vk as char),
        0x30..=0x39 => pick(vk as char, [')', '!', '@', '#', '$', '%', '^', '&', '*', '('][usize::from(vk - 0x30)]),
        0x60..=0x69 => Some((b'0' + (vk - 0x60)) as char),
        0xBA => pick(';', ':'),
        0xBB => pick('=', '+'),
        0xBC => pick(',', '<'),
        0xBD => pick('-', '_'),
        0xBE => pick('.', '>'),
        0xBF => pick('/', '?'),
        0xDE => pick('\'', '"'),
        0x6A => Some('*'),
        0x6B => Some('+'),
        0x6D => Some('-'),
        0x6E => Some('.'),
        0x6F => Some('/'),
        _ => None,
    }
}

impl Runner {
    /// A runner for `pending` (indices into `list.tests`, in the order to play them) and its first actions.
    pub fn new(list: TestList, pending: Vec<usize>) -> (Runner, Vec<Action>) {
        let mut r = Runner {
            list,
            pending,
            pos: 0,
            state: State::Loading,
            step: 0,
            waiting: None,
            now: None,
            in_mission: false,
            loaded: None,
            hidden: false,
            pad_last: false,
            down: [false; 256],
            note: String::new(),
            tag: None,
            counts: [0; 4],
            why: String::new(),
            error_until: None,
        };
        let mut out = vec![Action::ClaimKeys(CLAIMED.to_vec())];
        if r.pending.is_empty() {
            r.summary(&mut out);
        } else {
            r.start(false, &mut out);
        }
        (r, out)
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn list(&self) -> &TestList {
        &self.list
    }

    /// The test being played (none at the summary and after it).
    pub fn current(&self) -> Option<&Test> {
        match self.state {
            State::Summary | State::Done => None,
            _ => self.pending.get(self.pos).map(|i| &self.list.tests[*i]),
        }
    }

    /// The index in the list of the test being played (none at the summary and after it).
    pub fn current_index(&self) -> Option<usize> {
        match self.state {
            State::Summary | State::Done => None,
            _ => self.pending.get(self.pos).copied(),
        }
    }

    fn test(&self) -> &Test {
        &self.list.tests[self.pending[self.pos]]
    }

    fn card_text(&self, state: CardState) -> CardText {
        let t = self.test();
        let hints: &[&str] = if self.pad_last { &PAD_HINTS } else { &KEY_HINTS };
        CardText {
            // The test's place in the whole list, so a rerun of what is pending still says which test it is.
            head: format!("TEST {} / {}", self.pending[self.pos] + 1, self.list.tests.len()),
            feature: self.list.feature.clone(),
            title: t.title.clone(),
            check: t.check.clone(),
            hints: hints.iter().map(|s| s.to_string()).collect(),
            state,
        }
    }

    fn show_card(&self, out: &mut Vec<Action>) {
        let state = match self.state {
            State::Loading | State::Steps => CardState::SettingUp,
            State::Ready | State::NoteFor(_) => CardState::Ready,
            State::Error => CardState::ListError(self.why.clone()),
            State::Summary | State::Done => return,
        };
        let corner = self.test().card;
        out.push(Action::Card((!self.hidden).then(|| self.card_text(state)), corner));
    }

    /// Starts the test at `pos`. Its mission is started unless the test keeps the running one
    /// (`force` starts it regardless: "again" and "back").
    fn start(&mut self, force: bool, out: &mut Vec<Action>) {
        let i = self.pending[self.pos];
        let t = &self.list.tests[i];
        let keep = !force && t.keep_mission && self.in_mission && self.loaded.is_some_and(|l| same_mission(&self.list.tests[l], t));
        self.step = 0;
        self.waiting = None;
        if keep {
            self.loaded = Some(i);
            self.state = State::Steps;
            self.show_card(out);
            self.run_steps(out);
        } else {
            out.push(Action::StartMission { test: i, leave_first: self.in_mission });
            self.state = State::Loading;
            self.show_card(out);
        }
    }

    /// Runs scene steps from `self.step` until one has to be waited for; after the last, the card is ready.
    fn run_steps(&mut self, out: &mut Vec<Action>) {
        match self.test().steps.get(self.step).cloned() {
            None => {
                self.state = State::Ready;
                self.show_card(out);
            }
            Some(Step::Wait(_)) => self.waiting = Some(self.now),
            Some(s) => out.push(Action::RunStep(s)),
        }
    }

    fn wait_tick(&mut self, out: &mut Vec<Action>) {
        let (Some(from), Some(now), Some(Step::Wait(secs))) = (self.waiting, self.now, self.test().steps.get(self.step).cloned()) else {
            return;
        };
        match from {
            // The wait began before any tick said what time it is: it begins now.
            None => self.waiting = Some(Some(now)),
            Some(from) if now >= from + secs => {
                self.waiting = None;
                self.step += 1;
                self.run_steps(out);
            }
            Some(_) => {}
        }
    }

    fn append(&mut self, verdict: Verdict, note: String, out: &mut Vec<Action>) {
        self.counts[verdict as usize] += 1;
        out.push(Action::Append { test: self.pending[self.pos], verdict, note });
    }

    fn next(&mut self, out: &mut Vec<Action>) {
        self.pos += 1;
        if self.pos < self.pending.len() {
            self.start(false, out);
        } else {
            self.summary(out);
        }
    }

    fn summary(&mut self, out: &mut Vec<Action>) {
        self.state = State::Summary;
        let [pass, fail, skip, note] = self.counts;
        out.push(Action::Card(None, Corner::default()));
        // Any key goes on: take them all.
        out.push(Action::TextCapture(true));
        out.push(Action::Summary { pass, fail, skip, note });
    }

    fn finish(&mut self, out: &mut Vec<Action>) {
        self.state = State::Done;
        out.push(Action::TextCapture(false));
        out.push(Action::ClaimKeys(Vec::new()));
        out.push(Action::Finished);
    }

    fn open_note(&mut self, verdict: Verdict, pad: bool, out: &mut Vec<Action>) {
        self.state = State::NoteFor(verdict);
        self.note.clear();
        self.tag = pad.then_some(0);
        // The mark is of the moment the key was pressed, before the box is on screen.
        out.push(Action::Mark);
        // A fail is a verdict the moment it is given: on record before the box opens, so a game
        // that dies while the note is typed has not lost it. Its note follows as a note record.
        if verdict == Verdict::Fail {
            self.append(Verdict::Fail, String::new(), out);
        }
        out.push(Action::TextCapture(true));
        out.push(Action::NoteBox(Some(String::new()), self.tag));
    }

    /// Closes the note box. For a NOTE, `note` is the verdict's record (`None` drops it). For a
    /// FAIL (already on record) a non-empty `note` is written as a note record of the same test
    /// (the driver gives it the fail's mark); it is not counted as a NOTE.
    fn close_note(&mut self, verdict: Verdict, note: Option<String>, out: &mut Vec<Action>) {
        match (verdict, note) {
            (Verdict::Note, Some(n)) => self.append(Verdict::Note, n, out),
            (Verdict::Fail, Some(n)) if !n.is_empty() => {
                out.push(Action::Append { test: self.pending[self.pos], verdict: Verdict::Note, note: n });
            }
            _ => {}
        }
        out.push(Action::TextCapture(false));
        out.push(Action::NoteBox(None, None));
        self.note.clear();
        self.tag = None;
        if verdict == Verdict::Note {
            self.state = State::Ready;
        } else {
            self.next(out);
        }
    }

    fn verdict(&mut self, v: PadVerdict, pad: bool, out: &mut Vec<Action>) {
        match v {
            PadVerdict::Pass => {
                self.append(Verdict::Pass, String::new(), out);
                self.next(out);
            }
            PadVerdict::Skip => {
                self.append(Verdict::Skip, String::new(), out);
                self.next(out);
            }
            PadVerdict::Fail => self.open_note(Verdict::Fail, pad, out),
            PadVerdict::Note => self.open_note(Verdict::Note, pad, out),
            PadVerdict::Again => self.start(true, out),
            PadVerdict::Back => {
                if self.pos > 0 {
                    self.pos -= 1;
                    self.start(true, out);
                }
            }
            PadVerdict::TagLeft | PadVerdict::TagRight | PadVerdict::TagPick => {}
        }
    }

    fn set_pad(&mut self, pad: bool, out: &mut Vec<Action>) {
        if self.pad_last != pad {
            self.pad_last = pad;
            if self.state == State::Ready {
                self.show_card(out);
            }
        }
    }

    fn key(&mut self, vk: u8, fresh: bool, out: &mut Vec<Action>) {
        match self.state {
            State::Summary if fresh => self.finish(out),
            State::NoteFor(v) => match vk {
                VK_ENTER if fresh => {
                    let note = std::mem::take(&mut self.note);
                    self.close_note(v, Some(note), out);
                }
                VK_ESCAPE if fresh => self.close_note(v, None, out),
                VK_BACKSPACE => {
                    self.note.pop();
                    out.push(Action::NoteBox(Some(self.note.clone()), self.tag));
                }
                _ => {}
            },
            State::Loading | State::Steps | State::Ready | State::Error if fresh && vk == KEY_HIDE => {
                self.hidden = true;
                self.show_card(out);
            }
            // Any other key: the tester has read the error.
            State::Error if fresh => self.next(out),
            State::Ready if fresh => {
                let v = match vk {
                    KEY_PASS => PadVerdict::Pass,
                    KEY_FAIL => PadVerdict::Fail,
                    KEY_NOTE => PadVerdict::Note,
                    KEY_SKIP => PadVerdict::Skip,
                    KEY_AGAIN => PadVerdict::Again,
                    KEY_BACK => PadVerdict::Back,
                    _ => return,
                };
                self.verdict(v, false, out);
            }
            _ => {}
        }
    }

    fn pad(&mut self, p: PadVerdict, out: &mut Vec<Action>) {
        match self.state {
            State::Summary => self.finish(out),
            State::Error => self.next(out),
            State::Ready => self.verdict(p, true, out),
            State::NoteFor(v) => {
                let last = NOTE_TAGS.len() - 1;
                match p {
                    PadVerdict::TagLeft => self.tag = Some(self.tag.map_or(0, |t| t.saturating_sub(1))),
                    PadVerdict::TagRight => self.tag = Some(self.tag.map_or(0, |t| (t + 1).min(last))),
                    PadVerdict::TagPick => {
                        let note = match self.tag {
                            Some(t) if t == last => String::new(),
                            Some(t) => NOTE_TAGS[t].to_string(),
                            None => std::mem::take(&mut self.note),
                        };
                        return self.close_note(v, Some(note), out);
                    }
                    _ => return,
                }
                out.push(Action::NoteBox(Some(self.note.clone()), self.tag));
            }
            _ => {}
        }
    }

    /// What to do about `input`.
    pub fn step(&mut self, input: Input) -> Vec<Action> {
        let mut out = Vec::new();
        match input {
            Input::Tick { game_seconds } => {
                self.now = Some(game_seconds);
                if self.state == State::Steps {
                    self.wait_tick(&mut out);
                }
                if self.state == State::Error {
                    match self.error_until {
                        None => self.error_until = Some(game_seconds + ERROR_HOLD),
                        Some(until) if game_seconds >= until => self.next(&mut out),
                        Some(_) => {}
                    }
                }
            }
            Input::Key(vk) => {
                let fresh = !std::mem::replace(&mut self.down[usize::from(vk)], true);
                if fresh {
                    self.set_pad(false, &mut out);
                }
                self.key(vk, fresh, &mut out);
            }
            Input::KeyUp(vk) => {
                self.down[usize::from(vk)] = false;
                if vk == KEY_HIDE && self.hidden {
                    self.hidden = false;
                    self.show_card(&mut out);
                }
            }
            Input::Char(c) => {
                if matches!(self.state, State::NoteFor(_)) && !c.is_control() && self.note.chars().count() < NOTE_MAX {
                    self.note.push(c);
                    out.push(Action::NoteBox(Some(self.note.clone()), self.tag));
                }
            }
            Input::Pad(p) => {
                self.set_pad(true, &mut out);
                self.pad(p, &mut out);
            }
            Input::MissionReady => {
                if self.state == State::Loading {
                    self.in_mission = true;
                    self.loaded = Some(self.pending[self.pos]);
                    self.state = State::Steps;
                    self.run_steps(&mut out);
                }
            }
            Input::MissionFailed(why) => {
                if matches!(self.state, State::Loading | State::Steps) {
                    if self.state == State::Loading {
                        self.in_mission = false;
                        self.loaded = None;
                    }
                    // The error stays on the card until a key, a pad chord or its time is up (a
                    // tick); the next test starts then. The skip is written at once.
                    self.state = State::Error;
                    self.why = why.clone();
                    self.error_until = self.now.map(|now| now + ERROR_HOLD);
                    self.show_card(&mut out);
                    self.append(Verdict::Skip, why, &mut out);
                }
            }
            Input::StepDone => {
                if self.state == State::Steps && self.waiting.is_none() {
                    self.step += 1;
                    self.run_steps(&mut out);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(second: &str) -> TestList {
        TestList::parse(&format!(
            "id = \"doors\"\nfeature = \"Doors\"\n\
             [[test]]\nid = \"a\"\ntitle = \"First\"\ncheck = [\"One\"]\nmap = \"Bank\"\nplan = \"p.pln\"\nsteps = [\"aid Setup\", \"console ghost\"]\n\
             [[test]]\nid = \"b\"\ntitle = \"Second\"\ncheck = [\"Two\"]\nmap = \"Bank\"\nplan = \"p.pln\"\ncard = \"bottom-left\"\n{second}"
        ))
        .unwrap()
    }

    fn two() -> (Runner, Vec<Action>) {
        Runner::new(list(""), vec![0, 1])
    }

    /// Brings the current test from `Loading` to `Ready`; returns every action on the way.
    fn ready(r: &mut Runner) -> Vec<Action> {
        let mut out = r.step(Input::MissionReady);
        while r.state() == State::Steps {
            out.extend(r.step(Input::StepDone));
        }
        assert_eq!(r.state(), State::Ready);
        out
    }

    fn card_state(a: &Action) -> Option<CardState> {
        match a {
            Action::Card(Some(t), _) => Some(t.state.clone()),
            _ => None,
        }
    }

    fn press(r: &mut Runner, vk: u8) -> Vec<Action> {
        let out = r.step(Input::Key(vk));
        assert!(r.step(Input::KeyUp(vk)).is_empty());
        out
    }

    fn typed(r: &mut Runner, s: &str) {
        for c in s.chars() {
            r.step(Input::Char(c));
        }
    }

    /// A rerun plays only what is not done; its card still counts in the whole list, so the head
    /// says which test of the list it is.
    /// The card's hide key is NumPad . (Decimal): the spec's Minus is the Community Edition's
    /// `irons` key in `[Engine.Input]` and R6MenuSong reads it raw, so a run must not take it.
    #[test]
    fn the_hide_key_is_free_in_the_stock_and_pack_profiles() {
        assert_eq!(KEY_HIDE, 0x6E);
        use crate::keys::readers::{self, By};
        let packs = |k| readers::of(k).any(|r| matches!(r.by, By::Pack(_)));
        assert!(!packs(rs3_pad::Input::Key(rs3_pad::Key::NumPadPeriod)));
        assert!(packs(rs3_pad::Input::Key(rs3_pad::Key::Minus)), "the reason for the move still holds");
    }

    #[test]
    fn a_rerun_card_counts_in_the_whole_list() {
        let (_, out) = Runner::new(list(""), vec![1]);
        let head = out.iter().find_map(|a| match a {
            Action::Card(Some(t), _) => Some(t.head.clone()),
            _ => None,
        });
        assert_eq!(head.as_deref(), Some("TEST 2 / 2"));
    }

    #[test]
    fn the_test_being_played_is_known_by_its_list_index() {
        let (mut r, _) = Runner::new(list(""), vec![1]);
        assert_eq!(r.current_index(), Some(1));
        ready(&mut r);
        assert_eq!(r.current_index(), Some(1));
        press(&mut r, KEY_PASS);
        assert_eq!(r.current_index(), None, "at the summary");
    }

    #[test]
    fn a_new_run_claims_its_keys_and_starts_the_first_mission() {
        let (r, out) = two();
        assert_eq!(out[0], Action::ClaimKeys(vec![0x67, 0x68, 0x69, 0x65, 0x66, 0x2E, 0x6E]));
        assert_eq!(out[1], Action::StartMission { test: 0, leave_first: false });
        assert_eq!(card_state(&out[2]), Some(CardState::SettingUp));
        assert_eq!(out.len(), 3);
        assert_eq!((r.state(), r.current().unwrap().id.as_str()), (State::Loading, "a"));
        let Action::Card(Some(t), Corner::TopRight) = &out[2] else { panic!() };
        assert_eq!((t.head.as_str(), t.feature.as_str(), t.title.as_str()), ("TEST 1 / 2", "Doors", "First"));
    }

    #[test]
    fn the_steps_run_in_order_and_then_the_card_is_ready() {
        let (mut r, _) = two();
        assert_eq!(r.step(Input::MissionReady), [Action::RunStep(Step::Aid("Setup".into()))]);
        assert_eq!(r.state(), State::Steps);
        assert_eq!(r.step(Input::StepDone), [Action::RunStep(Step::Console("ghost".into()))]);
        let out = r.step(Input::StepDone);
        assert_eq!(out.len(), 1);
        assert_eq!(card_state(&out[0]), Some(CardState::Ready));
        assert_eq!(r.state(), State::Ready);
        assert!(r.step(Input::StepDone).is_empty() && r.step(Input::MissionReady).is_empty(), "late answers are ignored");
    }

    #[test]
    fn a_verdict_key_before_the_scene_is_ready_does_nothing() {
        let (mut r, _) = two();
        for vk in [KEY_PASS, KEY_FAIL, KEY_NOTE, KEY_SKIP, KEY_AGAIN, KEY_BACK] {
            assert!(press(&mut r, vk).is_empty(), "loading, key {vk:#x}");
        }
        assert!(r.step(Input::Pad(PadVerdict::Pass)).is_empty());
        r.step(Input::MissionReady);
        for vk in [KEY_PASS, KEY_FAIL, KEY_NOTE, KEY_SKIP, KEY_AGAIN, KEY_BACK] {
            assert!(press(&mut r, vk).is_empty(), "steps, key {vk:#x}");
        }
        assert_eq!(r.state(), State::Steps);
        // The scene comes up and the test is still the first one, with nothing recorded.
        r.step(Input::StepDone);
        r.step(Input::StepDone);
        assert_eq!((r.state(), r.current().unwrap().id.as_str()), (State::Ready, "a"));
    }

    #[test]
    fn pass_records_and_loads_the_next_test() {
        let (mut r, _) = two();
        ready(&mut r);
        let out = press(&mut r, KEY_PASS);
        assert_eq!(out[0], Action::Append { test: 0, verdict: Verdict::Pass, note: String::new() });
        assert_eq!(out[1], Action::StartMission { test: 1, leave_first: true });
        assert_eq!(out[2], Action::Card(Some(r.card_text(CardState::SettingUp)), Corner::BottomLeft));
        assert_eq!(r.current().unwrap().id, "b");
        // A held key repeats: the repeat is not a verdict on the next test.
        let (mut r, _) = two();
        ready(&mut r);
        r.step(Input::Key(KEY_PASS));
        ready(&mut r);
        assert!(r.step(Input::Key(KEY_PASS)).is_empty(), "auto-repeat of the held key");
        assert_eq!(r.state(), State::Ready);
    }

    #[test]
    fn fail_takes_a_mark_then_a_note_then_moves_on() {
        let (mut r, _) = two();
        ready(&mut r);
        assert_eq!(
            press(&mut r, KEY_FAIL),
            [
                Action::Mark,
                Action::Append { test: 0, verdict: Verdict::Fail, note: String::new() },
                Action::TextCapture(true),
                Action::NoteBox(Some(String::new()), None)
            ]
        );
        assert_eq!(r.state(), State::NoteFor(Verdict::Fail));
        assert_eq!(r.step(Input::Char('h')), [Action::NoteBox(Some("h".into()), None)]);
        typed(&mut r, "i!");
        assert_eq!(press(&mut r, VK_BACKSPACE), [Action::NoteBox(Some("hi".into()), None)]);
        assert!(press(&mut r, KEY_PASS).is_empty(), "a verdict key is text while the box is open");
        // The fail is on record already: the text is a note of the same test (and the same mark).
        let out = press(&mut r, VK_ENTER);
        assert_eq!(
            out[..4],
            [
                Action::Append { test: 0, verdict: Verdict::Note, note: "hi".into() },
                Action::TextCapture(false),
                Action::NoteBox(None, None),
                Action::StartMission { test: 1, leave_first: true }
            ]
        );
        // Escape, or Enter on an empty box: the fail stands, with nothing more written.
        for close in [VK_ESCAPE, VK_ENTER] {
            let (mut r, _) = two();
            ready(&mut r);
            press(&mut r, KEY_FAIL);
            if close == VK_ESCAPE {
                typed(&mut r, "never mind");
            }
            let out = press(&mut r, close);
            assert_eq!(out[..3], [Action::TextCapture(false), Action::NoteBox(None, None), Action::StartMission { test: 1, leave_first: true }], "{close:#x}");
            assert!(!out.iter().any(|a| matches!(a, Action::Append { .. })), "{close:#x}: {out:?}");
        }
    }

    /// FAIL is written at the key press, before the note box opens (after the mark is asked for,
    /// so the record names it): a game that dies while the box is open has lost no verdict.
    #[test]
    fn a_fail_is_on_record_before_its_note_box_opens() {
        for pad in [false, true] {
            let (mut r, _) = two();
            ready(&mut r);
            let out = if pad { r.step(Input::Pad(PadVerdict::Fail)) } else { press(&mut r, KEY_FAIL) };
            let at = |f: &dyn Fn(&Action) -> bool| out.iter().position(f).unwrap_or_else(|| panic!("{out:?}"));
            let mark = at(&|a| *a == Action::Mark);
            let fail = at(&|a| matches!(a, Action::Append { verdict: Verdict::Fail, .. }));
            let open = at(&|a| matches!(a, Action::NoteBox(Some(_), _)));
            assert!(mark < fail && fail < open, "pad {pad}: {out:?}");
        }
    }

    /// The results file of a run whose game died with the note box open ends right after the fail
    /// record: the test has its fail and is not done (the next run shows it again).
    #[test]
    fn a_file_that_ends_after_the_fail_record_has_the_fail() {
        use super::super::results::{Record, Results, results_path};
        let dir = tempfile::tempdir().unwrap();
        let p = results_path(dir.path(), "doors");
        let l = list("");
        let write = |out: Vec<Action>| {
            let mut f = Results::load(&p);
            for a in out {
                if let Action::Append { test, verdict, note } = a {
                    let t = &l.tests[test];
                    let rec = Record {
                        list: l.id.clone(),
                        test: t.id.clone(),
                        rev: t.rev,
                        verdict,
                        note,
                        mark: None,
                        session: None,
                        build: String::new(),
                        profile: String::new(),
                        time: String::new(),
                    };
                    f.append(&p, &rec).unwrap();
                }
            }
        };
        let (mut r, _) = Runner::new(l.clone(), vec![0, 1]);
        ready(&mut r);
        write(press(&mut r, KEY_FAIL));
        typed(&mut r, "the door cl");
        // The game dies here.
        let back = Results::load(&p);
        let fails = back.records().iter().filter(|x| x.test == "a" && x.verdict == Verdict::Fail).count();
        assert_eq!((back.records().len(), fails), (1, 1), "{:?}", back.records());
        assert!(!back.done(&l.tests[0]));
        assert_eq!(back.pending(&l).iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        // Had it lived, the note would follow and the test would still not be done.
        write(press(&mut r, VK_ENTER));
        let back = Results::load(&p);
        assert_eq!(back.records().iter().map(|x| x.verdict).collect::<Vec<_>>(), [Verdict::Fail, Verdict::Note]);
        assert!(!back.done(&l.tests[0]));
    }

    #[test]
    fn a_note_stays_on_the_test() {
        let (mut r, _) = two();
        ready(&mut r);
        assert_eq!(press(&mut r, KEY_NOTE), [Action::Mark, Action::TextCapture(true), Action::NoteBox(Some(String::new()), None)]);
        typed(&mut r, "odd shadow");
        assert_eq!(
            press(&mut r, VK_ENTER),
            [Action::Append { test: 0, verdict: Verdict::Note, note: "odd shadow".into() }, Action::TextCapture(false), Action::NoteBox(None, None)]
        );
        assert_eq!((r.state(), r.current().unwrap().id.as_str()), (State::Ready, "a"));
        // Escape drops a note altogether.
        press(&mut r, KEY_NOTE);
        typed(&mut r, "x");
        assert_eq!(press(&mut r, VK_ESCAPE), [Action::TextCapture(false), Action::NoteBox(None, None)]);
        assert_eq!(r.state(), State::Ready);
        // A note cannot grow without end.
        press(&mut r, KEY_NOTE);
        typed(&mut r, &"n".repeat(NOTE_MAX + 50));
        let out = press(&mut r, VK_ENTER);
        let Action::Append { note, .. } = &out[0] else { panic!() };
        assert_eq!(note.chars().count(), NOTE_MAX);
    }

    #[test]
    fn again_and_back() {
        let (mut r, _) = two();
        ready(&mut r);
        assert!(press(&mut r, KEY_BACK).is_empty(), "back on the first test");
        let out = press(&mut r, KEY_AGAIN);
        assert_eq!(out[0], Action::StartMission { test: 0, leave_first: true });
        assert_eq!((r.state(), card_state(&out[1])), (State::Loading, Some(CardState::SettingUp)));
        ready(&mut r);
        press(&mut r, KEY_SKIP);
        ready(&mut r);
        assert_eq!(r.current().unwrap().id, "b");
        let out = press(&mut r, KEY_BACK);
        assert_eq!(out[0], Action::StartMission { test: 0, leave_first: true });
        assert_eq!(r.current().unwrap().id, "a");
    }

    #[test]
    fn a_test_that_keeps_the_mission_only_runs_its_steps() {
        let (mut r, _) = Runner::new(list("keep_mission = true\nsteps = [\"aid Next\"]\n"), vec![0, 1]);
        ready(&mut r);
        let out = press(&mut r, KEY_PASS);
        assert_eq!(out[0], Action::Append { test: 0, verdict: Verdict::Pass, note: String::new() });
        assert_eq!(card_state(&out[1]), Some(CardState::SettingUp));
        assert_eq!(out[2], Action::RunStep(Step::Aid("Next".into())));
        assert!(!out.iter().any(|a| matches!(a, Action::StartMission { .. })));
        assert_eq!(card_state(&r.step(Input::StepDone)[0]), Some(CardState::Ready));
        // "Again" still starts the mission afresh.
        assert_eq!(press(&mut r, KEY_AGAIN)[0], Action::StartMission { test: 1, leave_first: true });
        // Another map: the mission is started even with keep_mission.
        let (mut r, _) = Runner::new(list("keep_mission = true\n"), vec![0, 1]);
        ready(&mut r);
        let mut other = list("keep_mission = true\n");
        other.tests[1].map = "Garage".into();
        let (mut r2, _) = Runner::new(other, vec![0, 1]);
        ready(&mut r2);
        assert!(press(&mut r2, KEY_PASS).contains(&Action::StartMission { test: 1, leave_first: true }));
        assert!(!press(&mut r, KEY_PASS).iter().any(|a| matches!(a, Action::StartMission { .. })));
        assert_eq!(r.state(), State::Ready, "no steps: ready at once");
    }

    #[test]
    fn a_mission_that_fails_is_skipped_with_its_reason() {
        let (mut r, _) = two();
        let out = r.step(Input::MissionFailed("no such map: Bnak".into()));
        assert_eq!(card_state(&out[0]), Some(CardState::ListError("no such map: Bnak".into())));
        assert_eq!(out[1], Action::Append { test: 0, verdict: Verdict::Skip, note: "no such map: Bnak".into() });
        assert_eq!(press(&mut r, KEY_SKIP)[0], Action::StartMission { test: 1, leave_first: false });
        assert_eq!(r.current().unwrap().id, "b");
        // A scene step that cannot run, with the mission up: the next test leaves it first.
        ready(&mut r);
        press(&mut r, KEY_BACK);
        r.step(Input::MissionReady);
        let out = r.step(Input::MissionFailed("unknown aid Setup".into()));
        assert_eq!(out[1], Action::Append { test: 0, verdict: Verdict::Skip, note: "unknown aid Setup".into() });
        assert_eq!(press(&mut r, KEY_SKIP)[0], Action::StartMission { test: 1, leave_first: true });
    }

    /// The LIST ERROR card is not replaced in the batch that shows it: it stays (the skip already
    /// written) until a key, a pad chord or [`ERROR_HOLD`] seconds of game time, then the next test.
    #[test]
    fn a_list_error_stays_on_the_card_until_a_key_or_its_time() {
        let (mut r, _) = two();
        r.step(Input::Tick { game_seconds: 10.0 });
        let out = r.step(Input::MissionFailed("no such map: Bnak".into()));
        assert_eq!(
            out,
            [
                Action::Card(Some(r.card_text(CardState::ListError("no such map: Bnak".into()))), Corner::TopRight),
                Action::Append { test: 0, verdict: Verdict::Skip, note: "no such map: Bnak".into() }
            ],
            "the skip is written at once and nothing replaces the error card"
        );
        assert_eq!((r.state(), r.current_index()), (State::Error, Some(0)));
        for t in [10.5, 12.0, 10.0 + ERROR_HOLD - 0.1] {
            assert!(r.step(Input::Tick { game_seconds: t }).is_empty(), "held at {t}");
        }
        for i in [Input::StepDone, Input::MissionReady, Input::MissionFailed("late".into()), Input::KeyUp(KEY_PASS)] {
            assert!(r.step(i.clone()).is_empty(), "{i:?}");
        }
        // The hide key hides it, as any card.
        assert_eq!(r.step(Input::Key(KEY_HIDE)), [Action::Card(None, Corner::TopRight)]);
        assert_eq!(card_state(&r.step(Input::KeyUp(KEY_HIDE))[0]), Some(CardState::ListError("no such map: Bnak".into())));
        assert_eq!(r.state(), State::Error);
        // A key goes on.
        let out = press(&mut r, KEY_PASS);
        assert_eq!(out[0], Action::StartMission { test: 1, leave_first: false });
        assert_eq!(card_state(&out[1]), Some(CardState::SettingUp));
        assert!(!out.iter().any(|a| matches!(a, Action::Append { .. })), "the key is no verdict: {out:?}");
        assert_eq!(r.current().unwrap().id, "b");
        // The time goes on (counted from the first tick when none came before the error).
        let (mut r, _) = two();
        r.step(Input::MissionFailed("no such map: Bnak".into()));
        assert!(r.step(Input::Tick { game_seconds: 3.0 }).is_empty());
        assert!(r.step(Input::Tick { game_seconds: 3.0 + ERROR_HOLD - 0.1 }).is_empty());
        assert_eq!(r.step(Input::Tick { game_seconds: 3.0 + ERROR_HOLD })[0], Action::StartMission { test: 1, leave_first: false });
        // A pad chord goes on.
        let (mut r, _) = two();
        r.step(Input::MissionFailed("no such map: Bnak".into()));
        assert!(r.step(Input::Pad(PadVerdict::Pass)).contains(&Action::StartMission { test: 1, leave_first: false }));
        // The last test's error goes on to the summary.
        let (mut r, _) = Runner::new(list(""), vec![1]);
        r.step(Input::MissionFailed("x".into()));
        assert_eq!(press(&mut r, KEY_SKIP).last(), Some(&Action::Summary { pass: 0, fail: 0, skip: 1, note: 0 }));
    }

    #[test]
    fn the_summary_counts_and_any_key_ends_the_list() {
        let (mut r, _) = two();
        ready(&mut r);
        press(&mut r, KEY_NOTE);
        press(&mut r, VK_ENTER);
        press(&mut r, KEY_PASS);
        ready(&mut r);
        r.step(Input::Key(KEY_FAIL));
        r.step(Input::KeyUp(KEY_FAIL));
        // A fail's note is no NOTE verdict: the counts stay one fail, one note.
        typed(&mut r, "too dark");
        let out = r.step(Input::Key(VK_ENTER));
        assert_eq!(
            out[out.len() - 3..],
            [Action::Card(None, Corner::TopRight), Action::TextCapture(true), Action::Summary { pass: 1, fail: 1, skip: 0, note: 1 }]
        );
        assert_eq!((r.state(), r.current().is_none()), (State::Summary, true));
        assert!(r.step(Input::Key(VK_ENTER)).is_empty(), "the key that closed the note is still held");
        r.step(Input::KeyUp(VK_ENTER));
        assert_eq!(r.step(Input::Key(0x41)), [Action::TextCapture(false), Action::ClaimKeys(vec![]), Action::Finished]);
        assert_eq!(r.state(), State::Done);
        assert!(r.step(Input::Key(0x42)).is_empty());
        // Nothing pending: straight to the summary.
        let (r, out) = Runner::new(list(""), vec![]);
        assert_eq!(r.state(), State::Summary);
        assert_eq!(out.last(), Some(&Action::Summary { pass: 0, fail: 0, skip: 0, note: 0 }));
    }

    #[test]
    fn a_wait_ends_on_the_first_tick_at_or_past_its_time() {
        let mut l = list("");
        l.tests[0].steps = vec![Step::Wait(2.0), Step::Aid("Setup".into())];
        let (mut r, _) = Runner::new(l, vec![0]);
        r.step(Input::Tick { game_seconds: 10.0 });
        assert!(r.step(Input::MissionReady).is_empty(), "a wait sends no step");
        assert!(r.step(Input::Tick { game_seconds: 11.9 }).is_empty());
        assert!(r.step(Input::StepDone).is_empty(), "a wait is not ended by a step answer");
        assert_eq!(r.step(Input::Tick { game_seconds: 12.0 }), [Action::RunStep(Step::Aid("Setup".into()))]);
        assert!(r.step(Input::Tick { game_seconds: 30.0 }).is_empty());
        // No tick before the wait began: it begins at the first tick.
        let mut l = list("");
        l.tests[0].steps = vec![Step::Wait(2.0)];
        let (mut r, _) = Runner::new(l, vec![0]);
        r.step(Input::MissionReady);
        assert!(r.step(Input::Tick { game_seconds: 100.0 }).is_empty());
        assert!(r.step(Input::Tick { game_seconds: 101.0 }).is_empty());
        assert_eq!(card_state(&r.step(Input::Tick { game_seconds: 102.5 })[0]), Some(CardState::Ready));
    }

    #[test]
    fn minus_hides_the_card_while_held() {
        let (mut r, _) = two();
        ready(&mut r);
        assert_eq!(r.step(Input::Key(KEY_HIDE)), [Action::Card(None, Corner::TopRight)]);
        assert!(r.step(Input::Key(KEY_HIDE)).is_empty(), "auto-repeat");
        let out = r.step(Input::KeyUp(KEY_HIDE));
        assert_eq!(card_state(&out[0]), Some(CardState::Ready));
        // Hidden through a change of test: the new card stays hidden until the key is let go.
        r.step(Input::Key(KEY_HIDE));
        let out = press(&mut r, KEY_PASS);
        assert_eq!(out[2], Action::Card(None, Corner::BottomLeft));
        assert_eq!(card_state(&r.step(Input::KeyUp(KEY_HIDE))[0]), Some(CardState::SettingUp));
    }

    #[test]
    fn the_pad_gives_verdicts_and_picks_a_tag() {
        let (mut r, _) = two();
        ready(&mut r);
        let out = r.step(Input::Pad(PadVerdict::Fail));
        let Action::Card(Some(t), _) = &out[0] else { panic!("the card turns to the pad's hints: {out:?}") };
        assert_eq!(t.hints[0], PAD_HINTS[0]);
        assert_eq!(
            out[1..],
            [
                Action::Mark,
                Action::Append { test: 0, verdict: Verdict::Fail, note: String::new() },
                Action::TextCapture(true),
                Action::NoteBox(Some(String::new()), Some(0))
            ]
        );
        assert_eq!(r.step(Input::Pad(PadVerdict::TagLeft)), [Action::NoteBox(Some(String::new()), Some(0))]);
        assert_eq!(r.step(Input::Pad(PadVerdict::TagRight)), [Action::NoteBox(Some(String::new()), Some(1))]);
        let out = r.step(Input::Pad(PadVerdict::TagPick));
        assert_eq!(out[0], Action::Append { test: 0, verdict: Verdict::Note, note: "WRONG NUMBER".into() });
        assert_eq!(out[3], Action::StartMission { test: 1, leave_first: true });
        ready(&mut r);
        r.step(Input::Pad(PadVerdict::Note));
        for _ in 0..10 {
            r.step(Input::Pad(PadVerdict::TagRight));
        }
        let out = r.step(Input::Pad(PadVerdict::TagPick));
        assert_eq!(out[0], Action::Append { test: 1, verdict: Verdict::Note, note: String::new() }, "NO NOTE saves an empty note");
        assert_eq!(r.state(), State::Ready);
        assert_eq!(r.step(Input::Pad(PadVerdict::Pass))[0], Action::Append { test: 1, verdict: Verdict::Pass, note: String::new() });
        assert_eq!(r.step(Input::Pad(PadVerdict::Pass)), [Action::TextCapture(false), Action::ClaimKeys(vec![]), Action::Finished]);
    }

    #[test]
    fn keys_type_what_a_us_keyboard_types() {
        assert_eq!(key_char(0x41, false), Some('a'));
        assert_eq!(key_char(0x41, true), Some('A'));
        assert_eq!((key_char(0x31, false), key_char(0x31, true)), (Some('1'), Some('!')));
        assert_eq!((key_char(0x20, true), key_char(0x67, false), key_char(0xBD, false)), (Some(' '), Some('7'), Some('-')));
        assert_eq!((key_char(0xBF, true), key_char(0xDE, false)), (Some('?'), Some('\'')));
        assert_eq!((key_char(0x0D, false), key_char(0x70, false), key_char(0x10, false)), (None, None, None));
    }
}
