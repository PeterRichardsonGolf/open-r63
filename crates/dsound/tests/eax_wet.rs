//! The reverb send of a 3D source against distance (2026-12-11). As with DSOAL on
//! OpenAL Soft, the wet path does not take the dry distance attenuation: it takes the listener
//! block's room rolloff (inverse distance; 0, the shipped blocks' value, is none) and the EFX
//! automatic send decay, which brings back what the dry path lost, less 60 dB over DecayTime x
//! the speed of sound.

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
    b: u32,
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
        dsound::install(&mut m, Box::new(dsound::NullSink::default()));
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
            b,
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
