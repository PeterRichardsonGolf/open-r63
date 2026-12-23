//! `rs3 features` end to end, on session folders made here.

use std::path::Path;

use assert_cmd::Command;
use serde_json::{Value, json};

const FIRST: &str = "20261221-180000-100";
const SECOND: &str = "20261221-190000-200";

struct Run {
    ok: bool,
    out: String,
    err: String,
}

/// `rs3 features <args>` with `data` as the player folder.
fn features(data: &Path, args: &[&str]) -> Run {
    let mut cmd = Command::cargo_bin("rs3").unwrap();
    let cmd = cmd.env("RS3_DATA_DIR", data).arg("features").args(args);
    let o = cmd.output().unwrap();
    Run {
        ok: o.status.success(),
        out: String::from_utf8(o.stdout).unwrap(),
        err: String::from_utf8(o.stderr).unwrap(),
    }
}

fn as_json(run: &Run) -> Value {
    serde_json::from_str(&run.out).unwrap_or_else(|e| panic!("not JSON ({e}): {}", run.out))
}

fn session(data: &Path, name: &str) -> std::path::PathBuf {
    let dir = data.join("sessions").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn log(data: &Path, name: &str, features: Value, missing: Value) {
    let text = json!({"version": 1, "features": features, "missing": missing}).to_string();
    std::fs::write(session(data, name).join("features.json"), text).unwrap();
}

fn entry(id: &str, state: &str, count: u64, first: Value) -> Value {
    let label = format!("The {id}");
    json!({"id": id, "label": label, "state": state, "count": count, "first": first})
}

fn first(time: f64, detail: Value) -> Value {
    json!({"frame": 7, "time": time, "detail": detail})
}

fn not_seen(id: &str) -> Value {
    entry(id, "not_seen", 0, Value::Null)
}

/// The table's row that has `text`.
fn row<'a>(run: &'a Run, text: &str) -> &'a str {
    let mut rows = run.out.lines().filter(|l| l.contains(text));
    let row = rows.next();
    let row = row.unwrap_or_else(|| panic!("no row with {text}: {}{}", run.out, run.err));
    assert!(rows.next().is_none(), "one row with {text}: {}", run.out);
    row
}

#[test]
fn two_sessions_join() {
    let d = tempfile::tempdir().unwrap();
    let akm = |time| first(time, json!({"class": "AKMNormal"}));
    // The earlier session has the later time within itself.
    let a = json!([
        entry("akm", "seen", 2, akm(65.4)),
        not_seen("saiga"),
        not_seen("rmr")
    ]);
    let saiga = entry(
        "saiga",
        "seen",
        1,
        first(9.0, json!({"class": "AKSUNormal"})),
    );
    let b = json!([entry("akm", "seen", 3, akm(1.0)), saiga, not_seen("rmr")]);
    log(
        d.path(),
        FIRST,
        a,
        json!([{"name": "a.dll!f", "called": false}]),
    );
    log(
        d.path(),
        SECOND,
        b,
        json!([{"name": "a.dll!f", "called": false}]),
    );

    // The order they are named in does not matter, nor does naming one twice.
    let path = d.path().join("sessions").join(FIRST);
    let args = [SECOND, FIRST, path.to_str().unwrap()];
    let run = features(d.path(), &args);
    assert!(run.ok, "{}", run.err);
    assert!(row(&run, FIRST).starts_with("#1 "), "{}", run.out);
    assert!(row(&run, SECOND).starts_with("#2 "), "{}", run.out);
    let words = |text| -> Vec<&str> { row(&run, text).split_whitespace().collect() };
    assert_eq!(
        words("The akm"),
        ["The", "akm", "seen", "5", "#1", "1:05", "AKMNormal"]
    );
    assert_eq!(
        words("The saiga"),
        ["The", "saiga", "seen", "1", "#2", "0:09", "AKSUNormal"]
    );
    assert_eq!(words("The rmr"), ["The", "rmr", "not", "seen", "-", "-"]);
    assert!(
        run.out
            .contains("3 features listed: 2 seen, 1 not seen, 0 problems"),
        "{}",
        run.out
    );
    assert!(!run.out.contains("lists differ"), "{}", run.out);

    let v = as_json(&features(d.path(), &[&args[..], &["--json"]].concat()));
    assert_eq!(v["sessions"].as_array().unwrap().len(), 2);
    assert_eq!(v["lists_differ"], false);
    assert_eq!(v["features"][0]["count"], 5);
    assert_eq!(v["features"][0]["first"]["session"], FIRST);
    assert_eq!(v["features"][0]["first"]["time"], 65.4);
    assert_eq!(
        v["missing"],
        json!([{"name": "a.dll!f", "called": false, "sessions": []}])
    );
}

#[test]
fn a_problem_wins() {
    let d = tempfile::tempdir().unwrap();
    let hands = |state, detail| entry("hands", state, 1, first(3.0, detail));
    let opened = json!({"file": "hands.ukx", "layer": "ce-base", "bytes": 5});
    let broken = json!({"file": "hands.ukx", "problem": "asked for, never opened"});
    let akm = || entry("akm", "seen", 1, first(1.0, json!({"class": "AKMNormal"})));
    log(
        d.path(),
        FIRST,
        json!([akm(), hands("seen", opened)]),
        json!([]),
    );
    log(
        d.path(),
        SECOND,
        json!([akm(), hands("problem", broken)]),
        json!([]),
    );
    let run = features(d.path(), &[FIRST, SECOND]);
    let hands = row(&run, "The hands");
    assert!(hands.contains("problem"), "{hands}");
    assert!(hands.contains("#2 0:03"), "the problem's own time: {hands}");
    assert!(hands.contains("hands.ukx: never opened"), "{hands}");
    let at = |text| run.out.find(text).unwrap();
    assert!(
        at("The hands") < at("The akm"),
        "problems come first: {}",
        run.out
    );
}

#[test]
fn a_session_without_a_log_is_named_and_skipped() {
    let d = tempfile::tempdir().unwrap();
    log(d.path(), FIRST, json!([not_seen("akm")]), json!([]));
    session(d.path(), SECOND);
    let run = features(d.path(), &[SECOND, FIRST]);
    assert!(run.ok, "{}", run.err);
    row(&run, "The akm");
    assert!(
        run.err.contains(SECOND) && run.err.contains("no features.json"),
        "{}",
        run.err
    );
    assert!(run.err.contains("only just started"), "{}", run.err);

    std::fs::write(session(d.path(), SECOND).join("crash.txt"), "x").unwrap();
    let run = features(d.path(), &[SECOND, FIRST]);
    assert!(run.err.contains("ended in a crash"), "{}", run.err);
    let v = as_json(&features(d.path(), &[SECOND, FIRST, "nosuch", "--json"]));
    let crashed = |name| {
        let mut sessions = v["sessions"].as_array().unwrap().iter();
        sessions.find(|s| s["name"] == name).unwrap()["crashed"].clone()
    };
    assert_eq!(crashed(FIRST), false);
    assert_eq!(crashed(SECOND), true);
    assert_eq!(crashed("nosuch"), false);

    // Nothing to show: an error. It is also the newest session, the default.
    for args in [&[SECOND][..], &[]] {
        let run = features(d.path(), args);
        assert!(!run.ok);
        assert_eq!(run.out, "");
        assert!(
            run.err.contains(SECOND) && run.err.contains("no features.json"),
            "{}",
            run.err
        );
    }
}

#[test]
fn the_table_never_says_works() {
    let d = tempfile::tempdir().unwrap();
    let list = json!([
        entry("akm", "seen", 4, first(1.0, json!({"class": "AKMNormal"}))),
        entry(
            "menu",
            "seen",
            1,
            first(1.0, json!({"dll": "menu.dll", "standin": false}))
        ),
        entry(
            "coop",
            "problem",
            1,
            first(1.0, json!({"dll": "coop.dll", "standin": true}))
        ),
        not_seen("rmr"),
    ]);
    log(d.path(), FIRST, list, json!([]));
    let text = features(d.path(), &[]).out.to_lowercase();
    assert!(text.contains("the akm"), "{text}");
    for word in ["work", " ok", "pass", "fine"] {
        assert!(!text.contains(word), "{word}: {text}");
    }
}

#[test]
fn a_bad_session_does_not_hide_the_others() {
    let d = tempfile::tempdir().unwrap();
    log(d.path(), FIRST, json!([not_seen("akm")]), json!([]));
    let bad = [
        ("20261221-200000-1", "{\"features\": [", "cannot be read"),
        ("20261221-200000-2", "[]", "format"),
        (
            "20261221-200000-3",
            "{\"version\": 2, \"features\": [], \"missing\": []}",
            "format",
        ),
        (
            "20261221-200000-4",
            "{\"features\": [{\"id\": \"a\", \"label\": \"A\", \"state\": \"glimpsed\", \"count\": 1}], \"missing\": []}",
            "format",
        ),
    ];
    let mut args = vec!["nosuch"];
    for (name, text, _) in bad {
        std::fs::write(session(d.path(), name).join("features.json"), text).unwrap();
        args.push(name);
    }
    let all_bad = features(d.path(), &args);
    assert!(!all_bad.ok);
    args.push(FIRST);
    let run = features(d.path(), &args);
    assert!(run.ok, "{}", run.err);
    row(&run, "The akm");
    for run in [&all_bad, &run] {
        let line = |name| {
            run.err
                .lines()
                .find(|l| l.contains(name))
                .unwrap_or_default()
        };
        for (name, _, why) in bad {
            assert!(line(name).contains(why), "{name}: {}", run.err);
        }
        assert!(line("nosuch").contains("no such session"), "{}", run.err);
        assert!(
            !run.err.contains(d.path().to_str().unwrap()),
            "no path: {}",
            run.err
        );
    }

    let v = as_json(&features(d.path(), &[&args[..], &["--json"]].concat()));
    let errors = v["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| !s["error"].is_null());
    assert_eq!(errors.count(), 5);
}

#[test]
fn a_damaged_list_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let akm = || entry("akm", "seen", 1, first(1.0, json!({"class": "AKMNormal"})));
    let damaged = [
        ("the id \"akm\" is there twice", json!([akm(), akm()])),
        ("first use", json!([entry("akm", "seen", 1, Value::Null)])),
        ("first use", json!([entry("akm", "problem", 1, json!({}))])),
        (
            "first use",
            json!([entry("akm", "seen", 1, json!({"frame": 7, "detail": null}))]),
        ),
        (
            "first use",
            json!([entry(
                "akm",
                "seen",
                1,
                json!({"time": 1.0, "detail": null})
            )]),
        ),
        (
            "first use",
            json!([entry("akm", "seen", 1, json!({"frame": 7, "time": 1.0}))]),
        ),
    ];
    for (why, list) in damaged {
        log(d.path(), FIRST, list.clone(), json!([]));
        let run = features(d.path(), &[FIRST]);
        assert!(!run.ok, "{list}: {}", run.out);
        assert!(
            run.err.contains(FIRST) && run.err.contains(why),
            "{}",
            run.err
        );
    }
    // The same id in two sessions is what joining is for, and a row not seen needs no first use.
    log(d.path(), FIRST, json!([akm(), not_seen("rmr")]), json!([]));
    log(d.path(), SECOND, json!([akm()]), json!([]));
    assert!(features(d.path(), &[FIRST, SECOND]).ok);
}

#[test]
fn an_unknown_session_is_named_without_its_path() {
    let d = tempfile::tempdir().unwrap();
    log(d.path(), FIRST, json!([not_seen("akm")]), json!([]));
    let lost = d.path().join("elsewhere/lost-one");
    let run = features(d.path(), &[lost.to_str().unwrap(), FIRST, "--json"]);
    assert!(run.ok, "{}", run.err);
    let v = as_json(&run);
    let names: Vec<&str> = v["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, [FIRST, "lost-one"]);
    assert!(run.err.contains("lost-one"), "{}", run.err);
    assert!(
        !run.err.contains("elsewhere") && !run.out.contains("elsewhere"),
        "{}{}",
        run.err,
        run.out
    );
}

#[test]
fn no_session_yet_is_an_error() {
    let d = tempfile::tempdir().unwrap();
    let run = features(d.path(), &[]);
    assert!(!run.ok);
    assert!(run.err.contains("no session"), "{}", run.err);

    // A folder that cannot be read is something else.
    std::fs::write(d.path().join("sessions"), "a file").unwrap();
    let run = features(d.path(), &[]);
    assert!(!run.ok);
    assert!(!run.err.contains("no session"), "{}", run.err);
    assert!(run.err.contains("cannot be read: "), "{}", run.err);
}

/// Files made before the version was written have none.
#[test]
fn a_file_without_a_version_is_read() {
    let d = tempfile::tempdir().unwrap();
    let text = json!({"features": [not_seen("akm")], "missing": []}).to_string();
    std::fs::write(session(d.path(), FIRST).join("features.json"), text).unwrap();
    let run = features(d.path(), &[]);
    assert!(run.ok, "{}", run.err);
    row(&run, "The akm");
}

#[test]
fn a_closed_pipe_ends_quietly() {
    let d = tempfile::tempdir().unwrap();
    log(d.path(), FIRST, json!([not_seen("akm")]), json!([]));
    for json in [&[][..], &["--json"]] {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let o = std::process::Command::new(env!("CARGO_BIN_EXE_rs3"))
            .env("RS3_DATA_DIR", d.path())
            .args(["features", FIRST, "nosuch"])
            .args(json)
            .stdout(writer)
            .output()
            .unwrap();
        let err = String::from_utf8(o.stderr).unwrap();
        assert!(o.status.success(), "{err}");
        assert_eq!(err.lines().count(), 1, "only the skipped session: {err}");
    }
}

#[test]
fn different_lists_join_by_id_and_say_so() {
    let d = tempfile::tempdir().unwrap();
    let akm = |n| entry("akm", "seen", n, first(1.0, json!({"class": "AKMNormal"})));
    log(d.path(), FIRST, json!([akm(1), not_seen("old")]), json!([]));
    log(
        d.path(),
        SECOND,
        json!([not_seen("new"), akm(1)]),
        json!([]),
    );
    let run = features(d.path(), &[FIRST, SECOND]);
    assert!(run.out.contains("lists differ"), "{}", run.out);
    for id in ["The akm", "The old", "The new"] {
        row(&run, id);
    }
    assert!(row(&run, "The akm").contains(" 2 "), "{}", run.out);
}

#[test]
fn only_called_missing_functions_get_a_row() {
    let d = tempfile::tempdir().unwrap();
    let missing = json!([
        {"name": "a.dll!linked", "called": false},
        {"name": "b.dll!ghost", "called": true},
        {"name": "a.dll!other", "called": false},
    ]);
    log(d.path(), FIRST, json!([not_seen("akm")]), missing);
    std::fs::write(session(d.path(), FIRST).join("crash.txt"), "x").unwrap();
    let run = features(d.path(), &[]);
    assert!(row(&run, "b.dll!ghost").contains("problem"), "{}", run.out);
    assert!(!run.out.contains("a.dll!"), "{}", run.out);
    let totals = "1 feature listed: 0 seen, 1 not seen, 0 problems, 1 missing function called";
    assert_eq!(row(&run, " listed: "), totals);
    let linked = "2 more missing Windows functions were linked, never called (--json names them)";
    assert_eq!(row(&run, "never called"), linked);
    assert!(row(&run, FIRST).contains("crash"), "{}", run.out);

    let v = as_json(&features(d.path(), &["--json"]));
    assert_eq!(v["missing"].as_array().unwrap().len(), 3);
    assert_eq!(v["missing"][1]["sessions"], json!([FIRST]));
    assert_eq!(v["sessions"][0]["crashed"], true);

    // With none called, the totals and the count line do not mention any.
    let missing = json!([{"name": "a.dll!linked", "called": false}]);
    log(d.path(), SECOND, json!([not_seen("akm")]), missing);
    let run = features(d.path(), &[SECOND]);
    assert!(
        row(&run, " listed: ").ends_with("0 problems"),
        "{}",
        run.out
    );
    let linked = "1 missing Windows function was linked, never called (--json names it)";
    assert_eq!(row(&run, "never called"), linked);
}

#[test]
fn a_missing_function_names_every_session_it_ended() {
    let d = tempfile::tempdir().unwrap();
    let third = "20261221-200000-300";
    for (name, called) in [(FIRST, true), (SECOND, false), (third, true)] {
        let missing = json!([{"name": "b.dll!ghost", "called": called}]);
        log(d.path(), name, json!([not_seen("akm")]), missing);
    }
    let run = features(d.path(), &[FIRST, SECOND, third]);
    let ghost = row(&run, "b.dll!ghost");
    assert!(ghost.ends_with("called, which ended #1, #3"), "{ghost}");
    let v = as_json(&features(d.path(), &[FIRST, SECOND, third, "--json"]));
    assert_eq!(v["missing"][0]["sessions"], json!([FIRST, third]));
}

#[test]
fn a_package_shows_its_layer_and_no_count() {
    let d = tempfile::tempdir().unwrap();
    let detail = json!({"file": "hands.ukx", "layer": "ce-base", "bytes": 5});
    log(
        d.path(),
        FIRST,
        json!([entry("hands", "seen", 43, first(1.0, detail))]),
        json!([]),
    );
    let run = features(d.path(), &[]);
    let hands = row(&run, "The hands");
    assert!(
        hands.contains("ce-base") && !hands.contains("43"),
        "{hands}"
    );
}

#[test]
fn a_colour_key_tap_alone_stays_not_seen() {
    let d = tempfile::tempdir().unwrap();
    let tap = first(8.0, json!({"class": "Opticsrmr", "tap": true}));
    log(
        d.path(),
        FIRST,
        json!([entry("rmr", "not_seen", 0, tap)]),
        json!([]),
    );
    let run = features(d.path(), &[]);
    let rmr = row(&run, "The rmr");
    assert!(
        rmr.contains("not seen") && rmr.contains("Opticsrmr"),
        "{rmr}"
    );
    assert!(!rmr.contains("0:08"), "not a first use: {rmr}");
}

#[test]
fn the_table_fits_100_columns() {
    let d = tempfile::tempdir().unwrap();
    let long = "a line of the game log ".repeat(12);
    let mut wide = entry(
        "wide",
        "seen",
        123_456,
        first(36_000.0, json!({"starts": long})),
    );
    wide["label"] = "A label that is a good deal longer than any real one would be".into();
    let ghost = format!("some.dll!{}", "x".repeat(150));
    let huge = entry(
        "huge",
        "seen",
        u64::MAX,
        first(1e300, json!({"starts": long})),
    );
    // Control and format characters must not reach the terminal.
    let bell = entry(
        "bell",
        "seen",
        1,
        first(
            1.0,
            json!({"class": "a\u{1b}[31mb\u{202e}c\u{2066}\u{200b}\u{feff}"}),
        ),
    );
    let missing = json!([{"name": ghost, "called": true}]);
    for name in [FIRST, SECOND] {
        log(d.path(), name, json!([wide, huge, bell]), missing.clone());
    }
    let run = features(d.path(), &[FIRST, SECOND]);
    for l in run.out.lines() {
        assert!(l.chars().count() <= 100, "{}: {l}", l.chars().count());
        assert!(l == l.trim_end(), "trailing space: {l:?}");
    }
    let wide = row(&run, "A label that");
    let cut = wide.strip_suffix("...").unwrap_or_else(|| panic!("{wide}"));
    let last = cut.split_whitespace().last().unwrap();
    assert!(
        long.split_whitespace().any(|w| w == last),
        "cut at a word: {wide}"
    );
    row(&run, "a [31mbc");
    assert!(
        run.out
            .chars()
            .all(|c| c == '\n' || c.is_ascii_graphic() || c == ' '),
        "{:?}",
        run.out
    );
}
