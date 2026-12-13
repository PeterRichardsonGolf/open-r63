//! TEST RUN in the game: a list played headless, its verdict keys pressed by the test the way a
//! tester presses them (window key events, through the window layer's claim). Game-gated; the runs
//! with the smart-target layer need `RS3_SMART_TARGET_LAYER` (see `common/mod.rs`).
//!
//! The keys are pressed from a frame probe when the runner shows the state a key is meant for
//! (`testrun::drive::live`), so a slow mission load on a busy machine cannot move a key into the
//! load, where the runner ignores it.

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use rs3_launch::testrun::drive::{self, TestRunConfig, TestRunOutcome};
use rs3_launch::testrun::list::TestList;
use rs3_launch::testrun::runner::State;
use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, play};
use win_api::window::HostEvent;

/// The multiplayer Training map as Terrorist Hunt, with the plan the game ships for it (as `game_map_start`).
const TRAINING: &str = "map = \"Training\"\nplan = \"(MP) Training/Terrorist Hunt/TRN_TERRORIST_ACTION.pln\"\n";

const NUM7: u8 = 0x67;
const NUM8: u8 = 0x68;
const NUM6: u8 = 0x66;
const HOME: u8 = 0x24;
const DELETE: u8 = 0x2E;
const ENTER: u8 = 0x0D;
const ESCAPE: u8 = 0x1B;
const SPACE: u8 = 0x20;
const W: u8 = 0x57;
const PEEK_RIGHT: u8 = 0x45;

/// A list of `tests`: (id, extra TOML lines), each on Training unless its lines name another map.
fn list(id: &str, tests: &[(&str, &str)]) -> TestList {
    let mut text = format!("id = \"{id}\"\nfeature = \"Test run\"\n");
    for (t, extra) in tests {
        text.push_str(&format!("\n[[test]]\nid = \"{t}\"\ntitle = \"Test {t}\"\ncheck = [\"Look at it\"]\n"));
        if !extra.contains("map =") {
            text.push_str(TRAINING);
        }
        text.push_str(extra);
        text.push('\n');
    }
    TestList::parse(&text).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

/// When an act's keys go: the runner shows this state (a new showing since the act before).
#[derive(Debug, Clone, Copy)]
enum When {
    /// Ready on this test (index in the list).
    Ready(usize),
    /// The note box is open.
    Note,
    /// The card shows a LIST ERROR.
    Error,
    Summary,
}

struct Act {
    when: When,
    /// Events by frame, counted from the moment the state shows (plus a short settle).
    keys: Vec<(u64, HostEvent)>,
}

fn key(vk: u8, down: bool) -> HostEvent {
    HostEvent::Key { vk, scan: 0, down }
}

/// A press and release of `vk` from `at`.
fn tap(at: u64, vk: u8) -> Vec<(u64, HostEvent)> {
    vec![(at, key(vk, true)), (at + 2, key(vk, false))]
}

/// NumPad7 as the window sends it with Num Lock off: Home with the numpad's scan code.
fn tap_num7_num_lock_off(at: u64) -> Vec<(u64, HostEvent)> {
    let k = |down| HostEvent::Key { vk: HOME, scan: 0x47, down };
    vec![(at, k(true)), (at + 2, k(false))]
}

fn act(when: When, keys: Vec<(u64, HostEvent)>) -> Act {
    Act { when, keys }
}

/// Frames between a state showing and an act's first event.
const SETTLE: u64 = 30;

/// The card's rectangle as each act started (`d3d8::card_state`), in act order.
type ActCards = Arc<Mutex<Vec<Option<(u32, u32, u32, u32)>>>>;

/// The probe that plays `acts` in order, then closes the window once the run has finished.
fn driver(acts: Vec<Act>, cards: ActCards) -> FrameProbe {
    let mut i = 0;
    // The frame the running act started at, and the live change count it started from.
    let mut started: Option<u64> = None;
    let mut seen_changes = 0u64;
    let mut closed = false;
    FrameProbe::new(move |frame, m| {
        let live = drive::live();
        if let Some(l) = &live
            && l.finished
        {
            if !closed {
                closed = true;
                win_api::window::push_event(m, HostEvent::Close);
            }
            return;
        }
        let Some(a) = acts.get(i) else { return };
        let Some(l) = live else { return };
        if started.is_none() {
            let now = match a.when {
                When::Ready(t) => l.state == State::Ready && l.test == Some(t),
                When::Note => matches!(l.state, State::NoteFor(_)),
                When::Error => l.state == State::Error,
                When::Summary => l.state == State::Summary,
            };
            if now && l.changes > seen_changes {
                started = Some(frame + SETTLE);
                cards.lock().unwrap().push(d3d8::card_state(m));
                // The next act waits for a state shown after this one (its keys change it).
                seen_changes = l.changes;
            }
        }
        if let Some(at) = started {
            for (off, e) in &a.keys {
                if at + off == frame {
                    win_api::window::push_event(m, *e);
                }
            }
            if a.keys.iter().all(|(off, _)| at + off <= frame) {
                i += 1;
                started = None;
            }
        }
    })
}

struct Run {
    log: String,
    events: Vec<serde_json::Value>,
    out: TestRunOutcome,
    data: PathBuf,
    overlay: PathBuf,
    session: PathBuf,
    /// The overlay's `user.ini` as written before the run (with `binds`).
    ini_before: Option<String>,
    act_cards: Vec<Option<(u32, u32, u32, u32)>>,
}

impl Run {
    fn lines(&self, needle: &str) -> Vec<&str> {
        self.log.lines().filter(|l| l.contains(needle)).collect()
    }
}

struct Opts {
    /// With the smart-target layer (else the vanilla game).
    layer: bool,
    gpu: bool,
    binds: &'static [(&'static str, &'static str)],
    /// Keep the data folder of an earlier run of this name (results, sessions).
    keep_data: bool,
    /// A scripted pad (`rs3_pad::script`), instead of none.
    pad: Option<&'static str>,
}

const VANILLA: Opts = Opts { layer: false, gpu: false, binds: &[], keep_data: false, pad: None };
const LAYER: Opts = Opts { layer: true, gpu: false, binds: &[], keep_data: false, pad: None };

fn game() -> PathBuf {
    std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| common::root().join("game"))
}

/// Why `opts` cannot run here, if it cannot.
fn skip(test: &str, opts: &Opts) -> bool {
    let why = if opts.layer {
        common::skip_reason(opts.gpu)
    } else if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        Some("RS3_SKIP_GAME_TESTS=1".to_string())
    } else if !game().join("system").is_dir() {
        Some("no game folder".to_string())
    } else if opts.gpu && (std::env::var_os("RS3_SKIP_GPU_TESTS").is_some() || !d3d8::gpu_available()) {
        Some("no GPU".to_string())
    } else {
        None
    };
    if let Some(w) = &why {
        common::skipped(test, w);
    }
    why.is_some()
}

/// Plays `lists` as a TEST RUN (or, with `lists` empty, the plain `script`) and reads back the log,
/// the session's events and the outcome.
fn play_lists(name: &str, lists: Vec<TestList>, acts: Vec<Act>, opts: &Opts, script: Option<&str>) -> Run {
    let game = game();
    let base = common::root().join(".run/tests").join(name);
    let overlay = base.join("overlay");
    let data = base.join("data");
    let _ = std::fs::remove_dir_all(&overlay);
    if !opts.keep_data {
        let _ = std::fs::remove_dir_all(&data);
    }
    let ini_before = (!opts.binds.is_empty()).then(|| {
        let text = common::bound_user_ini(&game, opts.binds, None);
        std::fs::create_dir_all(overlay.join("Save/Profiles")).unwrap();
        std::fs::write(overlay.join("Save/Profiles/user.ini"), &text).unwrap();
        text
    });
    let act_cards: ActCards = Arc::default();
    let mut cfg = PlayConfig::new(&game, &overlay);
    if opts.layer {
        cfg.layers = vec![PathBuf::from(std::env::var_os("RS3_SMART_TARGET_LAYER").expect("layer"))];
    }
    cfg.start_mod = Some("RavenShield".into());
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = if opts.gpu { RendererKind::Wgpu } else { RendererKind::Null };
    cfg.audio = false;
    cfg.data_dir = Some(data.clone());
    cfg.max_frames = Some(40_000);
    if let Some(p) = opts.pad {
        std::fs::create_dir_all(&base).unwrap();
        let f = base.join("pad.txt");
        std::fs::write(&f, p).unwrap();
        cfg.pad_script = Some(f);
    }
    match script {
        Some(s) => {
            let s = Script::parse(s).unwrap();
            cfg.max_frames = Some(s.last_frame() + 30);
            cfg.add_script(&s);
        }
        None => {
            cfg.test_run = Some(TestRunConfig { lists, profile: "test".into() });
            cfg.frame_probe = Some(driver(acts, act_cards.clone()));
        }
    }
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let dir = out.session.clone().expect("a session");
    let events = std::fs::read_to_string(dir.join("events.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let log = String::from_utf8_lossy(&std::fs::read(overlay.join("system/RavenShield.log")).unwrap_or_default()).into_owned();
    let act_cards = act_cards.lock().unwrap().clone();
    Run { log, events, out: out.test_run.unwrap_or_default(), data, overlay, session: dir, ini_before, act_cards }
}

fn verdicts(r: &Run) -> Vec<(String, String, String)> {
    r.out.records.iter().map(|x| (x.test.clone(), format!("{:?}", x.verdict), x.note.clone())).collect()
}

fn v(test: &str, verdict: &str, note: &str) -> (String, String, String) {
    (test.into(), verdict.into(), note.into())
}

/// One run for every test that reads it (`None`: skipped here).
fn once(cell: &'static OnceLock<Option<Run>>, name: &str, opts: &Opts, make: impl FnOnce() -> Run) -> Option<&'static Run> {
    cell.get_or_init(|| (!skip(name, opts)).then(make)).as_ref()
}

const TWO_OPTS: Opts = Opts { binds: &[("NumPad7", "Debug_EX")], ..LAYER };

/// Two tests on Training with the smart-target layer, PASS and PASS; test one's scene runs the aid
/// `Hold_EX`. NumPad7 is bound in the overlay's profile to `Debug_EX`, which the mod logs. The
/// second PASS is NumPad7 as the window sends it with Num Lock off (Home, scan 0x47).
fn two() -> Option<&'static Run> {
    static RUN: OnceLock<Option<Run>> = OnceLock::new();
    once(&RUN, "game_test_run two", &TWO_OPTS, || {
        let l = list("two", &[("one", "steps = [\"aid Hold_EX\"]"), ("two", "")]);
        let acts = vec![act(When::Ready(0), tap(0, NUM7)), act(When::Ready(1), tap_num7_num_lock_off(0)), act(When::Summary, tap(0, SPACE))];
        play_lists("test_run_two", vec![l], acts, &TWO_OPTS, None)
    })
}

/// PASS, PASS: two records, a card for each test and the summary, and the run reaches its end
/// after the summary's key.
#[test]
fn a_two_test_list_runs_to_the_summary() {
    let Some(r) = two() else { return };
    assert_eq!(verdicts(r), [v("one", "Pass", ""), v("two", "Pass", "")], "{:?}", r.out);
    assert!(r.out.cards >= 3, "two test cards and the summary: {:?}", r.out);
    assert!(r.out.finished, "the run reached its end: {:?}", r.out);
    let on_disk = rs3_launch::testrun::results::Results::load(&rs3_launch::testrun::results::results_path(&r.data, "two"));
    assert_eq!(on_disk.records().len(), 2, "both records are on disk");
    assert!(!r.events.is_empty() && r.overlay.is_dir());
}

/// NumPad7 is the PASS key and is bound to a logged command in the profile: the run takes it
/// before the game sees it, with Num Lock on and off (then the window sends Home, the game's
/// "previous member", which the game is not given either).
#[test]
fn verdict_keys_never_reach_the_game() {
    let Some(r) = two() else { return };
    // The keys were pressed in this run, and taken: both PASS records exist (else the check below
    // would pass with no key pressed at all).
    assert_eq!(verdicts(r), [v("one", "Pass", ""), v("two", "Pass", "")], "the verdict keys were not taken: {:?}", r.out);
    assert!(r.lines("command Debug_EX").is_empty(), "NumPad7 reached the game: {:?}", r.lines("[SmartTarget] command"));
    let input = std::fs::read_to_string(r.session.join("input.txt")).unwrap_or_default();
    let home: Vec<&str> = input.lines().filter(|l| l.contains(" key 0x24 ")).collect();
    assert!(home.is_empty(), "NumPad7 with Num Lock off reached the game as Home: {home:?}");
}

/// The scene step `aid Hold_EX` runs the mod's command with no key bound to it, and the run leaves
/// the profile's key bindings as they were.
#[test]
fn an_aid_runs_without_a_key_binding() {
    let Some(r) = two() else { return };
    assert_eq!(r.lines("] command Hold_EX ").len(), 1, "{:?}", r.lines("[SmartTarget] command"));
    let before = r.ini_before.as_deref().expect("the run wrote the profile");
    let after = String::from_utf8_lossy(&std::fs::read(r.overlay.join("Save/Profiles/user.ini")).unwrap()).into_owned();
    let input = |t: &str| -> Vec<String> {
        let mut inside = false;
        let mut out = Vec::new();
        for l in t.lines() {
            if l.starts_with('[') {
                inside = l.trim().eq_ignore_ascii_case("[Engine.Input]");
            } else if inside {
                out.push(l.trim().to_string());
            }
        }
        out
    };
    assert!(!after.contains("Hold_EX"), "the run bound the aid in the profile");
    assert!(input(before).iter().all(|l| !l.contains("Hold_EX")));
    // The launcher seeds the overlay's bindings at every start (the smart-target keys, Regroup): a
    // TEST RUN must leave them exactly as a plain run on the same profile does.
    let Some(plain) = none() else { return };
    let plain = String::from_utf8_lossy(&std::fs::read(plain.overlay.join("Save/Profiles/user.ini")).unwrap()).into_owned();
    assert_eq!(input(&after), input(&plain), "the TEST RUN's bindings differ from a plain run's");
}

/// One test whose scene runs two aids in a row, PASS.
fn aids() -> Option<&'static Run> {
    static RUN: OnceLock<Option<Run>> = OnceLock::new();
    once(&RUN, "game_test_run aids", &TWO_OPTS, || {
        let l = list("aids", &[("pair", "steps = [\"aid Hold_EX\", \"aid Hold_EX\"]")]);
        play_lists("test_run_aids", vec![l], vec![act(When::Ready(0), tap(0, NUM7)), act(When::Summary, tap(0, SPACE))], &TWO_OPTS, None)
    })
}

/// An aid reads state that is fresh only after a frame is drawn (a pawn's eye), so the step after
/// an aid waits at least two drawn frames, as after every other step kind.
#[test]
fn an_aid_is_followed_by_two_drawn_frames() {
    let Some(r) = aids() else { return };
    let frames: Vec<u64> = r.events.iter().filter(|e| e["kind"] == "test_run_step").filter_map(|e| e["frame"].as_u64()).collect();
    assert_eq!(frames.len(), 2, "two aid steps: {:?}", r.events);
    assert!(frames[1] >= frames[0] + 2, "the second aid ran {} frames after the first", frames[1] - frames[0]);
}

const FAIL_OPTS: Opts = Opts { gpu: true, ..VANILLA };

/// Types `text` (lower case letters and spaces) as key taps from `at`, four frames apart.
fn typing(at: u64, text: &str) -> Vec<(u64, HostEvent)> {
    let mut out = Vec::new();
    for (i, c) in text.chars().enumerate() {
        let vk = if c == ' ' { SPACE } else { c.to_ascii_uppercase() as u8 };
        out.extend(tap(at + 4 * i as u64, vk));
    }
    out
}

/// Two tests on Training, rendered (marks have a frame): FAIL with the note `too dark`; FAIL, W
/// held for 60 frames in the note box, then Escape.
fn fails() -> Option<&'static Run> {
    static RUN: OnceLock<Option<Run>> = OnceLock::new();
    once(&RUN, "game_test_run fails", &FAIL_OPTS, || {
        let l = list("fails", &[("dark", ""), ("still", "")]);
        let mut note = typing(0, "too dark");
        note.extend(tap(40, ENTER));
        let acts = vec![
            act(When::Ready(0), tap(0, NUM8)),
            act(When::Note, note),
            // E (lean right) first: a key the game is given, so the record of its input is shown to work.
            act(When::Ready(1), [tap(0, PEEK_RIGHT), tap(10, NUM8)].concat()),
            act(When::Note, vec![(0, key(W, true)), (60, key(W, false)), (70, key(ESCAPE, true)), (72, key(ESCAPE, false))]),
            act(When::Summary, tap(0, SPACE)),
        ];
        play_lists("test_run_fails", vec![l], acts, &FAIL_OPTS, None)
    })
}

/// FAIL writes a mark of the moment (with the frame) and its record at the key press; the typed
/// note follows as a note record naming the same mark.
#[test]
fn fail_writes_a_mark_and_a_note() {
    let Some(r) = fails() else { return };
    assert_eq!(verdicts(r), [v("dark", "Fail", ""), v("dark", "Note", "too dark"), v("still", "Fail", "")], "{:?}", r.out);
    for rec in &r.out.records {
        let mark = PathBuf::from(rec.mark.as_deref().expect("a fail and its note name the mark"));
        assert!(mark.join("shot.png").is_file(), "{} has no shot.png", mark.display());
    }
    assert_eq!(r.out.records[0].mark, r.out.records[1].mark, "the note names the fail's mark");
}

fn read_png(p: &Path) -> (u32, u32, Vec<u8>) {
    let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(p).unwrap()));
    let mut rd = dec.read_info().unwrap();
    let mut buf = vec![0; rd.output_buffer_size().unwrap()];
    let info = rd.next_frame(&mut buf).unwrap();
    let ch = info.color_type.samples();
    let mut rgba = Vec::with_capacity((info.width * info.height * 4) as usize);
    for px in buf[..info.buffer_size()].chunks(ch) {
        rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
    (info.width, info.height, rgba)
}

/// The card was on screen when FAIL was pressed, and the mark's frame has none of it: no pixel of
/// the card's accent colour in the card's rectangle.
#[test]
fn the_card_is_not_in_the_evidence() {
    let Some(r) = fails() else { return };
    let (x, y, w, h) = r.act_cards.get(1).copied().flatten().expect("the card was up when the note box opened");
    let mark = PathBuf::from(r.out.records[0].mark.as_deref().expect("a mark"));
    let (sw, sh, px) = read_png(&mark.join("shot.png"));
    let accent = rs3_launch::testrun::card::ACCENT;
    let mut hits = 0;
    for yy in y..(y + h).min(sh) {
        for xx in x..(x + w).min(sw) {
            let i = ((yy * sw + xx) * 4) as usize;
            if px[i..i + 3] == accent[..3] {
                hits += 1;
            }
        }
    }
    assert_eq!(hits, 0, "{hits} accent pixels of the card in the mark's frame ({sw}x{sh}, card at {x},{y} {w}x{h})");
}

/// In the note box W (held 60 frames) and Escape never reach the game: the session's record of
/// what the game was given has neither, and Escape closed the box (the fail stands, no note).
#[test]
fn typing_a_note_does_not_drive_the_game() {
    let Some(r) = fails() else { return };
    let input = std::fs::read_to_string(r.session.join("input.txt")).unwrap_or_default();
    let given: Vec<&str> = input.lines().filter(|l| l.contains(" key 0x57 ") || l.contains(" key 0x1b ")).collect();
    assert!(given.is_empty(), "the game was given W or Escape: {given:?}");
    assert!(input.lines().any(|l| l.contains(" key 0x45 ")), "E is not in the record of the game's input: the check proves nothing\n{input}");
    let still: Vec<_> = r.out.records.iter().filter(|x| x.test == "still").map(|x| (format!("{:?}", x.verdict), x.note.as_str())).collect();
    assert_eq!(still, [("Fail".to_string(), "")], "Escape kept the fail and wrote no note: {:?}", r.out.records);
}

/// Training twice: PASS; on test 2 "again" (NumPad6), then "back" (Delete) to test 1, PASS, then
/// FAIL test 2 with an empty note.
fn nav() -> Option<&'static Run> {
    static RUN: OnceLock<Option<Run>> = OnceLock::new();
    once(&RUN, "game_test_run nav", &VANILLA, || {
        let l = list("nav", &[("one", ""), ("two", "")]);
        let acts = vec![
            act(When::Ready(0), tap(0, NUM7)),
            act(When::Ready(1), tap(0, NUM6)),
            act(When::Ready(1), tap(0, DELETE)),
            act(When::Ready(0), tap(0, NUM7)),
            act(When::Ready(1), tap(0, NUM8)),
            act(When::Note, tap(0, ENTER)),
            act(When::Summary, tap(0, SPACE)),
        ];
        play_lists("test_run_nav", vec![l], acts, &VANILLA, None)
    })
}

fn starts(r: &Run) -> Vec<&str> {
    r.out.starts.iter().map(|(_, t)| t.as_str()).collect()
}

#[test]
fn set_up_again_reloads_the_scene() {
    let Some(r) = nav() else { return };
    let s = starts(r);
    assert_eq!(&s[..3], ["one", "two", "two"], "NumPad6 started test 2 again: {s:?}");
}

#[test]
fn back_goes_to_the_previous_test() {
    let Some(r) = nav() else { return };
    assert_eq!(starts(r), ["one", "two", "two", "one", "two"]);
    assert_eq!(verdicts(r), [v("one", "Pass", ""), v("one", "Pass", ""), v("two", "Fail", "")], "{:?}", r.out);
}

/// The same list again on the same data: only test 2 (failed) is pending; its card says which
/// test of the list it is.
#[test]
fn a_rerun_plays_only_what_is_not_done() {
    static RUN: OnceLock<Option<Run>> = OnceLock::new();
    if nav().is_none() {
        return;
    }
    let opts = Opts { keep_data: true, ..VANILLA };
    let Some(r) = once(&RUN, "a_rerun_plays_only_what_is_not_done", &opts, || {
        let l = list("nav", &[("one", ""), ("two", "")]);
        let acts = vec![act(When::Ready(1), tap(0, NUM7)), act(When::Summary, tap(0, SPACE))];
        play_lists("test_run_nav", vec![l], acts, &opts, None)
    }) else {
        return;
    };
    assert_eq!(r.out.heads.first().map(String::as_str), Some("TEST 2 / 2"), "{:?}", r.out.heads);
    assert_eq!(starts(r), ["two"]);
    assert_eq!(verdicts(r), [v("two", "Pass", "")]);
    let all = rs3_launch::testrun::results::Results::load(&rs3_launch::testrun::results::results_path(&r.data, "nav"));
    assert_eq!(all.records().len(), 4, "the second run appended to the first's results");
}

/// A map that does not exist, an aid on the vanilla game (no smart-target mod), then a test that
/// runs: two skips naming why, a pass, and the summary. Each error stays on the card: the first
/// until a key, the second until its time is up.
#[test]
fn a_missing_map_is_a_list_error() {
    if skip("a_missing_map_is_a_list_error", &VANILLA) {
        return;
    }
    let l = list("missing", &[("gone", "map = \"NoSuchMap\""), ("aid", "steps = [\"aid Hold_EX\"]"), ("fine", "")]);
    let acts = vec![
        act(When::Error, tap(0, NUM7)),
        act(When::Error, Vec::new()),
        act(When::Ready(2), tap(0, NUM7)),
        act(When::Summary, tap(0, SPACE)),
    ];
    let r = play_lists("test_run_missing", vec![l], acts, &VANILLA, None);
    // The error card was up (set as a panel) when each error showed, and stayed for the act.
    assert!(r.act_cards.len() >= 2 && r.act_cards[..2].iter().all(Option::is_some), "the error card was not up: {:?}", r.act_cards);
    let got = verdicts(&r);
    assert_eq!(got.len(), 3, "{got:?}");
    assert_eq!((got[0].0.as_str(), got[0].1.as_str()), ("gone", "Skip"));
    assert!(got[0].2.contains("NoSuchMap"), "the skip names the map: {:?}", got[0].2);
    assert_eq!((got[1].0.as_str(), got[1].1.as_str()), ("aid", "Skip"));
    assert!(got[1].2.contains("Hold_EX"), "the skip names the aid: {:?}", got[1].2);
    assert_eq!(got[2], v("fine", "Pass", ""));
    assert!(r.out.finished, "{:?}", r.out);
}

/// The same profile and bindings with no TEST RUN: a Training mission, NumPad7 pressed in it.
fn none() -> Option<&'static Run> {
    static RUN: OnceLock<Option<Run>> = OnceLock::new();
    once(&RUN, "game_test_run none", &TWO_OPTS, || {
        let script = "10 map Training plan (MP) Training/Terrorist Hunt/TRN_TERRORIST_ACTION.pln\n1400 key 0x67 down\n1403 key 0x67 up\n1500 quit\n";
        play_lists("test_run_none", Vec::new(), Vec::new(), &TWO_OPTS, Some(script))
    })
}

/// No TEST RUN: NumPad7 (bound to `Debug_EX`) reaches the mod as always and nothing of a run is written.
#[test]
fn no_test_run_changes_nothing() {
    let Some(r) = none() else { return };
    assert_eq!(r.lines("] command Debug_EX ").len(), 1, "NumPad7 did not reach the game: {:?}", r.lines("[SmartTarget] command"));
    assert!(!r.data.join("test-runs").exists(), "a run with no TEST RUN wrote test-runs/");
    assert!(r.events.iter().all(|e| !e["kind"].as_str().unwrap_or("").starts_with("test_run")));
    assert!(r.out.records.is_empty() && r.out.cards == 0);
}

/// The pad's chord, every 400 frames for 6000 frames: View down, Menu down one frame later, B tapped, Menu and
/// View let go; then D-pad right and A tapped. One frame, because a frame's `dt` is the measured time (clamped to
/// 0.25 s) and View held 0.35 s is the operative selector, which any key at the summary would take for a key: with
/// six frames between them a slow machine (200 ms frames) made View a hold before Menu came, the list ended on it and the
/// Menu press then went to the game as Escape. In the mission's load nothing of it counts; once the
/// card is ready the chord is FAIL, the D-pad picks the second tag and A saves it; at the summary
/// the next chord ends the list.
fn pad_cycles() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| {
        let mut s = String::new();
        for k in 0..15u64 {
            let f = 100 + 400 * k;
            for (at, line) in [
                (0, "btn back down"),
                (1, "btn start down"),
                (12, "btn b down"),
                (16, "btn b up"),
                (22, "btn start up"),
                (28, "btn back up"),
                (80, "btn right down"),
                (84, "btn right up"),
                (140, "btn a down"),
                (144, "btn a up"),
            ] {
                s.push_str(&format!("{} {line}\n", f + at));
            }
        }
        s
    })
}

/// A whole test on the pad: FAIL by the chord, a tag picked as the note, the list ended; the chord
/// sends the game no Escape.
#[test]
fn the_pad_gives_verdicts_and_notes() {
    if skip("the_pad_gives_verdicts_and_notes", &VANILLA) {
        return;
    }
    let opts = Opts { pad: Some(pad_cycles()), ..VANILLA };
    let l = list("pad", &[("only", "")]);
    let r = play_lists("test_run_pad", vec![l], Vec::new(), &opts, None);
    assert_eq!(verdicts(&r), [v("only", "Fail", ""), v("only", "Note", "WRONG NUMBER")], "{:?}", r.out);
    assert!(r.out.finished, "the chord at the summary ended the list: {:?}", r.out);
    let input = std::fs::read_to_string(r.session.join("input.txt")).unwrap_or_default();
    let esc: Vec<&str> = input.lines().filter(|l| l.contains(" key 0x1b ")).collect();
    assert!(esc.is_empty(), "the chord sent Escape: {esc:?}");
}
