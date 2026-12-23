//! The EAX 3 reverb on its own and in the engine.

use dsound::eax::Listener3;
use dsound::engine::{Engine, VoiceParams};
use dsound::mixer::{Format, RATE};
use dsound::reverb::Reverb;

mod blocks;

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
    eprintln!("RT60 {t:.3} s for DecayTime 1.49 s");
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
    e.set_params(
        id,
        VoiceParams {
            gains: (1.0, 1.0),
            rate: RATE,
            looping: false,
            send,
            elsewhere: None,
        },
    );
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
    e.set_params(
        2,
        VoiceParams {
            gains: (0.3, 0.9),
            rate: RATE,
            looping: false,
            send: 0.5,
            elsewhere: None,
        },
    );
    e.play(2);
    let out = render(&e, RATE as usize);
    assert!(out[9600..].iter().any(|&s| s != 0.0));
}

// The ringing, flutter and level of the late reverb in real blocks (2026-12-11: Oil
// Refinery's small-room block rang at fixed pitches in play). Spectra by a plain radix-2 FFT.

/// An in-place radix-2 FFT of `re`/`im` (power-of-two length).
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f64::consts::PI / len as f64;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (c, s) = ((ang * k as f64).cos(), (ang * k as f64).sin());
                let (a, b) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}

/// `a` convolved with `b` (by FFT; the full length).
fn convolve(a: &[f64], b: &[f64]) -> Vec<f64> {
    let len = a.len() + b.len() - 1;
    let n = len.next_power_of_two();
    let spectrum = |x: &[f64]| {
        let mut re = x.to_vec();
        re.resize(n, 0.0);
        let mut im = vec![0.0; n];
        fft(&mut re, &mut im);
        (re, im)
    };
    let ((ar, ai), (br, bi)) = (spectrum(a), spectrum(b));
    // The product, conjugated: the forward FFT of a conjugate, conjugated and scaled, is the
    // inverse.
    let mut re: Vec<f64> = (0..n).map(|k| ar[k] * br[k] - ai[k] * bi[k]).collect();
    let mut im: Vec<f64> = (0..n).map(|k| -(ar[k] * bi[k] + ai[k] * br[k])).collect();
    fft(&mut re, &mut im);
    re.truncate(len);
    re.iter_mut().for_each(|x| *x /= n as f64);
    re
}

/// The power spectrum of `x` zero-padded to a power of two, with the bin spacing in Hz.
fn power(x: &[f64]) -> (Vec<f64>, f64) {
    let n = x.len().next_power_of_two();
    let mut re = x.to_vec();
    re.resize(n, 0.0);
    let mut im = vec![0.0; n];
    fft(&mut re, &mut im);
    let p = (0..n / 2).map(|k| re[k] * re[k] + im[k] * im[k]).collect();
    (p, f64::from(RATE) / n as f64)
}

/// The largest over the median magnitude in 40-1000 Hz of `x` under a Hann window, in dB: how far
/// the strongest pitch stands above the spectrum's bulk.
fn peak_over_median_db(x: &[f64]) -> f64 {
    let n = x.len();
    let w: Vec<f64> = x
        .iter()
        .enumerate()
        .map(|(i, s)| {
            s * (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64).cos())
        })
        .collect();
    let (p, hz) = power(&w);
    let mut band: Vec<f64> = (0..p.len())
        .filter(|&k| (40.0..1000.0).contains(&(k as f64 * hz)))
        .map(|k| p[k].sqrt())
        .collect();
    band.sort_by(f64::total_cmp);
    10.0 * (band[band.len() - 1] / band[band.len() / 2]).log10() * 2.0
}

/// Left and right averaged.
fn mono(stereo: &[f32]) -> Vec<f64> {
    stereo
        .chunks(2)
        .map(|f| 0.5 * f64::from(f[0] + f[1]))
        .collect()
}

fn secs(t: f64) -> usize {
    (t * f64::from(RATE)) as usize
}

/// The reverb's response to the stereo `input` (settled on `l` first).
fn wet(l: &Listener3, input: &[f32]) -> Vec<f32> {
    let mut r = Reverb::new(RATE);
    r.set_target(l);
    r.settle();
    let mut out = vec![0.0f32; input.len()];
    for (i, o) in input.chunks(960).zip(out.chunks_mut(960)) {
        r.process(i, o);
    }
    out
}

#[test]
fn a_small_room_block_does_not_ring() {
    let ir = mono(&impulse_response(&blocks::fire_hangar(), 4.0));
    let db = peak_over_median_db(&ir[secs(0.1)..secs(1.1)]);
    eprintln!("small-room tail: strongest 40-1000 Hz peak {db:.1} dB over the median");
    assert!(
        db <= 20.0,
        "the tail rings: a pitch {db:.1} dB over the median"
    );
}

#[test]
fn a_small_room_has_no_flutter() {
    // The first second's envelope (|x| smoothed over 1 ms), divided by its 100 ms trend so the
    // decay itself does not correlate (an ideal exponential noise tail reads 0.96 at 4 ms
    // without it, 0.06 with it), against itself 4-50 ms later: a repeating echo pattern
    // correlates (the first reverb read 0.50 at 5.6 ms).
    let ir = mono(&impulse_response(&blocks::fire_hangar(), 1.0));
    let smooth = |x: &[f64], k: usize| -> Vec<f64> {
        let mut sum = vec![0.0; x.len() + 1];
        for (i, v) in x.iter().enumerate() {
            sum[i + 1] = sum[i] + v;
        }
        (0..x.len())
            .map(|i| {
                let (a, b) = (i.saturating_sub(k / 2), (i + k - k / 2).min(x.len()));
                (sum[b] - sum[a]) / k as f64
            })
            .collect()
    };
    let env = smooth(&ir.iter().map(|s| s.abs()).collect::<Vec<_>>(), secs(0.001));
    let trend = smooth(&env, secs(0.1));
    let mut f: Vec<f64> = (secs(0.05)..secs(0.95))
        .map(|i| env[i] / trend[i])
        .collect();
    let mean = f.iter().sum::<f64>() / f.len() as f64;
    f.iter_mut().for_each(|e| *e -= mean);
    let zero: f64 = f.iter().map(|e| e * e).sum();
    let r = |lag: usize| f.iter().zip(&f[lag..]).map(|(a, b)| a * b).sum::<f64>() / zero;
    let (lag, worst) = (secs(0.004)..=secs(0.05))
        .map(|l| (l, r(l)))
        .fold((0, f64::MIN), |a, b| if b.1 > a.1 { b } else { a });
    let ms = lag as f64 * 1000.0 / f64::from(RATE);
    eprintln!("small-room envelope: autocorrelation {worst:.2} at {ms:.1} ms");
    assert!(
        worst < 0.25,
        "the envelope repeats every {ms:.1} ms (r {worst:.2})"
    );
}

#[test]
fn a_looping_source_stays_untonal() {
    // A fire-barrel-like loop: a low noise bed with sparse crackles, 4 s, through the small room.
    let mut g = blocks::Lcg(7);
    let input: Vec<f32> = (0..secs(4.0))
        .flat_map(|_| {
            let mut s = 0.05 * g.next();
            if g.next() > 0.9985 {
                s += 0.8 * g.next().signum();
            }
            [s, s]
        })
        .collect();
    let l = blocks::fire_hangar();
    let out = mono(&wet(&l, &input));
    let db = peak_over_median_db(&out[secs(1.0)..]);
    // The reference: the same loop through an ideal diffuse tail, white noise decaying at the
    // block's DecayTime (no modes of its own). Even it reads well above 0 dB, because a noisy
    // loop times a dense room's spectrum has strong chance peaks; and one noise draw differs
    // from the next by up to 3 dB, so the reference is the mean over four fixed draws.
    let dry: Vec<f64> = input.iter().step_by(2).map(|&s| f64::from(s)).collect();
    let ideals: Vec<f64> = [5, 6, 8, 9]
        .into_iter()
        .map(|seed| {
            let mut g = blocks::Lcg(seed);
            let ir: Vec<f64> = (0..secs(4.0))
                .map(|i| {
                    f64::from(g.next())
                        * 10f64.powf(-3.0 * i as f64 / f64::from(RATE) / f64::from(l.decay_time))
                })
                .collect();
            peak_over_median_db(&convolve(&dry, &ir)[secs(1.0)..dry.len()])
        })
        .collect();
    let ideal_db = ideals.iter().sum::<f64>() / ideals.len() as f64;
    eprintln!(
        "small-room crackle loop: strongest 40-1000 Hz peak {db:.1} dB over the median, ideal tail {ideal_db:.1} dB (draws {ideals:.1?})"
    );
    assert!(
        db <= ideal_db + 2.0,
        "the loop's reverb is tonal: a pitch {db:.1} dB over the median, ideal {ideal_db:.1} dB"
    );
}

/// The late reverb's level (reflections off) in 100-1000 Hz, against a unit impulse, in dB.
fn late_level_db(l: &Listener3) -> f64 {
    let mut l = *l;
    l.reflections = -10_000;
    let ir = impulse_response(&l, 4.0);
    let (pl, hz) = power(
        &ir.iter()
            .step_by(2)
            .map(|&s| f64::from(s))
            .collect::<Vec<_>>(),
    );
    let (pr, _) = power(
        &ir.iter()
            .skip(1)
            .step_by(2)
            .map(|&s| f64::from(s))
            .collect::<Vec<_>>(),
    );
    let band: Vec<usize> = (0..pl.len())
        .filter(|&k| (100.0..1000.0).contains(&(k as f64 * hz)))
        .collect();
    let mean = band.iter().map(|&k| 0.5 * (pl[k] + pr[k])).sum::<f64>() / band.len() as f64;
    10.0 * mean.log10()
}

#[test]
fn wet_energy_matches_room_and_reverb() {
    // EAX 3: Room is the reverb's level at low frequencies, Reverb the late part's against it,
    // so a unit impulse leaves (Room + Reverb) mB of late energy below the HF reference.
    let seen: Vec<(&str, f64, f64)> = [
        ("small room", blocks::fire_hangar()),
        ("exterior", blocks::meat_exterior()),
    ]
    .into_iter()
    .map(|(name, l)| {
        (
            name,
            late_level_db(&l),
            f64::from(l.room + l.reverb) / 100.0,
        )
    })
    .collect();
    eprintln!("late level against Room + Reverb (dB): {seen:.1?}");
    for (name, got, want) in seen {
        assert!(
            (got - want).abs() <= 3.0,
            "{name}: late level {got:.1} dB for Room + Reverb {want:.1} dB"
        );
    }
}

/// A small-room noise tail switched to the listener blocks in `switches` (at each time, in
/// seconds): the largest sample-to-sample step over the tail's RMS in the steady tail before
/// the first switch, and in the 20 ms after each switch (against the RMS just before it).
fn zone_steps(switches: &[(f64, Listener3)]) -> (f64, Vec<f64>) {
    let mut g = blocks::Lcg(13);
    let input: Vec<f32> = (0..secs(1.4))
        .flat_map(|i| {
            let s = if i < secs(0.5) { 0.5 * g.next() } else { 0.0 };
            [s, s]
        })
        .collect();
    zone_run(&input, switches, false)
}

/// The small-room reverb of the stereo `input`, switched as in [`zone_steps`]. With `playing`
/// (a source that keeps sounding, so the level may change at a switch), each switch's step is
/// against the larger of the RMS before the switch and after its 20 ms crossfade.
fn zone_run(input: &[f32], switches: &[(f64, Listener3)], playing: bool) -> (f64, Vec<f64>) {
    let n = input.len() / 2;
    let mut r = Reverb::new(RATE);
    r.set_target(&blocks::fire_hangar());
    r.settle();
    let mut out = vec![0.0f32; n * 2];
    let at: Vec<usize> = switches.iter().map(|&(t, _)| secs(t)).collect();
    let mut from = 0;
    for (k, &end) in at.iter().chain([n].iter()).enumerate() {
        for f in (from..end).step_by(480) {
            let e = (f + 480).min(end);
            r.process(&input[2 * f..2 * e], &mut out[2 * f..2 * e]);
        }
        if let Some((_, b)) = switches.get(k) {
            r.set_target(b);
        }
        from = end;
    }
    let left: Vec<f64> = out.iter().step_by(2).map(|&s| f64::from(s)).collect();
    let rms = |a: usize, b: usize| {
        (left[a..b].iter().map(|s| s * s).sum::<f64>() / (b - a) as f64).sqrt()
    };
    let step = |a: usize, b: usize| {
        left[a..b]
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f64::max)
    };
    let before = step(at[0] - secs(0.1), at[0]) / rms(at[0] - secs(0.1), at[0]);
    let level = |t: usize| {
        let pre = rms(t - secs(0.1), t);
        if playing {
            pre.max(rms(t + secs(0.02), (t + secs(0.12)).min(n)))
        } else {
            pre
        }
    };
    let after = at
        .iter()
        .map(|&t| step(t - 1, t + secs(0.02)) / level(t))
        .collect();
    (before, after)
}

#[test]
fn a_zone_change_does_not_click() {
    // A small-room tail switched to the exterior block mid-tail and back: the line lengths
    // change, and the largest step after each switch must stay within twice the steady tail's.
    let (before, after) =
        zone_steps(&[(0.8, blocks::meat_exterior()), (1.1, blocks::fire_hangar())]);
    eprintln!(
        "zone change: largest step over the tail RMS {before:.2} steady, after each switch {after:.2?}"
    );
    for (k, a) in after.iter().enumerate() {
        assert!(
            *a <= 2.0 * before,
            "switch {k}: a step of {a:.2} x the tail RMS, steady {before:.2}"
        );
    }
}

#[test]
fn rapid_zone_changes_do_not_click() {
    // Three switches 5 ms apart: each one lands inside the last one's crossfade.
    let (before, after) = zone_steps(&[
        (0.8, blocks::meat_exterior()),
        (0.805, blocks::fire_hangar()),
        (0.81, blocks::meat_exterior()),
        (1.1, blocks::fire_hangar()),
    ]);
    eprintln!(
        "rapid zone changes: largest step over the tail RMS {before:.2} steady, after each switch {after:.2?}"
    );
    for (k, a) in after.iter().enumerate() {
        assert!(
            *a <= 2.0 * before,
            "switch {k}: a step of {a:.2} x the tail RMS, steady {before:.2}"
        );
    }
}

#[test]
fn a_zone_change_with_a_playing_source_does_not_click() {
    // A low tone that keeps playing through the switches (a loop sending while the listener
    // walks out of the small room and back): the pre-delay reads (early taps, late input) move
    // too, under a signal whose own steps are small.
    let input: Vec<f32> = (0..secs(1.4))
        .flat_map(|i| {
            let s = 0.5 * (2.0 * std::f32::consts::PI * 110.0 * i as f32 / RATE as f32).sin();
            [s, s]
        })
        .collect();
    let (before, after) = zone_run(
        &input,
        &[(0.8, blocks::meat_exterior()), (1.1, blocks::fire_hangar())],
        true,
    );
    eprintln!(
        "zone change, 110 Hz playing: largest step over the RMS {before:.3} steady, after each switch {after:.3?}"
    );
    for (k, a) in after.iter().enumerate() {
        assert!(
            *a <= 2.0 * before,
            "switch {k}: a step of {a:.3} x the RMS, steady {before:.3}"
        );
    }
}

#[test]
fn five_room_sizes_inside_one_fade_do_not_click() {
    // Five distinct small-room sizes 4 ms apart: each read point fades out more old points than
    // a crossfade holds (the newest change always lands inside the last ones' fades).
    let sized = |m: f32| {
        let mut b = blocks::fire_hangar();
        b.environment_size = m;
        b
    };
    let switches: Vec<(f64, Listener3)> = [1.0, 1.3, 1.6, 1.9, 2.2]
        .iter()
        .enumerate()
        .map(|(k, &m)| (0.8 + 0.004 * k as f64, sized(m)))
        .collect();
    let (before, after) = zone_steps(&switches);
    eprintln!(
        "five sizes 4 ms apart: largest step over the tail RMS {before:.2} steady, after each switch {after:.2?}"
    );
    for (k, a) in after.iter().enumerate() {
        assert!(
            *a <= 2.0 * before,
            "switch {k}: a step of {a:.2} x the tail RMS, steady {before:.2}"
        );
    }
}

/// The loudest sample 10 s after one impulse into the reverb under `l` (not a number if any is).
fn long_after(l: &Listener3) -> f32 {
    let mut r = Reverb::new(RATE);
    r.set_target(l);
    r.settle();
    let n = 2 * RATE as usize;
    let mut input = vec![0.0f32; n];
    (input[0], input[1]) = (1.0, 1.0);
    let mut out = vec![0.0f32; n];
    r.process(&input, &mut out);
    (0..9).for_each(|_| r.process(&vec![0.0; n], &mut out));
    out[n * 9 / 10..]
        .iter()
        .fold(0.0, |m, x| if x.is_nan() { *x } else { x.abs().max(m) })
}

#[test]
fn one_odd_sample_does_not_stay_in_the_reverb() {
    for odd in [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        -1.0e30,
    ] {
        let mut r = Reverb::new(RATE);
        r.set_target(&generic());
        r.settle();
        let mut out = vec![0.0f32; 2 * RATE as usize];
        r.process(&[odd, odd], &mut out[..2]);
        let mut input = vec![0.0f32; out.len()];
        r.process(&input, &mut out);
        assert!(out.iter().all(|x| x.abs() < 1.0), "{odd} is still in it");
        // And it works on.
        (input[0], input[1]) = (1.0, 1.0);
        out.fill(0.0);
        r.process(&input, &mut out);
        assert!(
            out[4800..].iter().any(|x| x.abs() > 1e-6),
            "silent after {odd}"
        );
    }
}

/// A block out of the EAX 3 ranges cannot make the network grow.
#[test]
fn a_block_out_of_range_is_limited() {
    type Set = fn(&mut Listener3, f32);
    let fields: [(&str, Set); 8] = [
        ("diffusion", |l, v| l.environment_diffusion = v),
        ("size", |l, v| l.environment_size = v),
        ("decay time", |l, v| l.decay_time = v),
        ("HF ratio", |l, v| l.decay_hf_ratio = v),
        ("reflections delay", |l, v| l.reflections_delay = v),
        ("reverb delay", |l, v| l.reverb_delay = v),
        ("HF reference", |l, v| l.hf_reference = v),
        ("levels", |l, v| {
            (l.room, l.room_hf, l.reflections, l.reverb) = (v as i32, v as i32, v as i32, v as i32);
        }),
    ];
    for (name, set) in fields {
        for v in [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            -1.0,
            0.0,
            2.0,
            1.0e30,
        ] {
            let mut l = generic();
            set(&mut l, v);
            let left = long_after(&l);
            assert!(left < 4.0, "{name} {v}: {left}");
        }
    }
}
