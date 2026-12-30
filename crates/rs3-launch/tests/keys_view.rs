//! What the launcher sees of the keys, on made-up folders, against what a start of the same profile does.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use rs3_launch::builtin_layers::{Around, play_layers_in};
use rs3_launch::keys::choices::{Change, Scope, Want, save};
use rs3_launch::keys::functions::{FUNCTIONS, Function};
use rs3_launch::keys::start::{Parts, Place, apply};
use rs3_launch::keys::view::{KeysView, all};
use rs3_launch::keys::{Keys, plan::Row};
use rs3_launch::modprofile::ModProfile;
use rs3_pad::Input;

struct Folders {
    dir: tempfile::TempDir,
    hidden: HashSet<String>,
}

fn f(action: &str) -> &'static Function {
    FUNCTIONS.iter().find(|f| f.action == action).unwrap()
}

fn key(name: &str) -> Input {
    Input::from_ini_name(name).unwrap()
}

impl Folders {
    /// Vanilla, a pack with Elite Counter-Terror and keys of its own, and a plain mod.
    fn new() -> Self {
        let me = Self { dir: tempfile::tempdir().unwrap(), hidden: HashSet::new() };
        me.put("game/System/Core.u", "");
        me.put("game/Save/Profiles/user.ini", "[Engine.Input]\r\nR=ToggleTeamHold\r\nF12=Shot\r\n0=\r\n");
        let ect = "[Engine.R6Mod]\r\nm_szKeyword=SupplyDrop\r\nm_DefaultRainbowAI=ECTPerformance.ECTOptimizedAI\r\n";
        me.put("data/mods/ce/Mods/SupplyDrop.mod", ect);
        let pack = "[Engine.Input]\r\nR=rmr\r\nNumPad0=fov\r\nK=ToggleRadioSilence\r\nF7=\r\n";
        me.put("data/mods/ce/Save/Profiles/user.ini", pack);
        me.put("data/mods/ce/System/R6ModernHandling.u", "");
        me.put("data/mods/plain/Mods/Plain.mod", "[Engine.R6Mod]\r\nm_szKeyword=Plain\r\n");
        for (name, keyword, layer) in [("overhaul", "SupplyDrop", "ce"), ("plain", "Plain", "plain")] {
            let p = ModProfile {
                name: name.into(),
                mod_keyword: keyword.into(),
                layers: vec![layer.into()],
                ..ModProfile::vanilla()
            };
            p.save(&me.data()).unwrap();
        }
        me
    }

    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    fn game(&self) -> PathBuf {
        self.dir.path().join("game")
    }

    fn put(&self, rel: &str, text: &str) {
        let file = self.dir.path().join(rel);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn view(&self, squad_orders: bool) -> KeysView {
        all(&self.data(), Some((&self.game(), &self.hidden)), squad_orders)
    }

    fn save(&self, scope: Scope, action: &str, want: Want) {
        save(&self.data(), &[Change { scope, function: f(action), want: Some(want) }]).unwrap();
    }

    /// As `rs3 play --profile`.
    fn start(&self, name: &str, squad_orders: bool) -> Vec<Row> {
        let (data, game) = (self.data(), self.game());
        let p = ModProfile::load(&data, name).unwrap();
        let overlay = p.overlay_dir(&data);
        let around = Around { overlay: &overlay, game: Some((&game, &self.hidden)) };
        let layers = play_layers_in(&p, &data, squad_orders, around).unwrap();
        let r = p.resolve_with(&data, layers, &game).unwrap();
        let place = Place { game: &game, layers: &r.layers, overlay: &r.overlay, vanilla: None };
        let done = apply(&place, &Keys::read(&data, name).0, Parts::of(&game, &self.hidden, &r.layers));
        assert_eq!(done.errors, Vec::<String>::new());
        done.rows
    }
}

fn tree(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    for e in fs::read_dir(dir).unwrap().flatten() {
        out.insert(e.path(), Vec::new());
        if e.path().is_dir() {
            out.extend(tree(&e.path()));
        } else {
            out.insert(e.path(), fs::read(e.path()).unwrap());
        }
    }
    out
}

fn rows(v: &KeysView, name: &str) -> Vec<Row> {
    v.profiles.iter().find(|p| p.name == name).unwrap().keys.as_ref().unwrap().rows.clone()
}

#[test]
fn a_view_shows_what_the_next_start_does_and_writes_nothing() {
    for vanilla_first in [false, true] {
        for squad_orders in [true, false] {
            let me = Folders::new();
            me.save(Scope::All, "SmartGunRose", Want::Key { key: key("R"), over: vec!["ToggleTeamHold".into()] });
            me.save(Scope::Profile("vanilla".into()), "RegroupOnMe", Want::Key { key: key("J"), over: vec![] });
            me.save(Scope::Profile("plain".into()), "SmartRoe", Want::NoKey);
            if vanilla_first {
                me.start("vanilla", squad_orders);
            }
            for _ in 0..2 {
                let before = tree(me.dir.path());
                let v = me.view(squad_orders);
                assert_eq!(tree(me.dir.path()), before);
                assert_eq!(v.unreadable, None);
                assert_eq!(v.profiles.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["vanilla", "overhaul", "plain"]);
                for name in ["overhaul", "plain"] {
                    assert_eq!(rows(&v, name), me.start(name, squad_orders), "{name}, {squad_orders}");
                }
                if vanilla_first {
                    assert_eq!(rows(&v, "vanilla"), me.start("vanilla", squad_orders));
                }
            }
        }
    }
}

/// A note whose `user.ini` was deleted says nothing about the new one, which vanilla's file makes here.
#[test]
fn a_note_that_was_left_over_counts_in_neither() {
    let me = Folders::new();
    me.start("vanilla", true);
    let own = |n: &str| me.data().join("overlays/plain/Save/Profiles").join(n);
    me.start("plain", true);
    let fresh = tree(&me.data().join("overlays/plain"));
    // It has the weapon menu on R, and the player moved the team menu to J in the game.
    me.save(Scope::Profile("plain".into()), "SmartGunRose", Want::Key { key: key("R"), over: vec!["ToggleTeamHold".into()] });
    let text = fs::read_to_string(own("user.ini")).unwrap();
    fs::write(own("user.ini"), text.replace("SingleQuote=SmartTeamRose", "J=SmartTeamRose")).unwrap();
    me.start("plain", true);
    fs::remove_file(own("user.ini")).unwrap();
    me.save(Scope::Profile("plain".into()), "SmartGunRose", Want::AsForAll);
    let seen = rows(&me.view(true), "plain");
    assert_eq!(seen, me.start("plain", true));
    assert_eq!(fs::read(own("user.ini")).unwrap(), fresh[&own("user.ini")]);
}

/// Setup hides what a mod pack put into the game folder: the game does not load it for any profile.
#[test]
fn files_of_the_game_folder_that_are_hidden_do_not_count() {
    let mut me = Folders::new();
    me.put("game/System/R6ModernHandling.u", "");
    me.put("game/System/SmartTarget.u", "");
    me.put("game/Mods/Plain/System/R6SupplyHub.u", "");
    let packages = |me: &Folders, name: &str| {
        let v = me.view(false);
        let p = v.profiles.iter().find(|p| p.name == name).unwrap();
        let k = p.keys.as_ref().unwrap().clone();
        let exists = k.rows.iter().any(|r| r.function.action == "SmartTeamRose" && r.exists);
        (k.packages, exists)
    };
    me.put("data/overlays/plain/Save/Profiles/user.ini", "[Engine.Input]\r\nJ=SmartTeamRose\r\n");
    assert_eq!(packages(&me, "vanilla").0, ["R6ModernHandling"]);
    let (all, menu) = packages(&me, "plain");
    assert!(all.len() == 2 && menu, "{all:?}");
    me.hidden = ["system/r6modernhandling.u", "system/smarttarget.u", "mods/plain"].map(String::from).into();
    assert_eq!(packages(&me, "vanilla").0, Vec::<&str>::new());
    assert_eq!(packages(&me, "plain"), (vec![], false));
    assert_eq!(packages(&me, "overhaul").0, ["R6ModernHandling"], "the pack has its own");
    assert_eq!(rows(&me.view(false), "plain"), me.start("plain", false));
}

#[test]
fn a_profile_that_was_never_started_shows_the_packs_own_radio_silence() {
    let me = Folders::new();
    for squad_orders in [true, false] {
        let v = me.view(squad_orders);
        let of = |name: &str| rows(&v, name).into_iter().find(|r| r.function.action == "ToggleRadioSilence").unwrap();
        assert_eq!(of("overhaul").key.unwrap().as_str(), "K");
        assert!(!of("plain").exists && !of("vanilla").exists);
    }
    // A pack without a key for it gets one with our fixes, whose folder is not written yet.
    me.put("data/mods/ce/Save/Profiles/user.ini", "[Engine.Input]\r\nK=\r\n");
    let key = |on| rows(&me.view(on), "overhaul").into_iter().find(|r| r.function.action == "ToggleRadioSilence").unwrap().key;
    assert_eq!((key(true).unwrap().as_str(), key(false)), ("NumPad8", None));
}

#[test]
fn a_profile_with_a_folder_missing_is_not_complete() {
    let me = Folders::new();
    fs::remove_dir_all(me.data().join("mods/plain")).unwrap();
    let v = me.view(true);
    let p = v.profiles.iter().find(|p| p.name == "plain").unwrap();
    assert!(p.keys.as_ref().unwrap_err().contains("plain"));
    assert_eq!(rows(&v, "overhaul").len(), 10);
}

#[test]
fn keys_that_cannot_be_read_say_why() {
    let me = Folders::new();
    fs::write(me.data().join("keys.json"), "{").unwrap();
    let v = me.view(true);
    assert!(v.unreadable.as_ref().unwrap().contains("keys.json") && v.profiles.is_empty());
    // The game then has the standard keys, the window too.
    for f in &FUNCTIONS {
        assert_eq!(v.for_all(f), Some(Input::Key(f.standard[0])), "{}", f.action);
    }
}

/// The uses that `f` takes `key` from: whose, and with leave for what.
fn taken(v: &KeysView, scope: &Scope, f: &'static Function, key: Input) -> (Vec<(String, String)>, Vec<String>) {
    let (changes, after) = v.give(scope, &[(f, Some(key))]);
    let lost = v.difference(&after).lost;
    let Some(Want::Key { over, .. }) = changes[0].want.clone() else { panic!("{changes:?}") };
    (lost.into_iter().map(|u| (u.profile, u.action.to_string())).collect(), over)
}

fn shown(v: &KeysView, name: &str) -> String {
    v.profiles.iter().find(|p| p.name == name).unwrap().shown.clone()
}

#[test]
fn a_change_takes_a_key_only_in_its_scope() {
    let me = Folders::new();
    let v = me.view(true);
    let one = |name: &str| Scope::Profile(name.into());
    let gun = f("SmartGunRose");
    let (lost, over) = taken(&v, &Scope::All, gun, key("R"));
    // Vanilla has no weapon menu, so nothing changes there.
    assert_eq!(lost, [(shown(&v, "overhaul"), "rmr".into()), (shown(&v, "plain"), "ToggleTeamHold".into())]);
    assert_eq!(over, ["rmr", "ToggleTeamHold"]);
    assert_eq!(taken(&v, &one("overhaul"), gun, key("R")).1, ["rmr"]);
    assert_eq!(taken(&v, &one("overhaul"), gun, key("J")), (vec![], vec![]));
    assert!(v.uses(&Scope::All, gun, key("F4")).refused.unwrap().contains("F4"));

    // Where the profile keeps its own key, there is nothing to have leave for.
    me.save(one("plain"), "SmartGunRose", Want::Key { key: key("K"), over: vec![] });
    assert_eq!(taken(&me.view(true), &Scope::All, gun, key("R")).1, ["rmr"]);

    // Who reads the key.
    let me = Folders::new();
    let u = v.uses(&Scope::All, gun, key("F7"));
    assert_eq!(u.readers.len(), 1);
    assert_eq!((u.readers[0].0.amber, &u.readers[0].1), (true, &vec![shown(&v, "overhaul")]));
    assert!(v.uses(&one("plain"), gun, key("F7")).readers.is_empty());
    // Only of the profiles that have the function: vanilla has no weapon menu, and the plain mod no radio
    // silence.
    me.put("data/mods/plain/System/R6ModernHandling.u", "");
    let v = me.view(true);
    assert_eq!(v.uses(&Scope::All, gun, key("F7")).readers[0].1, [shown(&v, "overhaul"), shown(&v, "plain")]);
    assert_eq!(v.uses(&Scope::All, f("ToggleRadioSilence"), key("F7")).readers[0].1, [shown(&v, "overhaul")]);
    assert_eq!(v.uses(&Scope::All, f("RegroupOnMe"), key("GreyStar")).readers.len(), 1, "the game's own");
    let everyone: Vec<_> = v.profiles.iter().map(|p| p.shown.clone()).collect();
    assert_eq!(v.uses(&Scope::All, f("RegroupOnMe"), key("GreyStar")).readers[0].1, everyone);
    assert_eq!(v.uses(&Scope::All, gun, key("GreyStar")).readers[0].1, [shown(&v, "overhaul"), shown(&v, "plain")]);
}

/// What the launcher works out for a change is what the starts do once it is saved.
#[test]
fn the_keys_after_a_change_are_those_of_the_next_start() {
    let one = |name: &str| Scope::Profile(name.into());
    let started = Folders::new();
    for name in ["vanilla", "overhaul", "plain"] {
        started.start(name, true);
    }
    // The player gave the team menu another key in the game.
    let ini = started.data().join("overlays/plain/Save/Profiles/user.ini");
    let text = fs::read_to_string(&ini).unwrap();
    fs::write(&ini, text.replace("SingleQuote=SmartTeamRose", "H=SmartTeamRose")).unwrap();
    for me in [Folders::new(), started] {
        me.save(Scope::All, "SmartGunRose", Want::Key { key: key("R"), over: vec!["ToggleTeamHold".into()] });
        me.save(one("overhaul"), "SmartRoe", Want::NoKey);
        for (scope, keys) in [
            (Scope::All, vec![("SmartGunRose", Some("F6")), ("SmartGoRose", Some("R"))]),
            (Scope::All, vec![("SmartGearRose", Some("NumPad0"))]),
            (Scope::All, vec![("panel", Some("F12")), ("screenshot", Some("F10"))]),
            (Scope::All, vec![("SmartTeamRose", None)]),
            (one("overhaul"), vec![("SmartRoe", Some("R"))]),
            (one("plain"), vec![("SmartTeamRose", Some("GreyStar"))]),
            (one("vanilla"), vec![("RegroupOnMe", Some("R"))]),
        ] {
            let v = me.view(true);
            let keys: Vec<_> = keys.into_iter().map(|(a, k)| (f(a), k.map(key))).collect();
            let (mut changes, after) = v.give(&scope, &keys);
            let same = |after: &KeysView| {
                let now = me.view(true);
                assert_eq!(after.window, now.window);
                for name in ["vanilla", "overhaul", "plain"] {
                    assert_eq!(rows(after, name), rows(&now, name), "{name}: {changes:?}");
                }
            };
            save(&me.data(), &changes).unwrap();
            same(&after);
            // And back.
            for c in &mut changes {
                c.want = None;
            }
            let back = me.view(true).after(&changes);
            save(&me.data(), &changes).unwrap();
            let now = me.view(true);
            assert!(["vanilla", "overhaul", "plain"].iter().all(|n| rows(&back, n) == rows(&now, n)), "{changes:?}");
        }
    }
}

#[test]
fn the_key_it_has_is_a_new_choice_only_where_something_is_in_the_way() {
    let me = Folders::new();
    let v = me.view(true);
    let one = |name: &str| Scope::Profile(name.into());
    let gear = f("SmartGearRose");
    assert!(v.uses(&Scope::All, f("SmartGoRose"), key("F6")).current);
    assert!(v.uses(&one("plain"), gear, key("NumPad0")).current);
    assert!(!v.uses(&one("overhaul"), gear, key("GreyPlus")).current, "it is there because Keypad 0 is in use");
    assert!(!v.uses(&Scope::All, gear, key("NumPad0")).current, "Overhaul has another use for it");
    assert_eq!(taken(&v, &Scope::All, gear, key("NumPad0")).1, ["fov"]);
    assert_eq!(v.for_all(gear), Some(key("NumPad0")));
    // The weapon menu cannot have R there, so it has its standard key. That key again is a new choice.
    me.save(Scope::Profile("plain".into()), "SmartGunRose", Want::Key { key: key("R"), over: vec![] });
    let v = me.view(true);
    let row = rows(&v, "plain").into_iter().find(|r| r.function.action == "SmartGunRose").unwrap();
    assert!(row.key == Some(key("GreyStar").into()) && row.wanted.is_some(), "{row:?}");
    assert!(!v.uses(&one("plain"), f("SmartGunRose"), key("GreyStar")).current);
    me.save(Scope::Profile("plain".into()), "SmartGunRose", Want::Key { key: key("GreyStar"), over: vec![] });
    let v = me.view(true);
    assert!(v.uses(&one("plain"), f("SmartGunRose"), key("GreyStar")).current);
}

/// A player without a mod has only vanilla, which has no menus of ours. Their keys are there to be changed already.
#[test]
fn two_functions_do_not_get_one_key_for_all_profiles() {
    let me = Folders::new();
    let mut v = me.view(true);
    v.profiles.retain(|p| p.name == "vanilla");
    let gun = f("SmartGunRose");
    let moved = |k: &str| {
        let (_, after) = v.give(&Scope::All, &[(gun, Some(key(k)))]);
        let all = v.difference(&after).moved;
        all.into_iter().filter(|m| m.function != gun).map(|m| (m.profile, m.function.action)).collect::<Vec<_>>()
    };
    assert_eq!(moved("NumPad0"), [(None, "SmartGearRose")]);
    assert_eq!(moved("0"), [(None, "RegroupOnMe")], "vanilla keeps it: nothing takes it there");
    assert_eq!(moved("H"), []);
    assert!(v.uses(&Scope::All, gun, key("GreyStar")).current);
}

#[test]
fn a_window_key_is_kept_from_the_game_in_every_profile() {
    let me = Folders::new();
    let v = me.view(true);
    let (shot, panel) = (f("screenshot"), f("panel"));
    assert!(v.uses(&Scope::All, shot, key("F12")).current);
    let does = |f, k: &str| v.difference(&v.give(&Scope::All, &[(f, Some(key(k)))]).1);
    let d = does(shot, "F6");
    assert_eq!(d.moved.iter().filter(|m| m.function == self::f("SmartGoRose") && m.profile.is_some()).count(), 2);
    let d = does(panel, "R");
    assert!(d.hidden.is_empty(), "it types");
    let d = does(panel, "F12");
    let of: Vec<_> = d.hidden.iter().map(|u| (u.key.as_str(), u.action.as_str())).collect();
    assert_eq!(of, [("F12", "Shot"); 2]);
    assert!(d.lost.is_empty(), "their own setting stays");
    me.save(Scope::All, "panel", Want::Key { key: key("ScrollLock"), over: vec![] });
    assert_eq!(me.view(true).for_all(f("panel")), Some(key("ScrollLock")));
}

#[test]
fn an_order_of_the_controller_is_named_as_one() {
    let me = Folders::new();
    let action = rs3_pad::layout::OUTER_ACTIONS[0];
    me.put("data/overlays/plain/Save/Profiles/user.ini", &format!("[Engine.Input]\r\nO={action}\r\n"));
    let v = me.view(true);
    let (_, after) = v.give(&Scope::Profile("plain".into()), &[(f("SmartGunRose"), Some(key("O")))]);
    let lost = v.difference(&after).lost;
    assert!(lost.len() == 1 && lost[0].pad_order, "{lost:?}");
}
