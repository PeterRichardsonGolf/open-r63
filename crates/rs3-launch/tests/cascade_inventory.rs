//! The command cascade's coverage matrix: every vanilla, mod and SmartTarget team command in
//! `fixtures/command_inventory.md` has a home in
//! `fixtures/command_cascade_inventory.tsv`: an LB cascade path, an RB TEAM page path, a key, or n/a with
//! the reason. Each non-n/a home names the behaviour test that proves it. No game needed.
//!
//! Fixture columns (tab-separated): `id home where path label source test`.
//! - `home`: `LB`, `RB`, `KEY` or `NA`.
//! - `where`: LB = a self-test sample name (`closed-door`, `floor`, ...), RB = `team`, KEY = the key or
//!   input, NA = `-`.
//! - `path`: the cascade path ("5.2") for LB and RB, `-` otherwise; `label`: the builder's label there
//!   (LB/RB), what the key does (KEY), or why (NA).
//! - `source`: `inventory` when the home is the kind the inventory's Mapping cell names, else
//!   `spec:<section>` for the section or ruling that moved it.
//! - `test`: `<file>::<fn>` of a behaviour test (`-` for NA). A file under `crates/rs3-launch/tests`, or
//!   `rs3-pad/...` / `rs3-launch/src/...` under `crates/`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

fn crates() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn inventory_doc() -> String {
    std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/command_inventory.md")).expect("the inventory doc")
}

pub struct Row {
    pub id: String,
    pub home: String,
    pub place: String,
    pub path: String,
    pub label: String,
    pub source: String,
    pub test: String,
}

fn fixture() -> Vec<Row> {
    let text = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/command_cascade_inventory.tsv"))
        .expect("the fixture");
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("id\thome\twhere\tpath\tlabel\tsource\ttest"), "fixture header");
    lines
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            assert_eq!(c.len(), 7, "seven columns: {l:?}");
            Row {
                id: c[0].into(),
                home: c[1].into(),
                place: c[2].into(),
                path: c[3].into(),
                label: c[4].into(),
                source: c[5].into(),
                test: c[6].into(),
            }
        })
        .collect()
}

fn is_id(s: &str) -> bool {
    let mut ch = s.chars();
    matches!(ch.next(), Some('V' | 'T' | 'E' | 'S' | 'P' | 'D' | 'W' | 'I' | 'X' | 'O'))
        && s.len() > 1
        && s[1..].chars().all(|c| c.is_ascii_digit())
}

/// The inventory's table rows with an ID in the first cell: id -> the row's last cell (its Mapping).
fn doc_rows() -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for l in inventory_doc().lines() {
        let l = l.trim();
        if !l.starts_with('|') {
            continue;
        }
        let cells: Vec<&str> = l.trim_matches('|').split('|').map(str::trim).collect();
        if cells.len() >= 3 && is_id(cells[0]) {
            assert!(out.insert(cells[0].to_string(), cells[cells.len() - 1].to_string()).is_none(), "{} twice in the doc", cells[0]);
        }
    }
    out
}

#[test]
fn every_inventory_id_is_in_the_fixture() {
    let doc: BTreeSet<String> = doc_rows().into_keys().collect();
    let fix: BTreeSet<String> = fixture().into_iter().map(|r| r.id).collect();
    let missing: Vec<_> = doc.difference(&fix).collect();
    let extra: Vec<_> = fix.difference(&doc).collect();
    assert!(missing.is_empty() && extra.is_empty(), "missing from the fixture {missing:?}, not in the doc {extra:?}");
    let count = |p: char| doc.iter().filter(|i| i.starts_with(p)).count();
    assert_eq!(count('V'), 40, "vanilla");
    assert_eq!(count('O'), 20, "ours");
    assert_eq!(doc.len() - 40 - 20, 38, "mods (the tables list 38)");
}

#[test]
fn every_fixture_row_names_a_home_and_a_source() {
    for r in fixture() {
        let at = format!("{} {} {} {}", r.id, r.home, r.place, r.path);
        assert!(matches!(r.home.as_str(), "LB" | "RB" | "KEY" | "NA"), "{at}: home");
        assert!(r.source == "inventory" || r.source.starts_with("spec:") && r.source.len() > 5, "{at}: source {}", r.source);
        assert!(!r.label.is_empty() && r.label != "-", "{at}: label");
        match r.home.as_str() {
            "LB" | "RB" => {
                assert!(!r.path.is_empty() && r.path.split('.').all(|d| d.len() == 1 && d.chars().all(|c| c.is_ascii_digit())), "{at}: path");
                if r.home == "RB" {
                    assert_eq!(r.place, "team", "{at}: an RB row's place is `team`");
                }
            }
            _ => assert_eq!(r.path, "-", "{at}: only LB and RB rows have a path"),
        }
        if r.home == "NA" {
            assert_eq!(r.test, "-", "{at}: an n/a row names no test");
        } else {
            let (file, func) = r.test.split_once("::").unwrap_or_else(|| panic!("{at}: test `{}` is not <file>::<fn>", r.test));
            assert!(file.ends_with(".rs") && !func.is_empty(), "{at}: test `{}`", r.test);
            assert!(r.place != "-" && !r.place.is_empty(), "{at}: where");
        }
    }
}

/// The kinds a Mapping cell names: `` `LB `` / `` `RB `` / `KEY` / `n/a`, and `GAP`.
fn kinds(cell: &str) -> Vec<&'static str> {
    let mut k = Vec::new();
    if cell.contains("`LB") {
        k.push("LB");
    }
    if cell.contains("`RB") {
        k.push("RB");
    }
    if cell.contains("KEY") {
        k.push("KEY");
    }
    if cell.contains("n/a") {
        k.push("NA");
    }
    if cell.contains("GAP") {
        k.push("GAP");
    }
    k
}

#[test]
fn the_fixture_agrees_with_the_inventorys_mapping_kinds() {
    let fix = fixture();
    let mut bad = Vec::new();
    for (id, cell) in doc_rows() {
        let mine: Vec<&Row> = fix.iter().filter(|r| r.id == id).collect();
        let moved = mine.iter().any(|r| r.source.starts_with("spec:"));
        for k in kinds(&cell) {
            let ok = if k == "GAP" { moved } else { moved || mine.iter().any(|r| r.home == k) };
            if !ok {
                bad.push(format!("{id}: the doc names {k} ({cell}) but the fixture has {:?}", mine.iter().map(|r| r.home.as_str()).collect::<Vec<_>>()));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Each non-n/a row's test exists: its file contains `fn <name>`.
#[test]
fn every_fixture_test_exists() {
    let mut bad = Vec::new();
    for r in fixture() {
        if r.home == "NA" {
            continue;
        }
        let (file, func) = r.test.split_once("::").unwrap();
        let path = if file.starts_with("rs3-pad/") || file.starts_with("rs3-launch/src/") {
            crates().join(file)
        } else {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join(file)
        };
        let src = std::fs::read_to_string(&path).unwrap_or_default();
        if !src.contains(&format!("fn {func}(")) {
            bad.push(format!("{} {}: {}", r.id, r.home, r.test));
        }
    }
    assert!(bad.is_empty(), "tests that do not exist yet:\n{}", bad.join("\n"));
}
