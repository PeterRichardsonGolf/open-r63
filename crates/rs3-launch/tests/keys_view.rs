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
    assert!(v.unreadable.unwrap().contains("keys.json") && v.profiles.is_empty());
}

#[test]
fn a_key_is_looked_up_in_the_scope() {
    let me = Folders::new();
    let v = me.view(true);
    let one = |name: &str| Scope::Profile(name.into());
    let gun = f("SmartGunRose");
    let u = v.uses(&Scope::All, gun, key("R"));
    let game: Vec<_> = u.game.iter().map(|u| (u.profile.clone(), u.action.to_string(), u.pad_order)).collect();
    let shown = |name: &str| v.profiles.iter().find(|p| p.name == name).unwrap().shown.clone();
    // Vanilla has no weapon menu, so nothing changes there.
    assert_eq!(game, [(shown("overhaul"), "rmr".into(), false), (shown("plain"), "ToggleTeamHold".into(), false)]);
    assert_eq!(u.over(), ["rmr", "ToggleTeamHold"]);
    assert!(!u.is_free() && !u.current);
    assert_eq!(v.uses(&one("overhaul"), gun, key("R")).over(), ["rmr"]);
    assert!(v.uses(&one("overhaul"), gun, key("J")).is_free());

    let u = v.uses(&one("plain"), gun, key("F6"));
    assert_eq!(u.ours, [(shown("plain"), f("SmartGoRose"))]);
    assert_eq!(v.uses(&Scope::All, gun, key("F10")).window, Some(f("panel")));
    assert!(v.uses(&Scope::All, gun, key("F4")).refused.unwrap().contains("F4"));

    // Who reads the key.
    let u = v.uses(&Scope::All, gun, key("F7"));
    assert!(u.is_free());
    assert_eq!(u.readers.len(), 1);
    assert_eq!((u.readers[0].0.amber, &u.readers[0].1), (true, &vec![shown("overhaul")]));
    assert!(v.uses(&one("plain"), gun, key("F7")).readers.is_empty());
    // Only of the profiles that have the function: vanilla has no weapon menu, and the plain mod no radio
    // silence.
    me.put("data/mods/plain/System/R6ModernHandling.u", "");
    let v = me.view(true);
    assert_eq!(v.uses(&Scope::All, gun, key("F7")).readers[0].1, [shown("overhaul"), shown("plain")]);
    assert_eq!(v.uses(&Scope::All, f("ToggleRadioSilence"), key("F7")).readers[0].1, [shown("overhaul")]);
    assert_eq!(v.uses(&Scope::All, f("RegroupOnMe"), key("GreyStar")).readers.len(), 1, "the game's own");
    let everyone: Vec<_> = v.profiles.iter().map(|p| p.shown.clone()).collect();
    assert_eq!(v.uses(&Scope::All, f("RegroupOnMe"), key("GreyStar")).readers[0].1, everyone);
    assert_eq!(v.uses(&Scope::All, gun, key("GreyStar")).readers[0].1, [shown("overhaul"), shown("plain")]);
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
    let u = v.uses(&Scope::All, gear, key("NumPad0"));
    assert!(!u.current, "Overhaul has another use for it");
    assert_eq!(u.over(), ["fov"]);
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
fn two_functions_cannot_have_one_key_for_all_profiles_without_a_question() {
    let me = Folders::new();
    let mut v = me.view(true);
    v.profiles.retain(|p| p.name == "vanilla");
    let u = v.uses(&Scope::All, f("SmartGunRose"), key("NumPad0"));
    assert!(u.for_all == Some(f("SmartGearRose")) && !u.is_free(), "{u:?}");
    assert_eq!(v.uses(&Scope::All, f("SmartGunRose"), key("0")).for_all, Some(f("RegroupOnMe")));
    assert_eq!(v.uses(&Scope::All, f("panel"), key("F6")).for_all, Some(f("SmartGoRose")));
    assert!(v.uses(&Scope::All, f("SmartGunRose"), key("H")).is_free());
    assert!(v.uses(&Scope::All, f("SmartGunRose"), key("GreyStar")).current);
}

#[test]
fn a_window_key_is_looked_up_in_every_profile() {
    let me = Folders::new();
    let v = me.view(true);
    let shot = f("screenshot");
    assert!(v.uses(&Scope::All, shot, key("F12")).current);
    let u = v.uses(&Scope::Profile("plain".into()), shot, key("F6"));
    assert_eq!(u.ours.len(), 2, "the go-code menu in both mods");
    assert_eq!(v.uses(&Scope::All, shot, key("F11")).window, Some(f("fullscreen")));
    let u = v.uses(&Scope::All, f("panel"), key("F12"));
    assert_eq!((u.window, u.over()), (Some(shot), vec!["Shot".to_string()]));
    me.save(Scope::All, "panel", Want::Key { key: key("ScrollLock"), over: vec![] });
    assert_eq!(me.view(true).for_all(f("panel")), Some(key("ScrollLock")));
}

#[test]
fn an_order_of_the_controller_is_named_as_one() {
    let me = Folders::new();
    let action = rs3_pad::layout::OUTER_ACTIONS[0];
    me.put("data/overlays/plain/Save/Profiles/user.ini", &format!("[Engine.Input]\r\nO={action}\r\n"));
    let u = me.view(true).uses(&Scope::Profile("plain".into()), f("SmartGunRose"), key("O"));
    assert!(u.game.len() == 1 && u.game[0].pad_order, "{u:?}");
}
