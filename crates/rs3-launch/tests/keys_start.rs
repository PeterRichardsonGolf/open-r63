//! What a start does with the keys, on made-up folders: which `user.ini` a profile begins with, what is
//! written in which order, and which keys come out for each kind of run.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use rs3_launch::keys::choices::{Change, OwnKeys, Scope, Want, save};
use rs3_launch::keys::functions::{FUNCTIONS, Function};
use rs3_launch::keys::ini::{binds, decoded, encoded};
use rs3_launch::keys::note::{Note, Write, writes};
use rs3_launch::keys::plan::Has;
use rs3_launch::keys::start::{Outcome, Parts, Place, apply, for_window};
use rs3_launch::keys::{Keys, NOTE};
use rs3_launch::modprofile::ModProfile;
use rs3_launch::setup::copy::fail_writes_of;
use rs3_pad::{Input, Key};

const ALL: Parts = Parts { squad_orders: Has::Yes, ect_fixes: true };
const VANILLA: Parts = Parts { squad_orders: Has::No, ect_fixes: false };

struct Folders {
    dir: tempfile::TempDir,
}

fn ini(lines: &str) -> String {
    format!("[Engine.Input]\r\n{}\r\n[Other]\r\nR=x\r\n", lines.replace(' ', "\r\n"))
}

impl Folders {
    fn new() -> Self {
        let f = Self { dir: tempfile::tempdir().unwrap() };
        f.put("game", ini("R=ToggleTeamHold K=GoCodeAlpha 0="));
        let layer = f.path("data/mods/pack");
        fs::create_dir_all(&layer).unwrap();
        let p = ModProfile { name: "pack".into(), layers: vec!["pack".into()], ..ModProfile::vanilla() };
        p.save(&f.path("data")).unwrap();
        f
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }

    fn file(&self, root: &str) -> PathBuf {
        self.path(root).join("Save/Profiles/user.ini")
    }

    fn put(&self, root: &str, text: impl AsRef<[u8]>) {
        let file = self.file(root);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn save(&self, scope: Scope, action: &str, key: &str, over: &[&str]) {
        let function: &'static Function = FUNCTIONS.iter().find(|f| f.action == action).unwrap();
        let over = over.iter().map(|o| o.to_string()).collect();
        let want = Some(Want::Key { key: Input::from_ini_name(key).unwrap(), over });
        save(&self.path("data"), &[Change { scope, function, want }]).unwrap();
    }

    /// A start of the profile with the player's keys, as `rs3 play --profile` does it.
    fn start(&self, name: &str, parts: Parts) -> Outcome {
        let data = self.path("data");
        let (keys, message) = Keys::read(&data, name);
        assert_eq!(message, None);
        self.start_with(name, parts, &keys)
    }

    fn start_with(&self, name: &str, parts: Parts, keys: &Keys) -> Outcome {
        let data = self.path("data");
        let (p, game) = (ModProfile::load(&data, name).unwrap(), self.path("game"));
        let r = p.resolve_with(&data, p.resolve_layers(&data).unwrap(), &game).unwrap();
        let place = Place { game: &game, layers: &r.layers, overlay: &r.overlay, vanilla: None };
        apply(&place, keys, parts)
    }

    /// What `key` does in the profile's file.
    fn on(&self, root: &str, key: &str) -> String {
        let text = decoded(&fs::read(self.file(root)).unwrap()).0;
        binds(&text).get(&key.into()).map_or(String::new(), ToString::to_string)
    }
}

fn as_is() -> Keys {
    Keys::AsIs(Default::default())
}

/// Every file under `dir` and what is in it.
fn tree(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    for e in fs::read_dir(dir).unwrap().flatten() {
        if e.path().is_dir() {
            out.extend(tree(&e.path()));
        } else {
            out.insert(e.path(), fs::read(e.path()).unwrap());
        }
    }
    out
}

const PACK: &str = "data/overlays/pack";

#[test]
fn a_new_profile_starts_from_vanillas_file_without_vanillas_own_keys() {
    let f = Folders::new();
    f.save(Scope::Profile("vanilla".into()), "RegroupOnMe", "K", &["GoCodeAlpha"]);
    f.start("vanilla", VANILLA);
    assert_eq!(f.on("data/overlay", "K"), "RegroupOnMe");
    let done = f.start("pack", ALL);
    assert_eq!(done.errors, Vec::<String>::new());
    assert_eq!((f.on(PACK, "K"), f.on(PACK, "0")), ("GoCodeAlpha".into(), "RegroupOnMe".into()));
    assert_eq!(f.on(PACK, "SingleQuote"), "SmartTeamRose", "a key without a line gets one");
}

#[test]
fn a_new_profile_without_vanillas_file_starts_from_the_packs_else_the_games() {
    let f = Folders::new();
    f.start("pack", ALL);
    assert_eq!(f.on(PACK, "K"), "GoCodeAlpha", "the game's");
    let f = Folders::new();
    f.put("data/mods/pack", ini("NumPad0=fov K=Talk F4=DrawingTool"));
    f.start("pack", ALL);
    assert_eq!((f.on(PACK, "K"), f.on(PACK, "NumPad0")), ("Talk".into(), "fov".into()));
    assert_eq!(f.on(PACK, "GreyPlus"), "SmartGearRose");
}

#[test]
fn the_game_folder_is_never_written_and_other_lines_stay() {
    let f = Folders::new();
    let game = tree(&f.path("game"));
    f.save(Scope::All, "RegroupOnMe", "R", &["ToggleTeamHold"]);
    f.start("vanilla", VANILLA);
    assert_eq!(tree(&f.path("game")), game);
    let text = fs::read_to_string(f.file("data/overlay")).unwrap();
    assert_eq!(text, ini("R=RegroupOnMe K=GoCodeAlpha 0="));
}

#[test]
fn an_older_profile_keeps_its_menus_and_point_aiming_leaves_f11() {
    let f = Folders::new();
    f.put(PACK, ini("F7=SmartTeamRose F8=SmartGunRose F11=SmartPointAim F6=SmartGoRose"));
    f.start("pack", ALL);
    let on = |k| f.on(PACK, k);
    assert_eq!([on("F7"), on("F8"), on("F11"), on("GreySlash")], ["SmartTeamRose", "SmartGunRose", "", "SmartPointAim"]);
}

#[test]
fn squad_orders_off_gives_the_keys_back_and_on_takes_them_again() {
    let f = Folders::new();
    f.save(Scope::All, "SmartGunRose", "R", &["ToggleTeamHold"]);
    f.start("pack", ALL);
    let on = fs::read(f.file(PACK)).unwrap();
    assert_eq!(f.on(PACK, "R"), "SmartGunRose");
    f.start("pack", VANILLA);
    assert_eq!((f.on(PACK, "R"), f.on(PACK, "F6")), ("ToggleTeamHold".into(), String::new()));
    f.start("pack", ALL);
    assert_eq!(fs::read(f.file(PACK)).unwrap(), on);
}

#[test]
fn a_second_start_writes_nothing() {
    let f = Folders::new();
    f.save(Scope::All, "SmartGunRose", "R", &["ToggleTeamHold"]);
    let start_twice = || {
        f.start("pack", ALL);
        let files = tree(&f.path(PACK));
        // Not even the same bytes: a folder that cannot be written is no trouble.
        let time = |p: &Path| fs::metadata(p).unwrap().modified().unwrap();
        let times: Vec<_> = files.keys().map(|p| time(p)).collect();
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert_eq!(f.start("pack", ALL).errors, Vec::<String>::new());
        assert_eq!(tree(&f.path(PACK)), files);
        assert_eq!(files.keys().map(|p| time(p)).collect::<Vec<_>>(), times);
    };
    start_twice();
    // The standard key, chosen: only the note changes.
    let ini = fs::read(f.file(PACK)).unwrap();
    f.save(Scope::All, "SmartGoRose", "F6", &[]);
    start_twice();
    assert_eq!(fs::read(f.file(PACK)).unwrap(), ini);
}

/// Cut off after each write, made by hand from the files before and after.
#[test]
fn a_start_that_was_cut_off_is_finished_by_the_next() {
    let f = Folders::new();
    f.save(Scope::All, "SmartGunRose", "R", &["ToggleTeamHold"]);
    f.start("pack", ALL);
    let (ini_path, note_path) = (f.file(PACK), f.file(PACK).with_file_name(NOTE));
    let before = (fs::read(&ini_path).unwrap(), fs::read(&note_path).unwrap());
    f.save(Scope::All, "SmartGunRose", "K", &["GoCodeAlpha"]);
    // The new `user.ini` cannot be written: the start stops after the note.
    let done = fail_writes_of("user.ini", || f.start("pack", ALL));
    assert_eq!(done.errors.len(), 1);
    assert!(done.message().is_some() && done.rows.is_empty() && done.untouched);
    let now = (fs::read(&ini_path).unwrap(), fs::read(&note_path).unwrap());
    assert_eq!(now, before, "the old keys, and the note of them");
    f.start("pack", ALL);
    let after = tree(&f.path(PACK));
    assert_eq!((f.on(PACK, "R"), f.on(PACK, "K")), ("ToggleTeamHold".into(), "SmartGunRose".into()));
    // A power cut before `user.ini` was written, and one before the last write of the note.
    let new = (fs::read(&ini_path).unwrap(), fs::read(&note_path).unwrap());
    let state = Note::read(&new.1).unwrap().state(&new.0).unwrap().clone();
    let first = writes(&before.0, Some(&Note::read(&before.1).unwrap()), new.0.clone(), state).remove(0);
    let Write::Note(half) = first else { panic!("the note comes first") };
    for ini in [&before.0, &new.0] {
        fs::write(&ini_path, ini).unwrap();
        fs::write(&note_path, half.bytes()).unwrap();
        f.start("pack", ALL);
        assert_eq!(tree(&f.path(PACK)), after);
    }
    // And without a cut it is the same.
    fs::write(&ini_path, before.0).unwrap();
    fs::write(&note_path, before.1).unwrap();
    f.start("pack", ALL);
    assert_eq!(tree(&f.path(PACK)), after);
}

/// The game goes on after a failed start, and writes its `user.ini` with whatever the player does there.
#[test]
fn a_failed_start_and_then_a_game_that_writes_the_file_lose_no_bind() {
    let f = Folders::new();
    f.save(Scope::All, "SmartGunRose", "R", &["ToggleTeamHold"]);
    f.start("pack", ALL);
    f.save(Scope::All, "SmartGunRose", "K", &["GoCodeAlpha"]);
    fail_writes_of("user.ini", || f.start("pack", ALL));
    let text = fs::read_to_string(f.file(PACK)).unwrap();
    assert!(text.contains("R=SmartGunRose\r\n"), "{text}");
    f.put(PACK, text.replace("0=RegroupOnMe\r\n", "0=RegroupOnMe\r\nJ=Talk\r\n"));
    f.start("pack", ALL);
    let on = |k| f.on(PACK, k);
    assert_eq!([on("R"), on("K"), on("J")], ["ToggleTeamHold", "SmartGunRose", "Talk"]);
    f.start("pack", VANILLA);
    assert_eq!([on("R"), on("K")], ["ToggleTeamHold", "GoCodeAlpha"]);
}

#[test]
fn a_note_that_cannot_be_read_is_not_none() {
    let f = Folders::new();
    f.save(Scope::All, "SmartGunRose", "R", &["ToggleTeamHold"]);
    f.start("pack", ALL);
    let note = f.file(PACK).with_file_name(NOTE);
    f.save(Scope::All, "SmartGunRose", "K", &["GoCodeAlpha"]);
    let kept = fs::read(&note).unwrap();
    // Reading a folder is an error on every system.
    fs::remove_file(&note).unwrap();
    fs::create_dir(&note).unwrap();
    // A choice could be older than what is in it, and the start would then not take it.
    let function = FUNCTIONS.iter().find(|f| f.action == "SmartRoe").unwrap();
    let change = Change { scope: Scope::All, function, want: Some(Want::NoKey) };
    assert!(save(&f.path("data"), &[change]).unwrap_err().contains(NOTE));
    let before = fs::read(f.file(PACK)).unwrap();
    let done = f.start("pack", ALL);
    assert!(done.untouched && done.errors.len() == 1 && done.message().is_some(), "{done:?}");
    assert_eq!(fs::read(f.file(PACK)).unwrap(), before);
    fs::remove_dir(&note).unwrap();
    fs::write(&note, kept).unwrap();
    f.start("pack", ALL);
    assert_eq!([f.on(PACK, "R"), f.on(PACK, "K")], ["ToggleTeamHold", "SmartGunRose"]);
}

/// The first start of a profile while vanilla's keys cannot be read: the game still starts, and when they
/// can be read again the profile gets them, also when the game made a `user.ini` of its own meanwhile.
#[test]
fn a_new_profile_waits_for_vanillas_keys() {
    for what in ["user.ini", NOTE, "newer"] {
        for game_writes in [false, true] {
            let f = Folders::new();
            f.save(Scope::Profile("vanilla".into()), "RegroupOnMe", "K", &["GoCodeAlpha"]);
            f.put("data/overlay", ini("R=Crouch K=GoCodeAlpha 0="));
            f.start("vanilla", VANILLA);
            let file = f.file("data/overlay").with_file_name(if what == "newer" { NOTE } else { what });
            let kept = fs::read(&file).unwrap();
            fs::remove_file(&file).unwrap();
            if what == "newer" {
                fs::write(&file, r#"{"version": 9}"#).unwrap();
            } else {
                fs::create_dir(&file).unwrap();
            }
            for keys in [Keys::read(&f.path("data"), "pack").0, as_is()] {
                let done = f.start_with("pack", ALL, &keys);
                assert!(done.untouched && done.errors.len() == 1, "{what}: {done:?}");
                assert!(done.message().unwrap().contains("Vanilla"), "{what}");
                assert!(!f.file(PACK).exists(), "{what}");
            }
            if game_writes {
                // The game starts from its own file, and the player gives two keys something else.
                f.put(PACK, ini("R=ToggleTeamHold K=Talk 0= J=Jump"));
                let before = fs::read(f.file(PACK)).unwrap();
                assert!(f.start("pack", ALL).untouched);
                assert_eq!(fs::read(f.file(PACK)).unwrap(), before, "{what}");
                // The pack is updated meanwhile: that is no change of the player's.
                f.put("data/mods/pack", ini("R=Prone K=GoCodeAlpha 0="));
            }
            if what != "newer" {
                fs::remove_dir(&file).unwrap();
            }
            fs::write(&file, kept).unwrap();
            let done = f.start("pack", ALL);
            assert!(done.message().is_none(), "{what}: {done:?}");
            let on = |k| f.on(PACK, k);
            let (k, j) = if game_writes { ("Talk", "Jump") } else { ("GoCodeAlpha", "") };
            assert_eq!([on("R"), on("K"), on("J")], ["Crouch", k, j], "{what}, {game_writes}");
            assert_eq!([on("0"), on("F6")], ["RegroupOnMe", "SmartGoRose"]);
            let after = tree(&f.path(PACK));
            assert_eq!(after.len(), 2, "only the file and its note: {:?}", after.keys());
            f.start("pack", ALL);
            assert_eq!(tree(&f.path(PACK)), after);
        }
    }
}

/// A profile whose first start could not read vanilla's keys, and the file of vanilla's that is in the way.
fn waiting(f: &Folders, vanillas: &str) -> PathBuf {
    f.put("data/overlay", vanillas);
    let away = f.file("data/overlay").with_file_name("away");
    fs::rename(f.file("data/overlay"), &away).unwrap();
    fs::create_dir(f.file("data/overlay")).unwrap();
    let done = f.start("pack", ALL);
    assert!(done.waits && done.untouched, "{done:?}");
    away
}

fn readable_again(f: &Folders, away: &Path) {
    fs::remove_dir(f.file("data/overlay")).unwrap();
    fs::rename(away, f.file("data/overlay")).unwrap();
}

/// The mark says what the game began with: a file of the folders, else the defaults that the game makes its
/// `user.ini` from, else that nobody knows.
#[test]
fn stock_keys_are_no_change_of_the_players() {
    for (defaults, unreadable) in [(true, false), (false, false), (false, true)] {
        let f = Folders::new();
        fs::remove_file(f.file("game")).unwrap();
        let stock = "R=ToggleTeamHold K=GoCodeAlpha 0=";
        if defaults {
            fs::create_dir_all(f.path("game/system")).unwrap();
            fs::write(f.path("game/system/DefUser.ini"), ini(stock)).unwrap();
        }
        if unreadable {
            fs::create_dir(f.file("game")).unwrap();
        }
        let away = waiting(&f, &ini("R=Crouch K=LeanRight 0="));
        f.put(PACK, ini("R=ToggleTeamHold K=GoCodeAlpha 0= J=Jump"));
        readable_again(&f, &away);
        let done = f.start("pack", ALL);
        assert!(done.message().is_none(), "{done:?}");
        let on = |k| f.on(PACK, k);
        // When nobody knows, nothing of what the profile has is lost.
        let (r, k) = if defaults { ("Crouch", "LeanRight") } else { ("ToggleTeamHold", "GoCodeAlpha") };
        assert_eq!([on("R"), on("K"), on("J")], [r, k, "Jump"], "{defaults}");
        assert!(!f.file(PACK).with_file_name("user.ini.rs3-wait").exists());
    }
}

#[test]
fn other_settings_of_a_waiting_session_are_kept() {
    let f = Folders::new();
    let with = |lines: &str, sense: &str, name: &str| {
        format!("{}[Engine.PlayerInput]\r\nMouseSensitivity={sense}\r\nbInvertMouse=False\r\n[DefaultPlayer]\r\nName={name}\r\n", ini(lines))
    };
    f.put("game", with("R=ToggleTeamHold K=GoCodeAlpha 0=", "3.0", "Rook"));
    let away = waiting(&f, &with("R=Crouch K=GoCodeAlpha 0=", "5.0", "Ren\u{e9}").replace("Invert", "Swap"));
    let own = with("R=ToggleTeamHold K=Talk 0=", "3.0", "\u{39b}\u{3ad}\u{3c9}").replace("Mouse=False", "Mouse=True");
    f.put(PACK, encoded(&own, true));
    readable_again(&f, &away);
    f.start("pack", ALL);
    let (text, utf16) = decoded(&fs::read(f.file(PACK)).unwrap());
    assert!(utf16);
    for line in ["R=Crouch", "K=Talk", "MouseSensitivity=5.0", "bInvertMouse=True", "bSwapMouse=False", "Name=\u{39b}\u{3ad}\u{3c9}"] {
        assert!(text.contains(&format!("{line}\r\n")), "{line}: {text}");
    }
}

#[test]
fn a_mark_is_of_the_last_start_without_a_file() {
    let f = Folders::new();
    f.put("data/mods/pack", ini("R=Prone K=GoCodeAlpha 0="));
    let away = waiting(&f, &ini("R=Crouch K=GoCodeAlpha 0="));
    f.put("data/mods/pack", ini("R=Flash K=GoCodeAlpha 0="));
    assert!(f.start("pack", ALL).waits);
    f.put(PACK, ini("R=Flash K=GoCodeAlpha 0="));
    f.put("data/mods/pack", ini("R=Smoke K=GoCodeAlpha 0="));
    assert!(f.start("pack", ALL).waits);
    readable_again(&f, &away);
    f.start("pack", ALL);
    assert_eq!(f.on(PACK, "R"), "Crouch");
}

#[test]
fn a_waiting_start_leaves_no_note_of_an_old_file() {
    let f = Folders::new();
    f.save(Scope::All, "SmartGunRose", "R", &["ToggleTeamHold"]);
    f.start("pack", ALL);
    fs::remove_file(f.file(PACK)).unwrap();
    let away = waiting(&f, &ini("R=Crouch"));
    assert!(!f.file(PACK).with_file_name(NOTE).exists());
    // Vanilla's file is gone after that.
    fs::remove_dir(f.file("data/overlay")).unwrap();
    fs::remove_file(away).unwrap();
    f.put(PACK, ini("R= K=GoCodeAlpha 0="));
    f.start("pack", VANILLA);
    assert_eq!(f.on(PACK, "R"), "", "the old note had something under it");
}

/// Reading a folder is an error on every system.
#[test]
fn only_vanillas_own_trouble_is_called_vanillas() {
    for name in ["user.ini", "user.ini.rs3-wait"] {
        let f = Folders::new();
        let away = waiting(&f, &ini("R=Crouch K=GoCodeAlpha 0="));
        f.put(PACK, ini("R=ToggleTeamHold K=Talk 0="));
        readable_again(&f, &away);
        let file = f.file(PACK).with_file_name(name);
        let kept = fs::read(&file).unwrap();
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        let done = f.start("pack", ALL);
        assert!(done.untouched && !done.waits && done.errors[0].contains(name), "{done:?}");
        assert!(!done.message().unwrap().contains("Vanilla"), "{name}");
        fs::remove_dir(&file).unwrap();
        fs::write(&file, kept).unwrap();
        assert_eq!(f.start("pack", ALL).errors, Vec::<String>::new());
        assert_eq!([f.on(PACK, "R"), f.on(PACK, "K")], ["Crouch", "Talk"]);
    }
}

#[cfg(unix)]
#[test]
fn a_link_that_leads_nowhere_is_not_nothing() {
    use std::os::unix::fs::symlink;
    let f = Folders::new();
    f.save(Scope::All, "SmartGunRose", "R", &["ToggleTeamHold"]);
    f.start("pack", ALL);
    let note = f.file(PACK).with_file_name(NOTE);
    f.save(Scope::All, "SmartGunRose", "K", &["GoCodeAlpha"]);
    let away = f.path("away");
    fs::rename(&note, &away).unwrap();
    symlink(f.path("not there"), &note).unwrap();
    let done = f.start("pack", ALL);
    assert!(done.untouched && done.errors.len() == 1, "{done:?}");
    fs::remove_file(&note).unwrap();
    symlink(&away, &note).unwrap();
    f.start("pack", ALL);
    assert_eq!([f.on(PACK, "R"), f.on(PACK, "K")], ["ToggleTeamHold", "SmartGunRose"]);

    // Vanilla's note, and the folder of vanilla's keys.
    for rel in ["Save/Profiles/user.ini.rs3-keys", "Save/Profiles", "Save"] {
        let f = Folders::new();
        f.save(Scope::Profile("vanilla".into()), "RegroupOnMe", "K", &["GoCodeAlpha"]);
        f.start("vanilla", VANILLA);
        let at = f.path("data/overlay").join(rel);
        fs::rename(&at, f.path("away")).unwrap();
        symlink(f.path("not there"), &at).unwrap();
        assert!(f.start("pack", ALL).waits, "{rel}");
        fs::remove_file(&at).unwrap();
        fs::rename(f.path("away"), &at).unwrap();
        f.start("pack", ALL);
        assert_eq!(f.on(PACK, "K"), "GoCodeAlpha", "{rel}");
    }
}

/// On a system that tells `save` from `Save`.
#[cfg(target_os = "linux")]
#[test]
fn folders_in_other_letters_are_used_and_an_unreadable_one_is_no_empty_one() {
    use std::os::unix::fs::PermissionsExt;
    let f = Folders::new();
    let small = |root: &str| f.path(root).join("save/profiles/user.ini");
    fs::create_dir_all(small("data/overlay").parent().unwrap()).unwrap();
    fs::write(small("data/overlay"), ini("R=Crouch K=GoCodeAlpha 0=")).unwrap();
    fs::create_dir_all(small(PACK).parent().unwrap()).unwrap();
    let mode = |m| fs::set_permissions(small("data/overlay").parent().unwrap(), fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    if fs::read_dir(small("data/overlay").parent().unwrap()).is_err() {
        assert!(f.start("pack", ALL).waits);
    } // else the tests run as root
    mode(0o755);
    f.start("pack", ALL);
    assert!(!f.path(PACK).join("Save").exists(), "the folder that is there");
    let text = fs::read_to_string(small(PACK)).unwrap();
    assert!(text.contains("R=Crouch\r\n"), "{text}");
}

#[test]
fn a_broken_note_is_put_aside() {
    let f = Folders::new();
    f.save(Scope::All, "SmartGunRose", "R", &["ToggleTeamHold"]);
    f.start("pack", ALL);
    let note = f.file(PACK).with_file_name(NOTE);
    let aside = f.file(PACK).with_file_name("user.ini.rs3-keys.broken");
    let half = &fs::read(&note).unwrap()[..40];
    fs::write(&note, half).unwrap();
    let done = f.start("pack", ALL);
    assert!(!done.untouched && !done.rows.is_empty(), "{done:?}");
    assert!(done.message().unwrap().contains("user.ini.rs3-keys.broken"), "{done:?}");
    assert_eq!(fs::read(&aside).unwrap(), half);
    let done = f.start("pack", ALL);
    assert!(done.message().is_none(), "only once: {done:?}");
    assert_eq!(fs::read(&aside).unwrap(), half);
}

/// The start that sets the keys tells about it, also when one before could write nothing.
#[test]
fn a_start_that_fails_leaves_the_broken_note() {
    for place in ["user.ini", NOTE] {
        let f = Folders::new();
        f.save(Scope::All, "SmartGunRose", "R", &["ToggleTeamHold"]);
        f.start("pack", ALL);
        let note = f.file(PACK).with_file_name(NOTE);
        fs::write(&note, "{").unwrap();
        // So that this start has keys to set.
        let text = fs::read_to_string(f.file(PACK)).unwrap();
        f.put(PACK, text.replace("SmartGoRose", ""));
        let done = fail_writes_of(place, || f.start("pack", ALL));
        assert!(done.untouched && done.errors.len() == 1, "{place}: {done:?}");
        assert_eq!(fs::read_to_string(&note).unwrap_or_default(), "{", "{place}");
        let done = f.start("pack", ALL);
        assert!(done.broken_note, "{place}: {done:?}");
        assert_eq!(fs::read(f.file(PACK).with_file_name("user.ini.rs3-keys.broken")).unwrap(), b"{");
        assert!(!f.start("pack", ALL).broken_note, "{place}");
    }
}

#[test]
fn each_kind_of_run_has_its_keys() {
    let f = Folders::new();
    f.save(Scope::All, "RegroupOnMe", "J", &[]);
    f.save(Scope::All, "fullscreen", "F9", &[]);
    f.save(Scope::All, "panel", "F11", &[]);
    let (player, _) = Keys::read(&f.path("data"), "vanilla");
    let window = |k: &Keys| k.of_window().into_iter().map(|(_, k)| k).collect::<Vec<_>>();
    let standard = [Some(Key::F11), Some(Key::F12), Some(Key::F10)];
    assert_eq!(window(&player), [Some(Key::F9), Some(Key::F12), Some(Key::F11)]);
    assert_eq!(window(&Keys::Standard), standard);
    assert_eq!(window(&as_is()), standard);

    f.put("data/overlay", ini("J= 0="));
    f.start_with("vanilla", VANILLA, &as_is());
    assert_eq!(fs::read_to_string(f.file("data/overlay")).unwrap(), ini("J= 0="));
    f.start_with("vanilla", VANILLA, &Keys::Standard);
    assert_eq!(f.on("data/overlay", "0"), "RegroupOnMe");
    f.start_with("vanilla", VANILLA, &player);
    assert_eq!((f.on("data/overlay", "0"), f.on("data/overlay", "J")), (String::new(), "RegroupOnMe".into()));
    let before = tree(f.dir.path());
    f.start_with("vanilla", VANILLA, &as_is());
    assert_eq!(tree(f.dir.path()), before);
}

#[test]
fn a_window_key_that_two_functions_have_goes_to_the_one_the_player_gave_it() {
    let f = Folders::new();
    f.save(Scope::All, "panel", "F11", &[]);
    let (keys, _) = Keys::read(&f.path("data"), "vanilla");
    let got: Vec<_> = keys.of_window().into_iter().map(|(f, k)| (f.action, k)).collect();
    assert_eq!(got, [("fullscreen", None), ("screenshot", Some(Key::F12)), ("panel", Some(Key::F11))]);
}

#[test]
fn keys_that_cannot_be_read_leave_the_profile_as_it_is() {
    let f = Folders::new();
    f.put(PACK, ini("R=SmartGunRose"));
    fs::write(f.path("data/keys.json"), r#"{"version": 9}"#).unwrap();
    let (keys, message) = Keys::read(&f.path("data"), "pack");
    assert_eq!(keys, as_is());
    assert!(message.is_some());
    // A profile's own keys that make no sense, too.
    fs::remove_file(f.path("data/keys.json")).unwrap();
    let mut p = ModProfile::load(&f.path("data"), "pack").unwrap();
    p.keys = serde_json::from_str::<OwnKeys>("[]").unwrap();
    p.save(&f.path("data")).unwrap();
    assert_eq!(Keys::read(&f.path("data"), "pack").0, as_is());
    assert!(matches!(Keys::read(&f.path("data"), "vanilla").0, Keys::Player { .. }));
}

#[test]
fn a_note_of_a_newer_version_is_left_alone_and_a_broken_one_is_not() {
    let f = Folders::new();
    f.put(PACK, ini("R=ToggleTeamHold F6="));
    let note = f.file(PACK).with_file_name(NOTE);
    fs::write(&note, r#"{"version": 2}"#).unwrap();
    let before = tree(&f.path(PACK));
    let done = f.start("pack", ALL);
    assert!(done.untouched && done.errors.len() == 1 && done.message().is_some());
    assert_eq!(tree(&f.path(PACK)), before);
    fs::write(&note, "{").unwrap();
    assert!(!f.start("pack", ALL).untouched);
    assert_eq!(f.on(PACK, "F6"), "SmartGoRose");
}

#[test]
fn a_note_without_its_file_says_nothing() {
    let f = Folders::new();
    f.save(Scope::All, "SmartGunRose", "R", &["ToggleTeamHold"]);
    f.start("pack", ALL);
    fs::remove_file(f.file(PACK)).unwrap();
    f.start("pack", ALL);
    assert_eq!(f.on(PACK, "R"), "SmartGunRose");
}

#[test]
fn a_utf_16_file_stays_one() {
    let f = Folders::new();
    let text = ini("R=ToggleTeamHold F6=").replace("R=x", "Name=\u{39b}\u{3ad}\u{3c9}");
    f.put(PACK, encoded(&text, true));
    f.start("pack", ALL);
    let (now, utf16) = decoded(&fs::read(f.file(PACK)).unwrap());
    assert!(utf16 && now.contains("Name=\u{39b}\u{3ad}\u{3c9}\r\n"));
    assert_eq!(f.on(PACK, "F6"), "SmartGoRose");
}

#[test]
fn the_telemetry_says_where_each_key_came_from() {
    let f = Folders::new();
    f.save(Scope::All, "SmartGunRose", "K", &[]);
    f.save(Scope::All, "panel", "F9", &[]);
    let (keys, _) = Keys::read(&f.path("data"), "pack");
    let done = f.start("pack", ALL);
    let v = done.json(&keys);
    assert_eq!(v["mode"], "player");
    assert_eq!(v["input"]["SmartGoRose"], serde_json::json!({ "key": "F6", "from": "standard" }));
    let gun = serde_json::json!({
        "key": "GreyStar", "from": "standard", "wanted": { "key": "K", "from": "all", "by": "GoCodeAlpha" }
    });
    assert_eq!(v["input"]["SmartGunRose"], gun);
    assert_eq!(v["window"], serde_json::json!({ "fullscreen": "F11", "screenshot": "F12", "panel": "F9" }));
    assert!(done.lines().contains(&"weapon menu: GreyStar (standard); K has GoCodeAlpha".to_string()), "{:?}", done.lines());
    assert!(done.message().is_none());
    let later = Outcome { errors: vec!["full".into()], ..done };
    assert!(later.message().unwrap().contains("controller"), "the player's own keys are set");
}

/// A game folder that was never played: the game would make its `user.ini` of this text.
#[test]
fn the_first_start_from_the_games_defaults_has_the_players_keys() {
    for (name, root) in [("vanilla", "data/overlay"), ("pack", PACK)] {
        let f = Folders::new();
        fs::remove_file(f.file("game")).unwrap();
        fs::create_dir_all(f.path("game/system")).unwrap();
        fs::write(f.path("game/system/DefUser.ini"), ini("R=ToggleTeamHold K=GoCodeAlpha 0=")).unwrap();
        let game = tree(&f.path("game"));
        f.save(Scope::All, "RegroupOnMe", "K", &["GoCodeAlpha"]);
        let done = f.start(name, VANILLA);
        assert!(done.message().is_none() && !done.untouched, "{done:?}");
        assert_eq!([f.on(root, "K"), f.on(root, "R")], ["RegroupOnMe", "ToggleTeamHold"], "{name}");
        assert_eq!(tree(&f.path("game")), game);
    }
}

/// `Save` is a folder that several copies share, and in that one `Profiles` leads into the game.
#[cfg(unix)]
#[test]
fn nothing_is_written_through_a_link_inside_a_linked_folder() {
    use std::os::unix::fs::symlink;
    for (name, root) in [("vanilla", "data/overlay"), ("pack", PACK)] {
        // The second time the link is on the file.
        for on_the_file in [false, true] {
            let f = Folders::new();
            for d in ["shared", root] {
                fs::create_dir_all(f.path(d)).unwrap();
            }
            symlink(f.path("shared"), f.path(root).join("Save")).unwrap();
            if on_the_file {
                fs::create_dir_all(f.path("shared/Profiles")).unwrap();
                symlink(f.file("game"), f.path("shared/Profiles/user.ini")).unwrap();
            } else {
                symlink(f.path("game/Save/Profiles"), f.path("shared/Profiles")).unwrap();
            }
            let (game, data) = (tree(&f.path("game")), f.path("data"));
            let place = Place { game: &f.path("game"), layers: &[], overlay: &f.path(root), vanilla: None };
            let done = apply(&place, &Keys::Standard, VANILLA);
            assert!(done.untouched && done.message().is_some(), "{name}: {done:?}");
            assert!(done.errors[0].contains("never writes there"), "{:?}", done.errors);
            if name == "pack" {
                // Vanilla's file, or the mark that it could not be read.
                for readable in [true, false] {
                    f.put("data/overlay", ini("K=Talk"));
                    if !readable {
                        fs::remove_file(f.file("data/overlay")).unwrap();
                        fs::create_dir(f.file("data/overlay")).unwrap();
                    }
                    let p = ModProfile::load(&data, name).unwrap();
                    let e = p.resolve_with(&data, p.resolve_layers(&data).unwrap(), &f.path("game")).err().expect("refused");
                    assert!(e.contains("never writes there"), "{e}");
                }
            }
            assert_eq!(tree(&f.path("game")), game, "{name} {on_the_file}");
        }
    }
}

/// A folder of the player's own that has a package of his, as a game folder does, is none.
#[test]
fn a_profile_with_a_core_package_of_its_own_gets_its_keys() {
    let f = Folders::new();
    fs::create_dir_all(f.path(PACK).join("system")).unwrap();
    fs::write(f.path(PACK).join("system/Core.u"), "his").unwrap();
    let done = f.start("pack", ALL);
    assert_eq!(done.errors, Vec::<String>::new());
    assert_eq!(f.on(PACK, "0"), "RegroupOnMe");
}

/// The game looks for `DefUser.ini` in the profile's own folder first, in any letters. A `user.ini` of the game
/// or of a mod still goes before it.
#[test]
fn the_first_start_takes_the_defaults_of_the_profiles_own_folder() {
    for (name, root) in [("vanilla", "data/overlay"), ("pack", PACK)] {
        for with_games in [false, true] {
            let f = Folders::new();
            if !with_games {
                fs::remove_file(f.file("game")).unwrap();
            }
            for (dir, file, action) in [
                ("game/system", "DefUser.ini", "GoCodeAlpha"),
                ("data/mods/pack/System", "DefUser.ini", "Talk"),
                (&*format!("{root}/System"), "defuser.INI", "Jump"),
            ] {
                fs::create_dir_all(f.path(dir)).unwrap();
                fs::write(f.path(dir).join(file), ini(&format!("R=ToggleTeamHold K={action} 0="))).unwrap();
            }
            f.start(name, VANILLA);
            assert_eq!(f.on(root, "K"), if with_games { "GoCodeAlpha" } else { "Jump" }, "{name} {with_games}");
        }
    }
}

#[test]
fn a_run_with_no_user_ini_anywhere_writes_none() {
    let f = Folders::new();
    fs::remove_file(f.file("game")).unwrap();
    let done = f.start("vanilla", VANILLA);
    assert!(done.untouched && done.errors.is_empty());
    assert!(!f.file("data/overlay").exists());
}

#[test]
fn a_window_key_that_types_or_that_the_card_uses_is_none() {
    let of = |k| {
        let w = for_window(&Keys::AsIs([("panel", Some(k))].into()).of_window());
        (w.panel, w.fullscreen)
    };
    let full = Some(Key::F11.codes());
    assert_eq!(of(Key::Insert), (Some((0x2D, 0x152)), full));
    assert_eq!(of(Key::N), (None, full));
    for vk in rs3_launch::testrun::runner::CLAIMED {
        assert_eq!(of(Key::from_vk(vk).unwrap()), (None, full), "{vk:#x}");
    }
    // The panel's text, the telemetry and the recording say the same.
    assert_eq!(Keys::AsIs([("panel", Some(Key::N))].into()).of_window()[2].1, None);
    assert_eq!(for_window(&Keys::Standard.of_window()), win_api::window::WindowKeys::default());
}
