//! Test lists: one TOML file per feature, written with the feature and committed with the feature.
//!
//! ```toml
//! id = "door-fall"
//! feature = "Falling door"
//! profile = "overhaul"
//!
//! [[test]]
//! id = "front-door"
//! rev = 1
//! title = "Front door falls away from you"
//! check = ["The door lands flat inside the bank"]
//! map = "Bank"
//! plan = "Banking House/Mission/BNK_MISSION.pln"
//! steps = ["wait 2", "aid CmdFallSetup_EX"]
//! ```

use serde::Deserialize;

/// The most check lines a card shows.
pub const MAX_CHECKS: usize = 3;
/// The longest check line a card shows, in characters.
pub const MAX_CHECK_CHARS: usize = 60;

#[derive(Debug, Clone, PartialEq)]
pub struct TestList {
    pub id: String,
    pub feature: String,
    /// The launch profile the list is for; `--profile` on the command line overrides it.
    pub profile: Option<String>,
    pub tests: Vec<Test>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Test {
    pub id: String,
    /// Raised when the feature changed: a `pass` at an older `rev` no longer counts.
    pub rev: u32,
    pub title: String,
    pub check: Vec<String>,
    pub map: String,
    pub plan: Option<String>,
    pub game: Option<String>,
    pub observer: bool,
    /// Reuse the running mission when the test before has the same map, plan and game.
    pub keep_mission: bool,
    pub card: Corner,
    pub steps: Vec<Step>,
    /// The tester stages this scene: no setup steps is then not a preflight fault.
    pub free_play: bool,
    /// Game-log lines the scene's setup must have produced (the preflight's scene pass).
    pub shows: Vec<String>,
}

/// Where the card sits. A test moves it when it checks something under the default corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Corner {
    #[default]
    TopRight,
    TopLeft,
    BottomLeft,
    BottomRight,
}

/// One scene step, run after the mission is in play; each waits for the one before.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Seconds of game time.
    Wait(f32),
    /// A mod test aid by name.
    Aid(String),
    /// A console command.
    Console(String),
    Key { vk: u8, down: bool },
    Click { x: i32, y: i32 },
}

/// What a lint checks names against.
#[derive(Debug, Clone, Default)]
pub struct LintFacts {
    /// The game's maps (package names); `None` when no game folder is at hand (not checked).
    pub maps: Option<Vec<String>>,
    /// Plan files under the trees' `Save/Plan`; `None`: not checked.
    pub plans: Option<Vec<String>>,
    /// The launch profiles; `None` when the player folder has none (not checked).
    pub profiles: Option<Vec<String>>,
    /// The mod's command names; `None` when the mod source is not at hand (aid names are then not checked).
    pub aids: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawList {
    id: String,
    feature: String,
    profile: Option<String>,
    #[serde(default, rename = "test")]
    tests: Vec<RawTest>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTest {
    id: String,
    #[serde(default = "one")]
    rev: u32,
    title: String,
    #[serde(default)]
    check: Vec<String>,
    map: String,
    plan: Option<String>,
    game: Option<String>,
    #[serde(default)]
    observer: bool,
    #[serde(default)]
    keep_mission: bool,
    #[serde(default)]
    card: Corner,
    #[serde(default)]
    steps: Vec<String>,
    #[serde(default)]
    free_play: bool,
    #[serde(default)]
    shows: Vec<String>,
}

fn one() -> u32 {
    1
}

impl TestList {
    /// Parses a list file. A step that does not parse is an error naming its test and the step.
    pub fn parse(text: &str) -> Result<TestList, String> {
        let raw: RawList = toml::from_str(text).map_err(|e| e.to_string())?;
        let mut tests = Vec::with_capacity(raw.tests.len());
        for t in raw.tests {
            let mut steps = Vec::with_capacity(t.steps.len());
            for s in &t.steps {
                steps.push(parse_step(s).map_err(|why| format!("test '{}': step '{s}': {why}", t.id))?);
            }
            tests.push(Test {
                id: t.id,
                rev: t.rev,
                title: t.title,
                check: t.check,
                map: t.map,
                plan: t.plan,
                game: t.game,
                observer: t.observer,
                keep_mission: t.keep_mission,
                card: t.card,
                steps,
                free_play: t.free_play,
                shows: t.shows,
            });
        }
        Ok(TestList { id: raw.id, feature: raw.feature, profile: raw.profile, tests })
    }

    /// Everything wrong with the list, one message each; empty when it is clean.
    pub fn lint(&self, facts: &LintFacts) -> Vec<String> {
        let mut out = Vec::new();
        if self.id.trim().is_empty() {
            out.push("the list has no id".to_string());
        }
        if self.tests.is_empty() {
            out.push("the list has no tests".to_string());
        }
        if let (Some(p), Some(known)) = (&self.profile, &facts.profiles)
            && !has(known, p)
        {
            out.push(format!("unknown profile '{p}'"));
        }
        for (i, t) in self.tests.iter().enumerate() {
            let at = format!("test '{}'", t.id);
            if self.tests[..i].iter().any(|o| o.id == t.id) {
                out.push(format!("{at}: duplicate test id"));
            }
            if t.rev == 0 {
                out.push(format!("{at}: rev must be 1 or more"));
            }
            if t.check.is_empty() || t.check.len() > MAX_CHECKS {
                out.push(format!("{at}: {} check lines (1 to {MAX_CHECKS} allowed)", t.check.len()));
            }
            for c in &t.check {
                let n = c.chars().count();
                if n > MAX_CHECK_CHARS {
                    out.push(format!("{at}: check line of {n} characters (at most {MAX_CHECK_CHARS}): '{c}'"));
                }
            }
            if facts.maps.as_ref().is_some_and(|k| !has(k, &t.map)) {
                out.push(format!("{at}: unknown map '{}'", t.map));
            }
            if let (Some(p), Some(known)) = (&t.plan, &facts.plans)
                && !has(known, p)
            {
                out.push(format!("{at}: unknown plan '{p}'"));
            }
            if let Some(aids) = &facts.aids {
                for s in &t.steps {
                    if let Step::Aid(a) = s
                        && !has(aids, a)
                    {
                        out.push(format!("{at}: unknown aid '{a}'"));
                    }
                }
            }
        }
        out
    }
}

/// Names compare as the game compares them: case ignored, either slash.
fn has(known: &[String], name: &str) -> bool {
    let norm = |s: &str| s.replace('\\', "/").to_ascii_lowercase();
    let n = norm(name);
    known.iter().any(|k| norm(k) == n)
}

fn parse_step(s: &str) -> Result<Step, String> {
    let s = s.trim();
    let (kind, rest) = match s.split_once(char::is_whitespace) {
        Some((k, r)) => (k, r.trim()),
        None => (s, ""),
    };
    match kind {
        "wait" => {
            let secs: f32 = rest.parse().map_err(|_| format!("'{rest}' is not a number of seconds"))?;
            if !secs.is_finite() || secs < 0.0 {
                return Err(format!("'{rest}' is not a number of seconds"));
            }
            Ok(Step::Wait(secs))
        }
        "aid" => {
            if rest.is_empty() || rest.contains(char::is_whitespace) {
                return Err("an aid is one name".to_string());
            }
            Ok(Step::Aid(rest.to_string()))
        }
        "console" => {
            if rest.is_empty() {
                return Err("a console step needs its command".to_string());
            }
            Ok(Step::Console(rest.to_string()))
        }
        "key" => {
            let mut w = rest.split_whitespace();
            let (Some(vk), Some(dir), None) = (w.next(), w.next(), w.next()) else {
                return Err("a key step is 'key <vk> down|up'".to_string());
            };
            let vk = match vk.strip_prefix("0x").or_else(|| vk.strip_prefix("0X")) {
                Some(h) => u8::from_str_radix(h, 16),
                None => vk.parse(),
            }
            .map_err(|_| format!("'{vk}' is not a key code"))?;
            let down = match dir {
                "down" => true,
                "up" => false,
                _ => return Err(format!("'{dir}' is not down or up")),
            };
            Ok(Step::Key { vk, down })
        }
        "click" => {
            let mut w = rest.split_whitespace();
            let (Some(x), Some(y), None) = (w.next(), w.next(), w.next()) else {
                return Err("a click step is 'click <x> <y>'".to_string());
            };
            let x = x.parse().map_err(|_| format!("'{x}' is not a number"))?;
            let y = y.parse().map_err(|_| format!("'{y}' is not a number"))?;
            Ok(Step::Click { x, y })
        }
        _ => Err(format!("unknown step '{kind}'")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example list of the design document.
    const EXAMPLE: &str = r#"
id = "door-fall"
feature = "Falling door"
profile = "overhaul"

[[test]]
id = "front-door"
rev = 1
title = "Front door falls away from you"
check = ["The door lands flat inside the bank", "Nothing clips through the floor"]
map = "Bank"
plan = "Banking House/Mission/BNK_MISSION.pln"
steps = ["wait 2", "aid CmdFallSetup_EX", "wait 3", "aid CmdFallAnim_EX"]
"#;

    fn facts() -> LintFacts {
        LintFacts {
            maps: Some(vec!["Bank".into()]),
            plans: Some(vec!["Banking House/Mission/BNK_MISSION.pln".into()]),
            profiles: Some(vec!["overhaul".into(), "vanilla".into()]),
            aids: Some(vec!["CmdFallSetup_EX".into(), "CmdFallAnim_EX".into()]),
        }
    }

    #[test]
    fn the_example_list_parses() {
        let l = TestList::parse(EXAMPLE).unwrap();
        assert_eq!((l.id.as_str(), l.feature.as_str(), l.profile.as_deref()), ("door-fall", "Falling door", Some("overhaul")));
        assert_eq!(l.tests.len(), 1);
        let t = &l.tests[0];
        assert_eq!((t.id.as_str(), t.rev, t.map.as_str()), ("front-door", 1, "Bank"));
        assert_eq!(t.plan.as_deref(), Some("Banking House/Mission/BNK_MISSION.pln"));
        assert_eq!(t.check.len(), 2);
        assert_eq!(
            t.steps,
            vec![Step::Wait(2.0), Step::Aid("CmdFallSetup_EX".into()), Step::Wait(3.0), Step::Aid("CmdFallAnim_EX".into())]
        );
        assert_eq!((t.card, t.observer, t.keep_mission, t.game.as_deref()), (Corner::TopRight, false, false, None));
    }

    #[test]
    fn the_card_corner_and_the_other_steps_parse() {
        let text = EXAMPLE.replace(
            "steps = [",
            "card = \"bottom-left\"\nkeep_mission = true\nobserver = true\ngame = \"R6Game.R6MissionGame\"\nsteps = [\"console ghost\", \"key 0x78 down\", \"key 120 up\", \"click 320 240\", ",
        );
        let t = &TestList::parse(&text).unwrap().tests[0];
        assert_eq!(t.card, Corner::BottomLeft);
        assert!(t.keep_mission && t.observer);
        assert_eq!(t.game.as_deref(), Some("R6Game.R6MissionGame"));
        assert_eq!(
            t.steps[..4],
            [
                Step::Console("ghost".into()),
                Step::Key { vk: 0x78, down: true },
                Step::Key { vk: 0x78, down: false },
                Step::Click { x: 320, y: 240 }
            ]
        );
    }

    #[test]
    fn an_unknown_step_names_its_test_and_the_step() {
        let e = TestList::parse(&EXAMPLE.replace("wait 3", "jump 3")).unwrap_err();
        assert!(e.contains("front-door") && e.contains("jump 3"), "{e}");
    }

    #[test]
    fn a_misspelt_field_is_an_error() {
        assert!(TestList::parse(&EXAMPLE.replace("title =", "titel =")).is_err());
        assert!(TestList::parse(&EXAMPLE.replace("wait 2", "wait soon")).is_err());
        assert!(TestList::parse(&EXAMPLE.replace("wait 2", "key 0x78 sideways")).is_err());
    }

    #[test]
    fn a_clean_list_lints_clean() {
        assert_eq!(TestList::parse(EXAMPLE).unwrap().lint(&facts()), Vec::<String>::new());
    }

    /// The lint's messages for `text`, each of which must hold `needle` exactly once in total.
    fn one_message(text: &str, facts: &LintFacts, needle: &str) {
        let m = TestList::parse(text).unwrap().lint(facts);
        assert_eq!(m.iter().filter(|s| s.contains(needle)).count(), 1, "{needle}: {m:?}");
        assert_eq!(m.len(), 1, "{m:?}");
    }

    #[test]
    fn lint_reports_each_fault() {
        let f = facts();
        let second = "\n[[test]]\nid = \"front-door\"\ntitle = \"Again\"\ncheck = [\"One\"]\nmap = \"Bank\"\n";
        one_message(&format!("{EXAMPLE}{second}"), &f, "duplicate test id");
        one_message(&EXAMPLE.replace("check = [\"The door lands flat inside the bank\", \"Nothing clips through the floor\"]", "check = []"), &f, "0 check lines");
        one_message(&EXAMPLE.replace("check = [", "check = [\"One\", \"Two\", "), &f, "4 check lines");
        let long = "x".repeat(61);
        one_message(&EXAMPLE.replace("Nothing clips through the floor", &long), &f, "61 characters");
        let ok = "x".repeat(60);
        assert!(TestList::parse(&EXAMPLE.replace("Nothing clips through the floor", &ok)).unwrap().lint(&f).is_empty());
        one_message(&EXAMPLE.replace("rev = 1", "rev = 0"), &f, "rev must be");
        one_message(&EXAMPLE.replace("map = \"Bank\"", "map = \"Bnak\""), &f, "unknown map 'Bnak'");
        one_message(&EXAMPLE.replace("BNK_MISSION.pln", "BNK_NONE.pln"), &f, "unknown plan");
        one_message(&EXAMPLE.replace("profile = \"overhaul\"", "profile = \"overhual\""), &f, "unknown profile 'overhual'");
        one_message(&EXAMPLE.replace("aid CmdFallAnim_EX", "aid CmdFallAnmi_EX"), &f, "unknown aid 'CmdFallAnmi_EX'");
    }

    #[test]
    fn names_compare_as_the_game_does_and_aids_are_skipped_without_the_mod_source() {
        let mut f = facts();
        f.aids = None;
        let text = EXAMPLE.replace("map = \"Bank\"", "map = \"bank\"").replace("Banking House/Mission", "banking house\\\\mission").replace("aid CmdFallAnim_EX", "aid Whatever");
        assert_eq!(TestList::parse(&text).unwrap().lint(&f), Vec::<String>::new());
    }

    /// Without a game folder (maps, plans) or a player folder with profiles, those names are not checked.
    #[test]
    fn facts_that_are_not_at_hand_are_not_checked() {
        let f = LintFacts { maps: None, plans: None, profiles: None, aids: None };
        let text = EXAMPLE.replace("map = \"Bank\"", "map = \"Nowhere\"").replace("BNK_MISSION.pln", "NONE.pln").replace("profile = \"overhaul\"", "profile = \"other\"");
        assert_eq!(TestList::parse(&text).unwrap().lint(&f), Vec::<String>::new());
    }

    #[test]
    fn a_missing_rev_is_one_and_a_list_without_tests_is_reported() {
        let l = TestList::parse(&EXAMPLE.replace("rev = 1\n", "")).unwrap();
        assert_eq!(l.tests[0].rev, 1);
        let empty = TestList::parse("id = \"x\"\nfeature = \"X\"\n").unwrap();
        assert_eq!(empty.lint(&facts()), vec!["the list has no tests".to_string()]);
    }
}
