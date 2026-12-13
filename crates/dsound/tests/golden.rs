//! Pins the mixer's output and every voice's parameters for one synthetic scene played through
//! the COM API, so the parameter and mixing paths can be optimised without changing the audio.
//!
//! The scene covers 8 and 16-bit data, mono, stereo and 3 channels, one-shots and loops, a
//! duplicate that outlives its parent, a streamed loop refilled while it plays (and starved),
//! 3D buffers in normal, head-relative and disabled modes, listener moves and turns, volume,
//! pan, frequency, play position, stop and replay. It runs twice: in frame mode (`pump` mixes
//! into a sink) and in real-time mode (a device renders the engine; `end_frame` once a tick).
//!
//! After every step the test records each voice's parameters, cursor and play state (compared
//! bit for bit) and the samples mixed during the step (compared within 1e-6: the engine sums
//! its voices in hash-map order, so the last bit of a sum of several voices may differ).
//!
//! `RS3_BLESS_GOLDEN=1` rewrites the golden files instead of comparing.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dsound::engine::Engine;
use guest_mem::GuestMemory;
use win_api::testing::{scratch, stdcall};
use x86_jit::Machine;

const DS: &str = "com:IDirectSound8";
const BUF: &str = "com:IDirectSoundBuffer8";
const B3D: &str = "com:IDirectSound3DBuffer";
const LIS: &str = "com:IDirectSound3DListener";

/// The engine ids the scene can create (sequential from 1).
const MAX_ID: u32 = 16;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Frame,
    Realtime,
}

/// Collects everything mixed in frame mode.
struct Capture(Arc<Mutex<Vec<f32>>>);

impl dsound::Sink for Capture {
    fn push(&mut self, samples: &[f32]) {
        self.0.lock().unwrap().extend_from_slice(samples);
    }
}

struct Scene {
    m: Machine,
    mode: Mode,
    engine: Engine,
    captured: Arc<Mutex<Vec<f32>>>,
    /// Reusable guest out-parameter slots.
    slots: [u32; 4],
    params: Vec<u32>,
    samples: Vec<f32>,
    rng: u32,
    _root: TempDir,
}

/// The scene's game and overlay folders, removed when it ends.
struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn call(m: &mut Machine, dll: &str, name: &str, args: &[u32]) -> u32 {
    stdcall(m, dll, name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn guid(d1: u32) -> Vec<u8> {
    let mut g = d1.to_le_bytes().to_vec();
    g.extend(0x4981u16.to_le_bytes());
    g.extend(0x11CEu16.to_le_bytes());
    g.extend([0xA5, 0x21, 0x00, 0x20, 0xAF, 0x0B, 0xE5, 0x60]);
    g
}

fn f(x: f32) -> u32 {
    x.to_bits()
}

impl Scene {
    fn new(mode: Mode) -> Self {
        let root = std::env::temp_dir().join(format!(
            "rs3-dsound-golden-{}-{:?}",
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
        let engine = Engine::new();
        let captured = Arc::new(Mutex::new(Vec::new()));
        match mode {
            Mode::Frame => {
                dsound::install_engine(&mut m, Box::new(Capture(captured.clone())), engine.clone());
                // The calls that mix up to "now" (Play, Stop, GetStatus, GetCurrentPosition)
                // never mix: only `pump` does, by exact frame counts.
                dsound::freeze_clock(&mut m);
            }
            Mode::Realtime => dsound::install_realtime(&mut m, engine.clone()),
        }
        let slots = [0; 4].map(|_| scratch(&mut m, &[0u8; 4]));
        Self {
            m,
            mode,
            engine,
            captured,
            slots,
            params: Vec::new(),
            samples: Vec::new(),
            rng: 0x1234_5678,
            _root: TempDir(root),
        }
    }

    fn read(&self, p: u32) -> u32 {
        self.m.mem().read_u32(p).unwrap()
    }

    fn device(&mut self) -> u32 {
        let p = self.slots[0];
        assert_eq!(
            call(&mut self.m, "dsound.dll", "DirectSoundCreate8", &[0, p, 0]),
            0
        );
        let ds = self.read(p);
        assert_eq!(
            call(&mut self.m, DS, "SetCooperativeLevel", &[ds, 0x10000, 2]),
            0
        );
        ds
    }

    /// The primary buffer (PRIMARYBUFFER | CTRL3D) and its listener.
    fn listener(&mut self, ds: u32) -> u32 {
        let desc: Vec<u8> = [36u32, 0x11, 0, 0, 0, 0, 0, 0, 0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let desc = scratch(&mut self.m, &desc);
        let p = self.slots[0];
        assert_eq!(
            call(&mut self.m, DS, "CreateSoundBuffer", &[ds, desc, p, 0]),
            0
        );
        let prim = self.read(p);
        let g = scratch(&mut self.m, &guid(0x279A_FA84));
        assert_eq!(call(&mut self.m, BUF, "QueryInterface", &[prim, g, p]), 0);
        self.read(p)
    }

    /// A secondary PCM buffer filled with pseudo-random samples.
    fn buffer(
        &mut self,
        ds: u32,
        channels: u16,
        bits: u16,
        rate: u32,
        bytes: u32,
        flags: u32,
    ) -> u32 {
        let block = channels * bits / 8;
        let mut wfx = 1u16.to_le_bytes().to_vec();
        wfx.extend(channels.to_le_bytes());
        wfx.extend(rate.to_le_bytes());
        wfx.extend((rate * u32::from(block)).to_le_bytes());
        wfx.extend(block.to_le_bytes());
        wfx.extend(bits.to_le_bytes());
        wfx.extend(0u16.to_le_bytes());
        let wfx = scratch(&mut self.m, &wfx);
        let desc: Vec<u8> = [36u32, flags, bytes, 0, wfx, 0, 0, 0, 0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let desc = scratch(&mut self.m, &desc);
        let p = self.slots[0];
        assert_eq!(
            call(&mut self.m, DS, "CreateSoundBuffer", &[ds, desc, p, 0]),
            0
        );
        let b = self.read(p);
        self.write(b, 0, bytes);
        b
    }

    /// Lock, fill `bytes` from `offset` (wrapping) with pseudo-random data, Unlock.
    fn write(&mut self, b: u32, offset: u32, bytes: u32) {
        let [p1, s1, p2, s2] = self.slots;
        assert_eq!(
            call(
                &mut self.m,
                BUF,
                "Lock",
                &[b, offset, bytes, p1, s1, p2, s2, 0]
            ),
            0
        );
        let regions = [
            (self.read(p1), self.read(s1)),
            (self.read(p2), self.read(s2)),
        ];
        for (ptr, n) in regions {
            let data: Vec<u8> = (0..n).map(|_| self.next_byte()).collect();
            if n > 0 {
                self.m.mem_mut().write_bytes(ptr, &data).unwrap();
            }
        }
        let args = [b, regions[0].0, regions[0].1, regions[1].0, regions[1].1];
        assert_eq!(call(&mut self.m, BUF, "Unlock", &args), 0);
    }

    fn next_byte(&mut self) -> u8 {
        self.rng = self.rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.rng >> 24) as u8
    }

    fn iface3d(&mut self, b: u32) -> u32 {
        let g = scratch(&mut self.m, &guid(0x279A_FA86));
        let p = self.slots[0];
        assert_eq!(call(&mut self.m, BUF, "QueryInterface", &[b, g, p]), 0);
        self.read(p)
    }

    fn duplicate(&mut self, ds: u32, b: u32) -> u32 {
        let p = self.slots[0];
        assert_eq!(
            call(&mut self.m, DS, "DuplicateSoundBuffer", &[ds, b, p]),
            0
        );
        self.read(p)
    }

    fn c(&mut self, iface: &str, name: &str, args: &[u32]) {
        assert_eq!(call(&mut self.m, iface, name, args), 0, "{name}");
    }

    /// Plays `frames` of audio and records the step. Frame mode pumps them; real-time mode
    /// renders them as the device would, after the tick's `end_frame` when `tick` is set.
    fn step(&mut self, frames: u32, tick: bool) {
        match self.mode {
            Mode::Frame => {
                // `pump` takes a duration: whole microseconds that give exactly `frames`.
                let us = (u64::from(frames) * 1_000_000).div_ceil(48_000);
                dsound::pump(&mut self.m, Duration::from_micros(us));
                let mut c = self.captured.lock().unwrap();
                self.samples.extend(c.drain(..));
            }
            Mode::Realtime => {
                if tick {
                    dsound::end_frame(&mut self.m);
                }
                let mut out = vec![0f32; 2 * frames as usize];
                self.engine.render(&mut out);
                self.samples.extend(out);
            }
        }
        for id in 1..=MAX_ID {
            let Some(v) = self.engine.params(id) else {
                continue;
            };
            let pos = self.engine.pos(id).to_bits();
            self.params.extend([
                id,
                v.gains.0.to_bits(),
                v.gains.1.to_bits(),
                v.rate,
                u32::from(v.looping),
                pos as u32,
                (pos >> 32) as u32,
                u32::from(self.engine.playing(id)),
            ]);
        }
        self.params.push(u32::MAX);
    }

    /// The game polls status and cursors every tick: they must not disturb the result.
    fn poll(&mut self, b: u32) {
        let [st, p, w, _] = self.slots;
        self.c(BUF, "GetStatus", &[b, st]);
        self.c(BUF, "GetCurrentPosition", &[b, p, w]);
        let s = self.read(st);
        let pos = self.read(p);
        self.params.extend([0xFFFF_0000, s, pos]);
    }
}

/// The scene: returns (params, samples).
fn play(mode: Mode) -> (Vec<u32>, Vec<f32>) {
    let mut s = Scene::new(mode);
    let ds = s.device();
    let lis = s.listener(ds);
    s.c(LIS, "SetPosition", &[lis, f(0.0), f(0.0), f(0.0), 0]);
    s.c(
        LIS,
        "SetOrientation",
        &[lis, f(0.0), f(0.0), f(1.0), f(0.0), f(1.0), f(0.0), 0],
    );

    // A: 16-bit mono 22050 one-shot, 0.1 s, quieter and panned right.
    let a = s.buffer(ds, 1, 16, 22050, 4410, 0xE0);
    s.c(BUF, "SetVolume", &[a, (-600i32) as u32]);
    s.c(BUF, "SetPan", &[a, 2000]);
    s.c(BUF, "Play", &[a, 0, 0, 0]);
    s.step(331, true);

    // B: 8-bit stereo 11025 loop at a changed frequency.
    let b = s.buffer(ds, 2, 8, 11025, 2205, 0xE0);
    s.c(BUF, "SetFrequency", &[b, 13_000]);
    s.c(BUF, "Play", &[b, 0, 0, 1]);
    s.step(517, true);

    // C: 3D 16-bit mono 44100 loop, placed ahead and right.
    let c = s.buffer(ds, 1, 16, 44100, 8820, 0xF0);
    let c3 = s.iface3d(c);
    s.c(B3D, "SetPosition", &[c3, f(3.0), f(1.0), f(4.0), 0]);
    s.c(B3D, "SetMinDistance", &[c3, f(2.0), 0]);
    s.c(B3D, "SetMaxDistance", &[c3, f(50.0), 0]);
    s.c(BUF, "Play", &[c, 0, 0, 1]);
    s.step(611, true);

    // D: a duplicate of C, head-relative, left and behind.
    let d = s.duplicate(ds, c);
    let d3 = s.iface3d(d);
    s.c(B3D, "SetMode", &[d3, 1, 0]);
    s.c(B3D, "SetPosition", &[d3, f(-2.0), f(0.0), f(-1.0), 0]);
    s.c(BUF, "SetVolume", &[d, (-300i32) as u32]);
    s.c(BUF, "Play", &[d, 0, 0, 1]);
    s.step(289, true);

    // E: 3D with 3D processing disabled: volume and pan only.
    let e = s.buffer(ds, 1, 16, 22050, 3000, 0xF0);
    let e3 = s.iface3d(e);
    s.c(B3D, "SetMode", &[e3, 2, 0]);
    s.c(B3D, "SetPosition", &[e3, f(100.0), f(0.0), f(0.0), 0]);
    s.c(BUF, "SetVolume", &[e, (-1200i32) as u32]);
    s.c(BUF, "SetPan", &[e, (-3000i32) as u32]);
    s.c(BUF, "Play", &[e, 0, 0, 0]);
    s.step(403, true);

    // F: a 16-bit stereo 48000 stream (25 ms loop) the game refills while it plays.
    let fb = s.buffer(ds, 2, 16, 48000, 4800, 0xE0);
    s.c(BUF, "Play", &[fb, 0, 0, 1]);
    s.step(500, true);
    s.write(fb, 0, 2400);
    s.step(700, true);
    s.write(fb, 2400, 2400);
    s.step(600, true);
    s.poll(fb);
    // No refill: it runs past what was written and starves.
    s.step(1500, true);

    // G: 16-bit, 3 channels (the general path); H: 8-bit mono 8000 loop.
    let g = s.buffer(ds, 3, 16, 32000, 6000, 0xE0);
    s.c(BUF, "Play", &[g, 0, 0, 0]);
    let h = s.buffer(ds, 1, 8, 8000, 800, 0xE0);
    s.c(BUF, "SetFrequency", &[h, 9_500]);
    s.c(BUF, "Play", &[h, 0, 0, 1]);
    s.step(377, true);

    // Listener moves and turns; real-time mode renders a span before the tick syncs it.
    s.c(LIS, "SetPosition", &[lis, f(1.0), f(0.5), f(2.0), 1]);
    s.step(250, false);
    s.step(250, true);
    s.c(
        LIS,
        "SetOrientation",
        &[lis, f(1.0), f(0.0), f(0.0), f(0.0), f(1.0), f(0.0), 1],
    );
    s.c(LIS, "CommitDeferredSettings", &[lis]);
    s.step(333, false);
    s.step(333, true);
    s.c(LIS, "SetRolloffFactor", &[lis, f(2.5), 0]);
    s.step(420, true);
    // DS3DLISTENER: size, position, velocity, front, top, distance, rolloff, doppler.
    let mut l = vec![0u8; 64];
    l[0..4].copy_from_slice(&64u32.to_le_bytes());
    for (at, v) in [
        (4, -1.5f32),
        (8, 0.0),
        (12, 3.0),
        (28, 0.0),
        (32, 0.0),
        (36, -1.0),
    ] {
        l[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    for (at, v) in [(44, 1.0f32), (52, 1.0), (56, 0.5), (60, 1.0)] {
        l[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    let l = scratch(&mut s.m, &l);
    s.c(LIS, "SetAllParameters", &[lis, l, 0]);
    s.step(299, false);
    s.step(301, true);
    // The same listener again: nothing moves.
    s.c(LIS, "SetAllParameters", &[lis, l, 0]);
    s.step(211, true);

    // Per-tick traffic: the same volume and frequency again, then real changes; C moves.
    for k in 0..6u32 {
        s.c(BUF, "SetVolume", &[d, (-300i32) as u32]);
        s.c(BUF, "SetFrequency", &[b, 13_000 + 500 * (k % 2)]);
        let x = 3.0 - k as f32 * 0.75;
        s.c(
            B3D,
            "SetPosition",
            &[c3, f(x), f(1.0), f(4.0 - k as f32), 0],
        );
        s.c(BUF, "SetPan", &[h, k * 1500]);
        s.step(97 + 31 * k, k % 2 == 0);
        s.poll(c);
    }

    // DS3DBUFFER for C: position, min 1, max 20, normal mode.
    let mut p = vec![0u8; 64];
    p[0..4].copy_from_slice(&64u32.to_le_bytes());
    for (at, v) in [(4, 0.5f32), (8, 0.0), (12, -6.0), (52, 1.0), (56, 20.0)] {
        p[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    let p = scratch(&mut s.m, &p);
    s.c(B3D, "SetAllParameters", &[c3, p, 0]);
    s.step(359, true);

    // Seek B, stop and restart C, replay the finished one-shot A at a new frequency.
    s.c(BUF, "SetCurrentPosition", &[b, 1000]);
    s.c(BUF, "Stop", &[c]);
    s.step(271, true);
    s.c(BUF, "Play", &[c, 0, 0, 1]);
    s.c(BUF, "SetFrequency", &[a, 30_000]);
    s.c(BUF, "Play", &[a, 0, 0, 0]);
    s.step(463, true);
    s.poll(a);

    // Release C: its duplicate D keeps the shared data and keeps playing.
    s.c(BUF, "Release", &[c]);
    s.step(389, true);
    s.c(BUF, "SetVolume", &[d, (-10000i32) as u32]);
    s.step(150, true);
    s.c(BUF, "SetVolume", &[d, 0]);
    s.c(BUF, "SetPan", &[d, 10000]);
    s.step(640, true);

    // I: a 3D loop. The listener moves, then I moves before the tick: real-time mode pushes I
    // against the new listener at once, while D (head-relative, a 3D buffer that didn't
    // change) keeps its gains until the tick.
    let i = s.buffer(ds, 1, 16, 22050, 4410, 0xF0);
    let i3 = s.iface3d(i);
    s.c(B3D, "SetPosition", &[i3, f(-4.0), f(0.0), f(2.0), 0]);
    s.c(BUF, "Play", &[i, 0, 0, 1]);
    s.step(203, true);
    s.c(
        LIS,
        "SetOrientation",
        &[lis, f(0.0), f(0.0), f(-1.0), f(0.0), f(1.0), f(0.0), 0],
    );
    s.c(LIS, "SetPosition", &[lis, f(-3.0), f(0.0), f(0.0), 0]);
    s.step(150, false);
    s.c(B3D, "SetPosition", &[i3, f(-4.0), f(0.0), f(5.0), 0]);
    s.step(170, false);
    s.step(190, true);

    // The distance factor on its own (it does not enter the gains yet).
    s.c(LIS, "SetDistanceFactor", &[lis, f(0.5), 0]);
    s.step(120, true);

    // J: a one-shot that ends exactly at a render boundary (240 frames at the mix rate).
    let j = s.buffer(ds, 1, 16, 48000, 480, 0xE0);
    s.c(BUF, "Play", &[j, 0, 0, 0]);
    s.step(240, true);
    s.poll(j);
    s.step(100, true);
    (s.params, s.samples)
}

fn golden_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/golden/{name}.bin"))
}

fn encode(params: &[u32], samples: &[f32]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend((params.len() as u32).to_le_bytes());
    b.extend((samples.len() as u32).to_le_bytes());
    for p in params {
        b.extend(p.to_le_bytes());
    }
    for x in samples {
        b.extend(x.to_bits().to_le_bytes());
    }
    b
}

fn decode(b: &[u8]) -> (Vec<u32>, Vec<f32>) {
    let w = |i: usize| u32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap());
    let (np, ns) = (w(0) as usize, w(1) as usize);
    let params = (0..np).map(|i| w(2 + i)).collect();
    let samples = (0..ns).map(|i| f32::from_bits(w(2 + np + i))).collect();
    (params, samples)
}

fn check(name: &str, mode: Mode) {
    let (params, samples) = play(mode);
    let path = golden_path(name);
    if std::env::var_os("RS3_BLESS_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, encode(&params, &samples)).unwrap();
        return;
    }
    let (gp, gs) =
        decode(&std::fs::read(&path).expect("golden file (RS3_BLESS_GOLDEN=1 writes it)"));
    if let Some(i) = (0..params.len().max(gp.len())).find(|&i| params.get(i) != gp.get(i)) {
        let lo = i.saturating_sub(8);
        panic!(
            "{name}: params differ at word {i}: got {:x?}, golden {:x?}",
            &params[lo..(i + 8).min(params.len())],
            &gp[lo..(i + 8).min(gp.len())]
        );
    }
    assert_eq!(samples.len(), gs.len(), "{name}: sample count");
    let (worst, at) = samples
        .iter()
        .zip(&gs)
        .enumerate()
        .map(|(i, (a, b))| ((a - b).abs(), i))
        .fold((0f32, 0), |m, x| if x.0 > m.0 { x } else { m });
    eprintln!("{name}: max sample difference {worst:e} (at {at})");
    assert!(
        worst <= 1e-6,
        "{name}: sample {at} off by {worst}: {} vs {}",
        samples[at],
        gs[at]
    );
    // The scene is not silent, and it clips somewhere (the limiter is in the path).
    assert!(gs.iter().any(|x| x.abs() > 0.5), "{name}: audible");
}

#[test]
fn frame_mode_mix_matches_the_golden() {
    check("mix-frame", Mode::Frame);
}

#[test]
fn realtime_mode_mix_matches_the_golden() {
    check("mix-realtime", Mode::Realtime);
}
