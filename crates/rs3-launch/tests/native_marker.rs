//! End to end: a native run that is killed leaves its marker, and the next one uses the translator.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};

use rs3_launch::backend;
use rs3_launch::devenv::native_marker::Marker;
use rs3_launch::settings::ExecSetting;

const DATA: &str = "RS3_TEST_MARKER_DATA";

/// Not a test: a run of the game as far as this matters, with nothing set. It says what runs, then waits.
#[test]
#[ignore = "only as a child of a_killed_run_makes_the_next_one_use_the_translator"]
fn child_run() {
    let Some(data) = std::env::var_os(DATA) else { return };
    let choice = backend::choice(None, ExecSetting::Auto);
    let (m, why, marker) = backend::marked_machine(choice, Default::default(), Some(Path::new(&data)), "1", true);
    println!("runs: {:?} {}", m.exec_mode(), why.unwrap_or_default());
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    marker.into_iter().for_each(Marker::finish);
}

/// Starts a run and gives what it says; `kill` ends it without a chance to clean up.
fn run(data: &Path, kill: bool) -> String {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_run", "--ignored", "--nocapture"])
        .env(DATA, data)
        .env_remove("RS3_EXEC_REQUIRE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let said = lines.by_ref().map(Result::unwrap).find_map(|l| l.split_once("runs: ").map(|(_, s)| s.to_owned()));
    if kill {
        let _ = child.kill();
    }
    drop(child.stdin.take()); // it goes on, to its end
    lines.for_each(drop); // a closed pipe would fail the child
    let end = child.wait().unwrap();
    assert!(kill || end.success(), "{end}");
    said.expect("the child says what runs")
}

#[test]
fn a_killed_run_makes_the_next_one_use_the_translator() {
    let data = tempfile::tempdir().unwrap();
    let first = run(data.path(), true);
    if let Err(why) = x86_jit::native::probe() {
        println!("no native mode here, nothing to test: {why}");
        let mut left = std::fs::read_dir(data.path()).unwrap().map(|e| e.unwrap().file_name());
        assert!(!left.any(|n| n.to_string_lossy().ends_with(".mark")), "no marker for the translator");
        return;
    }
    assert!(first.starts_with("Native"), "{first}");
    let died = "the last run in direct mode ended without a report";
    assert_eq!(run(data.path(), false), format!("Jit {died}"));
    assert!(run(data.path(), false).starts_with("Native"), "one death: it gets another chance");
    assert!(run(data.path(), true).starts_with("Native"), "the run before ended well");
    for _ in 0..2 {
        assert_eq!(run(data.path(), false), "Jit direct mode ended 2 times without a report on this computer");
    }
}
