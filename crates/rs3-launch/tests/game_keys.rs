//! The player's keys in the game itself: each function on a key that was given to it in the launcher, its
//! pad button all the same, and what the game's own Options and the launcher do to each other's keys from
//! one start to the next. What a start does with made-up files is in `keys_start.rs`. Game-gated: the
//! Community Edition part needs `RS3_SMART_TARGET_LAYER` and `RS3_CE26_DATA_DIR` (see
//! `game_ce26_menu_keys.rs`).

mod common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rs3_launch::devenv::guest_reflect::Reflect;
use rs3_launch::keys::Keys;
use rs3_launch::keys::choices::{Change, Scope, Want, save};
use rs3_launch::keys::functions::{FUNCTIONS, Page};
use rs3_launch::keys::ini::{binds, decoded};
use rs3_launch::modprofile::ModProfile;
use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, play};
use rs3_pad::Input;
use x86_jit::Machine;

/// A player's folder that stays from one start to the next.
struct Player {
    base: PathBuf,
    game: PathBuf,
    /// The profile, and the layers it plays with. `None`: vanilla.
    pack: Option<(ModProfile, Vec<PathBuf>)>,
}

/// Every key that has this action.
type On = Vec<String>;

impl Player {
    fn new(name: &str, pack: Option<(ModProfile, Vec<PathBuf>)>) -> Self {
        let base = common::root().join(".run/tests").join(name);
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("data")).unwrap();
        if let Some((p, _)) = &pack {
            p.save(&base.join("data")).unwrap();
        }
        let game = std::env::var_os("RS3_GAME_DIR").map_or_else(|| common::root().join("game"), PathBuf::from);
        Self { base, game, pack }
    }

    fn ini(&self) -> PathBuf {
        self.base.join("overlay/Save/Profiles/user.ini")
    }

    /// Gives functions a key for all profiles, as the launcher does.
    fn choose(&self, keys: &[(&str, &str, &[&str])]) {
        self.choose_for(&Scope::All, keys);
    }

    fn choose_for(&self, scope: &Scope, keys: &[(&str, &str, &[&str])]) {
        let changes: Vec<Change> = keys
            .iter()
            .map(|(action, key, over)| Change {
                scope: scope.clone(),
                function: FUNCTIONS.iter().find(|f| f.action == *action).unwrap(),
                want: Some(Want::Key {
                    key: Input::from_ini_name(key).unwrap(),
                    over: over.iter().map(ToString::to_string).collect(),
                }),
            })
            .collect();
        save(&self.base.join("data"), &changes).unwrap();
    }

    /// Restore standard keys, for all profiles.
    fn restore(&self) {
        let orders = FUNCTIONS.iter().filter(|f| f.page == Page::Orders);
        let changes: Vec<Change> =
            orders.map(|function| Change { scope: Scope::All, function, want: None }).collect();
        save(&self.base.join("data"), &changes).unwrap();
    }

    /// Starts the game, plays the script and gives back the game's log.
    fn start(&self, script: &str, pad: Option<&str>, probe: Option<FrameProbe>) -> String {
        let script = Script::parse(script).unwrap();
        let (data, overlay) = (self.base.join("data"), self.base.join("overlay"));
        let mut cfg = PlayConfig::new(&self.game, &overlay);
        let name = self.pack.as_ref().map_or("vanilla", |(p, _)| &p.name);
        let (keys, message) = Keys::read(&data, name);
        assert_eq!(message, None);
        cfg.keys = keys;
        if let Some((p, layers)) = &self.pack {
            cfg.layers = layers.clone();
            cfg.start_mod = Some(p.mod_keyword.clone());
        }
        cfg.backend = Backend::Headless(640, 480);
        cfg.renderer = RendererKind::Null;
        cfg.audio = false;
        cfg.max_frames = Some(script.last_frame() + 30);
        cfg.data_dir = Some(data);
        if let Some(text) = pad {
            let file = self.base.join("pad.txt");
            std::fs::write(&file, text).unwrap();
            cfg.pad_script = Some(file);
        }
        cfg.frame_probe = probe;
        cfg.add_script(&script);
        let out = play(cfg);
        assert!(out.exit.is_ok(), "{:?}", out.exit);
        let log = std::fs::read(overlay.join("system/RavenShield.log")).unwrap_or_default();
        String::from_utf8_lossy(&log).into_owned()
    }

    /// The keys that have `action` in the profile's file now.
    fn on(&self, action: &str) -> On {
        let text = decoded(&std::fs::read(self.ini()).unwrap()).0;
        let mut on: On = binds(&text)
            .iter()
            .filter(|(_, v)| v.to_string().eq_ignore_ascii_case(action))
            .map(|(k, _)| k.to_string())
            .collect();
        on.sort();
        on
    }
}

/// Whether the player's team holds, and whether the pack's radio silence is on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    /// The class of the player's controller.
    class: String,
    holds: bool,
    /// `None`: the class has no such thing.
    silent: Option<bool>,
}

fn look(m: &mut Machine) -> Option<Seen> {
    let r = Reflect::probe(m).ok()?;
    for (o, class) in r.objects_of_class(m, "R6PlayerController") {
        let team = r.find_property(m, class, "m_TeamManager")?;
        let Some(team) = r.read_ref(m, o, &team) else {
            continue;
        };
        let of = r.class_of(m, team)?;
        let holds = r.find_property(m, of, "m_bTeamIsHoldingPosition")?;
        let silent = r.find_property(m, class, "bRadioSilence");
        return Some(Seen {
            class: r.object_name(m, class)?,
            holds: r.read(m, team, &holds)? == "True",
            silent: silent.and_then(|p| r.read(m, o, &p)).map(|v| v == "True"),
        });
    }
    None
}

/// From which frame on it was so.
type Looks = Arc<Mutex<Vec<(u64, Seen)>>>;

fn probe() -> (Looks, FrameProbe) {
    let seen = Looks::default();
    let out = seen.clone();
    let probe = FrameProbe::new(move |frame, m| {
        if frame >= 2300
            && frame.is_multiple_of(5)
            && let Some(s) = look(m)
        {
            let mut out = out.lock().unwrap();
            if out.last().is_none_or(|l| l.1 != s) {
                out.push((frame, s));
            }
        }
    });
    (seen, probe)
}

/// What was seen last before `frame`.
fn before(seen: &Looks, frame: u64) -> Seen {
    let seen = seen.lock().unwrap();
    seen.iter().rev().find(|s| s.0 < frame).unwrap_or_else(|| panic!("nothing seen before {frame}")).1.clone()
}

fn skip(name: &str) -> bool {
    let why = common::skip_reason(false);
    if let Some(why) = &why {
        common::skipped(name, why);
    }
    why.is_some()
}

/// One test, because the game's clock and the settings that it reads belong to the whole program.
#[test]
fn the_players_keys_in_the_game() {
    regroup_works_on_the_key_of_team_hold_in_vanilla();
    every_function_works_on_another_key_in_community_edition();
    the_launcher_and_the_games_options_take_turns();
}

const REGROUP: &str = "RegroupOnMe";
const HOLD: &str = "ToggleTeamHold";
const BANK: &str = "Bank plan Banking House/Mission/BNK_MISSION.pln";

/// Vanilla has one of our functions, and no pad button for it. R loses Team Hold to it.
fn regroup_works_on_the_key_of_team_hold_in_vanilla() {
    if skip("game_keys") {
        return;
    }
    common::fixed_fps(30);
    let me = Player::new("keys-vanilla", None);
    me.choose(&[(REGROUP, "R", &[HOLD])]);
    let (seen, probe) = probe();
    let script = include_str!("scripts/keys_moved.txt").replace("MAP", BANK);
    let keyboard: Vec<&str> =
        script.lines().take_while(|l| !l.starts_with("33")).chain(["2960 quit"]).collect();
    me.start(&keyboard.join("\n"), None, Some(probe));
    let told = format!("{:?}", seen.lock().unwrap());
    assert!(before(&seen, 2900).holds, "H did not hold the team: {told}");
    assert!(!before(&seen, 2950).holds, "R did not call the team back: {told}");
    assert_eq!((me.on(REGROUP), me.on(HOLD)), (vec!["R".to_string()], On::new()));
}

/// All functions of the pack's profile on other keys, a held menu on a mouse button, then the same from
/// the pad. After Restore the pack's own key stays the pack's.
fn every_function_works_on_another_key_in_community_edition() {
    const NAME: &str = "game_keys";
    if skip(NAME) {
        return;
    }
    let Some(data) = std::env::var_os("RS3_CE26_DATA_DIR").map(PathBuf::from) else {
        common::skipped(NAME, "RS3_CE26_DATA_DIR is not set (a data folder whose overhaul profile has the 2.6 layers)");
        return;
    };
    let ours = PathBuf::from(std::env::var_os("RS3_SMART_TARGET_LAYER").expect("checked above"));
    let profile = ModProfile::load(&data, "overhaul").expect("the overhaul profile");
    let layers = profile.resolve_layers(&data).expect("its layers").into_iter();
    let layers = layers.map(|l| if l.ends_with("smart-target") { ours.clone() } else { l }).collect();
    common::fixed_fps(30);
    let me = Player::new("keys-ce26", Some((profile, layers)));
    // The pack's guide puts its zoom of the view on keypad 0.
    std::fs::create_dir_all(me.ini().parent().unwrap()).unwrap();
    std::fs::write(me.ini(), common::bound_user_ini(&me.game, &[("NumPad0", "fov")], None)).unwrap();
    me.choose(&[
        ("SmartTeamRose", "NumPad1", &[]),
        ("SmartGunRose", "Unknown05", &[]),
        ("SmartGearRose", "NumPad2", &[]),
        ("SmartGoRose", "NumPad5", &[]),
        ("SmartCommand", "NumPad6", &[]),
        ("SmartRoseCancel", "NumPad7", &[]),
        ("SmartPointAim", "GreyMinus", &[]),
        ("SmartRoe", "NumPad9", &[]),
        (REGROUP, "R", &[HOLD]),
        ("ToggleRadioSilence", "NumPadPeriod", &[]),
    ]);
    let plan = common::plan_with("keys-ce26", |p| {
        let o = &mut p.teams[0].operatives[0];
        o.weapons[0] = "R6AKM.AKMDescription".into();
        o.bullets[0] = "FMJ".into();
        o.weapon_gadgets[0] = String::new();
    });
    let (seen, probe) = probe();
    let script = include_str!("scripts/keys_moved.txt").replace("MAP", &format!("Bank plan {}", plan.display()));
    let log = me.start(&script, Some(include_str!("scripts/keys_moved.pad")), Some(probe));

    let marks = [
        ("[Cmd] team open", "teams"),
        ("[Cmd] list open", "team"),
        ("[Cmd] list close", "closed"),
        ("gun rose open", "weapon"),
        ("gear rose labels", "gear"),
        ("ROE key refused", "refused"),
        ("point aim now", "aim"),
        ("[SmartTarget] smart command", "quick"),
    ];
    let told: Vec<(&str, &str)> = log
        .lines()
        .filter_map(|l| {
            let roe = l.contains("[SmartTarget] hud:") && l.contains("ROE");
            let of = marks.iter().find(|(w, _)| l.contains(w)).map(|m| m.1);
            Some((of.or(roe.then_some("roe"))?, l))
        })
        .collect();
    let kinds: Vec<&str> = told.iter().map(|t| t.0).collect();
    let keyboard = ["team", "closed", "weapon", "gear", "teams", "closed", "roe", "aim", "aim", "quick"];
    let pad = ["team", "closed", "weapon", "gear", "teams", "closed", "roe", "aim", "quick"];
    assert_eq!(kinds, [&keyboard[..], &pad[..]].concat(), "{told:#?}");
    let told = format!("{:?}", seen.lock().unwrap());
    let silent = [2720, 2780, 2840].map(|f| before(&seen, f).silent);
    assert_eq!(silent, [false, true, false].map(Some), "radio silence: {told}");
    assert!(before(&seen, 2900).holds && !before(&seen, 2950).holds, "regroup on R: {told}");
    assert!(before(&seen, 3460).holds && !before(&seen, 3520).holds, "regroup on the pad: {told}");

    me.restore();
    me.start("300 quit", None, None);
    let on = |action| me.on(action).join(" ");
    assert_eq!((on("fov"), on("SmartGearRose")), ("NumPad0".into(), "GreyPlus".into()));
    assert_eq!((on(HOLD), on(REGROUP), on("SmartGunRose")), ("R".into(), "0".into(), "GreyStar".into()));
}

/// The launcher's word and the one of the game's Options (its `bind` gives the engine the same words), one
/// after the other: the newer one counts, and nothing of the game is lost.
fn the_launcher_and_the_games_options_take_turns() {
    if skip("game_keys") {
        return;
    }
    common::fixed_fps(30);
    let me = Player::new("keys-turns", None);
    let start = || {
        me.start("200 quit", None, None);
        (me.on(REGROUP).join(" "), me.on(HOLD).join(" "))
    };
    let is = |regroup: &str, hold: &str| (regroup.to_string(), hold.to_string());
    assert_eq!(start(), is("0", "R"));
    me.choose(&[(REGROUP, "R", &[HOLD])]);
    assert_eq!(start(), is("R", ""), "chosen in the launcher");
    me.restore();
    assert_eq!(start(), is("0", "R"), "restored");

    me.choose(&[(REGROUP, "R", &[HOLD])]);
    me.start("150 console bind R ToggleTeamHold\n300 quit", None, None);
    assert_eq!(me.on(HOLD), ["R"], "the game did not save the key");
    assert_eq!(start(), is("0", "R"), "set in the game");
    // For all profiles and for vanilla: the reset ends both.
    me.choose(&[(REGROUP, "R", &[HOLD])]);
    me.choose_for(&Scope::Profile("vanilla".into()), &[(REGROUP, "R", &[HOLD])]);
    assert_eq!(start(), is("R", ""), "chosen again");

    me.start(include_str!("scripts/keys_reset.txt"), None, None);
    assert_eq!((me.on(REGROUP), me.on(HOLD)), (On::new(), vec!["R".to_string()]), "the game did not reset its keys");
    assert_eq!(start(), is("0", "R"), "reset in the game");

    me.start("150 console bind Y RegroupOnMe\n300 quit", None, None);
    assert_eq!(start(), is("Y", "R"), "set in the game to a key of its own");
}
