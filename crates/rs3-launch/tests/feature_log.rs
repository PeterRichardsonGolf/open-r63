//! The feature log through `play`: a real mission with a small list (game-gated), and a run that
//! fails before the game starts.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rs3_launch::{Backend, PlayConfig, PlayOutcome, RendererKind, Script, play};
use serde_json::Value;

/// The runs read the environment.
static ENV: Mutex<()> = Mutex::new(());

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let g = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"));
    g.join("system").is_dir().then_some(g)
}

fn gpu() -> bool {
    std::env::var_os("RS3_SKIP_GPU_TESTS").is_none() && d3d8::gpu_available()
}

fn json(path: &Path) -> Value {
    serde_json::from_slice(
        &std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display())),
    )
    .unwrap()
}

fn events(dir: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(dir.join("events.jsonl")).unwrap();
    text.lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn of_kind<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events.iter().filter(|e| e["kind"] == kind).collect()
}

/// The entry `id` of a `features.json`.
fn entry<'a>(summary: &'a Value, id: &str) -> &'a Value {
    let all = summary["features"].as_array().unwrap();
    all.iter()
        .find(|f| f["id"] == id)
        .unwrap_or_else(|| panic!("no {id}: {summary}"))
}

/// The weapon the script fires, one nobody holds, and one entry for each other way in.
const LIST: &str = r#"
[[feature]]
id = "mp5"
label = "MP5A4"
signal = "fired"
classes = ["NormalSubMP5A4"]

[[feature]]
id = "ak"
label = "AK-47"
signal = "fired"
classes = ["NormalAssaultAK47"]

[[feature]]
id = "weapons-package"
label = "The weapons' package"
signal = "package"
file = "R63rdWeapons.u"

[[feature]]
id = "mission"
label = "A mission started"
signal = "log"
starts = "R6Console CreateInGameMenus"

[[feature]]
id = "typo"
label = "A property no class has"
signal = "prop"
class = "R6Rainbow"
prop = "NoSuchProperty"
value = "True"

[[feature]]
id = "bad"
label = "An entry with an unknown signal"
signal = "nope"
"#;

/// The mission with [`LIST`], and its pawn trace.
fn mission(name: &str, game: &Path) -> (PlayOutcome, String) {
    let base = root().join(".run/tests").join(name);
    let _ = std::fs::remove_dir_all(&base);
    let data = base.join("data");
    std::fs::create_dir_all(data.join("features")).unwrap();
    std::fs::write(data.join("features/test.toml"), LIST).unwrap();
    let script = Script::parse(include_str!("scripts/feature_log.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, base.join("overlay"));
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = if gpu() {
        RendererKind::Wgpu
    } else {
        RendererKind::Null
    };
    cfg.audio = false;
    cfg.max_frames = Some(script.last_frame() + 30);
    cfg.data_dir = Some(data);
    cfg.features = Some("test".into());
    cfg.add_script(&script);
    let trace = base.join("pawns.txt");
    let vars = [
        ("RS3_FIXED_FPS", "60".to_owned()),
        ("RS3_SEED", "7".to_owned()),
        ("RS3_PAWN_TRACE", format!("{}@1", trace.display())),
    ];
    // SAFETY: every test here holds `ENV`, and no game runs yet.
    vars.iter()
        .for_each(|(k, v)| unsafe { std::env::set_var(k, v) });
    let out = play(cfg);
    // SAFETY: as above; the game is over.
    vars.iter()
        .for_each(|(k, _)| unsafe { std::env::remove_var(k) });
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let text = std::fs::read_to_string(&trace).unwrap();
    // The last field is a guest address.
    let lines = text.lines().map(|l| l.split(" obj ").next().unwrap_or(l));
    (out, lines.collect::<Vec<_>>().join("\n"))
}

#[test]
fn a_mission_records_what_was_used_and_plays_the_same_without_the_log() {
    let Some(game) = game() else { return };
    let _env = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let (out, trace) = mission("feature-log-on", &game);
    let dir = out.session.expect("a session");
    let summary = json(&dir.join("features.json"));
    let events = events(&dir);
    let seen = of_kind(&events, "feature");
    eprintln!("{summary}\n{seen:?}\n{:?}", of_kind(&events, "warn"));

    let mp5 = entry(&summary, "mp5");
    assert_eq!(mp5["state"], "seen", "{summary}");
    assert!(mp5["count"].as_u64().unwrap() > 0, "{mp5}");
    assert_eq!(mp5["first"]["detail"]["class"], "NormalSubMP5A4", "{mp5}");
    assert!(
        (1500..1520).contains(&mp5["first"]["frame"].as_u64().unwrap()),
        "{mp5}"
    );
    assert_eq!(entry(&summary, "ak")["state"], "not_seen");
    assert_eq!(entry(&summary, "ak")["count"], 0);
    assert_eq!(
        entry(&summary, "weapons-package")["state"],
        "seen",
        "opened while the game boots"
    );
    assert_eq!(
        entry(&summary, "weapons-package")["first"]["detail"]["layer"],
        "game"
    );
    assert_eq!(entry(&summary, "mission")["state"], "seen");
    assert_eq!(entry(&summary, "typo")["state"], "not_seen");
    // One event for each feature seen, and the run's end stays last.
    let mut ids: Vec<&str> = seen.iter().map(|e| e["id"].as_str().unwrap()).collect();
    ids.sort_unstable();
    assert_eq!(ids, ["mission", "mp5", "weapons-package"]);
    assert_eq!(events.last().unwrap()["kind"], "exit");
    // The entry that does not parse, and the property that no found class has: once each.
    let mut warnings: Vec<&str> = of_kind(&events, "warn")
        .iter()
        .filter(|e| e["what"] == "features")
        .map(|e| e["error"].as_str().unwrap())
        .collect();
    // Without a GPU nothing is drawn, and that is told once too.
    let told = warnings.len();
    warnings.retain(|w| !w.contains("no pictures"));
    assert_eq!(told - warnings.len(), usize::from(!gpu()), "{warnings:?}");
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(
        warnings[0].contains("\"bad\"") && warnings[1].contains("NoSuchProperty"),
        "{warnings:?}"
    );
    let live = json(&dir.join("live.json"));
    // The mission's log line may still be in the game's own log buffer at the last `live.json`.
    assert!(live["features"]["seen"].as_u64().unwrap() >= 2, "{live}");
    assert_eq!(live["features"]["listed"], 5);
    if gpu() {
        let png = png::Decoder::new(std::io::BufReader::new(
            std::fs::File::open(dir.join("features/mp5.png")).unwrap(),
        ));
        let reader = png.read_info().unwrap();
        assert_eq!((reader.info().width, reader.info().height), (640, 480));
    }
    assert!(!dir.join("features/ak.png").exists());

    // SAFETY: `ENV` is held and no game runs.
    unsafe { std::env::set_var("RS3_FEATURES", "0") };
    let (out, without) = mission("feature-log-off", &game);
    // SAFETY: as above.
    unsafe { std::env::remove_var("RS3_FEATURES") };
    let dir = out.session.expect("a session");
    assert!(!dir.join("features.json").exists() && !dir.join("features").exists());
    assert_eq!(json(&dir.join("live.json"))["features"], Value::Null);
    let quiet = self::events(&dir);
    assert!(
        of_kind(&quiet, "feature").is_empty() && !quiet.iter().any(|e| e["what"] == "features")
    );
    let lines = trace.lines().count();
    let differ = trace.lines().zip(without.lines()).position(|(a, b)| a != b);
    eprintln!(
        "pawn traces: {lines} and {} lines, first difference {differ:?}",
        without.lines().count()
    );
    assert!(lines > 1000, "the trace has the mission: {lines} lines");
    assert!(
        trace == without,
        "the log changed the game at trace line {differ:?}"
    );
}

/// The overlay inside the game folder is refused before anything is installed.
fn refused(name: &str, list: &str) -> PathBuf {
    refused_with(name, list, "data")
}

/// The same with the list in the data folder `lists`.
fn refused_with(name: &str, list: &str, lists: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("rs3-feature-log-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let game = base.join("game");
    std::fs::create_dir_all(game.join("system")).unwrap();
    let from = base.join(lists);
    std::fs::create_dir_all(from.join("features")).unwrap();
    std::fs::write(from.join("features/test.toml"), LIST).unwrap();
    let mut cfg = PlayConfig::new(&game, game.join("overlay"));
    cfg.backend = Backend::Headless(640, 480);
    cfg.data_dir = Some(base.join("data"));
    cfg.features = Some(list.into());
    cfg.features_from = (lists != "data").then_some(from);
    let out = play(cfg);
    assert!(out.exit.is_err(), "{:?}", out.exit);
    out.session.expect("a session")
}

/// With the reticle sliding and no FOV setting nothing but the log wants the controller hook.
#[test]
fn a_hook_for_the_log_alone_only_looks() {
    let Some(game) = game() else { return };
    let _env = ENV.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: `ENV` is held and no game runs.
    unsafe { std::env::set_var("RS3_RETICLE_SLIDE", "1") };
    let (out, trace) = mission("feature-log-look", &game);
    // SAFETY: as above.
    unsafe { std::env::set_var("RS3_FEATURES", "0") };
    let (_, without) = mission("feature-log-look-off", &game);
    // SAFETY: as above.
    unsafe {
        std::env::remove_var("RS3_FEATURES");
        std::env::remove_var("RS3_RETICLE_SLIDE");
    }
    let dir = out.session.expect("a session");
    let summary = json(&dir.join("features.json"));
    assert_eq!(entry(&summary, "mp5")["state"], "seen", "{summary}");
    let differ = trace.lines().zip(without.lines()).position(|(a, b)| a != b);
    eprintln!(
        "pawn traces: {} lines, first difference {differ:?}",
        trace.lines().count()
    );
    assert!(
        trace.lines().count() > 1000 && trace == without,
        "first difference {differ:?}"
    );
    // What the full hook tells and does besides, some of it with scans of the object table.
    let events = events(&dir);
    let extra: Vec<&str> = events
        .iter()
        .filter_map(|e| e["kind"].as_str())
        .filter(|k| {
            *k == "vision_state" || k.starts_with("possession_") || k.starts_with("reticle_")
        })
        .collect();
    assert_eq!(extra, Vec::<&str>::new());
    assert_eq!(json(&dir.join("live.json"))["aim"], Value::Null);
}

#[test]
fn a_crash_keeps_the_log_and_the_lines_the_game_had_not_written() {
    let Some(game) = game() else { return };
    let _env = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let base = root().join(".run/tests/feature-log-crash");
    let _ = std::fs::remove_dir_all(&base);
    let data = base.join("data");
    std::fs::create_dir_all(data.join("features")).unwrap();
    // Logged at the end of the boot: still in the engine's log buffer at the first frames.
    const LINE: &str = "Game engine initialized";
    let list = format!(
        "[[feature]]\nid = \"boot\"\nlabel = \"B\"\nsignal = \"log\"\nstarts = \"{LINE}\"\n"
    );
    std::fs::write(data.join("features/test.toml"), list).unwrap();
    let mut cfg = PlayConfig::new(game, base.join("overlay"));
    cfg.backend = Backend::Headless(640, 480);
    cfg.audio = false;
    cfg.max_frames = Some(100);
    cfg.data_dir = Some(data);
    cfg.features = Some("test".into());
    let held = std::sync::Arc::new(Mutex::new(false));
    let h = held.clone();
    cfg.frame_probe = Some(rs3_launch::FrameProbe::new(move |_, m| {
        let held = win_api::unflushed_writes(m);
        *h.lock().unwrap() = held
            .iter()
            .any(|(_, b)| String::from_utf8_lossy(b).contains(LINE));
        panic!("injected crash");
    }));
    let out = play(cfg);
    assert!(out.exit.is_err(), "{:?}", out.exit);
    assert!(
        *held.lock().unwrap(),
        "the line was already written: this proves nothing"
    );
    let dir = out.session.expect("a session");
    assert!(dir.join("crash.txt").exists());
    assert_eq!(
        entry(&json(&dir.join("features.json")), "boot")["state"],
        "seen"
    );
    let events = events(&dir);
    let at = |kind| events.iter().position(|e| e["kind"] == kind).unwrap();
    assert!(at("crash") < at("feature"), "the crash bundle comes first");
}

#[test]
fn an_error_before_the_game_starts_still_leaves_the_list() {
    let _env = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let dir = refused("early", "test");
    let summary = json(&dir.join("features.json"));
    assert_eq!(
        summary["features"].as_array().unwrap().len(),
        5,
        "{summary}"
    );
    assert_eq!(entry(&summary, "mp5")["state"], "not_seen");
    assert!(dir.join("crash.txt").exists());
}

/// A headless run's session goes to another folder than the player's.
#[test]
fn the_list_comes_from_the_profiles_folder() {
    let _env = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let dir = refused_with("lists", "test", "player");
    let summary = json(&dir.join("features.json"));
    assert_eq!(entry(&summary, "mp5")["state"], "not_seen");
    assert!(dir.components().any(|c| c.as_os_str() == "data"), "{dir:?}");
}

#[test]
fn a_list_that_is_not_there_is_a_warning_and_no_log() {
    let _env = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let dir = refused("none", "no-such-list");
    let events = events(&dir);
    let warnings = of_kind(&events, "warn");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0]["error"]
            .as_str()
            .unwrap()
            .contains("no-such-list"),
        "{warnings:?}"
    );
    assert!(!dir.join("features.json").exists());
}
