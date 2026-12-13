//! DirectSound 8 COM objects over guest memory, mixed into a recording sink.

use std::time::Duration;

use guest_mem::GuestMemory;
use win_api::testing::{scratch, stdcall};
use x86_jit::Machine;

const DS: &str = "com:IDirectSound8";
const BUF: &str = "com:IDirectSoundBuffer8";
const B3D: &str = "com:IDirectSound3DBuffer";
const LIS: &str = "com:IDirectSound3DListener";
const KS: &str = "com:IKsPropertySet";

struct Env {
    m: Machine,
    _root: std::path::PathBuf,
}

fn env() -> Env {
    let root = std::env::temp_dir().join(format!(
        "rs3-dsound-{}-{:?}",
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
    Env { m, _root: root }
}

fn call(m: &mut Machine, dll: &str, name: &str, args: &[u32]) -> u32 {
    stdcall(m, dll, name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn out(m: &mut Machine) -> u32 {
    scratch(m, &[0u8; 4])
}

fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> Vec<u8> {
    let mut g = d1.to_le_bytes().to_vec();
    g.extend(d2.to_le_bytes());
    g.extend(d3.to_le_bytes());
    g.extend(d4);
    g
}

fn device(m: &mut Machine) -> u32 {
    let p = out(m);
    assert_eq!(call(m, "dsound.dll", "DirectSoundCreate8", &[0, p, 0]), 0);
    let ds = m.mem().read_u32(p).unwrap();
    assert_eq!(call(m, DS, "SetCooperativeLevel", &[ds, 0x10000, 2]), 0);
    ds
}

/// A secondary buffer: 16-bit mono at `rate`, `bytes` long, with `flags` (DSBCAPS_*).
fn buffer(m: &mut Machine, ds: u32, rate: u32, bytes: u32, flags: u32) -> u32 {
    // WAVEFORMATEX: tag 1 (PCM), channels 1, rate, avg bytes, block align 2, bits 16, cbSize 0.
    let mut wfx = 1u16.to_le_bytes().to_vec();
    wfx.extend(1u16.to_le_bytes());
    wfx.extend(rate.to_le_bytes());
    wfx.extend((rate * 2).to_le_bytes());
    wfx.extend(2u16.to_le_bytes());
    wfx.extend(16u16.to_le_bytes());
    wfx.extend(0u16.to_le_bytes());
    let wfx = scratch(m, &wfx);
    let desc: Vec<u8> = [36u32, flags, bytes, 0, wfx, 0, 0, 0, 0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let desc = scratch(m, &desc);
    let p = out(m);
    assert_eq!(call(m, DS, "CreateSoundBuffer", &[ds, desc, p, 0]), 0);
    m.mem().read_u32(p).unwrap()
}

/// Fills a buffer with a constant 16-bit sample.
fn fill(m: &mut Machine, b: u32, bytes: u32, value: i16) {
    let (p1, s1, p2, s2) = (out(m), out(m), out(m), out(m));
    assert_eq!(call(m, BUF, "Lock", &[b, 0, bytes, p1, s1, p2, s2, 0]), 0);
    let ptr = m.mem().read_u32(p1).unwrap();
    let data: Vec<u8> = (0..bytes / 2).flat_map(|_| value.to_le_bytes()).collect();
    m.mem_mut().write_bytes(ptr, &data).unwrap();
    let (a1, a2) = (m.mem().read_u32(p1).unwrap(), m.mem().read_u32(s1).unwrap());
    assert_eq!(call(m, BUF, "Unlock", &[b, a1, a2, 0, 0]), 0);
}

#[test]
fn lock_wraps_around_the_end_of_the_buffer() {
    let mut e = env();
    let ds = device(&mut e.m);
    let b = buffer(&mut e.m, ds, 22050, 1000, 0x80);
    let (p1, s1, p2, s2) = (out(&mut e.m), out(&mut e.m), out(&mut e.m), out(&mut e.m));
    assert_eq!(
        call(&mut e.m, BUF, "Lock", &[b, 800, 400, p1, s1, p2, s2, 0]),
        0
    );
    let r = |a| e.m.mem().read_u32(a).unwrap();
    assert_eq!(r(s1), 200, "to the end");
    assert_eq!(r(s2), 200, "wrapped part");
    assert_eq!(
        r(p2) + 800,
        r(p1),
        "the second region starts at the buffer start"
    );
}

#[test]
fn playing_advances_the_cursor_and_one_shots_stop() {
    let mut e = env();
    let ds = device(&mut e.m);
    // 0.5 s at 22050 Hz, 16-bit mono.
    let b = buffer(&mut e.m, ds, 22050, 22050, 0x80);
    fill(&mut e.m, b, 22050, 8000);
    assert_eq!(call(&mut e.m, BUF, "Play", &[b, 0, 0, 0]), 0);
    dsound::pump(&mut e.m, Duration::from_millis(250));
    let (play, write) = (out(&mut e.m), out(&mut e.m));
    call(&mut e.m, BUF, "GetCurrentPosition", &[b, play, write]);
    let pos = e.m.mem().read_u32(play).unwrap();
    // 250 ms of 22050 Hz 16-bit mono = 11025 bytes, plus the wall time GetCurrentPosition pumps.
    assert!((10_900..=11_900).contains(&pos), "about half way: {pos}");
    let st = out(&mut e.m);
    call(&mut e.m, BUF, "GetStatus", &[b, st]);
    assert_eq!(e.m.mem().read_u32(st).unwrap() & 1, 1, "DSBSTATUS_PLAYING");
    assert!(
        dsound::stats(&e.m).rms > 0.1,
        "audible: {:?}",
        dsound::stats(&e.m)
    );
    let s = dsound::stats(&e.m);
    assert!(
        s.peak > 0.2 && s.audible_frames > 10_000,
        "run-wide level: {s:?}"
    );
    dsound::pump(&mut e.m, Duration::from_millis(400));
    call(&mut e.m, BUF, "GetStatus", &[b, st]);
    assert_eq!(
        e.m.mem().read_u32(st).unwrap() & 1,
        0,
        "a one-shot stops at its end"
    );
}

#[test]
fn distance_attenuates_3d_sources() {
    let mut e = env();
    let ds = device(&mut e.m);
    let level = |e: &mut Env, x: f32| {
        // DSBCAPS_CTRL3D | CTRLVOLUME, looping.
        let b = buffer(&mut e.m, ds, 48000, 9600, 0x90);
        fill(&mut e.m, b, 9600, 16000);
        let g = scratch(
            &mut e.m,
            &guid(
                0x279A_FA86,
                0x4981,
                0x11CE,
                [0xA5, 0x21, 0x00, 0x20, 0xAF, 0x0B, 0xE5, 0x60],
            ),
        );
        let p = out(&mut e.m);
        assert_eq!(call(&mut e.m, BUF, "QueryInterface", &[b, g, p]), 0);
        let b3 = e.m.mem().read_u32(p).unwrap();
        assert_eq!(
            call(&mut e.m, B3D, "SetPosition", &[b3, x.to_bits(), 0, 0, 0]),
            0
        );
        call(&mut e.m, BUF, "Play", &[b, 0, 0, 1]);
        dsound::pump(&mut e.m, Duration::from_millis(50));
        let rms = dsound::stats(&e.m).rms;
        call(&mut e.m, BUF, "Stop", &[b]);
        rms
    };
    let near = level(&mut e, 1.0);
    let far = level(&mut e, 40.0);
    assert!(far < near * 0.25, "near {near}, far {far}");
}

#[test]
fn primary_listener_and_eax_property_sets_are_accepted() {
    let mut e = env();
    let p = out(&mut e.m);
    assert_eq!(
        call(&mut e.m, "eax.dll", "#6", &[0, p, 0]),
        0,
        "EAXDirectSoundCreate8"
    );
    let ds = e.m.mem().read_u32(p).unwrap();
    // Primary buffer with DSBCAPS_PRIMARYBUFFER | CTRL3D.
    let desc: Vec<u8> = [36u32, 0x11, 0, 0, 0, 0, 0, 0, 0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let desc = scratch(&mut e.m, &desc);
    assert_eq!(
        call(&mut e.m, DS, "CreateSoundBuffer", &[ds, desc, p, 0]),
        0
    );
    let prim = e.m.mem().read_u32(p).unwrap();
    let g = scratch(
        &mut e.m,
        &guid(
            0x279A_FA84,
            0x4981,
            0x11CE,
            [0xA5, 0x21, 0x00, 0x20, 0xAF, 0x0B, 0xE5, 0x60],
        ),
    );
    assert_eq!(call(&mut e.m, BUF, "QueryInterface", &[prim, g, p]), 0);
    let lis = e.m.mem().read_u32(p).unwrap();
    let one = 1.0f32.to_bits();
    assert_eq!(
        call(
            &mut e.m,
            LIS,
            "SetOrientation",
            &[lis, 0, 0, one, 0, one, 0, 0]
        ),
        0
    );
    assert_eq!(call(&mut e.m, LIS, "CommitDeferredSettings", &[lis]), 0);
    // A 3D secondary buffer's IKsPropertySet (EAX).
    let b = buffer(&mut e.m, ds, 22050, 4410, 0x90);
    let g = scratch(
        &mut e.m,
        &guid(
            0x31EF_AC30,
            0x515C,
            0x11D0,
            [0xA9, 0xAA, 0x00, 0xAA, 0x00, 0x61, 0xBE, 0x93],
        ),
    );
    assert_eq!(call(&mut e.m, BUF, "QueryInterface", &[b, g, p]), 0);
    let ks = e.m.mem().read_u32(p).unwrap();
    let eax = scratch(&mut e.m, &[0u8; 16]);
    let support = out(&mut e.m);
    assert_eq!(
        call(&mut e.m, KS, "QuerySupport", &[ks, eax, 1, support]),
        0
    );
    assert_eq!(e.m.mem().read_u32(support).unwrap() & 3, 3, "get and set");
    let data = scratch(&mut e.m, &[0u8; 4]);
    assert_eq!(call(&mut e.m, KS, "Set", &[ks, eax, 1, 0, 0, data, 4]), 0);
}

#[test]
fn set_all_parameters_reads_the_ds3dbuffer_layout() {
    let mut e = env();
    let ds = device(&mut e.m);
    let b = buffer(&mut e.m, ds, 22050, 4410, 0x90);
    let g = scratch(
        &mut e.m,
        &guid(
            0x279A_FA86,
            0x4981,
            0x11CE,
            [0xA5, 0x21, 0x00, 0x20, 0xAF, 0x0B, 0xE5, 0x60],
        ),
    );
    let p = out(&mut e.m);
    call(&mut e.m, BUF, "QueryInterface", &[b, g, p]);
    let b3 = e.m.mem().read_u32(p).unwrap();
    // DS3DBUFFER: size 64, position, velocity, cone in/out, cone orientation,
    // lConeOutsideVolume 0 (@48), flMinDistance 5 (@52), flMaxDistance 100 (@56), dwMode 1 (@60).
    let mut s = vec![0u8; 64];
    s[0..4].copy_from_slice(&64u32.to_le_bytes());
    s[52..56].copy_from_slice(&5.0f32.to_le_bytes());
    s[56..60].copy_from_slice(&100.0f32.to_le_bytes());
    s[60..64].copy_from_slice(&1u32.to_le_bytes());
    let s = scratch(&mut e.m, &s);
    assert_eq!(call(&mut e.m, B3D, "SetAllParameters", &[b3, s, 0]), 0);
    let f = out(&mut e.m);
    call(&mut e.m, B3D, "GetMinDistance", &[b3, f]);
    assert_eq!(e.m.mem().read_f32(f).unwrap(), 5.0);
    call(&mut e.m, B3D, "GetMaxDistance", &[b3, f]);
    assert_eq!(e.m.mem().read_f32(f).unwrap(), 100.0);
    call(&mut e.m, B3D, "GetMode", &[b3, f]);
    assert_eq!(e.m.mem().read_u32(f).unwrap(), 1, "DS3DMODE_HEADRELATIVE");
}

#[test]
fn a_one_shot_that_played_to_its_end_plays_again() {
    let mut e = env();
    let ds = device(&mut e.m);
    let b = buffer(&mut e.m, ds, 48000, 960, 0x80); // 10 ms
    fill(&mut e.m, b, 960, 12000);
    call(&mut e.m, BUF, "Play", &[b, 0, 0, 0]);
    dsound::pump(&mut e.m, Duration::from_millis(30));
    let st = out(&mut e.m);
    call(&mut e.m, BUF, "GetStatus", &[b, st]);
    assert_eq!(e.m.mem().read_u32(st).unwrap() & 1, 0, "stopped at its end");
    let before = dsound::stats(&e.m).audible_frames;
    call(&mut e.m, BUF, "Play", &[b, 0, 0, 0]);
    dsound::pump(&mut e.m, Duration::from_millis(5));
    assert!(
        dsound::stats(&e.m).audible_frames > before + 100,
        "audible again"
    );
}

#[test]
fn busy_polling_the_cursor_keeps_real_time() {
    let mut e = env();
    let ds = device(&mut e.m);
    // 2 s looping buffer at 48 kHz 16-bit mono: the cursor counts real time in bytes.
    let b = buffer(&mut e.m, ds, 48000, 192_000, 0x80);
    call(&mut e.m, BUF, "Play", &[b, 0, 0, 1]);
    let (play, write) = (out(&mut e.m), out(&mut e.m));
    let start = std::time::Instant::now();
    let mut pos = 0;
    while start.elapsed() < Duration::from_millis(60) {
        call(&mut e.m, BUF, "GetCurrentPosition", &[b, play, write]);
        pos = e.m.mem().read_u32(play).unwrap();
    }
    let real = start.elapsed().as_secs_f64() * 96_000.0;
    assert!(
        f64::from(pos) > real * 0.97,
        "cursor {pos} bytes vs {real:.0} of real time"
    );
}

#[test]
fn rapid_pumps_do_not_lose_time() {
    let mut e = env();
    let _ = device(&mut e.m);
    let before = dsound::stats(&e.m).mixed_frames;
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_millis(50) {
        dsound::pump_now(&mut e.m); // microseconds apart: less than a frame each
    }
    dsound::pump_now(&mut e.m);
    let mixed = (dsound::stats(&e.m).mixed_frames - before) as f64;
    let real = start.elapsed().as_secs_f64() * 48_000.0;
    assert!(
        mixed > real * 0.97,
        "mixed {mixed} frames vs {real:.0} of real time"
    );
}

#[test]
fn ring_keeps_last_ten_seconds() {
    let mut e = env();
    assert!(dsound::recent_audio(&e.m).is_empty());
    for _ in 0..48 {
        dsound::pump(&mut e.m, std::time::Duration::from_millis(250));
    }
    assert_eq!(dsound::recent_audio(&e.m).len(), dsound::RING_FRAMES * 2);
}

#[test]
fn ring_drops_oldest_first() {
    let mut r = dsound::sink::Ring::new(3);
    r.push(&[1.0, 1.0, 2.0, 2.0]);
    r.push(&[3.0, 3.0, 4.0, 4.0]);
    assert_eq!(r.snapshot(), vec![2.0, 2.0, 3.0, 3.0, 4.0, 4.0]);
}

#[test]
fn write_wav_round_trips_header() {
    let path = std::env::temp_dir().join(format!("rs3-ring-{}.wav", std::process::id()));
    dsound::write_wav(&path, &vec![0.25f32; 480 * 2]).unwrap();
    let b = std::fs::read(&path).unwrap();
    assert_eq!(b.len(), 44 + 480 * 4);
    assert_eq!(&b[0..4], b"RIFF");
    assert_eq!(&b[8..12], b"WAVE");
    assert_eq!(u32::from_le_bytes(b[4..8].try_into().unwrap()), 36 + 480 * 4);
    assert_eq!(u16::from_le_bytes(b[22..24].try_into().unwrap()), 2);
    assert_eq!(u32::from_le_bytes(b[24..28].try_into().unwrap()), 48_000);
    assert_eq!(u32::from_le_bytes(b[40..44].try_into().unwrap()), 480 * 4);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_device_thread_plays_buffers_while_the_game_is_busy() {
    let mut e = env();
    let engine = dsound::engine::Engine::new();
    dsound::install_realtime(&mut e.m, engine.clone());
    let ds = device(&mut e.m);
    // 1 s looping at 48 kHz 16-bit mono.
    let b = buffer(&mut e.m, ds, 48000, 96_000, 0x80);
    fill(&mut e.m, b, 96_000, 16384);
    call(&mut e.m, BUF, "Play", &[b, 0, 0, 1]);
    // The game's frame thread does nothing (no pump, no end_frame); the device renders 0.25 s.
    let dev = std::thread::spawn({
        let engine = engine.clone();
        move || {
            let mut out = vec![0f32; 2 * 480];
            let mut level = 0f32;
            for _ in 0..25 {
                engine.render(&mut out);
                level = level.max(out[0]);
            }
            level
        }
    });
    let level = dev.join().unwrap();
    assert!((level - 0.5).abs() < 0.05, "the written data plays: {level}");
    let (play, write) = (out(&mut e.m), out(&mut e.m));
    call(&mut e.m, BUF, "GetCurrentPosition", &[b, play, write]);
    assert_eq!(e.m.mem().read_u32(play).unwrap(), 12_000 * 2, "the device's cursor");
    dsound::pump(&mut e.m, Duration::from_millis(500));
    call(&mut e.m, BUF, "GetCurrentPosition", &[b, play, write]);
    assert_eq!(
        e.m.mem().read_u32(play).unwrap(),
        24_000,
        "frame pumps don't move it in real-time mode"
    );
}

/// `waveOut*` (the mods' hit cue, intel and arcade sounds) plays through the same engine:
/// audible in the mix, `WHDR_DONE` once it has played out.
#[test]
fn wave_out_plays_through_the_mixer() {
    let mut e = env();
    let m = &mut e.m;
    // 22.05 kHz mono 16-bit, a loud 440 Hz tone 100 ms long.
    let wfx = scratch(m, &[1, 0, 1, 0, 0x22, 0x56, 0, 0, 0x44, 0xAC, 0, 0, 2, 0, 16, 0, 0, 0]);
    let pcm: Vec<u8> = (0..2205)
        .flat_map(|i| {
            let x = (i as f32 * 440.0 * std::f32::consts::TAU / 22050.0).sin();
            ((x * 20000.0) as i16).to_le_bytes()
        })
        .collect();
    let data = scratch(m, &pcm);
    let mut h = data.to_le_bytes().to_vec();
    h.extend((pcm.len() as u32).to_le_bytes());
    h.extend([0u8; 24]);
    let hdr = scratch(m, &h);
    let p = out(m);
    assert_eq!(call(m, "winmm.dll", "waveOutOpen", &[p, u32::MAX, wfx, 0, 0, 0]), 0);
    let hwo = m.mem().read_u32(p).unwrap();
    assert_eq!(call(m, "winmm.dll", "waveOutPrepareHeader", &[hwo, hdr, 32]), 0);
    assert_eq!(call(m, "winmm.dll", "waveOutWrite", &[hwo, hdr, 32]), 0);
    assert_eq!(m.mem().read_u32(hdr + 16).unwrap() & 1, 0, "not done yet");
    dsound::pump(m, Duration::from_millis(50));
    assert!(dsound::stats(m).peak > 0.3, "the cue is in the mix: {:?}", dsound::stats(m));
    win_api::fire_wave(m).unwrap();
    assert_eq!(m.mem().read_u32(hdr + 16).unwrap() & 1, 0, "half way");
    dsound::pump(m, Duration::from_millis(100));
    win_api::fire_wave(m).unwrap();
    assert_eq!(m.mem().read_u32(hdr + 16).unwrap() & 0x11, 1, "done, not queued");
    let s = win_api::wave_stats(m);
    assert_eq!((s.writes, s.bytes, s.done), (1, pcm.len() as u64, 1));
}

#[test]
fn wave_out_empty_buffer_finishes_at_once() {
    let mut e = env();
    let m = &mut e.m;
    let wfx = scratch(m, &[1, 0, 1, 0, 0x22, 0x56, 0, 0, 0x44, 0xAC, 0, 0, 2, 0, 16, 0, 0, 0]);
    let mut h = scratch(m, &[0; 4]).to_le_bytes().to_vec();
    h.extend(0u32.to_le_bytes());
    h.extend([0u8; 24]);
    let hdr = scratch(m, &h);
    let p = out(m);
    call(m, "winmm.dll", "waveOutOpen", &[p, u32::MAX, wfx, 0, 0, 0]);
    let hwo = m.mem().read_u32(p).unwrap();
    call(m, "winmm.dll", "waveOutPrepareHeader", &[hwo, hdr, 32]);
    assert_eq!(call(m, "winmm.dll", "waveOutWrite", &[hwo, hdr, 32]), 0);
    win_api::fire_wave(m).unwrap();
    assert_eq!(m.mem().read_u32(hdr + 16).unwrap() & 0x11, 1);
}
