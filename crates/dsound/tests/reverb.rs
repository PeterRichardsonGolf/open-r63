//! The EAX 3 reverb on its own and in the engine.

use dsound::eax::Listener3;
use dsound::engine::{Engine, VoiceParams};
use dsound::mixer::{Format, RATE};
use dsound::reverb::Reverb;

fn generic() -> Listener3 {
    let f = |v: f32| v.to_bits();
    let w: [u32; 28] = [
        0, f(7.5), f(1.0), 0, 0, 0, f(1.49), f(1.0), f(1.0),
        (-2602i32) as u32, f(0.007), 0, 0, 0, 200, f(0.011), 0, 0, 0,
        f(0.25), 0, f(0.25), 0, f(-5.0), f(5000.0), f(250.0), 0, 0x3f,
    ];
    Listener3::from_words(&w)
}

/// The reverb's stereo response to one impulse, `secs` long.
fn impulse_response(l: &Listener3, secs: f32) -> Vec<f32> {
    let mut r = Reverb::new(RATE);
    r.set_target(l);
    r.settle();
    let n = (secs * RATE as f32) as usize;
    let mut input = vec![0.0f32; n * 2];
    input[0] = 1.0;
    input[1] = 1.0;
    let mut out = vec![0.0f32; n * 2];
    for (i, o) in input.chunks(1024).zip(out.chunks_mut(1024)) {
        r.process(i, o);
    }
    out
}

/// The -60 dB time of a response from its Schroeder decay curve (the -5 to -35 dB slope).
fn rt60(resp: &[f32]) -> f32 {
    let e: Vec<f64> = resp.chunks(2).map(|f| f64::from(f[0] * f[0] + f[1] * f[1])).collect();
    let mut tail = vec![0.0f64; e.len() + 1];
    for i in (0..e.len()).rev() {
        tail[i] = tail[i + 1] + e[i];
    }
    let db = |i: usize| 10.0 * (tail[i] / tail[0]).log10();
    let t5 = (0..e.len()).find(|&i| db(i) <= -5.0).unwrap();
    let t35 = (0..e.len()).find(|&i| db(i) <= -35.0).expect("decays 35 dB");
    ((t35 - t5) as f32 / RATE as f32) * 2.0
}

fn one_pole(x: &[f32], cutoff: f32, high: bool) -> Vec<f32> {
    let a = (-2.0 * std::f32::consts::PI * cutoff / RATE as f32).exp();
    let mut y = 0.0;
    x.iter().map(|&s| {
        y = (1.0 - a) * s + a * y;
        if high { s - y } else { y }
    })
    .collect()
}

#[test]
fn rt60_matches_decay_time() {
    let t = rt60(&impulse_response(&generic(), 4.0));
    assert!((t - 1.49).abs() <= 0.149, "RT60 {t} s for DecayTime 1.49 s");
}

#[test]
fn room_minus_10000_is_dry() {
    let mut l = generic();
    l.room = -10_000;
    let resp = impulse_response(&l, 1.0);
    assert!(resp.iter().all(|&s| s == 0.0), "no wet signal at Room -10000");
}

#[test]
fn hf_decays_faster_with_a_low_ratio() {
    let mut l = generic();
    l.decay_hf_ratio = 0.5;
    let resp = impulse_response(&l, 4.0);
    let mono: Vec<f32> = resp.chunks(2).map(|f| f[0] + f[1]).collect();
    let band = |x: Vec<f32>| -> Vec<f32> { x.into_iter().flat_map(|s| [s, 0.0]).collect() };
    let low = rt60(&band(one_pole(&one_pole(&mono, 500.0, false), 500.0, false)));
    let high = rt60(&band(one_pole(&one_pole(&mono, 8000.0, true), 8000.0, true)));
    assert!(high < 0.6 * low, "8 kHz RT60 {high} s against 500 Hz {low} s");
}

#[test]
fn no_zipper_on_change() {
    let mut r = Reverb::new(RATE);
    let mut l = generic();
    r.set_target(&l);
    r.settle();
    let n = RATE as usize;
    let sine: Vec<f32> = (0..n).flat_map(|i| {
        let s = (i as f32 * 2.0 * std::f32::consts::PI * 220.0 / RATE as f32).sin() * 0.5;
        [s, s]
    })
    .collect();
    let mut out = vec![0.0f32; n * 2];
    let half = n; // samples, interleaved: the middle
    r.process(&sine[..half], &mut out[..half]);
    l.room = -3000;
    l.reverb = -2000;
    r.set_target(&l);
    r.process(&sine[half..], &mut out[half..]);
    let worst = out.chunks(2).collect::<Vec<_>>().windows(2).map(|w| (w[1][0] - w[0][0]).abs()).fold(0.0f32, f32::max);
    assert!(worst < 0.05, "largest step {worst}");
}

#[test]
fn deterministic() {
    assert_eq!(impulse_response(&generic(), 0.5), impulse_response(&generic(), 0.5));
}

fn mono16() -> Format {
    Format { channels: 1, bits: 16, rate: RATE }
}

fn click_voice(e: &Engine, id: u32, send: f32) {
    let mut bytes = vec![0u8; 2 * 4800];
    bytes[0..2].copy_from_slice(&20000i16.to_le_bytes());
    e.add_voice(id, mono16(), bytes.len());
    e.write(id, 0, &bytes);
    e.set_params(id, VoiceParams { gains: (1.0, 1.0), rate: RATE, looping: false, send });
    e.play(id);
}

fn render(e: &Engine, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; frames * 2];
    for c in out.chunks_mut(512) {
        e.render(c);
    }
    out
}

#[test]
fn eax_off_is_bit_identical() {
    let (a, b) = (Engine::new(), Engine::new());
    click_voice(&a, 1, 1.0);
    click_voice(&b, 1, 1.0);
    b.set_reverb(None);
    assert_eq!(render(&a, 9600), render(&b, 9600));
}

#[test]
fn a_send_adds_a_tail_after_the_dry_click() {
    let (dry, wet) = (Engine::new(), Engine::new());
    click_voice(&dry, 1, 1.0);
    click_voice(&wet, 1, 1.0);
    wet.set_reverb(Some(generic()));
    let (d, w) = (render(&dry, RATE as usize), render(&wet, RATE as usize));
    let tail = |x: &[f32]| x[9600..].iter().map(|s| s * s).sum::<f32>();
    assert_eq!(tail(&d), 0.0, "the click is over in 0.1 s");
    assert!(tail(&w) > 0.0, "the reverb rings on");
}

#[test]
fn a_removed_voice_leaves_a_tail() {
    let e = Engine::new();
    e.set_reverb(Some(generic()));
    click_voice(&e, 1, 1.0);
    let _ = render(&e, 4800);
    e.remove_voice(1);
    let after = render(&e, 4800);
    assert!(after.iter().any(|&s| s != 0.0), "the tail decays on its own");
}

#[test]
fn stereo_and_3d_voices_send() {
    let e = Engine::new();
    e.set_reverb(Some(generic()));
    let mut bytes = vec![0u8; 4 * 4800];
    bytes[0..4].copy_from_slice(&[0x20, 0x4e, 0x20, 0x4e]);
    e.add_voice(2, Format { channels: 2, bits: 16, rate: RATE }, bytes.len());
    e.write(2, 0, &bytes);
    e.set_params(2, VoiceParams { gains: (0.3, 0.9), rate: RATE, looping: false, send: 0.5 });
    e.play(2);
    let out = render(&e, RATE as usize);
    assert!(out[9600..].iter().any(|&s| s != 0.0));
}
