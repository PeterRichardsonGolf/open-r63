//! `rs3 plan` end to end, on plans the tool writes itself.

use std::path::Path;

use assert_cmd::Command;
use serde_json::Value;

fn rs3() -> Command {
    Command::cargo_bin("rs3").unwrap()
}

fn json(out: &[u8]) -> Value {
    serde_json::from_slice(out)
        .unwrap_or_else(|e| panic!("not JSON ({e}): {}", String::from_utf8_lossy(out)))
}

const SPEC: &str = r#"{
  "map": "Embassy", "game_type": "Terrorist Hunt",
  "teams": [
    { "operatives": [{"id": 1, "armor": "A", "weapons": ["W", "P"]}],
      "waypoints": [ {"position": [0, 0, 0]}, {"position": [300, 400, 0]}, {"position": [300, 400, 100], "go_code": "alpha"} ] },
    { "operatives": [{"id": 2, "armor": "A", "weapons": ["W", "P"]}],
      "waypoints": [ {"position": [0, 0, 0]}, {"position": [0, 100, 0]} ] }
  ]
}"#;

fn write_plan(dir: &Path, rel: &str, spec: &str) -> std::path::PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let spec_path = dir.join("spec.json");
    std::fs::write(&spec_path, spec).unwrap();
    let out = dir.join(rel);
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let r = rs3()
        .args(["plan", "write", "--json"])
        .arg(&spec_path)
        .arg(&out)
        .assert()
        .success();
    let v = json(&r.get_output().stdout);
    assert_eq!(v["ok"], true, "{v}");
    out
}

#[test]
fn write_show_check_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let pln = write_plan(dir.path(), "a.pln", SPEC);

    let shown = rs3()
        .args(["plan", "show", "--json"])
        .arg(&pln)
        .assert()
        .success();
    let v = json(&shown.get_output().stdout);
    assert_eq!(v["plan"]["map"], "Embassy");
    assert_eq!(v["plan"]["teams"][0]["waypoints"][2]["go_code"], "alpha");
    assert_eq!(v["summary"]["path_length"], 700.0);

    // The show output feeds straight back into write and gives the same bytes.
    let spec2 = dir.path().join("shown.json");
    std::fs::write(&spec2, &shown.get_output().stdout).unwrap();
    let pln2 = dir.path().join("b.pln");
    rs3()
        .args(["plan", "write", "--json"])
        .arg(&spec2)
        .arg(&pln2)
        .assert()
        .success();
    assert_eq!(std::fs::read(&pln).unwrap(), std::fs::read(&pln2).unwrap());

    let checked = rs3()
        .args(["plan", "check", "--json"])
        .arg(&pln)
        .assert()
        .success();
    let c = json(&checked.get_output().stdout);
    assert_eq!(c["ok"], true);
    assert_eq!(c["go_codes"]["alpha"], 1);
    assert_eq!(c["go_codes_used"], true);
}

#[test]
fn errors_are_json_with_a_code() {
    let dir = tempfile::tempdir().unwrap();
    let junk = dir.path().join("junk.pln");
    std::fs::write(&junk, [1, 2, 3]).unwrap();
    let out = rs3()
        .args(["plan", "show", "--json"])
        .arg(&junk)
        .assert()
        .failure();
    let v = json(&out.get_output().stdout);
    assert_eq!(v["ok"], false);
    assert!(v["error"]["code"].is_string());

    let bad = dir.path().join("bad.json");
    std::fs::write(&bad, r#"{"map":"M","game_type":"G","teams":[{"waypoints":[{"position":[0,0,0],"mode":"sprint"}]}]}"#).unwrap();
    let out = rs3()
        .args(["plan", "write", "--json"])
        .arg(&bad)
        .arg(dir.path().join("x.pln"))
        .assert()
        .failure();
    let v = json(&out.get_output().stdout);
    assert_eq!(v["error"]["code"], "bad_spec");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("teams[0].waypoints[0].mode")
    );
}

#[test]
fn write_refuses_overwrite_and_invalid_plans() {
    let dir = tempfile::tempdir().unwrap();
    let pln = write_plan(dir.path(), "a.pln", SPEC);
    let spec = dir.path().join("spec.json");
    rs3()
        .args(["plan", "write", "--json"])
        .arg(&spec)
        .arg(&pln)
        .assert()
        .failure();
    rs3()
        .args(["plan", "write", "--overwrite", "--json"])
        .arg(&spec)
        .arg(&pln)
        .assert()
        .success();

    // 5 operatives in one team is a check error: not written without --force.
    let ops = [r#"{"armor":"A","weapons":["W"]}"#; 5].join(",");
    std::fs::write(
        &spec,
        format!(r#"{{"map":"M","game_type":"G","teams":[{{"operatives":[{ops}]}}]}}"#),
    )
    .unwrap();
    let out = dir.path().join("five.pln");
    let r = rs3()
        .args(["plan", "write", "--json"])
        .arg(&spec)
        .arg(&out)
        .assert()
        .failure();
    assert_eq!(
        json(&r.get_output().stdout)["error"]["code"],
        "check_failed"
    );
    assert!(!out.exists());
    rs3()
        .args(["plan", "write", "--force", "--json"])
        .arg(&spec)
        .arg(&out)
        .assert()
        .success();
    assert!(out.exists());
}

#[test]
fn list_filters_and_ranks() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("game/Save/Plan");
    write_plan(&root, "Embassy/Terrorist Hunt/with_go.pln", SPEC);
    let no_go = SPEC.replace(r#", "go_code": "alpha""#, "");
    write_plan(&root, "Embassy/Terrorist Hunt/clean.pln", &no_go);
    write_plan(&root, "Embassy/Mission/other.pln", &no_go);

    let run = |extra: &[&str]| {
        let mut c = rs3();
        c.args(["plan", "list", "--json", "--game"])
            .arg(dir.path().join("game"))
            .arg("--pack")
            .arg(dir.path().join("none"));
        c.args(extra);
        json(&c.assert().success().get_output().stdout)
    };
    assert_eq!(run(&[])["count"], 3);
    let th = run(&["--mode", "terrorist hunt", "--no-go-codes"]);
    assert_eq!(th["count"], 1);
    assert!(
        th["plans"][0]["path"]
            .as_str()
            .unwrap()
            .ends_with("clean.pln")
    );
    assert_eq!(th["plans"][0]["teams"], 2);
    assert_eq!(th["plans"][0]["waypoints"], 5);
    assert_eq!(
        run(&["--map", "embassy", "--sort", "length", "--limit", "1"])["count"],
        1
    );
    assert_eq!(run(&["--map", "nowhere"])["count"], 0);
}

#[test]
fn convert_changes_only_the_header() {
    let dir = tempfile::tempdir().unwrap();
    let src = write_plan(
        dir.path(),
        "m.pln",
        &SPEC.replace("Terrorist Hunt", "Mission"),
    );
    let out = dir.path().join("th.pln");
    let r = rs3()
        .args(["plan", "convert", "--mode", "Terrorist Hunt"])
        .arg(&src)
        .arg(&out)
        .assert()
        .success();
    let v = json(&r.get_output().stdout);
    assert_eq!(v["from"]["game_type"], "Mission");
    assert_eq!(v["to"]["game_type"], "Terrorist Hunt");
    let (a, b) = (std::fs::read(&src).unwrap(), std::fs::read(&out).unwrap());
    // header: i32 version, "Embassy" (1+8 bytes), then the mode string; the rest is identical.
    let head = 4 + 1 + "Embassy".len() + 1;
    let mode_len = |bytes: &[u8]| 1 + bytes[head] as usize;
    assert_eq!(a[..head], b[..head]);
    assert_eq!(a[head + mode_len(&a)..], b[head + mode_len(&b)..]);
    assert_eq!(&b[head + 1..head + mode_len(&b) - 1], b"Terrorist Hunt");
    // Refuses to overwrite; --map renames too.
    rs3()
        .args(["plan", "convert", "--mode", "Lone Wolf"])
        .arg(&src)
        .arg(&out)
        .assert()
        .failure();
    rs3()
        .args([
            "plan",
            "convert",
            "--mode",
            "Lone Wolf",
            "--map",
            "Garage",
            "--overwrite",
        ])
        .arg(&src)
        .arg(&out)
        .assert()
        .success();
    let shown = rs3()
        .args(["plan", "show", "--json"])
        .arg(&out)
        .assert()
        .success();
    let v = json(&shown.get_output().stdout);
    assert_eq!(v["plan"]["map"], "Garage");
    assert_eq!(v["plan"]["game_type"], "Lone Wolf");
}
