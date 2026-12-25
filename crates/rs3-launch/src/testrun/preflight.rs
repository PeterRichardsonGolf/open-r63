//! The TEST RUN preflight gate: before a tester plays a list, check that each card's setup can
//! show what the card asks them to look at.
//!
//! Two passes. [`preflight`] is static and runs on the list alone: a card whose scene is staged by
//! nothing, a key left held, a kept mission that is not the one before, a `shows` line with no
//! step that could produce it. [`scene_findings`] is the scene pass: after a headless run of one
//! test's setup it reads the game log and reports each `shows` line that never appeared and each
//! script warning that names one of the test's aids.
//! `rs3 testrun` refuses to play a list the static pass faults; `rs3 testrun preflight` and
//! `rs3 testrun preflight-log` run the passes by hand.

use super::list::{Step, Test, TestList};

/// Everything the static pass finds wrong, one message each; empty when the gate is open.
pub fn preflight(list: &TestList) -> Vec<String> {
    let mut out = Vec::new();
    for (i, t) in list.tests.iter().enumerate() {
        let at = format!("test '{}'", t.id);
        let stages = t.steps.iter().any(|s| !matches!(s, Step::Wait(_)));
        if !stages && !t.free_play {
            out.push(format!(
                "{at}: no step sets the scene up, so the card asks about something nothing shows (add steps, or free_play = true if the tester stages it)"
            ));
        }
        if !t.shows.is_empty() && !stages {
            out.push(format!("{at}: 'shows' lists log lines but no step could produce them"));
        }
        for (n, s) in t.steps.iter().enumerate() {
            if let Step::Key { vk, down: true } = s
                && !t.steps[n + 1..].iter().any(|o| matches!(o, Step::Key { vk: v, down: false } if v == vk))
            {
                out.push(format!("{at}: key {vk:#04x} is pressed and never released"));
            }
        }
        if t.keep_mission {
            match i.checked_sub(1).map(|p| &list.tests[p]) {
                None => out.push(format!("{at}: keep_mission on the first test: there is no mission to keep")),
                Some(prev) if !same_mission(prev, t) => {
                    out.push(format!("{at}: keep_mission, but the test before ('{}') starts a different mission", prev.id));
                }
                Some(_) => {}
            }
        }
    }
    out
}

fn same_mission(a: &Test, b: &Test) -> bool {
    let norm = |s: &Option<String>| s.as_deref().map(|p| p.replace('\\', "/").to_ascii_lowercase());
    a.map.eq_ignore_ascii_case(&b.map) && norm(&a.plan) == norm(&b.plan) && norm(&a.game) == norm(&b.game)
}

/// The scene pass over the game log of a headless run of `t`'s setup.
pub fn scene_findings(t: &Test, log: &str) -> Vec<String> {
    let mut out = Vec::new();
    for want in &t.shows {
        if !log.contains(want.as_str()) {
            out.push(format!("test '{}': the setup never logged '{want}'", t.id));
        }
    }
    for s in &t.steps {
        if let Step::Aid(a) = s
            && let Some(line) = log.lines().find(|l| l.starts_with("ScriptWarning") && l.contains(a.as_str()))
        {
            out.push(format!("test '{}': a script warning names aid {a}: {}", t.id, line.trim()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "id = \"x\"\nfeature = \"X\"\n";

    fn list(tests: &str) -> TestList {
        TestList::parse(&format!("{HEAD}{tests}")).unwrap_or_else(|e| panic!("{e}"))
    }

    const GOOD: &str = "[[test]]\nid = \"a\"\ntitle = \"A\"\ncheck = [\"See it\"]\nmap = \"Bank\"\nsteps = [\"wait 2\", \"aid CmdSetup_EX\"]\n";

    #[test]
    fn a_staged_card_passes() {
        assert_eq!(preflight(&list(GOOD)), Vec::<String>::new());
    }

    #[test]
    fn a_card_whose_setup_cannot_show_its_check_fails_the_gate() {
        // The check asks about the door falling, but the scene is only a wait: nothing stages it.
        let l = list("[[test]]\nid = \"door\"\ntitle = \"Door\"\ncheck = [\"The door falls\"]\nmap = \"Bank\"\nsteps = [\"wait 5\"]\n");
        let m = preflight(&l);
        assert_eq!(m.len(), 1, "{m:?}");
        assert!(m[0].contains("test 'door'") && m[0].contains("no step sets the scene up"), "{m:?}");
        // No steps at all is the same fault.
        let l = list("[[test]]\nid = \"door\"\ntitle = \"Door\"\ncheck = [\"The door falls\"]\nmap = \"Bank\"\n");
        assert_eq!(preflight(&l).len(), 1);
    }

    #[test]
    fn free_play_is_the_explicit_way_to_leave_the_scene_to_the_tester() {
        let l = list("[[test]]\nid = \"walk\"\ntitle = \"W\"\ncheck = [\"It feels right\"]\nmap = \"Bank\"\nfree_play = true\n");
        assert!(preflight(&l).is_empty());
    }

    #[test]
    fn shows_lines_need_a_step_that_could_produce_them() {
        let l = list("[[test]]\nid = \"a\"\ntitle = \"A\"\ncheck = [\"x\"]\nmap = \"Bank\"\nfree_play = true\nshows = [\"door ready\"]\nsteps = [\"wait 1\"]\n");
        let m = preflight(&l);
        assert!(m.iter().any(|s| s.contains("'shows' lists log lines")), "{m:?}");
    }

    #[test]
    fn a_key_left_down_fails_the_gate() {
        let l = list(&GOOD.replace("\"aid CmdSetup_EX\"", "\"key 0x78 down\", \"key 0x79 down\", \"key 0x79 up\""));
        let m = preflight(&l);
        assert_eq!(m.len(), 1, "{m:?}");
        assert!(m[0].contains("0x78") && m[0].contains("never released"), "{m:?}");
    }

    #[test]
    fn keep_mission_must_continue_the_mission_before() {
        let two = format!("{GOOD}[[test]]\nid = \"b\"\ntitle = \"B\"\ncheck = [\"y\"]\nmap = \"Bank\"\nkeep_mission = true\nsteps = [\"aid CmdOther_EX\"]\n");
        assert!(preflight(&list(&two)).is_empty());
        let other = two.replace("map = \"Bank\"\nkeep_mission", "map = \"Embassy\"\nkeep_mission");
        assert!(preflight(&list(&other)).iter().any(|s| s.contains("different mission")));
        let first = list(&GOOD.replace("map = \"Bank\"", "map = \"Bank\"\nkeep_mission = true"));
        assert!(preflight(&first).iter().any(|s| s.contains("first test")));
    }

    #[test]
    fn the_scene_pass_reports_missing_log_lines_and_aid_warnings() {
        let l = list(&GOOD.replace("steps =", "shows = [\"door ready\", \"charge placed\"]\nsteps ="));
        let t = &l.tests[0];
        let log = "ScriptLog: door ready\nScriptWarning: Foo (Function X.CmdSetup_EX:0012) Accessed None\n";
        let m = scene_findings(t, log);
        assert_eq!(m.len(), 2, "{m:?}");
        assert!(m.iter().any(|s| s.contains("never logged 'charge placed'")));
        assert!(m.iter().any(|s| s.contains("script warning names aid CmdSetup_EX")));
        assert!(scene_findings(t, "door ready\ncharge placed\n").is_empty());
    }

    #[test]
    fn the_committed_lists_open_the_gate() {
        // They are in the test program, which also runs on machines without the repository.
        macro_rules! lists {
            ($($name:literal),*) => {
                [$(($name, include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../test-runs/", $name)))),*]
            };
        }
        let lists = lists!["breach-slice-a.toml", "breaching-fix5.toml", "breaching.toml", "fast-v1.toml"];
        for (name, text) in lists {
            assert_eq!(preflight(&TestList::parse(text).unwrap()), Vec::<String>::new(), "{name}");
        }
        // Where the repository is, none may be missing above.
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-runs");
        if let Ok(dir) = std::fs::read_dir(dir) {
            let names = dir.map(|e| e.unwrap().file_name().into_string().unwrap());
            let mut committed: Vec<String> = names.filter(|n| n.ends_with(".toml")).collect();
            committed.sort();
            assert_eq!(committed, lists.map(|(name, _)| name), "add the new list above");
        }
    }
}
