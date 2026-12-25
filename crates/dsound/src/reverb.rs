//! The EAX 3 listener reverb: our own, from the EAX 3 parameter
//! definitions (DSOAL and OpenAL Soft are behaviour references only). Early reflections from a
//! tapped delay line; late reverb from a four-line feedback delay network whose decay follows
//! `DecayTime` and `DecayHFRatio`, levels from `Room`, `RoomHF`, `Reflections` and `Reverb`.
//!
//! The late network (2026-12-11 rework; the first one rang at fixed pitches in small rooms):
//! - Line lengths follow the EAX-to-EFX density, `EnvironmentSize`^3 / 16 capped at 1. Below a
//!   size of about 2.52 m (density 1) they scale with the cube root of the density, which is in
//!   proportion to the size. At and above it they stay at their longest, 95-190 ms. (Short lines
//!   in a small room were few, widely spaced modes: a pitched "metal tube".)
//! - `EnvironmentDiffusion` sets two all-pass diffusers inside each line's loop (echo density)
//!   and how much the lines scatter into each other per pass: from none (four separate combs, a
//!   grainy, echoing tail) to a full mix where every line feeds every line at +-1/2.
//! - The input into the network is scaled by `sqrt(1 - g^2)` for the average loop gain `g`, so
//!   the late energy of a unit impulse below the HF reference is `Room + Reverb` whatever the
//!   size and decay.

use crate::eax::{Listener3, mb_to_gain};

/// The late lines' lengths in seconds at density 1: steps of 2^(1/3) from 95 ms.
const LATE_LINES: [f32; 4] = [0.0950, 0.1197, 0.1508, 0.1900];
/// Each line's two in-loop all-pass diffusers, as fractions of its length.
const DIFFUSERS: [f32; 2] = [0.137, 0.0559];
/// Where each line takes its input, after `ReverbDelay`, in seconds at density 1 (spread so the
/// four lines do not start in step).
const LATE_TAPS: [f32; 4] = [0.0, 0.0061, 0.0127, 0.0173];
/// The diffusers' all-pass coefficient at `EnvironmentDiffusion` 1.
const DIFFUSER_GAIN: f32 = 0.7;
/// Early reflection taps after `ReflectionsDelay`, in samples at 48 kHz, and their gains.
const TAPS: [(usize, f32); 4] = [(0, 1.0), (149, 0.8), (254, 0.6), (418, 0.5)];
/// Seconds a change of a line's or diffuser's length crossfades over.
const FADE: f32 = 0.02;
/// Samples a parameter change takes (10 ms at 48 kHz).
const RAMP: f32 = 480.0;
/// The longest pre-delay in seconds (0.3 s reflections + 0.1 s reverb + the input taps).
const MAX_PRE: f32 = 0.42;

/// The loudest input sample taken (full scale is 1). What is past it, or not a number, is taken as
/// silence: the network feeds back into itself and would never lose it.
const MAX_IN: f32 = 1e6;

/// The values the sample loop uses, ramped toward their targets.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Params {
    room: f32,
    room_hf: f32,
    reflections: f32,
    reverb: f32,
    /// Per line: the gain at low frequencies, and the one-pole damping that brings it to the
    /// `DecayHFRatio` decay at the HF reference.
    g_lo: [f32; 4],
    damp: [f32; 4],
    /// The input's gain into the network, the diffusers' coefficient, and the cosine and sine
    /// of the scattering's rotation angle (see [`scatter`]).
    feed: f32,
    diffuse: f32,
    mix: (f32, f32),
}

/// A delay line read at a fixed distance behind its write head (power-of-two buffer).
#[derive(Debug, Clone)]
struct Delay {
    buf: Vec<f32>,
    mask: usize,
    at: usize,
}

impl Delay {
    /// A line that can be read up to `len` samples back.
    fn new(len: usize) -> Self {
        let n = (len + 1).next_power_of_two();
        Self {
            buf: vec![0.0; n],
            mask: n - 1,
            at: 0,
        }
    }

    fn push(&mut self, x: f32) {
        self.at = (self.at + 1) & self.mask;
        self.buf[self.at] = x;
    }

    /// The sample written `d` samples ago (0: the last one).
    fn tap(&self, d: usize) -> f32 {
        self.buf[self.at.wrapping_sub(d.min(self.mask)) & self.mask]
    }
}

/// How many old read points one crossfade can fade out together (each change that lands
/// inside a running fade adds one).
const FADING: usize = 4;

/// A delay line's read point, `len` samples back. When the length changes, the read crossfades
/// from the old point to the new one over `fade` samples instead of jumping (a jump in a full
/// line is a click). Out of a fade it reads one point, exactly as a fixed tap would.
#[derive(Debug, Clone, Copy)]
struct Reader {
    len: usize,
    from: [(usize, f32); FADING],
    n_from: usize,
    /// Samples into the fade (`fade`: none running).
    at: u32,
    fade: u32,
}

impl Reader {
    fn new(len: usize, fade: u32) -> Self {
        let fade = fade.max(1);
        Self {
            len,
            from: [(1, 0.0); FADING],
            n_from: 0,
            at: fade,
            fade,
        }
    }

    /// The weights of the old reads and of the new one `at` samples into a fade: equal gain,
    /// they sum to 1. (Equal power measured worse on a zone switch, 4.08 against 2.75 times the
    /// tail's RMS with 1.69 steady: the old and new reads of a line are partly correlated.)
    fn weights(&self, at: u32) -> (f32, f32) {
        let x = at as f32 / self.fade as f32;
        (1.0 - x, x)
    }

    /// Moves the read to `len`, now (`fade` false: nothing has been read yet) or by a crossfade.
    /// A change during a fade starts a new fade from the blend as it is, so nothing jumps:
    /// every point read now keeps its weight, and all of them fade out together.
    fn set(&mut self, len: usize, fade: bool) {
        if len == self.len {
            return;
        }
        if !fade {
            *self = Self::new(len, self.fade);
            return;
        }
        // The points read now with their weights (one more than a fade holds, for a moment).
        let mut pts = [(1, 0.0); FADING + 1];
        let mut n = 0;
        let mut add = |d: usize, w: f32| -> usize {
            if let Some(i) = pts[..n].iter().position(|e| e.0 == d) {
                pts[i].1 += w;
                i
            } else {
                pts[n] = (d, w);
                n += 1;
                n - 1
            }
        };
        let newest = if self.at >= self.fade {
            add(self.len, 1.0)
        } else {
            let (old, new) = self.weights(self.at);
            for &(d, w) in &self.from[..self.n_from] {
                add(d, w * old);
            }
            add(self.len, new)
        };
        if n > FADING {
            // More changes inside one fade than it holds: the faintest older point gives its
            // weight to the newest one, so the total stays 1 (a small change of content, not a
            // drop in level).
            let faint = (0..n)
                .filter(|&i| i != newest)
                .min_by(|&a, &b| pts[a].1.total_cmp(&pts[b].1))
                .unwrap_or(0);
            let w = pts[faint].1;
            pts[newest].1 += w;
            pts[faint] = pts[n - 1];
            n -= 1;
        }
        self.from.copy_from_slice(&pts[..FADING]);
        self.n_from = n;
        self.len = len;
        self.at = 0;
    }

    /// Ends any fade (tests: [`Reverb::settle`]).
    fn settle(&mut self) {
        self.at = self.fade;
    }

    fn read(&mut self, line: &Delay) -> f32 {
        if self.at >= self.fade {
            return line.tap(self.len - 1);
        }
        let (old, new) = self.weights(self.at);
        self.at += 1;
        let mut s = new * line.tap(self.len - 1);
        for &(d, w) in &self.from[..self.n_from] {
            s += old * w * line.tap(d - 1);
        }
        s
    }
}

/// A Schroeder all-pass of delay `read.len` and coefficient `a` (lossless: it moves energy in
/// time).
#[derive(Debug, Clone)]
struct Allpass {
    line: Delay,
    read: Reader,
}

impl Allpass {
    fn process(&mut self, x: f32, a: f32) -> f32 {
        let z = self.read.read(&self.line);
        let w = x + a * z;
        self.line.push(w);
        z - a * w
    }
}

/// The EAX 3 reverb, at one sample rate.
#[derive(Debug, Clone)]
pub struct Reverb {
    rate: f32,
    cur: Params,
    target: Params,
    /// Where the early reflections' taps and each late line's input read the pre-delay line.
    early_read: [Reader; 4],
    late_read: [Reader; 4],
    /// Where each late line is read (its length).
    line_read: [Reader; 4],
    tap_at: [usize; 4],
    /// The input after `RoomHF`'s low-pass, its one-pole coefficient.
    in_lp: f32,
    hf_coef: f32,
    pre: Delay,
    lines: [Delay; 4],
    diffusers: [[Allpass; 2]; 4],
    damp: [f32; 4],
    /// Audio has gone through: a length change crossfades from now on.
    started: bool,
}

/// The one-pole low-pass coefficient for a corner at `hz`.
fn coef(hz: f32, rate: f32) -> f32 {
    (-2.0 * std::f32::consts::PI * hz / rate).exp()
}

/// The one-pole coefficient `b` of a line filter `g_lo (1 - b) / (1 - b z^-1)` whose gain at
/// `hz` is `g_hf` (a line's high-frequency decay; Jot's absorption filter). 0 when the high
/// frequencies decay no faster (a ratio of 1 or more).
fn damping(g_lo: f32, g_hf: f32, hz: f32, rate: f32) -> f32 {
    if g_lo <= 0.0 || g_hf >= g_lo {
        return 0.0;
    }
    let r = (g_hf / g_lo).powi(2);
    let c = (2.0 * std::f32::consts::PI * hz / rate).cos();
    let p = 1.0 - r * c;
    let q = 1.0 - r;
    ((p - (p * p - q * q).max(0.0).sqrt()) / q).clamp(0.0, 0.999)
}

/// The smallest prime at or above `n` (line lengths without common factors).
fn prime_from(n: usize) -> usize {
    let prime = |m: usize| {
        m >= 2
            && (2..)
                .take_while(|d| d * d <= m)
                .all(|d| !m.is_multiple_of(d))
    };
    (n..).find(|&m| prime(m)).unwrap_or(n)
}

/// The lines scattering into each other once per pass: two layers of plane rotations by one
/// angle (cosine `c`, sine `s`), as in a butterfly. The first layer turns lines 0 and 1 into each
/// other, and 2 and 3; the second turns 0 and 2, and 1 and 3. Each rotation keeps the energy of
/// its pair, so the whole matrix is orthogonal and the loop's decay is set by the line gains
/// alone. At 0 degrees nothing mixes; at 45 degrees every output is half of each of the four
/// inputs, with signs (the most even mix four lines can have). `EnvironmentDiffusion` maps
/// linearly onto 0-45 degrees. While the angle ramps, `c` and `s` move on a chord inside the
/// unit circle, so each rotation can only shrink its pair a little, never grow it.
fn scatter(v: [f32; 4], c: f32, s: f32) -> [f32; 4] {
    let a = [
        c * v[0] + s * v[1],
        c * v[1] - s * v[0],
        c * v[2] + s * v[3],
        c * v[3] - s * v[2],
    ];
    [
        c * a[0] + s * a[2],
        c * a[1] + s * a[3],
        c * a[2] - s * a[0],
        c * a[3] - s * a[1],
    ]
}

/// How far the late lines are scaled down for a room of `size` metres: the cube root of the
/// EAX-to-EFX density (`size^3 / 16`, at most 1).
fn line_scale(size: f32) -> f32 {
    (size * size * size / 16.0).min(1.0).cbrt()
}

impl Reverb {
    pub fn new(rate: u32) -> Self {
        let zero = Params {
            room: 0.0,
            room_hf: 1.0,
            reflections: 0.0,
            reverb: 0.0,
            g_lo: [0.0; 4],
            damp: [0.0; 4],
            feed: 0.0,
            diffuse: 0.0,
            mix: (1.0, 0.0),
        };
        let rate = rate as f32;
        let samples = |t: f32| (t * rate).ceil() as usize;
        let longest = |k: usize| samples(LATE_LINES[k]) + 2;
        let fade = samples(FADE) as u32;
        let mut r = Self {
            rate,
            cur: zero,
            target: zero,
            early_read: TAPS.map(|(d, _)| Reader::new(d + 1, fade)),
            late_read: [Reader::new(1, fade); 4],
            line_read: [Reader::new(1, fade); 4],
            tap_at: [0; 4],
            in_lp: 0.0,
            hf_coef: coef(5000.0, rate),
            pre: Delay::new(samples(MAX_PRE).max(TAPS[3].0 * 2)),
            lines: std::array::from_fn(|k| Delay::new(longest(k) + 64)),
            diffusers: std::array::from_fn(|k| {
                DIFFUSERS.map(|f| Allpass {
                    line: Delay::new((longest(k) as f32 * f) as usize + 2),
                    read: Reader::new(2, fade),
                })
            }),
            damp: [0.0; 4],
            started: false,
        };
        r.set_lengths(1.0);
        r
    }

    /// The late lines', diffusers' and input taps' lengths for a line scale (0..=1).
    fn set_lengths(&mut self, scale: f32) {
        let fade = self.started;
        for k in 0..4 {
            let n = (LATE_LINES[k] * scale * self.rate) as usize;
            self.line_read[k].set(prime_from(n.max(8)).min(self.lines[k].mask), fade);
            for (d, f) in self.diffusers[k].iter_mut().zip(DIFFUSERS) {
                d.read.set(
                    prime_from(((n as f32 * f) as usize).max(2)).min(d.line.mask),
                    fade,
                );
            }
            self.tap_at[k] = (LATE_TAPS[k] * scale * self.rate) as usize;
        }
    }

    /// Moves toward the listener block `l`: levels and filters over the next 10 ms, and every
    /// delay (the pre-delay taps, the late lines' and diffusers' lengths) by a 20 ms crossfade.
    /// Its fields are limited to their EAX 3 ranges, outside of which the network can blow up.
    pub fn set_target(&mut self, l: &Listener3) {
        let l = l.limited();
        self.set_lengths(line_scale(l.environment_size));
        let max_pre = (MAX_PRE * self.rate) as usize - TAPS[3].0 - 1;
        let early = ((l.reflections_delay * self.rate) as usize).min(max_pre);
        let late = ((l.reflections_delay + l.reverb_delay) * self.rate) as usize;
        let late = late.min(max_pre - self.tap_at[3]);
        // A read `len` samples back gets the sample written `len - 1` ago (as `Delay::tap`).
        for (r, &(d, _)) in self.early_read.iter_mut().zip(&TAPS) {
            r.set(early + d + 1, self.started);
        }
        for (r, &at) in self.late_read.iter_mut().zip(&self.tap_at) {
            r.set(late + at + 1, self.started);
        }
        self.hf_coef = coef(l.hf_reference, self.rate);
        // A pass round a line's loop: the line and its two diffusers (an all-pass delays by its
        // length on average).
        let loop_len: [usize; 4] = std::array::from_fn(|k| {
            self.line_read[k].len + self.diffusers[k].iter().map(|d| d.read.len).sum::<usize>()
        });
        let gain = |len: f32, t60: f32| 10f32.powf(-3.0 * len / (self.rate * t60));
        let mean = loop_len.iter().sum::<usize>() as f32 / 4.0;
        let g = gain(mean, l.decay_time);
        let d = l.environment_diffusion;
        let angle = d * std::f32::consts::FRAC_PI_4;
        self.target = Params {
            room: mb_to_gain(l.room),
            room_hf: mb_to_gain(l.room_hf),
            reflections: mb_to_gain(l.reflections),
            reverb: mb_to_gain(l.reverb),
            g_lo: loop_len.map(|n| gain(n as f32, l.decay_time)),
            damp: loop_len.map(|n| {
                let n = n as f32;
                damping(gain(n, l.decay_time), gain(n, l.decay_time * l.decay_hf_ratio), l.hf_reference, self.rate)
            }),
            feed: (1.0 - g * g).max(0.0).sqrt(),
            diffuse: DIFFUSER_GAIN * d,
            mix: (angle.cos(), angle.sin()),
        };
    }

    /// Jumps to the target at once (tests; a first block is ramped otherwise).
    pub fn settle(&mut self) {
        self.cur = self.target;
        for (line, diffusers) in self.line_read.iter_mut().zip(&mut self.diffusers) {
            line.settle();
            diffusers.iter_mut().for_each(|d| d.read.settle());
        }
        self.early_read
            .iter_mut()
            .chain(&mut self.late_read)
            .for_each(Reader::settle);
    }

    fn step_params(&mut self) {
        let r = |c: &mut f32, t: f32| *c += (t - *c) / RAMP;
        let t = self.target;
        r(&mut self.cur.room, t.room);
        r(&mut self.cur.room_hf, t.room_hf);
        r(&mut self.cur.reflections, t.reflections);
        r(&mut self.cur.reverb, t.reverb);
        for i in 0..4 {
            r(&mut self.cur.g_lo[i], t.g_lo[i]);
            r(&mut self.cur.damp[i], t.damp[i]);
        }
        r(&mut self.cur.feed, t.feed);
        r(&mut self.cur.diffuse, t.diffuse);
        r(&mut self.cur.mix.0, t.mix.0);
        r(&mut self.cur.mix.1, t.mix.1);
    }

    /// Adds the reverb of the stereo send bus `input` into `out` (both interleaved, same length).
    pub fn process(&mut self, input: &[f32], out: &mut [f32]) {
        self.started = true;
        let a = self.hf_coef;
        for (i, o) in input.as_chunks::<2>().0.iter().zip(out.as_chunks_mut::<2>().0.iter_mut()) {
            self.step_params();
            let p = self.cur;
            // RoomHF: the part above the HF reference at `room_hf`, the rest as it is.
            let x = 0.5 * (i[0] + i[1]);
            let x = if x.abs() <= MAX_IN { x } else { 0.0 };
            self.in_lp = (1.0 - a) * x + a * self.in_lp;
            let x = p.room * (self.in_lp + p.room_hf * (x - self.in_lp));
            self.pre.push(x);
            // Early reflections, alternating sides.
            let (mut l, mut r) = (0.0, 0.0);
            for (k, &(_, g)) in TAPS.iter().enumerate() {
                let s = self.early_read[k].read(&self.pre) * g * p.reflections * 0.5;
                if k % 2 == 0 { l += s } else { r += s }
            }
            // Late: each line's output, damped, plus its share of the input, through its two
            // diffusers; then scattered back into the lines.
            let mut v = [0.0f32; 4];
            for k in 0..4 {
                let s = self.line_read[k].read(&self.lines[k]);
                // The decay at low frequencies, and at the HF reference at `DecayHFRatio`.
                let b = p.damp[k];
                self.damp[k] = (1.0 - b) * s + b * self.damp[k];
                let mut u = p.g_lo[k] * self.damp[k] + p.feed * self.late_read[k].read(&self.pre);
                for d in &mut self.diffusers[k] {
                    u = d.process(u, p.diffuse);
                }
                v[k] = u;
            }
            let w = scatter(v, p.mix.0, p.mix.1);
            for k in 0..4 {
                self.lines[k].push(w[k]);
            }
            let late = p.reverb * std::f32::consts::FRAC_1_SQRT_2;
            l += late * (v[0] + v[2]);
            r += late * (v[1] + v[3]);
            o[0] += l;
            o[1] += r;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scattering_is_orthogonal_at_every_diffusion() {
        for d in [0.0f32, 0.21, 0.5, 1.0] {
            let t = d * std::f32::consts::FRAC_PI_4;
            // The matrix's columns are its responses to the unit vectors; its rows are those of
            // the transpose.
            let cols: Vec<[f32; 4]> = (0..4)
                .map(|k| {
                    let mut e = [0.0; 4];
                    e[k] = 1.0;
                    scatter(e, t.cos(), t.sin())
                })
                .collect();
            for i in 0..4 {
                for j in 0..4 {
                    let dot: f32 = (0..4).map(|k| cols[k][i] * cols[k][j]).sum();
                    let want = if i == j { 1.0 } else { 0.0 };
                    assert!(
                        (dot - want).abs() < 1e-6,
                        "diffusion {d}: rows {i} and {j} dot {dot}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_crossfade_past_its_points_keeps_its_weight() {
        // Six distinct lengths, a change every 4 samples of a 20-sample fade: the fifth change
        // finds more points than a fade holds. Reading a line of ones gives the total weight.
        let mut line = Delay::new(64);
        (0..64).for_each(|_| line.push(1.0));
        let mut r = Reader::new(10, 20);
        for len in [20, 30, 40, 50, 60] {
            r.set(len, true);
            for _ in 0..4 {
                let w = r.read(&line);
                assert!((w - 1.0).abs() < 1e-6, "total weight {w} at length {len}");
            }
        }
        assert_eq!(r.n_from, FADING, "the cap was reached");
    }

    #[test]
    fn full_diffusion_mixes_every_line_into_every_line() {
        let t = std::f32::consts::FRAC_PI_4;
        for k in 0..4 {
            let mut e = [0.0; 4];
            e[k] = 1.0;
            let w = scatter(e, t.cos(), t.sin());
            assert!(
                w.iter().all(|x| (x.abs() - 0.5).abs() < 1e-6),
                "line {k}: {w:?}"
            );
        }
    }
}
