//! The examples of the spec, the cases that broke earlier rules, and random histories.

use std::collections::{BTreeMap, BTreeSet};

use super::super::ini::{binds, decoded, encoded, with_binds};
use super::super::note::{Note, Write, writes};
use super::*;

const TEAM: &str = "SmartTeamRose";
const GUN: &str = "SmartGunRose";
const GEAR: &str = "SmartGearRose";
const GO: &str = "SmartGoRose";
const POINT: &str = "SmartPointAim";
const REGROUP: &str = "RegroupOnMe";
const RADIO: &str = functions::RADIO_SILENCE;

fn name(s: &str) -> Name {
    s.into()
}

/// A profile's two files.
#[derive(Clone, Debug, PartialEq)]
struct Disk {
    ini: Vec<u8>,
    note: Option<Note>,
}

/// What the player chose, and what the profile has.
#[derive(Clone)]
struct World {
    own: Words,
    all: Words,
    has: BTreeMap<&'static str, Has>,
    window: Vec<Key>,
}

/// A start; with `cut`, only that many of its writes are done.
fn start(d: &Disk, w: &World, cut: Option<usize>) -> (Disk, Planned) {
    let (text, utf16) = decoded(&d.ini);
    let state = d.note.as_ref().and_then(|n| n.state(&d.ini));
    let has = |f: &Function| w.has.get(f.action).copied().unwrap_or(Has::No);
    let given =
        Given { binds: &binds(&text), state, own: &w.own, all: &w.all, has: &has, window: &w.window };
    let p = plan(&given);
    let ini = encoded(&with_binds(&text, &p.binds), utf16);
    let mut d = d.clone();
    for write in writes(&d.ini, d.note.as_ref(), ini, p.state.clone()).into_iter().take(cut.unwrap_or(9)) {
        match write {
            Write::Note(n) => d.note = Some(Note::read(&n.bytes()).unwrap()),
            Write::Ini(b) => d.ini = b,
        }
    }
    (d, p)
}

/// A profile that somebody plays with.
struct Play {
    disk: Disk,
    world: World,
    n: u64,
}

impl Play {
    /// With all ten functions, unless a test takes some away.
    fn new(input: &str) -> Self {
        let has = functions::of(Section::Input).map(|f| (f.action, Has::Yes)).collect();
        let window = vec![Key::F10, Key::F11, Key::F12];
        Self {
            disk: Disk { ini: format!("[Engine.Input]\r\n{}\r\n", input.replace(' ', "\r\n")).into_bytes(), note: None },
            world: World { own: Words::new(), all: Words::new(), has, window },
            n: 0,
        }
    }

    fn now(&self) -> Binds {
        binds(&decoded(&self.disk.ini).0)
    }

    /// What `key` does in the file.
    fn on(&self, key: &str) -> String {
        self.now().get(&name(key)).map_or(String::new(), |a| a.as_str().into())
    }

    /// A start, a second one that must change nothing, and the row of `f`.
    fn start(&mut self) -> Planned {
        let (d, p) = start(&self.disk, &self.world, None);
        assert_eq!(start(&d, &self.world, None).0, d, "a second start writes nothing");
        self.disk = d;
        p
    }

    /// The function's key after a start.
    fn key(&mut self, f: &str) -> Option<String> {
        self.row(f).key.map(|k| k.as_str().into())
    }

    fn row(&mut self, f: &str) -> Row {
        self.start().rows.into_iter().find(|r| r.function.action == f).unwrap()
    }

    /// The game's own Options.
    fn in_game(&mut self, action: &str, key: &str) {
        let mut b = self.now();
        for k in b.keys_of(&name(action)).into_iter().cloned().collect::<Vec<_>>() {
            b.set(k, None);
        }
        b.set(name(key), Some(name(action)));
        self.disk.ini = with_binds(&decoded(&self.disk.ini).0, &b).into_bytes();
    }

    fn word(&mut self, want: Want) -> Word {
        let seen = self.disk.note.as_ref().and_then(|n| n.state(&self.disk.ini)).map_or(0, |s| s.seen);
        self.n = self.n.max(seen) + 2;
        Word { want, n: self.n }
    }

    /// The launcher, for this profile, with a yes to `over`.
    fn own(&mut self, f: &'static str, key: &str, over: &[&str]) {
        let w = self.word(to(key, over));
        self.world.own.insert(f, w);
    }

    fn all(&mut self, f: &'static str, key: &str, over: &[&str]) {
        let w = self.word(to(key, over));
        self.world.all.insert(f, w);
    }
}

fn to(key: &str, over: &[&str]) -> Want {
    Want::Key { key: Input::from_ini_name(key).unwrap(), over: over.iter().map(|o| o.to_string()).collect() }
}

fn some(s: &str) -> Option<String> {
    Some(s.into())
}

// ---- The examples of the spec, section 9

#[test]
fn a_profile_with_no_choices_gets_the_standard_keys() {
    let mut p = Play::new("R=Reload");
    let rows = p.start().rows;
    for r in rows {
        assert_eq!(r.key, Some(Input::Key(r.function.standard[0]).into()), "{}", r.function.action);
        assert_eq!((r.from, r.wanted, r.under), (Some(From::Standard), None, None));
    }
    assert_eq!(p.on("R"), "Reload");
}

#[test]
fn what_stood_there_comes_back_unless_the_player_gave_it_a_new_key() {
    let mut p = Play::new("R=ToggleTeamHold H=");
    p.own(GUN, "R", &["ToggleTeamHold"]);
    assert_eq!(p.row(GUN).under, Some(name("ToggleTeamHold")));
    let mut other = Play { disk: p.disk.clone(), world: p.world.clone(), n: p.n };
    p.own(GUN, "T", &[]);
    assert_eq!((p.key(GUN), p.on("R")), (some("T"), "ToggleTeamHold".into()));
    // The same, but in between the player gave Team Hold the key H.
    other.in_game("ToggleTeamHold", "H");
    other.start();
    other.own(GUN, "T", &[]);
    assert_eq!((other.key(GUN), other.on("R"), other.on("H")), (some("T"), String::new(), "ToggleTeamHold".into()));
}

#[test]
fn a_use_on_two_keys_comes_back_on_both() {
    let mut p = Play::new("R=ToggleTeamHold H=ToggleTeamHold");
    p.own(GUN, "R", &["ToggleTeamHold"]);
    assert_eq!(p.key(GUN), some("R"));
    p.own(GUN, "T", &[]);
    p.start();
    assert_eq!((p.on("R"), p.on("H")), ("ToggleTeamHold".into(), "ToggleTeamHold".into()));
}

#[test]
fn a_key_that_the_player_takes_back_in_the_game_stays_taken() {
    let mut p = Play::new("R=ToggleTeamHold");
    p.own(GUN, "R", &["ToggleTeamHold"]);
    p.start();
    p.in_game("ToggleTeamHold", "R");
    let r = p.row(GUN);
    assert_eq!(r.key, Some(name("GreyStar")));
    let by = By::Use(name("ToggleTeamHold"));
    assert_eq!(r.wanted, Some(Wanted { key: name("R"), from: From::Own, by, set_in_game: true }));
    assert_eq!(p.on("R"), "ToggleTeamHold");
    // Chosen again, with the same key: a new word.
    p.own(GUN, "R", &["ToggleTeamHold"]);
    assert_eq!(p.key(GUN), some("R"));
}

#[test]
fn a_function_of_ours_that_is_moved_in_the_game_is_the_profiles_own_choice() {
    let mut p = Play::new("R=ToggleTeamHold");
    p.own(GUN, "R", &["ToggleTeamHold"]);
    p.start();
    // The team menu onto the key of the weapon menu, which stands on Team Hold.
    p.in_game(TEAM, "R");
    let t = p.row(TEAM);
    assert_eq!((t.key, t.from, t.under), (Some(name("R")), Some(From::Game), Some(name("ToggleTeamHold"))));
    let g = p.row(GUN);
    assert_eq!(g.key, Some(name("GreyStar")));
    assert_eq!(g.wanted.unwrap().by, By::Function(functions::of_action(TEAM).unwrap()));
}

#[test]
fn the_newer_of_two_choices_for_one_key_gets_it() {
    let mut p = Play::new("R=");
    p.own(GUN, "R", &[]);
    p.own(TEAM, "R", &[]);
    assert_eq!((p.key(TEAM), p.key(GUN)), (some("R"), some("GreyStar")));
    p.own(GUN, "R", &[]);
    assert_eq!((p.key(TEAM), p.key(GUN)), (some("SingleQuote"), some("R")));
}

#[test]
fn a_choice_for_the_profile_goes_before_a_newer_one_for_all() {
    let mut p = Play::new("R=");
    p.own(GUN, "R", &[]);
    p.all(GUN, "T", &[]);
    p.all(TEAM, "R", &[]);
    assert_eq!((p.key(GUN), p.key(TEAM)), (some("R"), some("SingleQuote")));
    let w = p.word(Want::AsForAll);
    p.world.own.insert(GUN, w);
    assert_eq!((p.key(GUN), p.key(TEAM)), (some("T"), some("R")));
}

#[test]
fn no_key_ends_the_wishes() {
    let mut p = Play::new("R=");
    let w = p.word(Want::NoKey);
    p.world.all.insert(GUN, w);
    let r = p.row(GUN);
    assert_eq!((r.key, r.off, r.wanted), (None, true, None));
    p.own(GUN, "R", &[]);
    assert_eq!((p.key(GUN), p.row(GUN).off), (some("R"), false));
    let w = p.word(Want::NoKey);
    p.world.own.insert(GUN, w);
    assert_eq!((p.key(GUN), p.on("R")), (None, String::new()));
}

#[test]
fn the_gear_menu_leaves_the_packs_key_alone() {
    let mut p = Play::new("NumPad0=fov");
    let r = p.row(GEAR);
    assert_eq!(r.key, Some(name("GreyPlus")));
    let by = By::Use(name("fov"));
    assert_eq!(r.wanted, Some(Wanted { key: name("NumPad0"), from: From::Standard, by, set_in_game: false }));
    p.in_game("MapZoomIn", "GreyPlus");
    assert_eq!(p.key(GEAR), None, "both are taken, and nothing stays where it was");
}

#[test]
fn a_reset_in_the_game_gives_our_functions_only_empty_keys() {
    let first = "R=ToggleTeamHold F5=Talk";
    let mut p = Play::new(first);
    p.own(GUN, "R", &["ToggleTeamHold"]);
    p.start();
    p.disk.ini = Play::new(first).disk.ini;
    assert_eq!((p.key(GUN), p.on("R"), p.on("F5")), (some("GreyStar"), "ToggleTeamHold".into(), "Talk".into()));
}

/// "Restore to default" in the game's Options.
fn restore_in_game(p: &mut Play, first: &str) {
    p.disk.ini = Play::new(first).disk.ini;
}

#[test]
fn a_reset_in_the_game_ends_every_yes_that_was_given_before() {
    let first = "R=ToggleTeamHold H=Talk";
    let hold = || "ToggleTeamHold".to_string();
    // For all profiles and for this one: only the second of them had the key.
    let mut p = Play::new(first);
    p.all(REGROUP, "R", &["ToggleTeamHold"]);
    p.own(REGROUP, "R", &["ToggleTeamHold"]);
    assert_eq!(p.key(REGROUP), some("R"));
    restore_in_game(&mut p, first);
    assert_eq!((p.key(REGROUP), p.on("R")), (some("0"), hold()));
    // Pressed again in the launcher, it is a new yes.
    p.all(REGROUP, "R", &["ToggleTeamHold"]);
    let w = p.word(Want::AsForAll);
    p.world.own.insert(REGROUP, w);
    assert_eq!((p.key(REGROUP), p.on("R")), (some("R"), REGROUP.into()));

    // The choice waited behind a key from the game when the reset came.
    let mut p = Play::new(first);
    p.all(REGROUP, "R", &["ToggleTeamHold"]);
    p.start();
    p.in_game(REGROUP, "H");
    assert_eq!((p.key(REGROUP), p.on("R")), (some("H"), hold()));
    restore_in_game(&mut p, first);
    assert_eq!((p.key(REGROUP), p.on("R"), p.on("H")), (some("0"), hold(), "Talk".into()));
    let w = p.word(Want::AsForAll);
    p.world.own.insert(REGROUP, w);
    assert_eq!((p.key(REGROUP), p.on("R")), (some("0"), hold()));
}

#[test]
fn a_reset_in_the_game_leaves_a_choice_that_takes_nothing() {
    let first = "R=ToggleTeamHold T=";
    let mut p = Play::new(first);
    p.own(GUN, "T", &[]);
    p.start();
    restore_in_game(&mut p, first);
    assert_eq!((p.key(GUN), p.on("R")), (some("T"), "ToggleTeamHold".into()));
    // A yes from after the reset counts, also when no start was in between.
    restore_in_game(&mut p, first);
    p.own(GUN, "R", &["ToggleTeamHold"]);
    assert_eq!(p.key(GUN), some("R"));
}

#[test]
fn a_packs_own_radio_silence_does_not_hide_a_reset() {
    let first = "R=ToggleTeamHold K=ToggleRadioSilence";
    let mut p = Play::new(first);
    p.all(GUN, "R", &["ToggleTeamHold"]);
    p.own(GUN, "R", &["ToggleTeamHold"]);
    p.start();
    restore_in_game(&mut p, first);
    assert_eq!((p.key(GUN), p.on("R"), p.on("K")), (some("GreyStar"), "ToggleTeamHold".into(), RADIO.into()));
}

/// With squad orders off a profile has one function of ours, or two. To give its key away is no reset.
#[test]
fn the_only_key_given_away_in_the_game_ends_no_yes_of_another_function() {
    let mut p = Play::new("R=ToggleTeamHold");
    p.own(GUN, "R", &["ToggleTeamHold"]);
    p.start();
    for f in functions::of(Section::Input).filter(|f| f.action != REGROUP) {
        p.world.has.insert(f.action, Has::No);
    }
    assert_eq!((p.key(REGROUP), p.on("R")), (some("0"), "ToggleTeamHold".into()));
    p.in_game("Talk", "0");
    assert_eq!((p.key(REGROUP), p.on("0")), (None, "Talk".into()));
    p.world.has.insert(GUN, Has::Yes);
    assert_eq!(p.key(GUN), some("R"));
}

#[test]
fn a_key_given_away_in_the_game_ends_only_the_yes_for_that_key() {
    let mut p = Play::new("R=ToggleTeamHold H=Talk");
    p.all(GUN, "R", &["ToggleTeamHold"]);
    p.own(GUN, "H", &["Talk"]);
    assert_eq!(p.key(GUN), some("H"));
    p.in_game("Talk", "H");
    assert_eq!((p.key(GUN), p.on("H"), p.on("R")), (some("R"), "Talk".into(), GUN.into()));
}

#[test]
fn a_function_that_the_profile_no_longer_has_gives_its_key_back() {
    let mut p = Play::new("R=ToggleTeamHold");
    p.own(GUN, "R", &["ToggleTeamHold"]);
    p.start();
    p.world.has.insert(GUN, Has::No);
    let r = p.row(GUN);
    assert_eq!((r.exists, r.key, p.on("R")), (false, None, "ToggleTeamHold".into()));
    p.world.has.insert(GUN, Has::Yes);
    assert_eq!(p.key(GUN), some("R"));
}

#[test]
fn a_window_key_is_never_given() {
    let mut p = Play::new("R=");
    p.world.window = vec![Key::F6];
    let r = p.row(GO);
    assert_eq!((r.key, r.wanted.unwrap().by), (None, By::Window));
    // Put there in the game, where the window takes it: that is no choice.
    p.in_game(GO, "F6");
    assert_eq!((p.key(GO), p.on("F6")), (None, String::new()));
}

/// The window has the key for a while. The player's choice in the game waits for it.
#[test]
fn a_choice_whose_key_the_window_takes_comes_back() {
    let mut p = Play::new("R=");
    p.world.window = vec![Key::F9];
    p.start();
    p.in_game(POINT, "F11");
    assert_eq!(p.row(POINT).from, Some(From::Game));
    p.world.window = vec![Key::F11];
    assert_eq!((p.key(POINT), p.on("F11")), (some("GreySlash"), String::new()));
    p.world.window = vec![Key::F9];
    assert_eq!((p.key(POINT), p.row(POINT).from), (some("F11"), Some(From::Game)));
    // A later choice in the launcher is newer than that one.
    p.world.window = vec![Key::F11];
    p.start();
    p.own(POINT, "J", &[]);
    assert_eq!(p.key(POINT), some("J"));
    p.world.window = vec![Key::F9];
    assert_eq!(p.key(POINT), some("J"));
}

#[test]
fn the_first_start_after_an_older_version() {
    let mut p = Play::new("F7=SmartTeamRose F8=SmartGunRose F11=SmartPointAim NumPad0=SmartGearRose 0=RegroupOnMe");
    let of = |p: &mut Play, f| (p.key(f), p.row(f).from.unwrap());
    assert_eq!(of(&mut p, TEAM), (some("F7"), From::Game), "we cannot know who chose it");
    assert_eq!(of(&mut p, GUN), (some("F8"), From::Game));
    assert_eq!(of(&mut p, POINT), (some("GreySlash"), From::Standard));
    assert_eq!(of(&mut p, GEAR), (some("NumPad0"), From::Standard));
    // "Restore standard keys" for the profile.
    let w = p.word(Want::AsForAll);
    p.world.own.insert(TEAM, w);
    assert_eq!(of(&mut p, TEAM), (some("SingleQuote"), From::Standard));
}

#[test]
fn without_us_the_old_binds_are_there() {
    let mut p = Play::new("K=GoCodeAlpha 0=Talk");
    p.own(REGROUP, "K", &["GoCodeAlpha"]);
    let base = p.start().base;
    assert_eq!(p.on("K"), REGROUP);
    assert_eq!(base, binds("[Engine.Input]\nK=GoCodeAlpha\n0=Talk\n"));
}

// ---- The cases that broke earlier rules (the first two are above: Team Hold on two keys, and "taken back")

#[test]
fn the_packs_own_radio_silence_stays_with_our_layer_and_without_it() {
    for (with, without) in [(Has::Yes, Has::IfFound), (Has::IfFound, Has::Yes)] {
        let mut p = Play::new("K=ToggleRadioSilence");
        p.world.has.insert(RADIO, with);
        assert_eq!((p.key(RADIO), p.on("K")), (some("K"), RADIO.into()));
        p.world.has.insert(RADIO, without);
        assert_eq!((p.key(RADIO), p.on("K")), (some("K"), RADIO.into()));
    }
    let mut p = Play::new("K=");
    p.world.has.insert(RADIO, Has::IfFound);
    assert!(!p.row(RADIO).exists, "a pack that has it not");
}

#[test]
fn the_launcher_wins_over_an_older_change_in_the_game() {
    let mut p = Play::new("R=");
    p.own(TEAM, "T", &[]);
    p.start();
    p.in_game(TEAM, "G");
    p.own(TEAM, "K", &[]);
    assert_eq!((p.key(TEAM), p.on("G"), p.on("T")), (some("K"), String::new(), String::new()));
    p.in_game(TEAM, "G");
    assert_eq!(p.key(TEAM), some("G"), "and a newer change in the game over the launcher");
}

#[test]
fn a_key_from_the_game_that_is_given_away_does_not_wake_an_older_choice() {
    let mut p = Play::new("R= T=");
    p.own(GUN, "R", &[]);
    p.start();
    p.in_game(GUN, "T");
    p.start();
    p.in_game("Reload", "T");
    assert_eq!((p.key(GUN), p.on("T"), p.on("R")), (some("GreyStar"), "Reload".into(), String::new()));
}

#[test]
fn a_choice_that_lost_its_leave_does_not_get_it_back_through_another() {
    let mut p = Play::new("R=ToggleTeamHold H=Talk");
    p.all(GUN, "R", &["ToggleTeamHold"]);
    p.start();
    p.in_game("ToggleTeamHold", "R");
    p.start();
    p.own(GUN, "H", &["Talk"]);
    p.start();
    p.in_game("Talk", "H");
    p.start();
    assert_eq!((p.on("R"), p.on("H")), ("ToggleTeamHold".into(), "Talk".into()));
    let w = p.word(Want::AsForAll);
    p.world.own.insert(GUN, w);
    assert_eq!((p.key(GUN), p.on("R")), (some("GreyStar"), "ToggleTeamHold".into()));
}

#[test]
fn a_start_that_changes_only_the_note_writes_only_that() {
    let mut p = Play::new("R=");
    p.start();
    p.all(GUN, "GreyStar", &[]);
    let note = p.disk.note.clone();
    let ini = p.disk.ini.clone();
    let new = start(&p.disk, &p.world, None).1.state;
    let w = writes(&ini, note.as_ref(), ini.clone(), new.clone());
    assert!(matches!(&w[..], [Write::Note(n)] if n.state(b"any other file") == Some(&new)), "{w:?}");
    p.start();
    assert_eq!(p.disk.ini, ini);
}

#[test]
fn a_menu_that_comes_back_does_not_take_a_key_that_was_given_away() {
    let mut p = Play::new("R=ToggleTeamHold");
    p.own(GUN, "R", &["ToggleTeamHold"]);
    p.start();
    p.world.has.insert(GUN, Has::No);
    p.start();
    p.in_game("Reload", "R");
    p.start();
    p.world.has.insert(GUN, Has::Yes);
    assert_eq!((p.key(GUN), p.on("R")), (some("GreyStar"), "Reload".into()));
}

#[test]
fn a_second_standard_key_from_the_game_is_a_choice() {
    let mut p = Play::new("NumPad0= GreyPlus=SmartGearRose");
    assert_eq!((p.key(GEAR), p.on("NumPad0")), (some("GreyPlus"), String::new()));
}

#[test]
fn a_function_that_only_another_version_knows_does_not_lose_what_it_stands_on() {
    let mut p = Play::new("R=SmartNext");
    let state = r#"{"version":1,"cur":{"seen":4,"lines":{"R":{"function":"SmartNext","under":"Reload","n":4}}}}"#;
    p.disk.note = Some(Note::read(state.as_bytes()).unwrap());
    p.start();
    assert_eq!(p.on("R"), "Reload");
}

#[test]
fn a_note_of_a_newer_version_is_not_a_broken_one() {
    use super::super::note::Unusable;
    assert_eq!(Note::read(br#"{"version":2,"what":[]}"#), Err(Unusable::Newer));
    for bad in ["", "{}", "{\"version\":1}", "[1]", "{\"version\":1,\"cur\":{\"lines\":3}}"] {
        assert!(matches!(Note::read(bad.as_bytes()), Err(Unusable::Broken(_))), "{bad}");
    }
}

// ---- Random histories

/// SplitMix64.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.next() as usize % of.len()]
    }

    /// True in `p` of 100.
    fn often(&mut self, p: u64) -> bool {
        self.next() % 100 < p
    }
}

/// Four functions: one that the pack may have itself, and one with two standard keys.
const FN: [&str; 4] = [TEAM, GUN, GEAR, RADIO];
/// Their standard keys, three others, and last one of the window.
const KEYS: [&str; 9] = ["SingleQuote", "GreyStar", "NumPad0", "GreyPlus", "NumPad8", "R", "H", "T", "F10"];
const FREE: [&str; 8] = ["SingleQuote", "GreyStar", "NumPad0", "GreyPlus", "NumPad8", "R", "H", "T"];
const USES: [&str; 4] = ["Reload", "Talk", "fov", "ToggleTeamHold"];

/// What the player last wanted for a function.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Last {
    Key(&'static str),
    NoKey,
    AsForAll,
}

macro_rules! check {
    ($ok:expr, $($why:tt)+) => {
        if !$ok {
            return Err(format!($($why)+));
        }
    };
}

fn ini_of(b: &Binds) -> Vec<u8> {
    let line = |k: &&str| format!("{k}={}\n", b.get(&name(k)).map_or("", Name::as_str));
    format!("[Engine.Input]\n{}", KEYS.iter().map(line).collect::<String>()).into_bytes()
}

fn put(b: &mut Binds, action: &str, key: &str) {
    for k in KEYS {
        if b.get(&name(k)) == Some(&name(action)) {
            b.set(name(k), None);
        }
    }
    b.set(name(key), Some(name(action)));
}

/// One history of 16 steps; what must be true after each start is checked there.
fn history(seed: u64) -> Result<(), String> {
    let r = &mut Rng(seed.wrapping_mul(0x2545_f491_4f6c_dd1d));
    let first_of = |b: &Binds, f: &str| KEYS.into_iter().find(|k| b.get(&name(k)) == Some(&name(f)));
    let others = |b: &Binds| {
        let mut b = b.clone();
        for k in KEYS {
            if b.get(&name(k)).is_some_and(is_ours) {
                b.set(name(k), None);
            }
        }
        b
    };
    let mut first = Binds::default();
    for k in KEYS {
        if r.often(57) {
            first.set(name(k), Some(name(r.pick(&USES))));
        }
    }
    let mut layer: BTreeSet<&'static str> = if r.often(30) { [TEAM].into() } else { FN.into() };
    let mut now = first.clone();
    // The key on which the pack has Radio silence itself, until the player changes that.
    let mut pack = None;
    if r.often(30) {
        let k = r.pick(&FREE);
        pack = Some(k);
        first.set(name(k), Some(name(RADIO)));
        now = first.clone();
    } else if r.often(40) {
        put(&mut now, TEAM, r.pick(&KEYS)); // from an older version
    }
    let mut must = others(&now);
    let mut note: Option<Note> = None;
    let mut world = World { own: Words::new(), all: Words::new(), has: BTreeMap::new(), window: vec![Key::F10] };
    let mut expect: BTreeMap<&'static str, &'static str> = BTreeMap::new();
    let mut last: BTreeMap<&'static str, Last> = BTreeMap::new();
    let mut moved: BTreeSet<&'static str> = BTreeSet::new();
    for f in [TEAM, RADIO] {
        if let Some(k) = first_of(&now, f) {
            last.insert(f, Last::Key(k));
        }
    }
    let (mut n, mut saved) = (0, false);
    // After a reset in the game: its uses that keep their keys, the highest number from before it, and the
    // function that it is about, when only one of ours was there.
    let mut kept: Option<(Binds, u64, Option<Name>)> = None;
    let other_than_radio = |a: &Name| is_ours(a) && *a != name(RADIO);
    let had_ours = |s: &State| -> Vec<Name> {
        s.lines.values().map(|l| l.function.clone()).filter(other_than_radio).collect()
    };
    let give_up = |e: &mut BTreeMap<&'static str, &'static str>, f: Option<&str>, k: Option<&str>| {
        e.retain(|ef, ek| Some(*ef) != f && Some(*ek) != k);
    };
    for _ in 0..16 {
        const STEPS: [&str; 14] = [
            "use", "use", "ours", "ours", "reset", "own", "own", "all", "follow", "none", "layer", "start", "start",
            "start",
        ];
        let step = r.pick(&STEPS);
        if matches!(step, "use" | "ours" | "reset") && saved {
            continue; // nobody plays without a start
        }
        saved |= matches!(step, "own" | "all" | "follow" | "none" | "layer");
        let with_our_layer = |f| if layer.contains(f) { Has::Yes } else if f == RADIO { Has::IfFound } else { Has::No };
        world.has = FN.into_iter().map(|f| (f, with_our_layer(f))).collect();
        let disk = Disk { ini: ini_of(&now), note: note.clone() };
        let old = disk.note.as_ref().and_then(|n| n.state(&disk.ini)).cloned();
        n = 2 + old.as_ref().map_or(0, |s| s.seen).max(n);
        let (after, p) = start(&disk, &world, None);
        let key_of = |f: &str| {
            let k = p.rows.iter().find(|r| r.function.action == f)?.key.clone()?;
            KEYS.into_iter().find(|x| name(x) == k)
        };
        let base = |k: &str| p.base.get(&name(k)).map(|a| a.as_str().to_string());
        let exists = |f: &str| layer.contains(f) || (f == RADIO && p.state.found.contains(&name(f)));
        match step {
            "use" => {
                let (a, k) = (r.pick(&USES), r.pick(&KEYS));
                put(&mut now, a, k);
                put(&mut must, a, k);
                if let Some((b, ..)) = &mut kept {
                    put(b, a, k);
                    b.set(name(k), None);
                }
                give_up(&mut expect, None, Some(k));
                pack = pack.filter(|p| *p != k);
            }
            "ours" => {
                let can: Vec<_> =
                    FN.into_iter().filter(|f| layer.contains(f) || (*f == RADIO && pack.is_some())).collect();
                if can.is_empty() {
                    continue;
                }
                let (f, k) = (r.pick(&can), r.pick(&FREE));
                if now.get(&name(k)) == Some(&name(f)) {
                    continue;
                }
                if !now.get(&name(k)).is_some_and(is_ours) {
                    must.set(name(k), None);
                }
                pack = pack.filter(|p| *p != k && f != RADIO);
                // One of ours that is put back in the same session: the file does not show the reset.
                if !now.iter().any(|(_, a)| other_than_radio(a)) {
                    kept = None;
                }
                if let Some((b, ..)) = &mut kept {
                    b.set(name(k), None);
                }
                put(&mut now, f, k);
                give_up(&mut expect, Some(f), Some(k));
                expect.insert(f, k);
                moved.insert(f);
            }
            "reset" => {
                kept = old.as_ref().and_then(|s| {
                    let had = had_ours(s);
                    let only = had.first().filter(|_| had.len() == 1).cloned();
                    (!had.is_empty()).then(|| (others(&first), s.seen, only))
                });
                now = first.clone();
                must = others(&now);
                expect.clear();
                pack = None;
                if first_of(&now, RADIO).is_some() {
                    moved.insert(RADIO);
                }
            }
            "own" => {
                let (f, k) = (r.pick(&FN), r.pick(&FREE));
                let had = key_of(f);
                if !exists(f) || had == Some(k) {
                    continue;
                }
                let over = |k: &str| base(k).into_iter().collect::<Vec<_>>();
                let word = |k: Option<&str>| Word {
                    want: k.map_or(Want::NoKey, |k| Want::Key {
                        key: Input::from_ini_name(k).unwrap(),
                        over: over(k),
                    }),
                    n,
                };
                let other = FN.into_iter().find(|&x| x != f && key_of(x) == Some(k));
                world.own.insert(f, word(Some(k)));
                last.insert(f, Last::Key(k));
                moved.remove(f);
                give_up(&mut expect, Some(f), Some(k));
                if let Some(g) = other {
                    world.own.insert(g, word(had));
                    last.insert(g, had.map_or(Last::NoKey, Last::Key));
                    moved.remove(g);
                    give_up(&mut expect, Some(g), had);
                    if let Some(had) = had {
                        expect.insert(g, had);
                    }
                }
                expect.insert(f, k);
                if f == RADIO || other == Some(RADIO) || pack == Some(k) {
                    pack = None;
                }
            }
            "all" => {
                let (f, k) = (r.pick(&FN), r.pick(&FREE));
                let over = base(k).filter(|_| r.often(70)).into_iter().collect();
                let want = Want::Key { key: Input::from_ini_name(k).unwrap(), over };
                world.all.insert(f, Word { want, n });
                // Radio silence on its standard key counts as put there by an older version of ours.
                if pack == Some("NumPad8") && (f == RADIO || k == "NumPad8") {
                    pack = None;
                }
            }
            "none" | "follow" => {
                let f = r.pick(&FN);
                if !exists(f) {
                    continue;
                }
                let (want, l) =
                    if step == "none" { (Want::NoKey, Last::NoKey) } else { (Want::AsForAll, Last::AsForAll) };
                world.own.insert(f, Word { want, n });
                last.insert(f, l);
                moved.remove(f);
                give_up(&mut expect, Some(f), None);
                if f == RADIO {
                    pack = None;
                }
            }
            "layer" => layer = FN.into_iter().filter(|_| r.often(70)).collect(),
            _ => {
                if let Some(cut) = [None, Some(1), Some(2)][r.next() as usize % 3] {
                    let part = start(&disk, &world, Some(cut)).0;
                    check!(start(&part, &world, None).0 == after, "after a cut at {cut} it ends otherwise");
                }
                check!(start(&after, &world, None).0 == after, "a second start writes");
                let now_new = binds(&decoded(&after.ini).0);
                let state = after.note.as_ref().unwrap().state(&after.ini).unwrap();
                for k in KEYS.map(name) {
                    let (was, is) = (p.base.get(&k), now_new.get(&k));
                    check!(must.get(&k).is_none() || was == must.get(&k), "a bind on {k} is lost");
                    let noted = state.lines.get(&k).is_some_and(|l| l.under.as_ref() == was);
                    check!(is == was || noted, "{k} is neither in the file nor in the note");
                    check!(was.is_none() || is == was || is.is_some_and(is_ours), "{k} does something else");
                    if let Some((b, seen, only)) = &kept
                        && let (Some(a), Some(f)) = (b.get(&k), is.filter(|f| is_ours(f)))
                        && only.as_ref().is_none_or(|o| o == f)
                    {
                        let newer = state.lines.get(&k).and_then(|l| l.n).is_some_and(|n| n > *seen);
                        check!(newer, "{k} was given back to {a} by a reset, and an older yes took it again");
                    }
                }
                for f in FN {
                    check!(now_new.keys_of(&name(f)).len() < 2, "{f} is on two keys");
                }
                check!(!now_new.get(&name("F10")).is_some_and(is_ours), "ours is on the window's key");
                if let Some(k) = pack {
                    check!(now_new.get(&name(k)) == Some(&name(RADIO)), "the pack's own bind of {RADIO} is gone");
                }
                // A function that the player moved away and back to where we have it, or to where an older
                // version put it, says nothing: the files do not show it.
                moved.retain(|f| {
                    let Some(k) = first_of(&now, f) else { return false };
                    let ours = |s: &State| s.lines.get(&name(k)).is_some_and(|l| l.function == name(f));
                    let shows = !old.as_ref().map_or_else(|| functions::standard(f).ini_name() == k, ours);
                    if !shows {
                        expect.remove(f);
                    }
                    shows
                });
                // All of ours went from the file, one after the other: that counts as a reset. A choice from before
                // it stands on nothing of the game any more.
                if let Some(s) = &old
                    && !now.iter().any(|(_, a)| other_than_radio(a))
                {
                    let had = had_ours(s);
                    expect.retain(|f, k| {
                        let about = had.len() > 1 || had.contains(&name(f));
                        let older = world.own.get(f).is_none_or(|w| w.n <= s.seen);
                        !(about && older && p.base.get(&name(k)).is_some())
                    });
                }
                for (f, k) in &expect {
                    check!(!exists(f) || key_of(f) == Some(*k), "{f} does not get its newest key {k}");
                }
                for f in &moved {
                    if let Some(k) = first_of(&now, f) {
                        last.insert(f, Last::Key(k));
                    }
                }
                moved.clear();
                for f in FN.into_iter().filter(|f| exists(f)) {
                    let Some(k) = key_of(f) else { continue };
                    let last = last.get(f).copied().unwrap_or(Last::AsForAll);
                    let standard = functions::of_action(f).unwrap().standard;
                    let for_all = world.all.get(f).is_some_and(|w| matches!(&w.want, Want::Key { key, .. } if key.ini_name() == k));
                    check!(last != Last::NoKey, "{f} has the key {k}, and the player wants none");
                    check!(
                        last == Last::Key(k) || for_all || standard.iter().any(|s| s.ini_name() == k),
                        "{f} has {k}, an old choice; the last was {last:?}"
                    );
                }
                let nobody = World { own: Words::new(), all: Words::new(), has: BTreeMap::new(), window: vec![] };
                let off = binds(&decoded(&start(&after, &nobody, None).0.ini).0);
                for k in KEYS.map(name) {
                    check!(off.get(&k) == p.base.get(&k), "without our functions {k} is not what it was");
                }
                must = p.base.clone();
                now = now_new;
                note = after.note;
                saved = false;
            }
        }
    }
    Ok(())
}

/// `RS3_KEYS_HISTORIES` sets how many (5,000 without it).
#[test]
fn whatever_the_player_does_no_bind_is_lost_and_the_newest_choice_counts() {
    let all = std::env::var("RS3_KEYS_HISTORIES").ok().and_then(|n| n.parse().ok()).unwrap_or(5_000u64);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get() as u64).min(4);
    let bad: Vec<(u64, String)> = std::thread::scope(|s| {
        let run = |t| s.spawn(move || (t..all).step_by(threads as usize).find_map(|i| Some((i, history(i).err()?))));
        let runs: Vec<_> = (0..threads).map(run).collect();
        runs.into_iter().filter_map(|h| h.join().unwrap()).collect()
    });
    assert!(bad.is_empty(), "{bad:#?}");
}
