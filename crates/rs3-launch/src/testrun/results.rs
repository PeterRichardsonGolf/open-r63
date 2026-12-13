//! The results of a list: one append-only file of JSON lines in the player folder, one record per
//! verdict. Tools read it; the runner reads it to know which tests are still pending.
//!
//! A test is done when its last verdict (pass, fail or skip) at its current `rev` is a pass. A note is
//! not a verdict: it neither completes a test nor undoes a pass.

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::list::{Test, TestList};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Pass,
    Fail,
    Skip,
    Note,
}

/// One line of the results file. A reader must accept records with fields it does not know.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub list: String,
    pub test: String,
    pub rev: u32,
    pub verdict: Verdict,
    #[serde(default)]
    pub note: String,
    /// The folder of the mark taken at the verdict (fail and note).
    #[serde(default)]
    pub mark: Option<String>,
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub build: String,
    #[serde(default)]
    pub profile: String,
    #[serde(default)]
    pub time: String,
}

#[derive(Debug, Clone, Default)]
pub struct Results {
    records: Vec<Record>,
}

/// `<data>/test-runs/results/<list id>.jsonl`. An id is used as a file name: anything but letters,
/// digits, `-` and `_` becomes `_`.
pub fn results_path(data: &Path, list_id: &str) -> PathBuf {
    let name: String = list_id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    data.join("test-runs").join("results").join(format!("{name}.jsonl"))
}

impl Results {
    /// Reads a results file. A missing file is empty; a line that does not parse is skipped.
    pub fn load(path: &Path) -> Results {
        let Ok(bytes) = fs::read(path) else { return Results::default() };
        let text = String::from_utf8_lossy(&bytes);
        Results { records: text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect() }
    }

    /// Appends one record as one line and syncs it to disk before returning.
    pub fn append(&mut self, path: &Path, r: &Record) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut f = fs::OpenOptions::new().read(true).append(true).create(true).open(path)?;
        let mut line = String::new();
        // A run that died while writing leaves half a line: start a new one so this record is not lost with it.
        let len = f.metadata()?.len();
        if len > 0 {
            let mut last = [0u8; 1];
            f.seek(SeekFrom::Start(len - 1))?;
            f.read_exact(&mut last)?;
            if last[0] != b'\n' {
                line.push('\n');
            }
        }
        line.push_str(&serde_json::to_string(r).map_err(std::io::Error::other)?);
        line.push('\n');
        f.write_all(line.as_bytes())?;
        f.sync_all()?;
        self.records.push(r.clone());
        Ok(())
    }

    pub fn records(&self) -> &[Record] {
        &self.records
    }

    /// Whether `t` is done: its last verdict at its current `rev` is a pass.
    pub fn done(&self, t: &Test) -> bool {
        self.records
            .iter()
            .rev()
            .find(|r| r.test == t.id && r.rev == t.rev && r.verdict != Verdict::Note)
            .is_some_and(|r| r.verdict == Verdict::Pass)
    }

    /// The tests of `l` that are not done, in list order.
    pub fn pending<'a>(&self, l: &'a TestList) -> Vec<&'a Test> {
        l.tests.iter().filter(|t| !self.done(t)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> TestList {
        let one = |id: &str, rev: u32| format!("[[test]]\nid = \"{id}\"\nrev = {rev}\ntitle = \"T\"\ncheck = [\"C\"]\nmap = \"Bank\"\n");
        TestList::parse(&format!("id = \"doors\"\nfeature = \"Doors\"\n{}{}{}", one("a", 1), one("b", 2), one("c", 1))).unwrap()
    }

    fn rec(test: &str, rev: u32, verdict: Verdict) -> Record {
        Record {
            list: "doors".into(),
            test: test.into(),
            rev,
            verdict,
            note: String::new(),
            mark: None,
            session: None,
            build: "0.1.0 abc".into(),
            profile: "overhaul".into(),
            time: "2026-12-04T12:00:00".into(),
        }
    }

    fn of(records: Vec<Record>) -> Results {
        Results { records }
    }

    fn ids(v: Vec<&Test>) -> Vec<&str> {
        v.into_iter().map(|t| t.id.as_str()).collect()
    }

    #[test]
    fn a_missing_or_empty_file_leaves_every_test_pending() {
        let dir = tempfile::tempdir().unwrap();
        let l = list();
        assert_eq!(ids(Results::load(&dir.path().join("none.jsonl")).pending(&l)), ["a", "b", "c"]);
        let empty = dir.path().join("empty.jsonl");
        fs::write(&empty, "").unwrap();
        assert_eq!(ids(Results::load(&empty).pending(&l)), ["a", "b", "c"]);
    }

    #[test]
    fn only_a_pass_at_the_current_rev_makes_a_test_done() {
        let l = list();
        let (a, b) = (&l.tests[0], &l.tests[1]);
        assert!(of(vec![rec("a", 1, Verdict::Pass)]).done(a));
        assert!(!of(vec![rec("b", 1, Verdict::Pass)]).done(b), "a pass at an older rev");
        assert!(of(vec![rec("b", 1, Verdict::Pass), rec("b", 2, Verdict::Pass)]).done(b));
        for v in [Verdict::Fail, Verdict::Skip, Verdict::Note] {
            assert!(!of(vec![rec("a", 1, v)]).done(a), "{v:?}");
        }
    }

    #[test]
    fn the_last_verdict_for_a_rev_wins_and_a_note_is_no_verdict() {
        let l = list();
        let a = &l.tests[0];
        assert!(!of(vec![rec("a", 1, Verdict::Pass), rec("a", 1, Verdict::Fail)]).done(a));
        assert!(of(vec![rec("a", 1, Verdict::Fail), rec("a", 1, Verdict::Pass)]).done(a));
        assert!(!of(vec![rec("a", 1, Verdict::Pass), rec("a", 1, Verdict::Skip)]).done(a));
        assert!(of(vec![rec("a", 1, Verdict::Pass), rec("a", 1, Verdict::Note)]).done(a), "a note does not undo a pass");
        assert!(!of(vec![rec("a", 1, Verdict::Fail), rec("a", 1, Verdict::Note)]).done(a));
    }

    #[test]
    fn unknown_tests_garbage_and_unknown_fields_are_tolerated() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("doors.jsonl");
        let text = [
            "not json at all",
            "{\"list\":\"doors\",\"test\":\"gone\",\"rev\":1,\"verdict\":\"pass\"}",
            "{\"list\":\"doors\",\"test\":\"a\",\"rev\":1,\"verdict\":\"pass\",\"later_field\":{\"x\":1}}",
            "{\"list\":\"doors\",\"test\":\"c\",\"rev\":1,\"verdict\":\"maybe\"}",
            "",
            "{\"list\":\"doors\",\"test\":\"b\",\"rev\":2,\"verdict\":\"fail\",\"note\":\"n\"}",
        ]
        .join("\n");
        fs::write(&p, text).unwrap();
        let r = Results::load(&p);
        assert_eq!(r.records().len(), 3);
        assert_eq!(ids(r.pending(&list())), ["b", "c"]);
    }

    #[test]
    fn append_then_load_round_trips_a_hard_note() {
        let dir = tempfile::tempdir().unwrap();
        let p = results_path(dir.path(), "doors");
        assert!(p.ends_with("test-runs/results/doors.jsonl"));
        let mut r = Results::default();
        let mut hard = rec("a", 1, Verdict::Fail);
        hard.note = "the \"left\" leaf\nclips: porte à côté, 扉".into();
        hard.mark = Some("marks/0003".into());
        hard.session = Some("20261204-120000-1".into());
        r.append(&p, &hard).unwrap();
        r.append(&p, &rec("b", 2, Verdict::Pass)).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap().lines().count(), 2, "one line per record");
        let back = Results::load(&p);
        assert_eq!(back.records(), [hard, rec("b", 2, Verdict::Pass)]);
        assert_eq!(back.records(), r.records());
        assert_eq!(ids(back.pending(&list())), ["a", "c"]);
    }

    #[test]
    fn a_record_appended_after_a_half_written_line_is_not_lost() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("doors.jsonl");
        let mut r = Results::default();
        r.append(&p, &rec("a", 1, Verdict::Pass)).unwrap();
        // The run died while it wrote the next record.
        fs::OpenOptions::new().append(true).open(&p).unwrap().write_all(b"{\"list\":\"doors\",\"te").unwrap();
        let mut again = Results::load(&p);
        assert_eq!(ids(again.pending(&list())), ["b", "c"], "the verdicts given before the crash are kept");
        again.append(&p, &rec("b", 2, Verdict::Pass)).unwrap();
        assert_eq!(ids(Results::load(&p).pending(&list())), ["c"]);
    }

    #[test]
    fn a_list_id_cannot_leave_the_results_folder() {
        let p = results_path(Path::new("/data"), "../../etc/x y");
        assert_eq!(p, Path::new("/data/test-runs/results/______etc_x_y.jsonl"));
    }
}
