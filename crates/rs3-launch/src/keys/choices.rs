//! What the player chose: `keys.json` in the data folder (all profiles, vanilla's own keys, the window's),
//! and `keys` in the file of each mod profile. What is not there is the standard.
//!
//! The files are kept as they were read, so a function, a key or a field that this version does not know
//! stays in them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rs3_pad::{Input, Key};
use serde_json::{Map, Value, json};

use super::functions::{self, Function, Section};
use crate::launcher::profiles;
use crate::modprofile::ModProfile;

const FILE: &str = "keys.json";
/// The form of `keys.json` that this version reads and writes.
const VERSION: u64 = 1;
/// The part of a set of keys that has those of a mission.
const INPUT: &str = "input";

/// What the player wants for one function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Want {
    /// This key, which may lose the uses in `over`: the player said yes to those.
    Key { key: Input, over: Vec<String> },
    NoKey,
    /// For one profile: as for all profiles.
    AsForAll,
}

/// A choice and its number: the higher number is the newer one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub want: Want,
    pub n: u64,
}

/// By the action of the function.
pub type Words = BTreeMap<&'static str, Word>;

/// The keys of the window's functions that the player changed. `None`: no key.
pub type Window = BTreeMap<&'static str, Option<Key>>;

/// The `keys` of a profile's file.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct OwnKeys(Value);

impl OwnKeys {
    pub fn is_empty(&self) -> bool {
        match &self.0 {
            Value::Null => true,
            Value::Object(o) => o.is_empty(),
            _ => false,
        }
    }

    /// The choices in it. What this version cannot use goes to `skipped`, as lines for the log.
    pub fn words(&self, skipped: &mut Vec<String>) -> Result<Words, String> {
        words(&self.0, skipped)
    }
}

/// `keys.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choices {
    pub all: Words,
    pub vanilla: Words,
    pub window: Window,
    /// What this version cannot use, as lines for the log.
    pub skipped: Vec<String>,
}

/// Whose keys a change is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    All,
    /// By its name; vanilla too.
    Profile(String),
}

/// One row of a save. The keys of the window's functions are the same for all profiles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub scope: Scope,
    pub function: &'static Function,
    /// `None`: nothing is chosen any more, so the standard counts.
    pub want: Option<Want>,
}

pub fn file(data: &Path) -> PathBuf {
    data.join(FILE)
}

/// Reads `keys.json`; one that is not there has no choices. An error: it cannot be used, and must stay.
pub fn read(data: &Path) -> Result<Choices, String> {
    choices(&read_file(data)?)
}

fn choices(file: &Value) -> Result<Choices, String> {
    let mut skipped = Vec::new();
    let all = words(&file["all"], &mut skipped)?;
    let vanilla = words(&file["vanilla"], &mut skipped)?;
    let window = window(&file["window"], &mut skipped)?;
    Ok(Choices { all, vanilla, window, skipped })
}

fn read_file(data: &Path) -> Result<Value, String> {
    let path = file(data);
    let failed = |e: String| format!("{}: {e}", path.display());
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(json!({ "version": VERSION })),
        Err(e) => return Err(failed(e.to_string())),
    };
    let v: Value = serde_json::from_slice(&bytes).map_err(|e| failed(e.to_string()))?;
    match v["version"].as_u64() {
        Some(VERSION) => Ok(v),
        Some(n) if n > VERSION => Err(failed(format!("it is from a newer version of Open-R63 (form {n})"))),
        _ => Err(failed("it does not say which form it has".into())),
    }
}

/// The value as an object. What is not there is an empty one.
fn object<'a>(v: &'a Value, name: &str) -> Result<Option<&'a Map<String, Value>>, String> {
    match v {
        Value::Null => Ok(None),
        Value::Object(o) => Ok(Some(o)),
        _ => Err(format!("`{name}` in the player's keys is not a list of names")),
    }
}

/// All numbers are below this one, which leaves room to count on.
const TOO_HIGH: u64 = 1 << 53;

/// The number of a choice. One that was typed in by hand can be anything.
fn number(v: &Value) -> u64 {
    v.as_u64().map_or(0, bounded)
}

pub(super) fn bounded(n: u64) -> u64 {
    if n < TOO_HIGH { n } else { 0 }
}

/// The number of a change in the game, after a start that knew all up to `seen`. The one before the last is the
/// highest that [`next_number`] gives, so this is newer than every choice even when it cannot go on.
pub(super) fn after(seen: u64) -> u64 {
    (seen + 1).min(TOO_HIGH - 1)
}

/// One set of keys: `{ "input": { "SmartGunRose": { "key": "R", "over": ["Reload"], "n": 7 } } }`.
fn words(set: &Value, skipped: &mut Vec<String>) -> Result<Words, String> {
    let mut out = Words::new();
    let Some(set) = object(set, "keys")? else { return Ok(out) };
    let Some(input) = object(set.get(INPUT).unwrap_or(&Value::Null), INPUT)? else { return Ok(out) };
    for (action, v) in input {
        let Some(f) = functions::of_action(action) else {
            skipped.push(format!("{action}: this version has no such function"));
            continue;
        };
        match want(f, v) {
            Ok(want) => {
                out.insert(f.action, Word { want, n: number(&v["n"]) });
            }
            Err(e) => skipped.push(format!("{action}: {e}")),
        }
    }
    Ok(out)
}

fn want(f: &Function, v: &Value) -> Result<Want, String> {
    let entry = v.as_object().ok_or("it is no choice")?;
    let name = match entry.get("key") {
        None => return Ok(Want::AsForAll),
        Some(Value::Null) => return Ok(Want::NoKey),
        Some(k) => k.as_str().ok_or("its key is not a name")?,
    };
    let key = Input::from_ini_name(name).ok_or_else(|| format!("this version does not know the key {name}"))?;
    if let Some(why) = f.refusal(key) {
        return Err(why);
    }
    let over = v["over"].as_array().into_iter().flatten().filter_map(|a| Some(a.as_str()?.to_string())).collect();
    Ok(Want::Key { key, over })
}

fn window(set: &Value, skipped: &mut Vec<String>) -> Result<Window, String> {
    let mut out = Window::new();
    for (name, v) in object(set, "window")?.into_iter().flatten() {
        let Some(f) = functions::of(Section::Window).find(|f| f.action == name) else {
            skipped.push(format!("window: {name}: this version has no such function"));
            continue;
        };
        match want(f, &json!({ "key": v })) {
            Ok(Want::Key { key: Input::Key(k), .. }) => {
                out.insert(f.action, Some(k));
            }
            Ok(_) => {
                out.insert(f.action, None);
            }
            Err(e) => skipped.push(format!("window: {name}: {e}")),
        }
    }
    Ok(out)
}

/// The window's keys of a recording. A key that this version does not know or that the function cannot have is
/// none: the standard one was the game's then.
pub fn recorded_window(names: &BTreeMap<String, Option<String>>) -> Window {
    let mut out = window(&json!(names), &mut Vec::new()).unwrap_or_default();
    for f in functions::of(Section::Window).filter(|f| names.contains_key(f.action)) {
        out.entry(f.action).or_insert(None);
    }
    out
}

/// The highest number of a choice anywhere in a file of ours.
fn highest(v: &Value) -> u64 {
    match v {
        Value::Object(o) => o
            .iter()
            .map(|(k, v)| if k == "n" || k == "seen" { number(v) } else { highest(v) })
            .max()
            .unwrap_or(0),
        Value::Array(a) => a.iter().map(highest).max().unwrap_or(0),
        _ => 0,
    }
}

/// The number for the next save: two more than the highest in the player's files and notes. The gap is
/// for a change in the game that no start has seen yet. An error: a note cannot be read, or nothing could be newer,
/// which only a number typed in by hand can do.
fn next_number(data: &Path, keys: &Value) -> Result<u64, String> {
    let mut top = highest(keys);
    for name in ModProfile::list(data) {
        let Ok(p) = ModProfile::load(data, &name) else { continue };
        let note = super::start::note_bytes(&p.overlay_dir(data)).map_err(|e| e.to_string())?;
        // One that makes no sense is put aside by the next start.
        let note = note.and_then(|b| serde_json::from_slice(&b).ok()).map_or(0, |n| highest(&n));
        top = top.max(highest(&p.keys.0)).max(note);
    }
    let next = top + 2;
    if next + 1 < TOO_HIGH { Ok(next) } else { Err(format!("a choice of keys has the number {top}, which leaves none for a newer one")) }
}

/// Makes the change in one set of keys.
fn change_input(set: &mut Value, c: &Change, n: u64) -> Result<(), String> {
    let make = |v: &mut Value| {
        if v.is_null() {
            *v = json!({});
        }
    };
    make(set);
    object(set, "keys")?;
    make(&mut set[INPUT]);
    object(&set[INPUT], INPUT)?;
    let input = set[INPUT].as_object_mut().expect("made above");
    // The name may be written in other letters, and must not be there twice.
    let names: Vec<String> = input.keys().filter(|k| k.eq_ignore_ascii_case(c.function.action)).cloned().collect();
    let mut entry = names.iter().filter_map(|k| input.remove(k)).find(Value::is_object).unwrap_or(json!({}));
    if let Some(want) = &c.want {
        let e = entry.as_object_mut().expect("an object");
        e.remove("key");
        e.remove("over");
        match want {
            Want::Key { key, over } => {
                e.insert("key".into(), key.ini_name().into());
                if !over.is_empty() {
                    e.insert("over".into(), over.clone().into());
                }
            }
            Want::NoKey => {
                e.insert("key".into(), Value::Null);
            }
            Want::AsForAll => {}
        }
        e.insert("n".into(), n.into());
        input.insert(c.function.action.into(), entry);
    }
    if input.is_empty() {
        set.as_object_mut().expect("checked above").remove(INPUT);
    }
    Ok(())
}

fn change_window(file: &mut Value, c: &Change) -> Result<(), String> {
    object(&file["window"], "window")?;
    if file["window"].is_null() {
        file["window"] = json!({});
    }
    let set = file["window"].as_object_mut().expect("made above");
    match &c.want {
        Some(Want::Key { key, .. }) => set.insert(c.function.action.into(), key.ini_name().into()),
        Some(Want::NoKey) => set.insert(c.function.action.into(), Value::Null),
        None | Some(Want::AsForAll) => set.remove(c.function.action),
    };
    Ok(())
}

/// Saves the changes, all with the same number. The files are read again when nothing else can change
/// them, and nothing is written when one of them cannot be used.
pub fn save(data: &Path, changes: &[Change]) -> Result<(), String> {
    let _lock = profiles::begin(data)?;
    let old = read_file(data)?;
    choices(&old)?;
    let n = next_number(data, &old)?;
    let mut file = old.clone();
    let mut mods: BTreeMap<&str, ModProfile> = BTreeMap::new();
    for c in changes {
        match &c.scope {
            _ if c.function.section == Section::Window => change_window(&mut file, c)?,
            Scope::All => change_input(&mut file["all"], c, n)?,
            Scope::Profile(p) if p == "vanilla" => change_input(&mut file["vanilla"], c, n)?,
            Scope::Profile(name) => {
                if !mods.contains_key(name.as_str()) {
                    mods.insert(name, profiles::open_profile(data, name)?);
                }
                let p = mods.get_mut(name.as_str()).expect("just put there");
                change_input(&mut p.keys.0, c, n).map_err(|e| format!("{name}: {e}"))?;
            }
        }
    }
    let mut saved = file != old;
    if saved {
        let text = serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())?;
        let path = self::file(data);
        crate::setup::copy::write_whole(&path, &text).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    // One that cannot be written does not keep the others from it, and is named.
    let mut lost = Vec::new();
    for (name, p) in mods {
        match p.save(data) {
            Ok(()) => saved = true,
            Err(e) => lost.push(format!("The keys of {name} are not saved: {e}.")),
        }
    }
    if lost.is_empty() {
        return Ok(());
    }
    if saved {
        lost.push("The other changes are saved.".into());
    }
    Err(lost.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn f(action: &str) -> &'static Function {
        functions::FUNCTIONS.iter().find(|f| f.action == action).unwrap()
    }

    fn key(name: &str, over: &[&str]) -> Option<Want> {
        Some(Want::Key { key: Input::from_ini_name(name).unwrap(), over: over.iter().map(|o| o.to_string()).collect() })
    }

    fn for_all(action: &str, want: Option<Want>) -> Change {
        Change { scope: Scope::All, function: f(action), want }
    }

    fn for_one(name: &str, action: &str, want: Option<Want>) -> Change {
        Change { scope: Scope::Profile(name.into()), function: f(action), want }
    }

    fn data() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for name in ["zombies", "merc"] {
            ModProfile { name: name.into(), original_hud: true, ..ModProfile::vanilla() }.save(d.path()).unwrap();
        }
        d
    }

    fn own(data: &Path, name: &str) -> Words {
        let mut skipped = Vec::new();
        let words = ModProfile::load(data, name).unwrap().keys.words(&mut skipped).unwrap();
        assert_eq!(skipped, Vec::<String>::new());
        words
    }

    #[test]
    fn a_save_that_fails_for_one_profile_names_it_and_saves_the_rest() {
        let d = data();
        let k = |scope: &str| for_one(scope, "SmartRoe", key("K", &[]));
        let changes = [for_all("SmartGunRose", key("R", &[])), k("merc"), k("zombies")];
        let why = crate::setup::copy::fail_writes_of("merc.json", || save(d.path(), &changes)).unwrap_err();
        assert!(why.starts_with("The keys of merc are not saved: ") && why.ends_with(" The other changes are saved."), "{why}");
        assert!(read(d.path()).unwrap().all.contains_key("SmartGunRose"));
        assert_eq!((own(d.path(), "merc").len(), own(d.path(), "zombies").len()), (0, 1));
        // Nothing else was to be saved.
        let why = crate::setup::copy::fail_writes_of("merc.json", || save(d.path(), &[k("merc")])).unwrap_err();
        assert!(why.starts_with("The keys of merc are not saved: ") && !why.contains("other changes"), "{why}");
    }

    #[test]
    fn what_is_saved_is_read_again() {
        let d = data();
        assert_eq!(read(d.path()).unwrap(), Choices::default(), "no file yet");
        save(
            d.path(),
            &[
                for_all("SmartGunRose", key("R", &["ToggleTeamHold"])),
                for_one("vanilla", "RegroupOnMe", Some(Want::NoKey)),
                for_one("zombies", "SmartGunRose", key("GreySlash", &[])),
                for_all("screenshot", key("ScrollLock", &[])),
                for_all("panel", Some(Want::NoKey)),
            ],
        )
        .unwrap();
        let c = read(d.path()).unwrap();
        let word = |want: Option<Want>, n| Word { want: want.unwrap(), n };
        assert_eq!(c.all, Words::from([("SmartGunRose", word(key("R", &["ToggleTeamHold"]), 2))]));
        assert_eq!(c.vanilla, Words::from([("RegroupOnMe", word(Some(Want::NoKey), 2))]));
        assert_eq!(c.window, Window::from([("screenshot", Some(Key::ScrollLock)), ("panel", None)]));
        assert_eq!(own(d.path(), "zombies"), Words::from([("SmartGunRose", word(key("GreySlash", &[]), 2))]));
        assert!(own(d.path(), "merc").is_empty());
        let text: Value = serde_json::from_slice(&fs::read(file(d.path())).unwrap()).unwrap();
        assert_eq!(
            text,
            json!({
                "version": 1,
                "all": { "input": { "SmartGunRose": { "key": "R", "over": ["ToggleTeamHold"], "n": 2 } } },
                "vanilla": { "input": { "RegroupOnMe": { "key": null, "n": 2 } } },
                "window": { "screenshot": "ScrollLock", "panel": null }
            }),
            "the form of the spec"
        );
    }

    #[test]
    fn each_save_has_a_higher_number_than_all_there_is() {
        let d = data();
        let save = |c: Change| save(d.path(), &[c]).unwrap();
        let r = || key("R", &[]);
        save(for_all("SmartGunRose", r()));
        save(for_all("SmartGunRose", r()));
        assert_eq!(read(d.path()).unwrap().all["SmartGunRose"].n, 4, "the same key again is a new word");
        save(for_one("merc", "SmartRoe", r()));
        save(for_one("zombies", "SmartRoe", Some(Want::AsForAll)));
        assert_eq!(own(d.path(), "zombies")["SmartRoe"], Word { want: Want::AsForAll, n: 8 });
        // A start of vanilla has seen a change in the game.
        let note = d.path().join("overlay/Save/Profiles/user.ini.rs3-keys");
        fs::create_dir_all(note.parent().unwrap()).unwrap();
        fs::write(&note, r#"{"cur":{"seen":40,"game":{"SmartRoe":{"key":"K","n":40}}}}"#).unwrap();
        save(for_all("SmartRoe", r()));
        assert_eq!(read(d.path()).unwrap().all["SmartRoe"].n, 42);
    }

    /// Only a number typed in by hand is ever that high.
    #[test]
    fn no_choice_is_saved_that_could_not_be_the_newest() {
        let d = data();
        let typed = |n: u64| {
            let text = json!({ "version": 1, "all": { "input": { "SmartRoe": { "key": "K", "n": n } } } }).to_string();
            fs::write(file(d.path()), &text).unwrap();
            text
        };
        let save = || save(d.path(), &[for_all("SmartGunRose", key("R", &[]))]);
        for n in [TOO_HIGH - 3, TOO_HIGH - 2, TOO_HIGH - 1] {
            let text = typed(n);
            assert!(save().unwrap_err().contains(&n.to_string()));
            assert_eq!(fs::read_to_string(file(d.path())).unwrap(), text);
        }
        for (n, next) in [(TOO_HIGH - 4, TOO_HIGH - 2), (TOO_HIGH, 2), (u64::MAX, 2)] {
            typed(n);
            save().unwrap();
            assert_eq!(read(d.path()).unwrap().all["SmartGunRose"].n, next);
        }
    }

    #[test]
    fn a_change_in_the_game_is_newer_than_every_choice() {
        assert_eq!(after(4), 5);
        let last_choice = TOO_HIGH - 2;
        let n = after(last_choice);
        assert!(n > last_choice && bounded(n) == n && after(n) == n);
    }

    #[test]
    fn a_word_can_be_taken_back() {
        let d = data();
        let save = |c: Change| save(d.path(), &[c]).unwrap();
        let before = fs::read(d.path().join("mod-profiles/merc.json")).unwrap();
        save(for_one("merc", "SmartRoe", key("K", &[])));
        save(for_one("merc", "SmartRoe", None));
        assert_eq!(fs::read(d.path().join("mod-profiles/merc.json")).unwrap(), before);
        save(for_all("panel", key("F9", &[])));
        save(for_all("panel", None));
        assert!(read(d.path()).unwrap().window.is_empty());
    }

    #[test]
    fn what_this_version_does_not_know_stays_in_the_files() {
        let d = data();
        let old = json!({
            "version": 1, "extra": 5,
            "all": {
                "input": {
                    "SmartNext": { "key": "K", "n": 9 }, "SmartRoe": { "key": "Hyper", "n": 3 },
                    "smartgunrose": { "key": "R", "over": ["Reload"], "n": 1, "held": true }, "SmartGoRose": 7,
                    "SmartCommand": { "key": "F4", "n": 2 }
                },
                "planning": { "MoveUp": { "key": "W", "n": 2 } }
            },
            "window": { "zoom": "F3", "panel": "N", "screenshot": "F8" }
        });
        fs::write(file(d.path()), old.to_string()).unwrap();
        let c = read(d.path()).unwrap();
        assert_eq!(c.all.keys().collect::<Vec<_>>(), [&"SmartGunRose"]);
        assert_eq!(c.window, Window::from([("screenshot", Some(Key::F8))]));
        assert_eq!(c.skipped.len(), 6, "{:?}", c.skipped);
        save(d.path(), &[for_all("SmartGunRose", key("K", &[]))]).unwrap();
        let mut want = old;
        want["all"]["input"].as_object_mut().unwrap().remove("smartgunrose");
        want["all"]["input"]["SmartGunRose"] = json!({ "key": "K", "n": 11, "held": true });
        let now: Value = serde_json::from_slice(&fs::read(file(d.path())).unwrap()).unwrap();
        assert_eq!(now, want);
    }

    #[test]
    fn a_file_that_cannot_be_used_is_never_written() {
        let d = data();
        for bad in ["{\"version\": 2}", "{}", "{ \"version\": 1", "[]", "{\"version\":1,\"all\":3}", ""] {
            fs::write(file(d.path()), bad).unwrap();
            assert!(read(d.path()).is_err(), "{bad}");
            let e = save(d.path(), &[for_all("SmartRoe", key("K", &[])), for_one("merc", "SmartRoe", Some(Want::NoKey))]);
            assert!(e.is_err(), "{bad}");
            assert_eq!(fs::read_to_string(file(d.path())).unwrap(), bad);
            assert!(own(d.path(), "merc").is_empty(), "and nothing else");
        }
        fs::remove_file(file(d.path())).unwrap();
        // The same for the keys in a profile's file, which itself still loads.
        let path = d.path().join("mod-profiles/merc.json");
        let text = r#"{"name":"merc","mod_keyword":"X","layers":[],"keys":[1]}"#;
        fs::write(&path, text).unwrap();
        assert!(save(d.path(), &[for_all("SmartRoe", key("K", &[])), for_one("merc", "SmartRoe", None)]).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        assert!(!file(d.path()).exists());
    }

    #[test]
    fn a_save_that_fails_leaves_the_old_file() {
        let d = data();
        save(d.path(), &[for_all("SmartRoe", key("K", &[]))]).unwrap();
        let old = fs::read(file(d.path())).unwrap();
        let again = || save(d.path(), &[for_all("SmartRoe", key("J", &[]))]);
        assert!(crate::setup::copy::fail_writes_of("keys.json", again).unwrap_err().contains("keys.json"));
        assert_eq!(fs::read(file(d.path())).unwrap(), old);
    }

    #[test]
    fn nothing_is_saved_while_the_game_runs() {
        let d = data();
        let _playing = profiles::begin(d.path()).unwrap();
        let e = save(d.path(), &[for_all("SmartRoe", key("K", &[]))]).unwrap_err();
        assert!(e.starts_with("The game is running"), "{e}");
        assert!(!file(d.path()).exists());
    }

    #[test]
    fn the_other_choices_for_a_profile_stay() {
        let d = data();
        save(d.path(), &[for_one("merc", "SmartRoe", key("K", &[]))]).unwrap();
        save(d.path(), &[for_one("merc", "SmartGoRose", key("J", &[]))]).unwrap();
        assert!(ModProfile::load(d.path(), "merc").unwrap().original_hud);
        profiles::set_original_hud(d.path(), "merc", false).unwrap();
        assert_eq!(own(d.path(), "merc").len(), 2);
        assert!(!d.path().join("settings.toml").exists());
        assert!(save(d.path(), &[for_one("nobody", "SmartRoe", None)]).is_err());
    }
}
