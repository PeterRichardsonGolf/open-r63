//! EAX 3 through `IKsPropertySet`: the listener block and a buffer's
//! `Room` reach the engine, `Get` returns what was set, and `QuerySupport` follows the offer.

//! DirectSound 8 COM objects over guest memory, mixed into a recording sink.

use guest_mem::GuestMemory;
use win_api::testing::{scratch, stdcall};
use x86_jit::Machine;

const DS: &str = "com:IDirectSound8";
const BUF: &str = "com:IDirectSoundBuffer8";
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

const EAX3_LISTENER: (u32, u16, u16, [u8; 8]) = (0xA8FA_6882, 0xB476, 0x11D3, [0xBD, 0xB9, 0x00, 0xC0, 0xF0, 0x2D, 0xDF, 0x87]);
const EAX3_BUFFER: (u32, u16, u16, [u8; 8]) = (0xA8FA_6881, 0xB476, 0x11D3, [0xBD, 0xB9, 0x00, 0xC0, 0xF0, 0x2D, 0xDF, 0x87]);

fn g(m: &mut Machine, id: (u32, u16, u16, [u8; 8])) -> u32 {
    scratch(m, &guid(id.0, id.1, id.2, id.3))
}

/// A device, one 3D buffer and its property set: (buffer, property set).
fn ks(m: &mut Machine) -> (u32, u32) {
    let ds = device(m);
    let b = buffer(m, ds, 22050, 4410, 0x90);
    let iid = scratch(m, &guid(0x31EF_AC30, 0x515C, 0x11D0, [0xA9, 0xAA, 0x00, 0xAA, 0x00, 0x61, 0xBE, 0x93]));
    let p = out(m);
    assert_eq!(call(m, BUF, "QueryInterface", &[b, iid, p]), 0);
    (b, m.mem().read_u32(p).unwrap())
}

/// EAX 3's "generic" listener block as 28 dwords.
fn generic() -> Vec<u8> {
    let f = |v: f32| v.to_bits();
    let w: [u32; 28] = [
        0, f(7.5), f(1.0), (-1000i32) as u32, (-100i32) as u32, 0, f(1.49), f(0.83), f(1.0),
        (-2602i32) as u32, f(0.007), 0, 0, 0, 200, f(0.011), 0, 0, 0,
        f(0.25), 0, f(0.25), 0, f(-5.0), f(5000.0), f(250.0), 0, 0x3f,
    ];
    w.iter().flat_map(|v| v.to_le_bytes()).collect()
}

#[test]
fn a_listener_set_reaches_the_engine() {
    let mut e = env();
    let (_, ks) = ks(&mut e.m);
    assert!(dsound::eax_listener(&e.m).is_none(), "nothing set yet");
    let set = g(&mut e.m, EAX3_LISTENER);
    let data = scratch(&mut e.m, &generic());
    assert_eq!(call(&mut e.m, KS, "Set", &[ks, set, 1, 0, 0, data, 112]), 0);
    let l = dsound::eax_listener(&e.m).expect("set");
    assert_eq!((l.room, l.decay_time), (-1000, 1.49));
}

#[test]
fn get_returns_what_was_set() {
    let mut e = env();
    let (_, ks) = ks(&mut e.m);
    let set = g(&mut e.m, EAX3_LISTENER);
    let data = scratch(&mut e.m, &generic());
    call(&mut e.m, KS, "Set", &[ks, set, 1, 0, 0, data, 112]);
    let back = scratch(&mut e.m, &[0u8; 112]);
    let got = out(&mut e.m);
    assert_eq!(call(&mut e.m, KS, "Get", &[ks, set, 1, 0, 0, back, 112, got]), 0);
    let mut bytes = vec![0u8; 112];
    e.m.mem().read_bytes(back, &mut bytes).unwrap();
    assert_eq!(bytes, generic());
}

#[test]
fn query_support_follows_the_offer() {
    let mut e = env();
    let (_, ks) = ks(&mut e.m);
    let set = g(&mut e.m, EAX3_LISTENER);
    let support = out(&mut e.m);
    assert_eq!(call(&mut e.m, KS, "QuerySupport", &[ks, set, 1, support]), 0);
    assert_eq!(e.m.mem().read_u32(support).unwrap() & 3, 3);
    dsound::set_eax_offered(&mut e.m, false);
    assert_ne!(call(&mut e.m, KS, "QuerySupport", &[ks, set, 1, support]), 0, "no EAX: the game greys its box");
}

#[test]
fn room_set_on_a_buffer_changes_its_send() {
    let mut e = env();
    let (_, ks) = ks(&mut e.m);
    let lset = g(&mut e.m, EAX3_LISTENER);
    let data = scratch(&mut e.m, &generic());
    call(&mut e.m, KS, "Set", &[ks, lset, 1, 0, 0, data, 112]);
    assert_eq!(dsound::eax_sends(&e.m), vec![1.0], "EAX 3's default Room is 0 mB");
    let bset = g(&mut e.m, EAX3_BUFFER);
    let room = scratch(&mut e.m, &(-2000i32).to_le_bytes());
    assert_eq!(call(&mut e.m, KS, "Set", &[ks, bset, 7, 0, 0, room, 4]), 0);
    let sends = dsound::eax_sends(&e.m);
    assert_eq!(sends.len(), 1);
    assert!((sends[0] - 0.1).abs() < 1e-5, "{sends:?}");
}

#[test]
fn the_status_reports_the_listener_and_sends() {
    let mut e = env();
    assert_eq!(dsound::eax_status(&e.m).listener_sets, 0);
    let (_, ks) = ks(&mut e.m);
    let set = g(&mut e.m, EAX3_LISTENER);
    let data = scratch(&mut e.m, &generic());
    call(&mut e.m, KS, "Set", &[ks, set, 1, 0, 0, data, 112]);
    let st = dsound::eax_status(&e.m);
    assert!(st.offered && st.enabled);
    assert_eq!((st.listener_sets, st.environment, st.room, st.voices_sending), (1, 0, -1000, 1));
    assert!((st.decay_time - 1.49).abs() < 1e-6);
}

/// A device with buffer A (mono, CTRL3D | CTRLVOLUME, 0x90) and its property set, and buffer
/// B (mono, the sound DLL's 2D stream flags 0x80e8: no CTRL3D): (A, A's property set, B).
fn a_3d_and_a_2d(m: &mut Machine) -> (u32, u32, u32) {
    let ds = device(m);
    let a = buffer(m, ds, 22050, 4410, 0x90);
    let iid = scratch(
        m,
        &guid(
            0x31EF_AC30,
            0x515C,
            0x11D0,
            [0xA9, 0xAA, 0x00, 0xAA, 0x00, 0x61, 0xBE, 0x93],
        ),
    );
    let p = out(m);
    assert_eq!(call(m, BUF, "QueryInterface", &[a, iid, p]), 0);
    let ks = m.mem().read_u32(p).unwrap();
    let b = buffer(m, ds, 22050, 4410, 0x80e8);
    (a, ks, b)
}

fn set_generic(m: &mut Machine, ks: u32) {
    let set = g(m, EAX3_LISTENER);
    let data = scratch(m, &generic());
    assert_eq!(call(m, KS, "Set", &[ks, set, 1, 0, 0, data, 112]), 0);
}

#[test]
fn a_2d_buffer_sends_nothing() {
    // DirectSound 2D buffers (no DSBCAPS_CTRL3D) get no reverb send, as in DSOAL: only A sends.
    let mut e = env();
    let (_, ks, _) = a_3d_and_a_2d(&mut e.m);
    set_generic(&mut e.m, ks);
    assert_eq!(dsound::eax_sends(&e.m), vec![1.0]);
}

/// One second of the mix after a one-sample click in the 2D buffer, with or without the
/// generic listener block.
fn click_in_2d(listener: bool) -> Vec<f32> {
    let mut e = env();
    dsound::freeze_clock(&mut e.m);
    let (_, ks, b) = a_3d_and_a_2d(&mut e.m);
    if listener {
        set_generic(&mut e.m, ks);
    }
    let (p1, s1, p2, s2) = (out(&mut e.m), out(&mut e.m), out(&mut e.m), out(&mut e.m));
    assert_eq!(
        call(&mut e.m, BUF, "Lock", &[b, 0, 4410, p1, s1, p2, s2, 0]),
        0
    );
    let ptr = e.m.mem().read_u32(p1).unwrap();
    let mut data = vec![0u8; 4410];
    data[..2].copy_from_slice(&16000i16.to_le_bytes());
    e.m.mem_mut().write_bytes(ptr, &data).unwrap();
    assert_eq!(call(&mut e.m, BUF, "Unlock", &[b, ptr, 4410, 0, 0]), 0);
    assert_eq!(call(&mut e.m, BUF, "Play", &[b, 0, 0, 0]), 0);
    for _ in 0..4 {
        dsound::pump(&mut e.m, std::time::Duration::from_millis(250));
    }
    dsound::recent_audio(&e.m)
}

#[test]
fn a_2d_voice_is_dry_with_eax_on() {
    let wet = click_in_2d(true);
    let dry = click_in_2d(false);
    assert_eq!(wet.len(), 2 * 48_000, "one second of stereo");
    assert!(dry.iter().any(|&x| x != 0.0), "the click is heard");
    // After 0.1 s (the buffer's length) nothing is left: no reverb tail.
    let tail = 2 * 4800;
    let loud = wet[tail..].iter().map(|x| x.abs()).fold(0.0f32, f32::max);
    assert!(
        wet[tail..].iter().all(|&x| x == 0.0),
        "a reverb tail, peak {loud}"
    );
    let same = wet
        .iter()
        .zip(&dry)
        .all(|(a, b)| a.to_bits() == b.to_bits());
    assert!(same, "the listener block changes a 2D voice's output");
}

#[test]
fn a_3d_buffer_in_disable_mode_keeps_its_send() {
    // The send follows the creation flag, not the 3D mode: DS3DMODE_DISABLE (2) keeps it.
    let mut e = env();
    let (a, ks, _) = a_3d_and_a_2d(&mut e.m);
    let iid = scratch(
        &mut e.m,
        &guid(
            0x279A_FA86,
            0x4981,
            0x11CE,
            [0xA5, 0x21, 0x00, 0x20, 0xAF, 0x0B, 0xE5, 0x60],
        ),
    );
    let p = out(&mut e.m);
    assert_eq!(call(&mut e.m, BUF, "QueryInterface", &[a, iid, p]), 0);
    let b3 = e.m.mem().read_u32(p).unwrap();
    assert_eq!(
        call(&mut e.m, "com:IDirectSound3DBuffer", "SetMode", &[b3, 2, 0]),
        0
    );
    set_generic(&mut e.m, ks);
    assert_eq!(dsound::eax_sends(&e.m), vec![1.0]);
}

#[test]
fn the_status_counts_playing_voices_sending_3d_and_2d() {
    let mut e = env();
    dsound::freeze_clock(&mut e.m);
    let (a, ks, b) = a_3d_and_a_2d(&mut e.m);
    set_generic(&mut e.m, ks);
    let st = dsound::eax_status(&e.m);
    assert_eq!(
        (st.playing_sending_3d, st.playing_sending_2d),
        (0, 0),
        "nothing plays yet"
    );
    // DSBPLAY_LOOPING: both stay playing.
    assert_eq!(call(&mut e.m, BUF, "Play", &[a, 0, 0, 1]), 0);
    assert_eq!(call(&mut e.m, BUF, "Play", &[b, 0, 0, 1]), 0);
    let st = dsound::eax_status(&e.m);
    assert_eq!(
        (
            st.voices_sending,
            st.playing_sending_3d,
            st.playing_sending_2d
        ),
        (1, 1, 0)
    );
}
