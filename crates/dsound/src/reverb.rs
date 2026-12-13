//! The EAX 3 listener reverb: our own, from the EAX 3 parameter
//! definitions (DSOAL and OpenAL Soft are behaviour references only). Early reflections from a
//! tapped delay line, late reverb from a four-line feedback delay network whose decay follows
//! `DecayTime` and `DecayHFRatio`, levels from `Room`, `RoomHF`, `Reflections` and `Reverb`.

use crate::eax::{Listener3, mb_to_gain};

/// The late reverb's line lengths in samples at 48 kHz for EAX's nominal 7.5 m room (mutually
/// prime, so the echoes do not stack).
const LINES: [usize; 4] = [1116, 1356, 1422, 1617];
/// Early reflection taps after `ReflectionsDelay`, in samples at 48 kHz, and their gains.
const TAPS: [(usize, f32); 4] = [(0, 1.0), (149, 0.8), (254, 0.6), (418, 0.5)];
/// Samples a parameter change takes (10 ms at 48 kHz).
const RAMP: f32 = 480.0;
/// The longest delay the lines and the pre-delay need (0.3 s + 0.1 s + room size 100 m).
const MAX_DELAY: usize = 48_000;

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
}

/// A delay line read at a fixed distance behind its write head.
#[derive(Debug, Clone)]
struct Delay {
    buf: Vec<f32>,
    at: usize,
}

impl Delay {
    fn new(len: usize) -> Self {
        Self { buf: vec![0.0; len.max(1)], at: 0 }
    }

    fn push(&mut self, x: f32) {
        self.at = (self.at + 1) % self.buf.len();
        self.buf[self.at] = x;
    }

    /// The sample written `d` samples ago (0: the last one).
    fn tap(&self, d: usize) -> f32 {
        let n = self.buf.len();
        self.buf[(self.at + n - d.min(n - 1)) % n]
    }
}

/// The EAX 3 reverb, at one sample rate.
#[derive(Debug, Clone)]
pub struct Reverb {
    rate: f32,
    cur: Params,
    target: Params,
    /// Samples (scaled to the rate) from the input to the first reflection and to the late reverb.
    early_delay: usize,
    late_delay: usize,
    line_len: [usize; 4],
    /// The input after `RoomHF`'s low-pass, its one-pole coefficient.
    in_lp: f32,
    hf_coef: f32,
    pre: Delay,
    lines: [Delay; 4],
    damp: [f32; 4],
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

impl Reverb {
    pub fn new(rate: u32) -> Self {
        let zero = Params { room: 0.0, room_hf: 1.0, reflections: 0.0, reverb: 0.0, g_lo: [0.0; 4], damp: [0.0; 4] };
        let rate = rate as f32;
        Self {
            rate,
            cur: zero,
            target: zero,
            early_delay: 0,
            late_delay: 0,
            line_len: LINES,
            in_lp: 0.0,
            hf_coef: coef(5000.0, rate),
            pre: Delay::new(MAX_DELAY),
            lines: LINES.map(|n| Delay::new(n * 14)),
            damp: [0.0; 4],
        }
    }

    /// Moves toward the listener block `l` over the next 10 ms (delays change at once).
    pub fn set_target(&mut self, l: &Listener3) {
        let k = self.rate / 48_000.0;
        let size = l.environment_size / 7.5;
        self.line_len = LINES.map(|n| ((n as f32 * size * k) as usize).clamp(16, n * 14 - 1));
        self.early_delay = ((l.reflections_delay * self.rate) as usize).min(MAX_DELAY / 2);
        self.late_delay = (((l.reflections_delay + l.reverb_delay) * self.rate) as usize).min(MAX_DELAY / 2);
        self.hf_coef = coef(l.hf_reference, self.rate);
        let gain = |len: usize, t60: f32| 10f32.powf(-3.0 * len as f32 / (self.rate * t60));
        self.target = Params {
            room: mb_to_gain(l.room),
            room_hf: mb_to_gain(l.room_hf),
            reflections: mb_to_gain(l.reflections),
            reverb: mb_to_gain(l.reverb),
            g_lo: self.line_len.map(|n| gain(n, l.decay_time)),
            damp: self.line_len.map(|n| {
                damping(gain(n, l.decay_time), gain(n, l.decay_time * l.decay_hf_ratio), l.hf_reference, self.rate)
            }),
        };
    }

    /// Jumps to the target at once (tests; a first block is ramped otherwise).
    pub fn settle(&mut self) {
        self.cur = self.target;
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
    }

    /// Adds the reverb of the stereo send bus `input` into `out` (both interleaved, same length).
    pub fn process(&mut self, input: &[f32], out: &mut [f32]) {
        let a = self.hf_coef;
        for (i, o) in input.as_chunks::<2>().0.iter().zip(out.as_chunks_mut::<2>().0.iter_mut()) {
            self.step_params();
            let p = self.cur;
            // RoomHF: the part above the HF reference at `room_hf`, the rest as it is.
            let x = 0.5 * (i[0] + i[1]);
            self.in_lp = (1.0 - a) * x + a * self.in_lp;
            let x = p.room * (self.in_lp + p.room_hf * (x - self.in_lp));
            self.pre.push(x);
            // Early reflections, alternating sides.
            let (mut l, mut r) = (0.0, 0.0);
            for (k, &(d, g)) in TAPS.iter().enumerate() {
                let s = self.pre.tap(self.early_delay + d) * g * p.reflections * 0.5;
                if k % 2 == 0 { l += s } else { r += s }
            }
            // Late: four lines, damped, mixed by a Hadamard matrix (energy-preserving).
            let feed = self.pre.tap(self.late_delay);
            let mut y = [0.0f32; 4];
            for k in 0..4 {
                let s = self.lines[k].tap(self.line_len[k] - 1);
                // The decay at low frequencies, and at the HF reference at `DecayHFRatio`.
                let b = p.damp[k];
                self.damp[k] = (1.0 - b) * s + b * self.damp[k];
                y[k] = p.g_lo[k] * self.damp[k];
            }
            let h = [
                y[0] + y[1] + y[2] + y[3],
                y[0] - y[1] + y[2] - y[3],
                y[0] + y[1] - y[2] - y[3],
                y[0] - y[1] - y[2] + y[3],
            ];
            for k in 0..4 {
                self.lines[k].push(0.5 * h[k] + feed);
            }
            let late = p.reverb * 0.5;
            l += late * (y[0] + y[2]);
            r += late * (y[1] + y[3]);
            o[0] += l;
            o[1] += r;
        }
    }
}
