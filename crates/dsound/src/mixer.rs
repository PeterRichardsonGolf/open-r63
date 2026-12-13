//! The mixer: PCM voices (8/16-bit, mono/stereo, any rate) into 48 kHz stereo `f32`, with
//! linear interpolation, DirectSound volume (hundredths of a dB) and pan.

/// Output rate.
pub const RATE: u32 = 48_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub channels: u16,
    pub bits: u16,
    pub rate: u32,
}

impl Format {
    pub fn frame_bytes(&self) -> u32 {
        u32::from(self.channels) * u32::from(self.bits / 8)
    }
}

/// One playing buffer, as the mixer sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Voice {
    pub fmt: Format,
    /// Play position in source frames.
    pub pos: f64,
    pub looping: bool,
    pub playing: bool,
    /// Left/right gains (volume, pan and 3D combined).
    pub gains: (f32, f32),
    /// Playback rate (`SetFrequency`), source frames per second.
    pub rate: u32,
}

/// A DirectSound volume (hundredths of a dB, -10000..=0) as a linear gain.
pub fn gain_db(hundredths: i32) -> f32 {
    if hundredths <= -10000 {
        0.0
    } else {
        10f32.powf(hundredths.min(0) as f32 / 2000.0)
    }
}

/// DirectSound pan (-10000 left .. 10000 right): the other side is attenuated.
pub fn pan_gains(pan: i32) -> (f32, f32) {
    let pan = pan.clamp(-10000, 10000);
    if pan > 0 {
        (gain_db(-pan), 1.0)
    } else {
        (1.0, gain_db(pan))
    }
}

/// Sample `frame`, channel `ch` of `data` in -1..1 (silence past the end).
fn sample(data: &[u8], fmt: Format, frame: usize, ch: usize) -> f32 {
    let ch = ch.min(usize::from(fmt.channels) - 1);
    let fb = fmt.frame_bytes() as usize;
    match fmt.bits {
        8 => data
            .get(frame * fb + ch)
            .map_or(0.0, |&b| (f32::from(b) - 128.0) / 127.0),
        _ => {
            let at = frame * fb + 2 * ch;
            data.get(at..at + 2).map_or(0.0, |b| {
                f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0
            })
        }
    }
}

/// Adds `voice` into `out` (interleaved stereo at [`RATE`]), advancing it; a one-shot voice
/// stops at its end, a looping one wraps.
pub fn mix_voice(out: &mut [f32], data: &[u8], v: &mut Voice) {
    let fb = v.fmt.frame_bytes().max(1) as usize;
    let frames = data.len() / fb;
    if frames == 0 || !v.playing {
        return;
    }
    // One loop per common format, so the per-sample work is a load and a convert; each reads
    // the same samples as [`sample`] (which the general case still uses).
    let s16 = |b: [u8; 2]| f32::from(i16::from_le_bytes(b)) / 32768.0;
    let s8 = |b: u8| (f32::from(b) - 128.0) / 127.0;
    match (v.fmt.bits, v.fmt.channels) {
        (16, 1) => {
            let d = data.as_chunks::<2>().0;
            mix_frames(out, frames, v, |i| {
                let x = s16(d[i]);
                (x, x)
            });
        }
        (16, 2) => {
            let d = data.as_chunks::<4>().0;
            mix_frames(out, frames, v, |i| {
                let f = d[i];
                (s16([f[0], f[1]]), s16([f[2], f[3]]))
            });
        }
        (8, 1) => mix_frames(out, frames, v, |i| {
            let x = s8(data[i]);
            (x, x)
        }),
        (8, 2) => {
            let d = data.as_chunks::<2>().0;
            mix_frames(out, frames, v, |i| (s8(d[i][0]), s8(d[i][1])));
        }
        _ => {
            let fmt = v.fmt;
            mix_frames(out, frames, v, |i| {
                (sample(data, fmt, i, 0), sample(data, fmt, i, 1))
            });
        }
    }
}

/// The mixing loop over a voice of `frames` source frames; `at(i)` is frame `i`'s left and
/// right sample.
#[inline(always)]
fn mix_frames(out: &mut [f32], frames: usize, v: &mut Voice, at: impl Fn(usize) -> (f32, f32)) {
    let step = f64::from(v.rate.max(1)) / f64::from(RATE);
    let (gl, gr) = v.gains;
    for o in out.as_chunks_mut::<2>().0 {
        if v.pos >= frames as f64 {
            if v.looping {
                v.pos %= frames as f64;
            } else {
                // A one-shot that reaches its end stops and rewinds, so Play() starts it over.
                v.playing = false;
                v.pos = 0.0;
                return;
            }
        }
        let i = v.pos as usize;
        let t = (v.pos - i as f64) as f32;
        let next = if i + 1 < frames {
            i + 1
        } else if v.looping {
            0
        } else {
            i
        };
        let (a, b) = (at(i), at(next));
        o[0] += (a.0 + (b.0 - a.0) * t) * gl;
        o[1] += (a.1 + (b.1 - a.1) * t) * gr;
        v.pos += step;
    }
    if v.pos >= frames as f64 {
        if v.looping {
            v.pos %= frames as f64;
        } else {
            // Played exactly to its end: finished.
            v.playing = false;
            v.pos = 0.0;
        }
    }
}

/// Above this level the limiter bends the signal.
const KNEE: f32 = 0.85;

/// Soft limiter for the final mix: samples below [`KNEE`] pass unchanged, louder ones are
/// compressed smoothly towards full scale (never past it), so summed voices do not hard-clip
/// in the output device.
pub fn limit(out: &mut [f32]) {
    let room = 1.0 - KNEE;
    for x in out {
        let a = x.abs();
        if a > KNEE {
            *x = (KNEE + room * ((a - KNEE) / room).tanh()).copysign(*x);
        }
    }
}

/// FNV-64 of a mixed block's samples (their `f32` bits, little-endian, in order). It hashes our
/// own output (`RS3_AUDIO_HASH`), so two runs that mixed the same audio hash the same.
pub fn block_hash(block: &[f32]) -> u64 {
    block.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, x| {
        x.to_bits()
            .to_le_bytes()
            .iter()
            .fold(h, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3))
    })
}
