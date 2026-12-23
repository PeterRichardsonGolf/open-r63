//! The reverb send of a 3D source against distance (2026-12-11). As with DSOAL on
//! OpenAL Soft, the wet path does not take the dry distance attenuation: it takes the listener
//! block's room rolloff (inverse distance; 0, the shipped blocks' value, is none) and the EFX
//! automatic send decay, which brings back what the dry path lost, less 60 dB over DecayTime x
//! the speed of sound.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;

use guest_mem::GuestMemory;
use win_api::testing::{scratch, stdcall};
use x86_jit::Machine;

mod blocks;

const DS: &str = "com:IDirectSound8";
const BUF: &str = "com:IDirectSoundBuffer8";
const B3D: &str = "com:IDirectSound3DBuffer";
const KS: &str = "com:IKsPropertySet";
const LISTENER: &str = "com:IDirectSound3DListener";
const RATE: u32 = 48_000;

fn call(m: &mut Machine, dll: &str, name: &str, args: &[u32]) -> u32 {
    stdcall(m, dll, name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn out(m: &mut Machine) -> u32 {
    scratch(m, &[0u8; 4])
}

fn guid_bytes(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> Vec<u8> {
    let mut g = d1.to_le_bytes().to_vec();
    g.extend(d2.to_le_bytes());
    g.extend(d3.to_le_bytes());
    g.extend(d4);
    g
}

/// A device with its listener, one 3D one-shot buffer holding a click, and the buffer's
/// property set (the listener block goes through it), on a frozen clock.
struct Scene {
    m: Machine,
    ds: u32,
    b: u32,
    b3: u32,
    listener: u32,
    engine: dsound::engine::Engine,
    ks: u32,
    looping: bool,
}

/// Where a scene's source is and how its distance counts.
#[derive(Clone, Copy)]
struct Src {
    /// Position: `x` to the listener's right, `z` straight ahead (units).
    x: f32,
    z: f32,
    min: f32,
    max: f32,
    /// The listener's DS3D distance factor (metres per unit) and rolloff factor.
    units: f32,
    rolloff: f32,
}

impl Src {
    fn ahead(z: f32) -> Self {
        Self {
            x: 0.0,
            z,
            min: 1.0,
            max: 1.0e9,
            units: 1.0,
            rolloff: 1.0,
        }
    }
}

impl Scene {
    fn new(src: Src) -> Self {
        let root = std::env::temp_dir().join(format!(
            "rs3-dsound-wet-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(root.join("game/System")).unwrap();
        std::fs::create_dir_all(root.join("overlay")).unwrap();
        let mut m = Machine::new(GuestMemory::new().unwrap()).unwrap();
        win_api::install(
            &mut m,
            win_api::ProcessConfig::new(root.join("game"), root.join("overlay")),
        );
        let engine = dsound::engine::Engine::new();
        dsound::install_engine(
            &mut m,
            Box::new(dsound::NullSink::default()),
            engine.clone(),
        );
        dsound::freeze_clock(&mut m);
        let mm = &mut m;
        let p = out(mm);
        assert_eq!(call(mm, "dsound.dll", "DirectSoundCreate8", &[0, p, 0]), 0);
        let ds = mm.mem().read_u32(p).unwrap();
        assert_eq!(call(mm, DS, "SetCooperativeLevel", &[ds, 0x10000, 2]), 0);
        let primary = buffer(mm, ds, 0x11, 0); // DSBCAPS_PRIMARYBUFFER | CTRL3D
        let listener = query(
            mm,
            primary,
            guid_bytes(
                0x279A_FA84,
                0x4981,
                0x11CE,
                [0xA5, 0x21, 0x00, 0x20, 0xAF, 0x0B, 0xE5, 0x60],
            ),
        );
        assert_eq!(
            call(
                mm,
                LISTENER,
                "SetDistanceFactor",
                &[listener, src.units.to_bits(), 0]
            ),
            0
        );
        assert_eq!(
            call(
                mm,
                LISTENER,
                "SetRolloffFactor",
                &[listener, src.rolloff.to_bits(), 0]
            ),
            0
        );
        // A 0.1 s one-shot 3D buffer (CTRL3D | CTRLVOLUME) holding one click.
        let b = buffer(mm, ds, 0x90, 9600);
        let (p1, s1, p2, s2) = (out(mm), out(mm), out(mm), out(mm));
        assert_eq!(call(mm, BUF, "Lock", &[b, 0, 9600, p1, s1, p2, s2, 0]), 0);
        let ptr = mm.mem().read_u32(p1).unwrap();
        mm.mem_mut()
            .write_bytes(ptr, &20000i16.to_le_bytes())
            .unwrap();
        let (a1, a2) = (
            mm.mem().read_u32(p1).unwrap(),
            mm.mem().read_u32(s1).unwrap(),
        );
        assert_eq!(call(mm, BUF, "Unlock", &[b, a1, a2, 0, 0]), 0);
        let b3 = query(
            mm,
            b,
            guid_bytes(
                0x279A_FA86,
                0x4981,
                0x11CE,
                [0xA5, 0x21, 0x00, 0x20, 0xAF, 0x0B, 0xE5, 0x60],
            ),
        );
        assert_eq!(
            call(mm, B3D, "SetMinDistance", &[b3, src.min.to_bits(), 0]),
            0
        );
        assert_eq!(
            call(mm, B3D, "SetMaxDistance", &[b3, src.max.to_bits(), 0]),
            0
        );
        assert_eq!(
            call(
                mm,
                B3D,
                "SetPosition",
                &[b3, src.x.to_bits(), 0, src.z.to_bits(), 0]
            ),
            0
        );
        let ks = query(
            mm,
            b,
            guid_bytes(
                0x31EF_AC30,
                0x515C,
                0x11D0,
                [0xA9, 0xAA, 0x00, 0xAA, 0x00, 0x61, 0xBE, 0x93],
            ),
        );
        Self {
            m,
            ds,
            b,
            b3,
            listener,
            engine,
            ks,
            looping: false,
        }
    }

    /// Sets the listener block, then lets the reverb's levels (which ramp in from zero) settle.
    fn block(&mut self, words: [u32; 28]) {
        let m = &mut self.m;
        let set = scratch(
            m,
            &guid_bytes(
                0xA8FA_6882,
                0xB476,
                0x11D3,
                [0xBD, 0xB9, 0x00, 0xC0, 0xF0, 0x2D, 0xDF, 0x87],
            ),
        );
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let data = scratch(m, &bytes);
        assert_eq!(call(m, KS, "Set", &[self.ks, set, 1, 0, 0, data, 112]), 0);
        dsound::pump(m, Duration::from_millis(100));
    }

    /// Plays the click looping for `secs` (started on the first call only: a later call lets it
    /// run on, with no new `Play`): the last second of output, interleaved stereo.
    fn play_loop(&mut self, secs: f64) -> Vec<f32> {
        let m = &mut self.m;
        if !self.looping {
            self.looping = true;
            call(m, BUF, "Play", &[self.b, 0, 0, 1]); // DSBPLAY_LOOPING
        }
        for _ in 0..(secs / 0.25).round() as usize {
            dsound::pump(m, Duration::from_millis(250));
        }
        let ring = dsound::recent_audio(m);
        ring[ring.len() - 2 * RATE as usize..].to_vec()
    }

    /// Plays the click: one second of output from it on, interleaved stereo.
    fn click(&mut self) -> Vec<f32> {
        let m = &mut self.m;
        call(m, BUF, "Play", &[self.b, 0, 0, 0]);
        for _ in 0..4 {
            dsound::pump(m, Duration::from_millis(250)); // at most 250 ms a call
        }
        let ring = dsound::recent_audio(m);
        ring[ring.len() - 2 * RATE as usize..].to_vec()
    }
}

/// The output of a click from `src` under the listener block `words`.
fn click(words: [u32; 28], src: Src) -> Vec<f32> {
    let mut s = Scene::new(src);
    s.block(words);
    s.click()
}

fn buffer(m: &mut Machine, ds: u32, flags: u32, bytes: u32) -> u32 {
    let mut wfx = 1u16.to_le_bytes().to_vec();
    wfx.extend(1u16.to_le_bytes());
    wfx.extend(RATE.to_le_bytes());
    wfx.extend((RATE * 2).to_le_bytes());
    wfx.extend(2u16.to_le_bytes());
    wfx.extend(16u16.to_le_bytes());
    wfx.extend(0u16.to_le_bytes());
    let wfx = if bytes == 0 { 0 } else { scratch(m, &wfx) };
    let desc: Vec<u8> = [36u32, flags, bytes, 0, wfx, 0, 0, 0, 0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let desc = scratch(m, &desc);
    let p = out(m);
    assert_eq!(call(m, DS, "CreateSoundBuffer", &[ds, desc, p, 0]), 0);
    m.mem().read_u32(p).unwrap()
}

fn query(m: &mut Machine, obj: u32, iid: Vec<u8>) -> u32 {
    let iid = scratch(m, &iid);
    let p = out(m);
    assert_eq!(call(m, BUF, "QueryInterface", &[obj, iid, p]), 0);
    m.mem().read_u32(p).unwrap()
}

/// Energy in dB of the dry click (the first millisecond; the first reflection comes 7 ms
/// later) and of the wet response (from 5 ms on), per channel.
fn dry_wet_db(x: &[f32]) -> (f64, f64) {
    let e = |a: usize, b: usize| {
        10.0 * (x[2 * a..2 * b]
            .iter()
            .map(|&s| f64::from(s) * f64::from(s))
            .sum::<f64>()
            / 2.0)
            .log10()
    };
    (e(0, 48), e(240, x.len() / 2))
}

/// The FireHangar block with another room rolloff factor and decay time.
fn block(room_rolloff: f32, decay: f32) -> [u32; 28] {
    let mut w = blocks::fire_hangar_words();
    w[26] = room_rolloff.to_bits();
    w[6] = decay.to_bits();
    w
}

/// The EFX automatic send decay, written from its definition: the wet gets the dry distance
/// gain back plus what the dry lost, less 60 dB per DecayTime x 343.3 m of path past the
/// minimum distance.
fn auto_decay(dry: f64, metres: f64, decay: f64) -> f64 {
    dry + (1.0 - dry) * 0.001f64.powf(metres / (decay * 343.3))
}

/// The wet level change (dB) from `near` to `far`, measured, and the change the geometry
/// predicts (the path is linear, so the two agree to a few hundredths of a dB): the dry inverse-distance gain on the clamped distance, the path past the minimum
/// on the true distance times the rolloff and the units, and the room rolloff.
fn wet_drop(words: [u32; 28], near: Src, far: Src) -> (f64, f64) {
    let gain = |s: Src| {
        let d = f64::from(s.x.hypot(s.z));
        let (min, max) = (f64::from(s.min), f64::from(s.max));
        let dc = d.clamp(min, max);
        let inverse = |r: f64| min / (min + r * (dc - min));
        let dry = inverse(f64::from(s.rolloff));
        let metres = (d - min).max(0.0) * f64::from(s.rolloff) * f64::from(s.units);
        let decay = f64::from(f32::from_bits(words[6]));
        inverse(f64::from(f32::from_bits(words[26]))) * auto_decay(dry, metres, decay)
    };
    let (_, a) = dry_wet_db(&click(words, near));
    let (_, b) = dry_wet_db(&click(words, far));
    (a - b, 20.0 * (gain(near) / gain(far)).log10())
}

#[test]
fn the_wet_send_does_not_follow_distance() {
    // Minimum distance 0.5 m, the source at 0.5 and 5 m: the dry falls 20 dB, the wet only by
    // the auto decay over 4.5 m (0.46 dB at 1.49 s; at a 1 m minimum, 1 and 10 m, 0.94 dB).
    let (near, far) = (
        Src {
            min: 0.5,
            ..Src::ahead(0.5)
        },
        Src {
            min: 0.5,
            ..Src::ahead(5.0)
        },
    );
    let (dry1, wet1) = dry_wet_db(&click(block(0.0, 1.49), near));
    let (dry10, wet10) = dry_wet_db(&click(block(0.0, 1.49), far));
    let (drop, want) = wet_drop(block(0.0, 1.49), near, far);
    eprintln!(
        "1x min: dry {dry1:.2} dB, wet {wet1:.2} dB; 10x min: dry {dry10:.2} dB, wet {wet10:.2} dB (wet drop {drop:.2}, expected {want:.2} dB)"
    );
    assert!(
        (dry1 - dry10 - 20.0).abs() <= 1.0,
        "the dry falls about 20 dB: {:.1}",
        dry1 - dry10
    );
    assert!(
        (wet1 - wet10).abs() <= 1.0,
        "the wet stays: {wet1:.1} against {wet10:.1} dB"
    );
    assert!(
        (drop - want).abs() <= 0.05,
        "the wet loses the auto decay only"
    );
}

#[test]
fn a_room_rolloff_factor_attenuates_the_wet() {
    let (drop, want) = wet_drop(block(1.0, 1.49), Src::ahead(1.0), Src::ahead(10.0));
    eprintln!("room rolloff 1: wet falls {drop:.2} dB from 1x to 10x min, expected {want:.2} dB");
    assert!((drop - want).abs() <= 0.05);
}

#[test]
fn auto_decay_attenuates_far_sources() {
    // A short decay and a far source make the decay term large: 100 units at 0.5 m per unit,
    // 49.5 m past the minimum, at DecayTime 0.5 s.
    let (near, far) = (
        Src {
            units: 0.5,
            ..Src::ahead(1.0)
        },
        Src {
            units: 0.5,
            ..Src::ahead(100.0)
        },
    );
    let (drop, want) = wet_drop(block(0.0, 0.5), near, far);
    eprintln!("auto decay: wet falls {drop:.2} dB from 1 to 100 units, expected {want:.2} dB");
    assert!((drop - want).abs() <= 0.05);
}

#[test]
fn the_rolloff_factor_scales_the_auto_decay() {
    // DS3D rolloff 0.5: the dry falls half as fast, and the decay's path is half the distance.
    let (near, far) = (
        Src {
            rolloff: 0.5,
            ..Src::ahead(1.0)
        },
        Src {
            rolloff: 0.5,
            ..Src::ahead(40.0)
        },
    );
    let (drop, want) = wet_drop(block(0.0, 0.5), near, far);
    eprintln!("rolloff 0.5: wet falls {drop:.2} dB from 1 to 40 units, expected {want:.2} dB");
    assert!((drop - want).abs() <= 0.05);
}

#[test]
fn beyond_the_max_distance_the_wet_keeps_decaying() {
    // Max distance 10: the dry stops falling there, the wet's decay does not.
    let at = |z: f32| Src {
        max: 10.0,
        ..Src::ahead(z)
    };
    let (d10, w10) = dry_wet_db(&click(block(0.0, 0.5), at(10.0)));
    let (d30, w30) = dry_wet_db(&click(block(0.0, 0.5), at(30.0)));
    let (drop, want) = wet_drop(block(0.0, 0.5), at(10.0), at(30.0));
    eprintln!(
        "beyond max: dry {d10:.2} / {d30:.2} dB at 10 / 30 units; wet falls {drop:.2} dB, expected {want:.2} dB"
    );
    assert!(
        (d10 - d30).abs() <= 0.01,
        "the dry holds past the max distance"
    );
    assert!(w10 - w30 > 3.0 && (drop - want).abs() <= 0.05);
}

#[test]
fn a_lateral_source_sends_like_one_straight_ahead() {
    // The reverb input does not follow the pan: hard right and straight ahead, same distance.
    let (_, ahead) = dry_wet_db(&click(block(0.0, 1.49), Src::ahead(5.0)));
    let (_, right) = dry_wet_db(&click(
        block(0.0, 1.49),
        Src {
            x: 5.0,
            ..Src::ahead(0.0)
        },
    ));
    eprintln!("wet straight ahead {ahead:.3} dB, hard right {right:.3} dB");
    assert!((ahead - right).abs() <= 0.01);
}

#[test]
fn a_new_block_changes_a_far_sources_send() {
    // A far source loops a click every 0.1 s under a long-decay block; the block changes to a
    // short decay while it plays, with no listener or source move and no new Play: its send
    // must follow the new DecayTime. 1.5 s after the change (the old tail long gone at 0.3 s)
    // the wet must match the short block set from the start.
    let far = Src::ahead(50.0);
    let wet_after = |first: [u32; 28], second: [u32; 28]| {
        let mut s = Scene::new(far);
        s.block(first);
        s.play_loop(1.0);
        s.block(second);
        let x = s.play_loop(1.5);
        // Leave out the dry clicks (the first millisecond of each 0.1 s loop).
        let e: f64 = x
            .chunks(2)
            .enumerate()
            .filter(|(i, _)| i % 4800 >= 48)
            .map(|(_, f)| f64::from(f[0] * f[0] + f[1] * f[1]) / 2.0)
            .sum();
        10.0 * e.log10()
    };
    let (long, short) = (block(0.0, 6.0), block(0.0, 0.3));
    let changed = wet_after(long, short);
    let direct = wet_after(short, short);
    let stayed = wet_after(long, long);
    eprintln!(
        "far looping source wet: long block {stayed:.2} dB, short block {direct:.2} dB, long then short {changed:.2} dB"
    );
    assert!(
        (changed - direct).abs() <= 0.1,
        "the send followed the new block"
    );
}

#[test]
fn close_sources_are_unchanged() {
    // Inside the minimum distance and straight ahead, the dry gains are 1 and the wet is the
    // send, as before this change: the same output as the engine with a send of 1 and dry
    // gains of 1 (straight ahead, the direction gains are sqrt(1/2) x sqrt 2 each).
    let got = click(blocks::fire_hangar_words(), Src::ahead(0.5));
    let g = (0.5f32).sqrt() * std::f32::consts::SQRT_2;
    let e = dsound::engine::Engine::new();
    e.set_reverb(Some(blocks::fire_hangar()));
    let mut bytes = vec![0u8; 9600];
    bytes[0..2].copy_from_slice(&20000i16.to_le_bytes());
    let mut settle = vec![0.0f32; 2 * 4800];
    e.render(&mut settle);
    e.add_voice(
        1,
        dsound::mixer::Format {
            channels: 1,
            bits: 16,
            rate: RATE,
        },
        bytes.len(),
    );
    e.write(1, 0, &bytes);
    e.set_params(
        1,
        dsound::engine::VoiceParams {
            gains: (g.min(1.0), g.min(1.0)),
            rate: RATE,
            looping: false,
            send: g.min(1.0),
            elsewhere: None,
        },
    );
    e.play(1);
    let mut want = vec![0.0f32; 2 * RATE as usize];
    e.render(&mut want);
    let worst = got
        .iter()
        .zip(&want)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    eprintln!("inside min distance: largest difference from the old path {worst:e}");
    assert!(worst <= 1e-6);
}

// Room-aware echo.

/// The rooms a scene's finder answers with (0: unknown) for the listener, at the origin, and for
/// any other place, in which level, and how often it was asked for each.
#[derive(Default)]
struct Rooms {
    /// The level's identity (0: no level).
    level: AtomicU32,
    listener: AtomicU32,
    source: AtomicU32,
    listener_asks: AtomicU32,
    source_asks: AtomicU32,
}

/// Gives the scene a room finder that moves count for from `step` units.
fn with_rooms(s: &mut Scene, listener: u32, source: u32, step: f32) -> Arc<Rooms> {
    let rooms = Arc::new(Rooms {
        level: 1.into(),
        listener: listener.into(),
        source: source.into(),
        ..Rooms::default()
    });
    let (r, l) = (rooms.clone(), rooms.clone());
    dsound::set_room_finder(
        &mut s.m,
        step,
        Box::new(move |_| Some(u64::from(l.level.load(Relaxed))).filter(|&k| k != 0)),
        Box::new(move |_, at| {
            let (room, asks) = if at == [0.0; 3] {
                (&r.listener, &r.listener_asks)
            } else {
                (&r.source, &r.source_asks)
            };
            asks.fetch_add(1, Relaxed);
            Some(room.load(Relaxed)).filter(|&k| k != 0)
        }),
    );
    rooms
}

/// [`click`] with the listener and the source in the given rooms (0: unknown).
fn click_in(listener: u32, source: u32, src: Src) -> Vec<f32> {
    let mut s = Scene::new(src);
    with_rooms(&mut s, listener, source, 1.0);
    s.block(block(0.0, 1.49));
    dsound::end_frame(&mut s.m);
    s.click()
}

fn bits(x: &[f32]) -> Vec<u32> {
    x.iter().map(|v| v.to_bits()).collect()
}

#[test]
fn the_same_or_an_unknown_room_changes_no_sample() {
    let src = Src::ahead(10.0);
    let plain = bits(&click(block(0.0, 1.49), src));
    assert!(bits(&click_in(3, 3, src)) == plain, "the same room");
    assert!(
        bits(&click_in(3, 0, src)) == plain,
        "the source's room is unknown"
    );
    assert!(
        bits(&click_in(0, 3, src)) == plain,
        "the listener's room is unknown"
    );
    assert!(bits(&click_in(0, 0, src)) == plain, "both are unknown");
}

#[test]
fn another_room_sends_10_db_below_the_dry_level() {
    // At the minimum distance the send in the same room is the dry level itself (1), so the wet
    // is 10 dB down; at 10x the minimum the dry is 20 dB lower, and the other room's wet with it.
    // It holds from the sound's first sample (the click): a sound that starts elsewhere does not
    // fade down from the full echo.
    let (near, far) = (Src::ahead(1.0), Src::ahead(10.0));
    let (dry_same, same) = dry_wet_db(&click_in(3, 3, near));
    let (dry1, wet1) = dry_wet_db(&click_in(3, 4, near));
    let (dry10, wet10) = dry_wet_db(&click_in(3, 4, far));
    let (dry10_same, _) = dry_wet_db(&click_in(3, 3, far));
    eprintln!(
        "same room 1x: wet {same:.2} dB; other room 1x: {wet1:.2} dB, 10x: {wet10:.2} dB (dry {dry1:.2} / {dry10:.2} dB)"
    );
    assert!(
        (same - wet1 - 10.0).abs() <= 0.05,
        "1x: {:.2} dB down",
        same - wet1
    );
    assert!(
        (same - wet10 - 30.0).abs() <= 0.05,
        "10x: {:.2} dB down",
        same - wet10
    );
    assert!(
        (dry1, dry10) == (dry_same, dry10_same),
        "the dry sound does not change"
    );
}

#[test]
fn another_room_is_never_louder_than_the_same_room() {
    // A room rolloff and a short decay take a far source's ordinary send below its dry level less 10 dB.
    let wet = |source: u32, rolloff: f32, decay: f32, x: f32| {
        let mut s = Scene::new(Src::ahead(x));
        with_rooms(&mut s, 3, source, 1.0);
        s.block(block(rolloff, decay));
        dsound::end_frame(&mut s.m);
        dry_wet_db(&s.click()).1
    };
    for rolloff in [0.0, 1.0] {
        for decay in [0.1, 1.49] {
            for x in [1.0, 10.0, 20.0] {
                let (same, other) = (wet(3, rolloff, decay, x), wet(4, rolloff, decay, x));
                eprintln!("room rolloff {rolloff}, decay {decay} s, {x}x: same {same:.2} dB, other {other:.2} dB");
                assert!(other <= same + 0.05, "rolloff {rolloff}, decay {decay} s, {x}x");
            }
        }
    }
}

#[test]
fn another_room_keeps_the_buffers_own_room() {
    let wet = |room_mb: i32| {
        let mut s = Scene::new(Src::ahead(5.0));
        with_rooms(&mut s, 3, 4, 1.0);
        s.block(block(0.0, 1.49));
        let set = scratch(
            &mut s.m,
            &guid_bytes(
                0xA8FA_6881,
                0xB476,
                0x11D3,
                [0xBD, 0xB9, 0x00, 0xC0, 0xF0, 0x2D, 0xDF, 0x87],
            ),
        );
        let data = scratch(&mut s.m, &room_mb.to_le_bytes());
        assert_eq!(call(&mut s.m, KS, "Set", &[s.ks, set, 7, 0, 0, data, 4]), 0);
        dsound::end_frame(&mut s.m);
        dry_wet_db(&s.click()).1
    };
    let drop = wet(0) - wet(-600);
    eprintln!("a Room of -600 mB in another room: {drop:.2} dB down");
    assert!((drop - 6.0).abs() <= 0.05);
}

/// Fills the scene's buffer with 11 whole periods of a 110 Hz tone (a loop with no seam).
fn tone(s: &mut Scene) {
    let m = &mut s.m;
    let (p1, s1, p2, s2) = (out(m), out(m), out(m), out(m));
    assert_eq!(call(m, BUF, "Lock", &[s.b, 0, 9600, p1, s1, p2, s2, 0]), 0);
    let ptr = m.mem().read_u32(p1).unwrap();
    let bytes: Vec<u8> = (0..4800)
        .flat_map(|i| {
            ((8000.0 * (2.0 * std::f64::consts::PI * 110.0 * f64::from(i) / 48_000.0).sin()) as i16)
                .to_le_bytes()
        })
        .collect();
    m.mem_mut().write_bytes(ptr, &bytes).unwrap();
    assert_eq!(call(m, BUF, "Unlock", &[s.b, ptr, 9600, 0, 0]), 0);
}

#[test]
fn a_change_of_room_does_not_click_and_takes_50_ms() {
    // A tone plays on while the listener goes to another room and back. What the change adds is
    // the difference to the same run with no change (the dry cancels out): its largest step in
    // each change against its RMS once settled stays within 1.3 times the settled one's (a jump
    // makes it twice that), and it settles only after the 50 ms fade.
    let run = |changes: bool| {
        let mut s = Scene::new(Src::ahead(5.0));
        tone(&mut s);
        let rooms = with_rooms(&mut s, 3, 3, 1.0);
        s.block(block(0.0, 0.3));
        s.play_loop(1.0);
        for room in [4, 3] {
            rooms
                .listener
                .store(if changes { room } else { 3 }, Relaxed);
            dsound::end_frame(&mut s.m);
            for _ in 0..4 {
                dsound::pump(&mut s.m, Duration::from_millis(250));
            }
        }
        let ring = dsound::recent_audio(&s.m);
        ring[ring.len() - 4 * RATE as usize..]
            .iter()
            .step_by(2)
            .map(|&x| f64::from(x))
            .collect::<Vec<_>>()
    };
    let d: Vec<f64> = run(true)
        .iter()
        .zip(run(false))
        .map(|(a, b)| a - b)
        .collect();
    let ms = |t: usize| t * RATE as usize / 1000;
    let rms = |a: usize, b: usize| {
        (d[ms(a)..ms(b)].iter().map(|s| s * s).sum::<f64>() / ms(b - a) as f64).sqrt()
    };
    let step = |a: usize, b: usize| {
        d[ms(a)..ms(b)]
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f64::max)
    };
    let level = rms(800, 1000);
    let steady = step(800, 1000) / level;
    let (away, back) = (step(0, 200) / level, step(1000, 1200) / level);
    let (early, half) = (rms(7, 17) / level, rms(27, 37) / level);
    eprintln!(
        "room change: largest step over the RMS {steady:.4} steady, {away:.4} away, {back:.4} back; level {early:.2} at 5 ms, {half:.2} at 25 ms"
    );
    assert!(level > 1e-4, "the echo changed: {level:e}");
    assert!(away <= 1.3 * steady && back <= 1.3 * steady, "no click");
    assert!(early < 0.35 && half < 0.9, "it fades, not jumps");
}

#[test]
fn rooms_are_looked_up_at_a_start_and_after_a_move() {
    let mut s = Scene::new(Src::ahead(100.0));
    let rooms = with_rooms(&mut s, 3, 4, 50.0);
    let asks = |r: &Rooms| (r.listener_asks.load(Relaxed), r.source_asks.load(Relaxed));
    dsound::end_frame(&mut s.m);
    call(&mut s.m, BUF, "Play", &[s.b, 0, 0, 1]);
    assert_eq!(asks(&rooms), (0, 0), "no reverb: nobody asks");
    s.block(block(0.0, 1.49));
    call(&mut s.m, BUF, "Stop", &[s.b]);
    dsound::end_frame(&mut s.m);
    assert_eq!(asks(&rooms), (1, 0), "a stopped sound is not looked up");
    call(&mut s.m, BUF, "Play", &[s.b, 0, 0, 1]);
    assert_eq!(asks(&rooms), (1, 1), "a sound that starts is, at once");
    let go = |s: &mut Scene, z: f32| {
        assert_eq!(
            call(&mut s.m, B3D, "SetPosition", &[s.b3, 0, 0, z.to_bits(), 0]),
            0
        );
        dsound::end_frame(&mut s.m);
    };
    go(&mut s, 140.0);
    assert_eq!(asks(&rooms), (2, 1), "40 units: not again");
    go(&mut s, 151.0);
    assert_eq!(asks(&rooms), (3, 2), "51 units from the last lookup");
    go(&mut s, 151.0);
    assert_eq!(asks(&rooms), (4, 2), "the listener is asked once a frame");
}

#[test]
fn the_status_counts_the_rooms() {
    let mut s = Scene::new(Src::ahead(5.0));
    s.block(block(0.0, 1.49));
    call(&mut s.m, BUF, "Play", &[s.b, 0, 0, 1]);
    dsound::end_frame(&mut s.m);
    let count = |s: &Scene| {
        let e = dsound::eax_status(&s.m);
        (
            e.rooms,
            e.listener_room,
            e.playing_same_room,
            e.playing_other_room,
            e.playing_unknown_room,
        )
    };
    assert_eq!(count(&s), (false, None, 0, 0, 0), "no finder");
    let rooms = with_rooms(&mut s, 3, 3, 1.0);
    dsound::end_frame(&mut s.m);
    assert_eq!(count(&s), (true, Some(3), 1, 0, 0));
    rooms.listener.store(4, Relaxed);
    dsound::end_frame(&mut s.m);
    assert_eq!(count(&s), (true, Some(4), 0, 1, 0));
    rooms.listener.store(0, Relaxed);
    dsound::end_frame(&mut s.m);
    assert_eq!(count(&s), (true, None, 0, 0, 1));
}

#[test]
fn a_head_relative_source_has_no_room() {
    // Its position is an offset from the listener, not a place in the world.
    let mut s = Scene::new(Src::ahead(5.0));
    let rooms = with_rooms(&mut s, 3, 4, 1.0);
    s.block(block(0.0, 1.49));
    assert_eq!(call(&mut s.m, B3D, "SetMode", &[s.b3, 1, 0]), 0);
    call(&mut s.m, BUF, "Play", &[s.b, 0, 0, 1]);
    dsound::end_frame(&mut s.m);
    assert_eq!(rooms.source_asks.load(Relaxed), 0);
    assert_eq!(dsound::eax_status(&s.m).playing_unknown_room, 1);
}

#[test]
fn a_2d_sound_and_one_with_3d_off_have_no_room() {
    let mut s = Scene::new(Src::ahead(5.0));
    let rooms = with_rooms(&mut s, 3, 4, 1.0);
    s.block(block(0.0, 1.49));
    assert_eq!(call(&mut s.m, B3D, "SetMode", &[s.b3, 2, 0]), 0); // DS3DMODE_DISABLE
    call(&mut s.m, BUF, "Play", &[s.b, 0, 0, 1]);
    let flat = buffer(&mut s.m, s.ds, 0x80, 9600); // CTRLVOLUME alone
    call(&mut s.m, BUF, "Play", &[flat, 0, 0, 1]);
    dsound::end_frame(&mut s.m);
    assert_eq!(rooms.source_asks.load(Relaxed), 0, "neither is looked up");
    let e = dsound::eax_status(&s.m);
    assert_eq!((e.playing_same_room, e.playing_other_room), (0, 0));
    // The buffer made for 3D still sends, by its volume; the 2D one is dry.
    assert_eq!((e.playing_unknown_room, e.playing_sending_2d), (1, 0));
}

#[test]
fn a_sound_placed_after_its_start_gets_the_room_it_was_placed_in() {
    let mut s = Scene::new(Src::ahead(5.0));
    let rooms = with_rooms(&mut s, 3, 4, 1.0);
    s.block(block(0.0, 1.49));
    call(&mut s.m, BUF, "Play", &[s.b, 0, 0, 1]);
    rooms.source.store(3, Relaxed);
    let z = 60.0f32.to_bits();
    assert_eq!(call(&mut s.m, B3D, "SetPosition", &[s.b3, 0, 0, z, 0]), 0);
    assert_eq!(
        dsound::playing_3d(&s.m)[0].room,
        Some(4),
        "where it started"
    );
    dsound::end_frame(&mut s.m);
    assert_eq!(found(&s), (Some(3), Some(3)), "by the end of the frame");
    assert_eq!(dsound::eax_status(&s.m).playing_same_room, 1);
}

#[test]
fn a_sound_moved_while_it_was_stopped_starts_in_its_new_room() {
    let mut s = Scene::new(Src::ahead(5.0));
    let rooms = with_rooms(&mut s, 3, 4, 50.0);
    s.block(block(0.0, 1.49));
    call(&mut s.m, BUF, "Play", &[s.b, 0, 0, 1]);
    dsound::end_frame(&mut s.m);
    assert_eq!(found(&s), (Some(4), Some(3)));
    call(&mut s.m, BUF, "Stop", &[s.b]);
    // Less than the finder's step: only the start itself has it looked up again.
    let z = 25.0f32.to_bits();
    assert_eq!(call(&mut s.m, B3D, "SetPosition", &[s.b3, 0, 0, z, 0]), 0);
    rooms.source.store(3, Relaxed);
    dsound::end_frame(&mut s.m);
    let asked = rooms.source_asks.load(Relaxed);
    call(&mut s.m, BUF, "Play", &[s.b, 0, 0, 1]);
    assert_eq!(rooms.source_asks.load(Relaxed), asked + 1, "at once");
    assert_eq!(found(&s), (Some(3), Some(3)));
}

/// The playing sound's room and the listener's, by the status and the voice.
fn found(s: &Scene) -> (Option<u32>, Option<u32>) {
    (
        dsound::playing_3d(&s.m)[0].room,
        dsound::eax_status(&s.m).listener_room,
    )
}

#[test]
fn a_still_sound_gets_a_new_room_in_another_level() {
    let mut s = Scene::new(Src::ahead(5.0));
    let rooms = with_rooms(&mut s, 3, 3, 1.0);
    s.block(block(0.0, 1.49));
    call(&mut s.m, BUF, "Play", &[s.b, 0, 0, 1]);
    dsound::end_frame(&mut s.m);
    assert_eq!(found(&s), (Some(3), Some(3)));
    // The next level, with the sound still playing where it was.
    rooms.level.store(2, Relaxed);
    rooms.listener.store(7, Relaxed);
    rooms.source.store(8, Relaxed);
    dsound::end_frame(&mut s.m);
    assert_eq!(found(&s), (Some(8), Some(7)), "not the old level's room");
    assert_eq!(dsound::eax_status(&s.m).playing_other_room, 1);
    let asked = rooms.source_asks.load(Relaxed);
    dsound::end_frame(&mut s.m);
    assert_eq!(rooms.source_asks.load(Relaxed), asked, "found once");
}

#[test]
fn a_sound_that_started_without_a_level_gets_its_room_when_there_is_one() {
    let mut s = Scene::new(Src::ahead(5.0));
    let rooms = with_rooms(&mut s, 0, 0, 1.0);
    rooms.level.store(0, Relaxed);
    s.block(block(0.0, 1.49));
    call(&mut s.m, BUF, "Play", &[s.b, 0, 0, 1]);
    dsound::end_frame(&mut s.m);
    assert_eq!(found(&s), (None, None), "loading");
    rooms.level.store(1, Relaxed);
    rooms.listener.store(3, Relaxed);
    rooms.source.store(4, Relaxed);
    dsound::end_frame(&mut s.m);
    assert_eq!(found(&s), (Some(4), Some(3)));
}

#[test]
fn the_first_sound_of_a_level_has_the_right_echo_at_once() {
    // Level 2 begins between two frames, and a sound starts before the next one ends: it must
    // not be compared with the listener's room in level 1.
    let mut s = Scene::new(Src::ahead(5.0));
    let rooms = with_rooms(&mut s, 3, 3, 1.0);
    s.block(block(0.0, 1.49));
    dsound::end_frame(&mut s.m);
    rooms.level.store(2, Relaxed);
    rooms.listener.store(7, Relaxed);
    rooms.source.store(7, Relaxed);
    call(&mut s.m, BUF, "Play", &[s.b, 0, 0, 1]);
    assert_eq!(found(&s), (Some(7), Some(7)));
}

/// The playing buffer's gains into the reverb and into the dry mix are between silence and full.
fn assert_gains(s: &Scene, what: &str) {
    let id = dsound::playing_3d(&s.m)[0].id;
    let p = s.engine.params(id).unwrap();
    for g in [p.send, p.reverb_gain(), p.gains.0, p.gains.1] {
        assert!((0.0..=1.0).contains(&g), "{what}: {p:?}");
    }
}

/// Whatever the game sets, no sample that is not a number reaches the reverb: its send stays between
/// silence and full, in the listener's room and in another, and the next good value works.
#[test]
fn odd_numbers_from_the_game_never_reach_the_reverb() {
    const BAD: [f32; 7] = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        -1.0,
        -1.0e30,
        1.0e30,
        f32::MAX,
    ];
    // (interface, method, how many numbers it takes, good ones)
    let setters = [
        (LISTENER, "SetRolloffFactor", 1, 1.0),
        (LISTENER, "SetDistanceFactor", 1, 1.0),
        (LISTENER, "SetPosition", 3, 0.0),
        (LISTENER, "SetOrientation", 6, 0.5),
        (B3D, "SetMinDistance", 1, 1.0),
        (B3D, "SetMaxDistance", 1, 1.0e9),
        (B3D, "SetPosition", 3, 10.0),
    ];
    for source in [1, 2] {
        let mut s = Scene::new(Src::ahead(10.0));
        with_rooms(&mut s, 1, source, 1.0);
        s.block(block(1.0, 1.49));
        s.play_loop(1.0);
        for (iface, method, n, good) in setters {
            for bad in BAD {
                let mut set = |v: f32| {
                    let this = if iface == B3D { s.b3 } else { s.listener };
                    let mut args = vec![v.to_bits(); n + 1];
                    args.insert(0, this);
                    assert_eq!(call(&mut s.m, iface, method, &args), 0);
                    dsound::end_frame(&mut s.m);
                    dsound::pump(&mut s.m, Duration::from_millis(20));
                    assert_gains(&s, &format!("room {source}, {method}({v})"));
                };
                set(bad);
                set(good);
            }
        }
        let after = s.play_loop(1.0);
        assert!(after.iter().all(|x| x.is_finite()));
        assert!(after.iter().any(|&x| x != 0.0), "still playing");
    }
}

/// The same through the calls that set everything at once.
#[test]
fn odd_numbers_in_a_block_of_parameters_are_cleaned_too() {
    let mut s = Scene::new(Src::ahead(10.0));
    s.block(block(1.0, 1.49));
    s.play_loop(1.0);
    for bad in [f32::NAN, f32::NEG_INFINITY, -1.0] {
        let words = scratch(&mut s.m, &bad.to_bits().to_le_bytes().repeat(16));
        let (l, b3) = (s.listener, s.b3);
        assert_eq!(
            call(&mut s.m, LISTENER, "SetAllParameters", &[l, words, 0]),
            0
        );
        dsound::end_frame(&mut s.m);
        assert_gains(&s, &format!("listener {bad}"));
        assert_eq!(call(&mut s.m, B3D, "SetAllParameters", &[b3, words, 0]), 0);
        dsound::end_frame(&mut s.m);
        assert_gains(&s, &format!("buffer {bad}"));
    }
}
