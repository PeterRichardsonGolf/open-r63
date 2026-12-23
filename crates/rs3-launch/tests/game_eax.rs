//! EAX 3 in a real mission (`eax`): vanilla Training > Room Clearing 1
//! with the game's EAX box ticked (`EAX=True` in the overlay's user.ini). Offered, the game sets
//! its listener reverb and the voices send to it; with `eax = false` the game sees no EAX and sets
//! nothing. Game-gated (audio mixed without a device).

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rs3_launch::devenv::guest_reflect::Reflect;
use rs3_launch::soundzones::{SoundZones, world};
use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, play};
use x86_jit::Machine;

fn root() -> PathBuf {
    // Cargo sets it for a run too: a test binary copied to another machine finds its own folder.
    let crate_dir =
        std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").into());
    PathBuf::from(crate_dir).join("../..")
}

fn game_dir() -> PathBuf {
    std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"))
}

/// Whether the test can run. If not, it says so (or fails, with `RS3_REQUIRE_GAME=1`).
fn game_is_there() -> bool {
    let skip = std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1");
    if skip || !game_dir().join("system").is_dir() {
        common::skipped("game_eax", "RS3_SKIP_GAME_TESTS=1 or no game");
        return false;
    }
    true
}

/// The game's `name` with each `key=` line's value replaced, windowed.
fn edited(game: &Path, name: &str, set: &[(&str, &str)]) -> String {
    let text = std::fs::read(game.join("system").join(name)).unwrap();
    String::from_utf8_lossy(&text)
        .lines()
        .map(|l| {
            let found = set.iter().find(|(k, _)| l.split_once('=').is_some_and(|(lk, _)| lk == *k));
            match found {
                Some((k, v)) => format!("{k}={v}"),
                None => l.replace("StartupFullscreen=True", "StartupFullscreen=False"),
            }
        })
        .collect::<Vec<_>>()
        .join("\r\n")
}

fn seed_overlay(game: &Path, overlay: &Path) {
    std::fs::create_dir_all(overlay.join("system")).unwrap();
    std::fs::write(overlay.join("system/RavenShield.ini"), edited(game, "RavenShield.ini", &[])).unwrap();
    let user = edited(game, "DefUser.ini", &[("EAX", "True")]);
    std::fs::create_dir_all(overlay.join("Save/Profiles")).unwrap();
    std::fs::write(overlay.join("Save/Profiles/user.ini"), user).unwrap();
}

fn run(offered: bool, rooms: bool) -> dsound::EaxStatus {
    let (eax, mixed) = run_counting(offered, rooms);
    eprintln!(
        "mixed frames: {mixed} ({:.1} s of audio)",
        mixed as f64 / f64::from(dsound::mixer::RATE)
    );
    eax
}

/// A headless run of `script` with the game's EAX box ticked, in an overlay of its own.
fn config(name: &str, script: &str) -> PlayConfig {
    let game = game_dir();
    let overlay = root().join(".run/tests").join(name);
    let _ = std::fs::remove_dir_all(&overlay);
    seed_overlay(&game, &overlay);
    let script = Script::parse(script).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = true;
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    cfg
}

/// The EAX status and the engine's mixed frames at the last frame.
fn run_counting(offered: bool, rooms: bool) -> (dsound::EaxStatus, u64) {
    let mut cfg = config(
        &format!("eax-{offered}-{rooms}"),
        include_str!("scripts/eax_mission.txt"),
    );
    cfg.settings.eax = offered;
    cfg.settings.eax_rooms = rooms;
    let seen = Arc::new(Mutex::new((dsound::EaxStatus::default(), 0u64)));
    let s = seen.clone();
    cfg.frame_probe = Some(FrameProbe::new(move |_, m| {
        *s.lock().unwrap() = (dsound::eax_status(m), dsound::stats(m).mixed_frames)
    }));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    *seen.lock().unwrap()
}

#[test]
fn the_game_sets_its_reverb_when_eax_is_offered() {
    if !game_is_there() {
        return;
    }
    let on = run(true, true);
    eprintln!("eax offered: {on:?}");
    assert!(on.enabled && on.listener_sets > 0, "the game set its listener reverb");
    assert!(on.voices_sending > 0, "voices send to it");
    assert!(on.reverb_us > 0, "the reverb ran");
    assert!(
        on.rooms && on.room_lookups > 0 && on.listener_room.is_some(),
        "the listener's room is found"
    );
    let all_one = run(true, false);
    eprintln!("eax_rooms off: {all_one:?}");
    assert!(
        all_one.enabled && all_one.reverb_us > 0,
        "the reverb itself does not need it"
    );
    assert!(
        !all_one.rooms && all_one.room_lookups == 0 && all_one.playing_other_room == 0,
        "nothing is looked up"
    );
    let off = run(false, true);
    eprintln!("eax not offered: {off:?}");
    assert!(!off.enabled && off.listener_sets == 0, "no EAX: the game sets nothing");
}

/// An actor's `Location` and its own `Region`: the zone actor and the zone's number.
fn place(r: &Reflect, m: &mut Machine, actor: u32) -> Option<([f32; 3], u32, u8)> {
    let class = r.class_of(m, actor)?;
    let (location, region) = (
        r.find_struct(m, class, "Location")?,
        r.find_struct(m, class, "Region")?,
    );
    let at = r.read_vec3(m, actor, location)?;
    Some((
        at,
        m.mem().read_u32(actor + region).ok()?,
        m.mem().read_u8(actor + region + 8).ok()?,
    ))
}

/// The `m_SoundZone` of a zone actor.
fn sound_zone(r: &Reflect, m: &mut Machine, zone: u32) -> Option<u32> {
    let class = r.class_of(m, zone)?;
    let at = r.find_property(m, class, "m_SoundZone")?.offset;
    m.mem().read_u8(zone + at).ok().map(u32::from)
}

fn player_pawn(r: &Reflect, m: &mut Machine) -> Option<u32> {
    r.objects_of_class(m, "PlayerController")
        .into_iter()
        .find_map(|(pc, class)| {
            let p = r.find_property(m, class, "Pawn")?;
            r.read_ref(m, pc, &p)
        })
}

fn put_player(r: &Reflect, m: &mut Machine, to: [f32; 3]) {
    let pawn = player_pawn(r, m).expect("the player has a pawn");
    let class = r.class_of(m, pawn).unwrap();
    let at = pawn + r.find_struct(m, class, "Location").unwrap();
    for (k, v) in to.into_iter().enumerate() {
        m.mem_mut()
            .write_u32(at + 4 * k as u32, v.to_bits())
            .unwrap();
    }
}

#[derive(Default)]
struct Rooms {
    /// Actors compared with their own `Region`, those that differ, and the sound zones met.
    actors: usize,
    wrong: Vec<String>,
    zones: std::collections::BTreeSet<u32>,
    /// The furthest the listener was from the player's pawn while the game played.
    listener_off: f32,
    /// Sounds at a pawn's place whose pawn is, by the game, in the listener's sound zone or in
    /// another: how many, and how many of them were not counted so.
    beside: (usize, usize),
    elsewhere: (usize, usize),
    /// Every one not in the zone of its pawn at that moment.
    off: Vec<String>,
    /// The heights of the pawns those sounds were at.
    heights: Vec<f32>,
    last: dsound::EaxStatus,
    /// The time each frame of the mission took for the rooms, microseconds, with its number.
    cost: Vec<(u64, u64)>,
}

/// Room-aware echo against the game's own answers: the zone found at an actor's place is the
/// actor's `Region`, the listener is where the player's pawn is, and a sound at a pawn counts as
/// in the same room or another as the two pawns' own zones say.
#[test]
fn sounds_are_in_the_rooms_the_game_says() {
    if !game_is_there() {
        return;
    }
    let mut cfg = config("eax-rooms", include_str!("scripts/eax_rooms.txt"));
    let seen = Arc::new(Mutex::new(Rooms::default()));
    let s = seen.clone();
    let mut readers: Option<(Reflect, SoundZones)> = None;
    // Where each playing sound was a frame ago.
    let mut before_now = std::collections::HashMap::<u32, [f32; 3]>::new();
    cfg.frame_probe = Some(FrameProbe::new(move |f, m| {
        let mut s = s.lock().unwrap();
        let before = s.last.room_us;
        s.last = dsound::eax_status(m);
        let cost = s.last.room_us - before;
        if f < 600 {
            return;
        }
        s.cost.push((cost, f));
        let voices = dsound::playing_3d(m);
        let now = voices.iter().map(|v| (v.id, world(v.pos))).collect();
        let last = std::mem::replace(&mut before_now, now);
        let (r, zones) = readers.get_or_insert_with(|| {
            let r = Reflect::new(m).expect("the script objects can be read");
            let engine = r.objects_of_class(m, "GameEngine")[0].0;
            let zones = SoundZones::new(m, engine).expect("the zones can be read");
            (r, zones)
        });
        if f == 600 {
            // Things that stand or walk in the world. (An attached weapon keeps an old `Region`.)
            for class in ["NavigationPoint", "R6Pawn"] {
                for (a, _) in r.objects_of_class(m, class) {
                    let Some((at, zone, number)) = place(r, m, a) else {
                        continue;
                    };
                    // The empty start level's actors are still loaded; the zones are the mission's.
                    let name = r.describe(m, a).unwrap_or_default();
                    if !name.starts_with("Oil_Refinery.") || number == 0 {
                        continue;
                    }
                    s.actors += 1;
                    match zones.at(m, at) {
                        Some(z) if (z.actor, z.number) == (zone, number) => {
                            _ = s.zones.insert(u32::from(z.sound_zone))
                        }
                        z => s
                            .wrong
                            .push(format!("{name} at {at:?}: {z:?}, the game says {number}")),
                    }
                }
            }
        }
        // Into the air of a big hall, with terrorists in it and in the rooms around: the start is
        // too far from every sound of another zone. He falls to the floor by the game's own
        // physics, which gives his pawn its `Region`.
        if (601..=605).contains(&f) {
            put_player(r, m, [3900.0, 300.0, 0.0]);
        }
        if f < 800 {
            return;
        }
        // The rooms were looked up at the end of the last frame, so only pawns that stand still
        // for the moment of the comparison count: within 1 unit of the sound.
        let Some((at, zone, _)) = player_pawn(r, m).and_then(|p| place(r, m, p)) else {
            return;
        };
        let ear = world(dsound::listener_position(m).unwrap());
        let distance = |a: [f32; 3], b: [f32; 3]| {
            a.iter()
                .zip(&b)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f32>()
                .sqrt()
        };
        if distance(at, ear) > 1.0 {
            s.listener_off = s.listener_off.max(distance(at, ear));
            return;
        }
        if voices.is_empty() {
            return;
        }
        let here = sound_zone(r, m, zone);
        let pawns: Vec<_> = r
            .objects_of_class(m, "R6Pawn")
            .into_iter()
            .filter_map(|(p, _)| place(r, m, p))
            .collect();
        for v in voices {
            let Some(p) = pawns.iter().find(|p| distance(p.0, world(v.pos)) < 1.0) else {
                continue;
            };
            let there = sound_zone(r, m, p.1);
            let same = here == there;
            // By the design a sound is looked up again only after 50 units, so just past a
            // border it still counts as where it came from. That holds for where it was at the
            // end of the last frame: this frame's move, seen here already, can be a long one.
            // (A sound that started since was looked up where it is.)
            let near = |at: [f32; 3]| {
                distance(at, p.0) < 50.0 || last.get(&v.id).is_some_and(|&l| distance(at, l) < 50.0)
            };
            let looked_up = v.room_at.map(world);
            let late = v.room != there;
            let fresh = |at: [f32; 3]| zones.at(m, at).map(|z| u32::from(z.sound_zone));
            let right = v.room.is_some()
                && fresh(p.0) == there
                && looked_up.is_some_and(|at| fresh(at) == v.room && near(at))
                && (late || same == (v.room == s.last.listener_room));
            if late || !right {
                let place = format!(
                    "frame {f} sound {} at {:?}: {:?} from {looked_up:?}, the game says {there:?}, right {right}",
                    v.id, p.0, v.room
                );
                s.off.push(place);
            }
            let c = if same {
                &mut s.beside
            } else {
                &mut s.elsewhere
            };
            c.0 += 1;
            c.1 += usize::from(!right);
            s.heights.push(p.0[2]);
        }
    }));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let s = seen.lock().unwrap();
    let heights = s
        .heights
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), &z| (lo.min(z), hi.max(z)));
    eprintln!(
        "{} actors in sound zones {:?}, {} wrong: {:#?}",
        s.actors,
        s.zones,
        s.wrong.len(),
        s.wrong
    );
    eprintln!("not in the zone of their pawn just then: {:#?}", s.off);
    eprintln!("listener at most {:.1} units off the pawn", s.listener_off);
    eprintln!(
        "sounds (counted, wrong): beside {:?}, elsewhere {:?}, at heights {heights:?}",
        s.beside, s.elsewhere
    );
    let mut cost = s.cost.clone();
    cost.sort_unstable();
    let (n, worst) = (cost.len(), cost.iter().rev().take(5).collect::<Vec<_>>());
    eprintln!(
        "rooms, microseconds a frame: median {}, 99% {}, worst (with the frame) {worst:?} of {n}",
        cost[n / 2].0,
        cost[n * 99 / 100].0
    );
    eprintln!("{:?}", s.last);
    assert!(
        s.actors > 100 && s.zones.len() > 2,
        "enough actors in different sound zones"
    );
    assert!(s.wrong.is_empty(), "every zone is the game's own");
    assert!(
        s.beside.0 > 0 && s.beside.1 == 0,
        "a sound by the player is in the same room"
    );
    assert!(
        s.elsewhere.0 > 0 && s.elsewhere.1 == 0,
        "a sound in another zone is in another room"
    );
    assert!(
        heights.1 - heights.0 > 100.0,
        "at different heights, so the Z axis is checked too"
    );
}
