//! A mission leaves nothing of its map behind: several missions back to back in one process,
//! each left through the menus' own path, and after every level change the guest's object
//! table holds the running map and the menus' `Entry` and nothing else. Needs the game; the
//! run with the Community Edition's mods also needs a data folder with its layers and a launch
//! profile (`RS3_MOD_DATA_DIR`, profile `RS3_MOD_PROFILE`, default `overhaul`) and is skipped
//! without it. See `crates/rs3-launch/src/interactions.rs` for what the mods leave behind.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use rs3_launch::devenv::guest_reflect::{PropKind, Reflect};
use rs3_launch::devenv::objects;
use rs3_launch::mapstart::{self, Chain};
use rs3_launch::modprofile::ModProfile;
use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, play};
use x86_jit::Machine;

const ENTRY: &str = "Entry.MyLevel";
/// `UWindowRootWindow.eGameWidgetID`: the multiplayer menu.
const MULTIPLAYER_WIDGET: u32 = 15;

/// One game at a time: the counts of level changes and collections are the process's.
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game_dir() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let dir = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    assert!(dir.is_dir(), "game files not found: set RS3_GAME_DIR or RS3_SKIP_GAME_TESTS=1");
    Some(dir)
}

/// An `objects` event: (frame, reason, levels, objects).
type Census = (u64, String, Vec<String>, u64);

/// The run's events of this kind.
fn events(session: &Path, kind: &str) -> Vec<serde_json::Value> {
    std::fs::read_to_string(session.join("events.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["kind"] == kind)
        .collect()
}

/// The frames at which the `map` steps asked the game for their map: the menus have to settle first.
fn asked(session: &Path) -> Vec<u64> {
    events(session, "map_start")
        .iter()
        .filter(|v| v["what"].as_str().is_some_and(|w| w.contains("PreloadMapForPlanning")))
        .filter_map(|v| v["frame"].as_u64())
        .collect()
}

/// The run's `objects` events.
fn census(session: &Path) -> Vec<Census> {
    events(session, "objects")
        .iter()
        .map(|v| {
            (
                v["frame"].as_u64().unwrap_or(0),
                v["reason"].as_str().unwrap_or("").to_owned(),
                v["levels"].as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect()).unwrap_or_default(),
                v["objects"].as_u64().unwrap_or(0),
            )
        })
        .collect()
}

/// What a look in the menus found, just before a `map` step.
#[derive(Debug, Clone, Default)]
struct MenuLook {
    frame: u64,
    /// `Root.m_eCurWidgetInUse`.
    widget: Option<u32>,
    /// Each live server list page and what its `OS` holds.
    pages: Vec<String>,
    /// The levels in the object table, before and after a forced collection.
    before: Vec<String>,
    after: Vec<String>,
}

/// The menus' root window: `Console.Root`.
fn menu_root(m: &mut Machine, r: &Reflect) -> Option<u32> {
    let (console, class) = r.objects_of_class(m, "Console").first().copied()?;
    let root = r.find_property(m, class, "Root")?;
    r.read_ref(m, console, &root)
}

/// Opens the server list page the way the main menu's MULTIPLAYER button does.
fn open_server_list(m: &mut Machine) {
    let r = Reflect::probe(m).expect("the reflection reader");
    let root = menu_root(m, &r).expect("the menus' root window");
    // The pack's root window calls the parameter `Page`; the function it overrides has it at the same place.
    mapstart::call(m, &r, root, "ChangeCurrentWidget", &[("widgetID", MULTIPLAYER_WIDGET)]).expect("the server list page");
}

fn look(m: &mut Machine, frame: u64) -> MenuLook {
    let r = Reflect::probe(m).expect("the reflection reader");
    let mut l = MenuLook { frame, before: r.census(m, 1).levels, ..MenuLook::default() };
    if let Some(root) = menu_root(m, &r)
        && let Some(class) = r.class_of(m, root)
        && let Some(p) = r.find_property(m, class, "m_eCurWidgetInUse").filter(|p| p.kind == PropKind::Byte)
    {
        l.widget = r.read(m, root, &p).and_then(|s| s.parse().ok());
    }
    for (page, class) in r.objects_of_class(m, "OpenMultiPlayerWidget") {
        let held = r.find_property(m, class, "OS").and_then(|p| r.read_ref(m, page, &p));
        let held = held.and_then(|o| r.describe(m, o)).unwrap_or_else(|| "nothing".into());
        l.pages.push(format!("{}: {held}", r.describe(m, page).unwrap_or_default()));
    }
    // `LoadMap` collects nothing on the way to the menus, so the map just left is still there.
    // Whether something holds it only a collection can tell.
    objects::exec(m, "OBJ GARBAGE").expect("a collection");
    r.forget();
    l.after = r.census(m, 1).levels;
    l
}

/// Plays `chain`; `looks`: the `map` steps (counted from 0) that a [`look`] precedes by 50 frames;
/// `at_frame` runs at each frame.
fn run(game: &Path, tag: &str, chain: &str, layers: Vec<PathBuf>, start_mod: Option<String>, looks: &[usize], mut at_frame: impl FnMut(u64, &mut Machine) + Send + 'static) -> (PathBuf, Vec<MenuLook>) {
    let base = root().join(".run/tests").join(tag);
    let _ = std::fs::remove_dir_all(&base);
    let script = Script::parse(chain).unwrap();
    let maps: Vec<u64> = script
        .map
        .iter()
        .map(|s| s.frame)
        .chain(script.chain.iter().filter_map(|c| if let Chain::Map(s) = c { Some(s.frame) } else { None }))
        .collect();
    let at: Vec<u64> = looks.iter().map(|&k| maps[k] - 50).collect();
    let mut cfg = PlayConfig::new(game, base.join("overlay"));
    cfg.layers = layers;
    cfg.start_mod = start_mod;
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = if script.shots.is_empty() { RendererKind::Null } else { RendererKind::Wgpu };
    cfg.audio = false;
    cfg.max_frames = Some(script.last_frame() + 100);
    cfg.add_script(&script);
    cfg.data_dir = Some(base.join("data"));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    cfg.frame_probe = Some(FrameProbe::new(move |frame, m| {
        at_frame(frame, m);
        if at.contains(&frame) {
            let l = look(m, frame);
            s.lock().unwrap().push(l);
        }
    }));
    let out = play(cfg);
    let looks = seen.lock().unwrap().clone();
    eprintln!("{tag}: {looks:#?}");
    assert!(out.exit.is_ok(), "{:?}\nrecent: {:x?}", out.exit, out.recent_blocks);
    for (frame, shot) in &out.screenshots {
        if let Some((_, name)) = script.shots.iter().find(|(f, _)| f == frame) {
            let file = std::fs::File::create(base.join(format!("{name}.png"))).unwrap();
            let mut png = png::Encoder::new(file, shot.w, shot.h);
            png.set_color(png::ColorType::Rgba);
            png.write_header().unwrap().write_image_data(&shot.rgba).unwrap();
        }
    }
    (out.session.expect("a session folder"), looks)
}

/// A mission: its map and the frames in which it runs.
type Mission = (String, Range<u64>);

/// The missions of `chain`: each from the frame after its map was `asked` for to the `leave` that ends
/// it (`leave 4` and `leave 6` retry the mission, which stays in its map).
fn missions(chain: &str, asked: &[u64]) -> Vec<Mission> {
    let script = Script::parse(chain).unwrap();
    let mut out: Vec<Mission> = script.map.iter().map(|s| (s.map.clone(), s.frame..u64::MAX)).collect();
    for c in &script.chain {
        match c {
            Chain::Map(s) => out.push((s.map.clone(), s.frame..u64::MAX)),
            Chain::Leave { to: 4 | 6, .. } => {}
            Chain::Leave { frame, .. } => out.last_mut().expect("a mission to leave").1.end = *frame,
        }
    }
    assert_eq!(asked.len(), out.len(), "each map was asked for once: {asked:?}, {out:?}");
    for ((_, frames), &at) in out.iter_mut().zip(asked) {
        assert!(frames.contains(&at), "asked for at {at}, in {frames:?}");
        frames.start = at + 1;
    }
    out
}

/// The objects counted at each load of `map` in these missions. A long stay in the menus has a count of
/// its own, with the map just left still in the table: that is no load, also when it comes while the
/// next `map` step waits for the menus.
fn loads(events: &[Census], map: &str, missions: &[Mission]) -> Vec<u64> {
    let level = format!("{map}.MyLevel");
    events
        .iter()
        .filter(|(frame, reason, levels, _)| reason == "level_change" && levels.contains(&level) && missions.iter().any(|(m, frames)| m == map && frames.contains(frame)))
        .map(|e| e.3)
        .collect()
}

#[test]
fn a_count_in_the_menus_is_no_load() {
    let count = |frame, map: &str, objects| (frame, "level_change".to_owned(), vec![ENTRY.to_owned(), format!("{map}.MyLevel")], objects);
    let events = [
        count(180, "Penthouse", 100),
        // 30 s in the menus: the map just left is still there.
        count(2800, "Penthouse", 130),
        count(3100, "Garage", 200),
        count(6000, "Penthouse", 101),
        count(8800, "Garage", 201),
    ];
    let m = missions(CHAIN, &[45, 2940, 5840, 8740]);
    let name = |map: &str, frames| (map.to_owned(), frames);
    assert_eq!(m, [name("Penthouse", 46..1500), name("Garage", 2941..4400), name("Penthouse", 5841..7300), name("Garage", 8741..u64::MAX)]);
    assert_eq!(loads(&events, "Penthouse", &m), [100, 101]);
    assert_eq!(loads(&events, "Garage", &m), [200, 201]);
    let retry = missions(RETRY, &[45, 5840]);
    assert_eq!(retry, [name("Penthouse", 46..4400), name("Garage", 5841..u64::MAX)], "the retry stays in the mission's map");
}

#[test]
fn a_count_while_the_next_map_waits_for_the_menus_is_no_load() {
    let count = |frame, objects| (frame, "level_change".to_owned(), vec![ENTRY.to_owned(), "Penthouse.MyLevel".to_owned()], objects);
    // The step is at 2900 and asks for its map at 2940; the menus' count comes between them.
    let events = [count(180, 100), count(2930, 130)];
    assert_eq!(loads(&events, "Penthouse", &missions(CHAIN, &[45, 2940, 5840, 8740])), [100], "another map next");
    let twice = "0 map Penthouse game hunt\n1500 leave\n2900 map Penthouse game hunt\n4400 quit\n";
    let events = [count(180, 100), count(2930, 130), count(2940, 131), count(3100, 101)];
    assert_eq!(loads(&events, "Penthouse", &missions(twice, &[45, 2940])), [100, 101], "the same map next");
}

#[test]
fn a_late_count_of_the_last_map_is_no_load_of_it() {
    // Garage has been asked for, and what is counted is still the map before it.
    let late = (2950, "level_change".to_owned(), vec![ENTRY.to_owned(), "Penthouse.MyLevel".to_owned()], 130);
    assert_eq!(loads(&[late], "Penthouse", &missions(CHAIN, &[45, 2940, 5840, 8740])), [0u64; 0]);
}

/// After each level change settles, the table holds `Entry` and the running map only, each time a
/// map is played the same (`times`: each map and how often), and in the menus nothing keeps the
/// map that was left.
fn assert_no_map_left_behind(session: &Path, looks: &[MenuLook], chain: &str, times: &[(&str, usize)]) {
    let events = census(session);
    for (frame, reason, levels, objects) in &events {
        eprintln!("frame {frame} {reason}: {levels:?}, {objects} objects");
    }
    for (frame, _, levels, _) in &events {
        let maps = levels.iter().filter(|l| *l != ENTRY).count();
        assert!(maps <= 1, "frame {frame}: maps left in memory: {levels:?}");
    }
    for l in looks {
        assert_eq!(l.after, [ENTRY], "frame {}, in the menus after a collection (before it: {:?}): {:?}", l.frame, l.before, l.pages);
    }
    let missions = missions(chain, &asked(session));
    for &(map, n) in times {
        let counts = loads(&events, map, &missions);
        assert_eq!(counts.len(), n, "{map}: a count each time it was loaded ({missions:?}): {events:?}");
        let (first, last) = (counts[0], counts[n - 1]);
        assert!(last * 100 <= first * 115, "{map}: objects grew from {first} to {last}");
    }
}

const CHAIN: &str = include_str!("scripts/mission_chain.txt");
const CHAIN_MAPS: [(&str, usize); 2] = [("Penthouse", 2), ("Garage", 2)];
const RETRY: &str = include_str!("scripts/mission_retry_servers.txt");
/// The retry loads nothing: it resets the level it is in.
const RETRY_MAPS: [(&str, usize); 2] = [("Penthouse", 1), ("Garage", 1)];
/// The mission before its retry, and the retry's planning screen, just before its first click.
const RETRY_BEFORE: u64 = 1400;
const RETRY_PLANNING: u64 = 2300;
/// The retried mission runs in these frames.
const RETRY_MISSION: Range<u64> = 2900..4400;
/// In the main menu after the retried mission.
const RETRY_SERVERS: u64 = 5600;

/// The most terrorists the `pawns` events count in these frames.
fn terrorists(session: &Path, frames: Range<u64>) -> u64 {
    events(session, "pawns")
        .iter()
        .filter(|v| v["frame"].as_u64().is_some_and(|f| frames.contains(&f)))
        .filter_map(|v| v["terrorists"]["total"].as_u64())
        .max()
        .unwrap_or(0)
}

/// The layers and mod of the launch profile the pack's runs use; `None` (skip) without one.
fn pack() -> Option<(Vec<PathBuf>, Option<String>)> {
    let Some(data) = std::env::var_os("RS3_MOD_DATA_DIR").map(PathBuf::from) else {
        eprintln!("skipping: RS3_MOD_DATA_DIR is not set");
        return None;
    };
    let name = std::env::var("RS3_MOD_PROFILE").unwrap_or_else(|_| "overhaul".into());
    let profile = ModProfile::load(&data, &name).expect("the launch profile");
    let layers = profile.resolve_layers(&data).expect("its layers");
    Some((layers, Some(profile.mod_keyword.clone())))
}

#[test]
fn vanilla_missions_leave_no_map_behind() {
    let Some(game) = game_dir() else { return };
    let _one = one_at_a_time();
    let (session, looks) = run(&game, "mission-chain-vanilla", CHAIN, Vec::new(), Some("RavenShield".into()), &[2, 3], |_, _| {});
    assert_eq!(looks.len(), 2);
    assert_no_map_left_behind(&session, &looks, CHAIN, &CHAIN_MAPS);
}

#[test]
fn the_overhaul_profile_leaves_no_map_behind() {
    let Some(game) = game_dir() else { return };
    let Some((layers, start_mod)) = pack() else { return };
    let _one = one_at_a_time();
    let (session, looks) = run(&game, "mission-chain-mods", CHAIN, layers, start_mod, &[2, 3], |_, _| {});
    assert_eq!(looks.len(), 2);
    assert_no_map_left_behind(&session, &looks, CHAIN, &CHAIN_MAPS);
}

#[test]
fn a_retry_and_the_server_list_leave_no_map_behind() {
    let Some(game) = game_dir() else { return };
    let Some((layers, start_mod)) = pack() else { return };
    let _one = one_at_a_time();
    let planning = Arc::new(Mutex::new(Vec::new()));
    let p = planning.clone();
    let (session, looks) = run(&game, "mission-retry-servers", RETRY, layers, start_mod, &[1], move |frame, m| match frame {
        RETRY_BEFORE | RETRY_PLANNING => p.lock().unwrap().push((frame, mapstart::planning_is_up(m))),
        RETRY_SERVERS => open_server_list(m),
        _ => {}
    });
    let [menu] = &looks[..] else { panic!("one look: {looks:?}") };
    assert_eq!(*planning.lock().unwrap(), [(RETRY_BEFORE, false), (RETRY_PLANNING, true)], "the retry's planning screen is up");
    assert!(terrorists(&session, RETRY_MISSION) > 0, "the retried mission runs");
    assert_eq!(menu.widget, Some(MULTIPLAYER_WIDGET), "the server list page is open: {menu:?}");
    assert!(!menu.pages.is_empty(), "the pack's page is there: {menu:?}");
    assert_no_map_left_behind(&session, &looks, RETRY, &RETRY_MAPS);
}
