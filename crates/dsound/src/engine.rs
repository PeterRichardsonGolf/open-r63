//! The mixing engine: every buffer's data (host copies, updated on `Unlock`) and play state,
//! behind one lock so the audio device's callback thread can mix while the game's frame thread
//! changes parameters. With a device, mixing runs on the device's clock and a slow game frame
//! no longer starves the output; without one (tests, headless) the frame loop renders.
//!
//! `render` sets flush-to-zero and denormals-are-zero (MXCSR) for its own scope only, and puts
//! the caller's MXCSR back before it returns. Rust and LLVM assume the default floating-point
//! environment, so code run under FTZ/DAZ may differ from it in subnormal values; that is fine
//! for mixing, but keep the scope to `render`: do not set them for longer or on other paths (the
//! game thread, which renders in frame mode, needs its MXCSR exactly as the launcher pins it).

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::mixer::{self, Format, Voice};
use crate::sink::{Ring, WavFile};

/// Hashes a `u32` id with one multiply: buffer ids are small and sequential, and the maps keyed
/// by them are looked up on every DirectSound call, where SipHash showed in profiles.
#[derive(Default)]
pub(crate) struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
    }

    fn write_u32(&mut self, x: u32) {
        self.0 = u64::from(x).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

/// A map keyed by buffer id.
pub(crate) type IdMap<V> = HashMap<u32, V, BuildHasherDefault<IdHasher>>;

impl VoiceParams {
    /// The same parameters to the bit (`==` would call 0.0 and -0.0 gains equal).
    pub fn same(&self, o: &Self) -> bool {
        self.gains.0.to_bits() == o.gains.0.to_bits()
            && self.gains.1.to_bits() == o.gains.1.to_bits()
            && self.send.to_bits() == o.send.to_bits()
            && self.elsewhere.map(f32::to_bits) == o.elsewhere.map(f32::to_bits)
            && self.rate == o.rate
            && self.looping == o.looping
    }

    /// The gain into the reverb now, once no change of room is fading.
    pub fn reverb_gain(&self) -> f32 {
        self.elsewhere.unwrap_or(self.send)
    }
}

/// What the frame thread decides about a voice (volume, pan and 3D folded into gains).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceParams {
    pub gains: (f32, f32),
    /// Source frames per second (`SetFrequency`, else the format's rate).
    pub rate: u32,
    pub looping: bool,
    /// The gain into the EAX reverb (volume, the buffer's `Room`, and for a 3D buffer the room
    /// rolloff and automatic send decay; not the dry gains); 0 without a listener block.
    pub send: f32,
    /// The gain into the reverb instead of `send` while the voice is in another room than the
    /// listener (`None`: the same room, or unknown). A playing voice fades over [`ROOM_FADE`]
    /// samples when it goes from one to the other.
    pub elsewhere: Option<f32>,
}

/// Samples a playing voice's send takes from one room's level to the other's: 50 ms.
const ROOM_FADE: u32 = mixer::RATE / 20;

/// The most frames mixed at once (250 ms): the scratch buffers are made this long at the start, so
/// that the audio device's callback thread never allocates. A longer block is mixed in pieces.
const BLOCK: usize = mixer::RATE as usize / 4;

/// Run-wide output telemetry.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EngineStats {
    pub mixed_frames: u64,
    /// Time spent in the EAX reverb, all told (nanoseconds): wall time, and the rendering
    /// thread's CPU time (without the time it was preempted; 0 where the platform has no
    /// thread clock).
    pub reverb_ns: u64,
    pub reverb_cpu_ns: u64,
    /// RMS of the last rendered span, and the largest sample so far (both before the limiter).
    pub rms: f32,
    pub peak: f32,
    pub audible_frames: u64,
}

#[derive(Debug)]
struct EVoice {
    data: u32,
    fmt: Format,
    pos: f64,
    playing: bool,
    params: VoiceParams,
    /// Source frames played since it last started.
    played: f64,
    /// A stream: a looping buffer the game refills while it plays. It is only played up to
    /// `fresh_until` (in `played` frames): past that the game didn't refill in time (a long
    /// load holds its stream thread), and replaying the stale loop sounds like a stuck record.
    streaming: bool,
    fresh_until: f64,
    /// A change of room fading: the send it started from, and the samples left.
    room_fade: (f32, u32),
}

impl EVoice {
    fn new(data: u32, fmt: Format, params: VoiceParams) -> Self {
        Self {
            data,
            fmt,
            pos: 0.0,
            playing: false,
            params,
            played: 0.0,
            streaming: false,
            fresh_until: 0.0,
            room_fade: (0.0, 0),
        }
    }

    /// The send `i` samples from now: the parameters' own, or on the way there from the send
    /// before a change of room.
    fn send_at(&self, i: usize) -> f32 {
        let (from, left) = self.room_fade;
        let to = self.params.reverb_gain();
        let left = left.saturating_sub(i as u32);
        if left == 0 {
            to
        } else {
            to + (from - to) * left as f32 / ROOM_FADE as f32
        }
    }

    fn set_params(&mut self, p: VoiceParams) {
        if p.elsewhere.is_some() != self.params.elsewhere.is_some() {
            // Only a sound being heard fades; one not mixed yet has its level from the start.
            let heard = self.playing && self.played > 0.0;
            self.room_fade = if heard {
                (self.send_at(0), ROOM_FADE)
            } else {
                (0.0, 0)
            };
        }
        self.params = p;
    }
}

struct State {
    /// The EAX 3 listener reverb the game set (`None`: EAX off, the dry mix only), and the
    /// send bus it reads ([`BLOCK`] frames, as `faded`).
    reverb: Option<crate::reverb::Reverb>,
    bus: Vec<f32>,
    /// Scratch: a voice whose send is fading.
    faded: Vec<f32>,
    voices: IdMap<EVoice>,
    /// Buffer bytes by data id (a duplicate's voice points at its parent's data).
    data: IdMap<Vec<u8>>,
    stats: EngineStats,
    ring: Ring,
    tap: Option<WavFile>,
    /// `RS3_AUDIO_HASH`: hash each mixed block (after the limiter), and log it.
    hash: Option<BlockHashes>,
}

/// The block hashes of a run: the last one, the block count, and the log file.
#[derive(Default)]
struct BlockHashes {
    last: u64,
    blocks: u64,
    log: Option<std::io::BufWriter<std::fs::File>>,
}

impl BlockHashes {
    /// From `RS3_AUDIO_HASH=<file>`: one line per mixed block, `<block> <frames> <fnv64 hex>`.
    fn from_env() -> Option<Self> {
        let path = std::env::var("RS3_AUDIO_HASH").ok()?;
        match std::fs::File::create(&path) {
            Ok(f) => {
                eprintln!("[audio-hash] per-block mixed-audio hash to {path}");
                Some(Self { log: Some(std::io::BufWriter::new(f)), ..Self::default() })
            }
            Err(e) => {
                eprintln!("[audio-hash] {path}: {e}");
                None
            }
        }
    }

    fn block(&mut self, out: &[f32]) {
        use std::io::Write;
        self.last = mixer::block_hash(out);
        self.blocks += 1;
        if let Some(f) = &mut self.log {
            let _ = writeln!(f, "{} {} {:016x}", self.blocks, out.len() / 2, self.last);
            if self.blocks.is_multiple_of(32) {
                let _ = f.flush();
            }
        }
    }
}

/// Flush to zero and denormals are zero (MXCSR bits 15 and 6) on the calling thread while it
/// lives; the caller's MXCSR comes back on drop. Nothing on targets without SSE control.
struct FlushToZero {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    saved: u32,
}

impl FlushToZero {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    fn new() -> Self {
        let mut saved = 0u32;
        // SAFETY: stores the calling thread's MXCSR to a local, then loads it with FTZ and DAZ
        // set (valid on every SSE2 CPU); `drop` loads the saved value back.
        unsafe {
            std::arch::asm!("stmxcsr [{0}]", in(reg) &mut saved, options(nostack));
            let ftz = saved | 0x8040;
            std::arch::asm!("ldmxcsr [{0}]", in(reg) &ftz, options(nostack, readonly));
        }
        Self { saved }
    }

    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    fn new() -> Self {
        Self {}
    }
}

impl Drop for FlushToZero {
    fn drop(&mut self) {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        // SAFETY: loads the value `new` stored from this thread's MXCSR.
        unsafe {
            std::arch::asm!("ldmxcsr [{0}]", in(reg) &self.saved, options(nostack, readonly));
        }
    }
}

/// The calling thread's CPU time so far in nanoseconds (0 without a thread clock).
fn thread_cpu_ns() -> u64 {
    #[cfg(unix)]
    {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: a valid out-pointer for the calling thread's clock.
        if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) } == 0 {
            return t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64;
        }
    }
    0
}

/// Cheap to clone: every clone is the same engine.
#[derive(Clone)]
pub struct Engine(Arc<Mutex<State>>);

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("voices", &self.lock().voices.len())
            .finish()
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(State {
            voices: IdMap::default(),
            data: IdMap::default(),
            stats: EngineStats::default(),
            ring: Ring::new(crate::RING_FRAMES),
            tap: None,
            hash: BlockHashes::from_env(),
            reverb: None,
            bus: vec![0.0; 2 * BLOCK],
            faded: vec![0.0; 2 * BLOCK],
        })))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The EAX 3 listener block to render (`None`: no reverb).
    pub fn set_reverb(&self, l: Option<crate::eax::Listener3>) {
        use crate::reverb::Reverb;
        // Its delay lines are large: they are made and freed without the lock, which the audio
        // device's callback thread waits for.
        let mut made =
            (l.is_some() && self.lock().reverb.is_none()).then(|| Reverb::new(mixer::RATE));
        let mut s = self.lock();
        let gone = match &l {
            Some(l) => {
                s.reverb
                    .get_or_insert_with(|| made.take().unwrap_or_else(|| Reverb::new(mixer::RATE)))
                    .set_target(l);
                None
            }
            None => s.reverb.take(),
        };
        drop(s);
        drop(gone);
    }

    /// A new buffer of `len` zero bytes, stopped at frame 0.
    pub fn add_voice(&self, id: u32, fmt: Format, len: usize) {
        let mut s = self.lock();
        s.data.insert(id, vec![0; len]);
        let params = VoiceParams {
            gains: (1.0, 1.0),
            rate: fmt.rate,
            looping: false,
            send: 0.0,
            elsewhere: None,
        };
        s.voices.insert(id, EVoice::new(id, fmt, params));
    }

    /// `DuplicateSoundBuffer`: `id` plays `from`'s data with its own state.
    pub fn share_voice(&self, id: u32, from: u32) {
        let mut s = self.lock();
        let Some(f) = s.voices.get(&from) else { return };
        let v = EVoice::new(f.data, f.fmt, f.params);
        s.voices.insert(id, v);
    }

    /// Forgets a voice, and its data once no voice uses it.
    pub fn remove_voice(&self, id: u32) {
        let mut s = self.lock();
        if let Some(v) = s.voices.remove(&id)
            && !s.voices.values().any(|o| o.data == v.data)
        {
            s.data.remove(&v.data);
        }
    }

    /// Copies `bytes` into the voice's data at `offset` (clipped to the buffer).
    pub fn write(&self, id: u32, offset: usize, bytes: &[u8]) {
        let mut s = self.lock();
        let Some(d) = s.voices.get(&id).map(|v| v.data) else {
            return;
        };
        let len = s.data.get(&d).map_or(0, Vec::len);
        if offset >= len {
            return;
        }
        let n = bytes.len().min(len - offset);
        if let Some(buf) = s.data.get_mut(&d) {
            buf[offset..offset + n].copy_from_slice(&bytes[..n]);
        }
        if let Some(v) = s.voices.get_mut(&id)
            && v.playing
            && v.params.looping
        {
            let fb = v.fmt.frame_bytes().max(1) as usize;
            let frames = (len / fb) as f64;
            if !v.streaming {
                // Everything already in the buffer was written for this pass.
                v.streaming = true;
                v.fresh_until = v.played + frames;
            }
            // Where the written frames come round next, counted in frames played.
            let ahead = ((offset / fb) as f64 - v.pos).rem_euclid(frames);
            let end = v.played + ahead + (n / fb) as f64;
            v.fresh_until = v.fresh_until.max(end);
        }
    }

    pub fn set_params(&self, id: u32, p: VoiceParams) {
        if let Some(v) = self.lock().voices.get_mut(&id) {
            v.set_params(p);
        }
    }

    /// New parameters for a voice that still plays: false, and nothing changed, if it does not. One
    /// step, so the audio thread cannot end the voice between the answer and the change.
    pub fn set_params_if_playing(&self, id: u32, p: VoiceParams) -> bool {
        let mut s = self.lock();
        let v = s.voices.get_mut(&id).filter(|v| v.playing);
        v.map(|v| v.set_params(p)).is_some()
    }

    /// [`Self::set_params`] for several voices under one lock.
    pub fn set_params_many(&self, items: &[(u32, VoiceParams)]) {
        if items.is_empty() {
            return;
        }
        let mut s = self.lock();
        for &(id, p) in items {
            if let Some(v) = s.voices.get_mut(&id) {
                v.set_params(p);
            }
        }
    }

    pub fn play(&self, id: u32) {
        if let Some(v) = self.lock().voices.get_mut(&id)
            && !v.playing
        {
            v.playing = true;
            v.room_fade = (0.0, 0);
            v.played = 0.0;
            v.streaming = false;
        }
    }

    pub fn stop(&self, id: u32) {
        if let Some(v) = self.lock().voices.get_mut(&id) {
            v.playing = false;
        }
    }

    /// Sets the play position (source frames).
    pub fn set_pos(&self, id: u32, frames: f64) {
        if let Some(v) = self.lock().voices.get_mut(&id) {
            v.pos = frames;
        }
    }

    pub fn pos(&self, id: u32) -> f64 {
        self.lock().voices.get(&id).map_or(0.0, |v| v.pos)
    }

    pub fn playing(&self, id: u32) -> bool {
        self.lock().voices.get(&id).is_some_and(|v| v.playing)
    }

    /// Keeps the ids whose voice is playing (one lock for all of them).
    pub(crate) fn retain_playing(&self, ids: &mut Vec<u32>) {
        if ids.is_empty() {
            return;
        }
        let s = self.lock();
        ids.retain(|id| s.voices.get(id).is_some_and(|v| v.playing));
    }

    /// The parameters the voice mixes with now (tests and telemetry).
    pub fn params(&self, id: u32) -> Option<VoiceParams> {
        self.lock().voices.get(&id).map(|v| v.params)
    }

    /// Also writes everything rendered to this WAV file (`--record-audio`), or stops.
    pub fn set_tap(&self, tap: Option<WavFile>) {
        self.lock().tap = tap;
    }

    /// Hashes every block rendered from now on (what `RS3_AUDIO_HASH` turns on, without a file).
    pub fn hash_blocks(&self, on: bool) {
        self.lock().hash = on.then(BlockHashes::default);
    }

    /// The hash of the last rendered block (0 when hashing is off or nothing rendered).
    pub fn last_block_hash(&self) -> u64 {
        self.lock().hash.as_ref().map_or(0, |h| h.last)
    }

    pub fn stats(&self) -> EngineStats {
        self.lock().stats
    }

    /// The last [`crate::RING_FRAMES`] rendered (interleaved stereo, oldest first).
    pub fn recent(&self) -> Vec<f32> {
        self.lock().ring.snapshot()
    }

    /// Mixes every playing voice into `out` (interleaved stereo at the mix rate, overwritten),
    /// advances their cursors, limits the result and records it.
    pub fn render(&self, out: &mut [f32]) {
        for part in out.chunks_mut(2 * BLOCK) {
            self.render_block(part);
        }
    }

    /// [`Self::render`] for [`BLOCK`] frames at most.
    fn render_block(&self, out: &mut [f32]) {
        out.fill(0.0);
        let frames = out.len() / 2;
        if frames == 0 {
            return;
        }
        // The reverb's feedback decays into subnormal numbers after a sound, which cost a slow
        // path per operation on x86: flush them to zero while mixing (the caller's mode returns
        // when `_ftz` drops).
        let _ftz = FlushToZero::new();
        let mut s = self.lock();
        let State {
            voices,
            data,
            stats,
            reverb,
            bus,
            faded,
            ..
        } = &mut *s;
        let (bus, faded) = (&mut bus[..out.len()], &mut faded[..out.len()]);
        if reverb.is_some() {
            bus.fill(0.0);
        }
        for v in voices.values_mut().filter(|v| v.playing) {
            let Some(bytes) = data.get(&v.data) else {
                continue;
            };
            let len_frames = (bytes.len() / v.fmt.frame_bytes().max(1) as usize) as f64;
            let step = frames as f64 * f64::from(v.params.rate) / f64::from(mixer::RATE);
            if v.streaming && v.played >= v.fresh_until && len_frames > 0.0 {
                // Starved: stay quiet, but the cursor runs on as on real hardware.
                v.pos = (v.pos + step).rem_euclid(len_frames);
                v.played += step;
                continue;
            }
            v.played += step;
            let mut voice = Voice {
                fmt: v.fmt,
                pos: v.pos,
                looping: v.params.looping,
                playing: true,
                gains: v.params.gains,
                rate: v.params.rate,
            };
            let send = v.params.reverb_gain();
            if reverb.is_some() && v.room_fade.1 > 0 {
                // A change of room: the span at full level, then into the bus sample by sample
                // at the fading send.
                faded.fill(0.0);
                let mut sent = voice;
                sent.gains = (1.0, 1.0);
                mixer::mix_voice(faded, bytes, &mut sent);
                for (i, (b, f)) in bus
                    .as_chunks_mut::<2>()
                    .0
                    .iter_mut()
                    .zip(faded.as_chunks::<2>().0)
                    .enumerate()
                {
                    let g = v.send_at(i);
                    b[0] += f[0] * g;
                    b[1] += f[1] * g;
                }
            } else if reverb.is_some() && send > 0.0 {
                // The send: the same span again, at the send's own gain, into the reverb's bus.
                let mut sent = voice;
                sent.gains = (send, send);
                mixer::mix_voice(bus, bytes, &mut sent);
            }
            v.room_fade.1 = v.room_fade.1.saturating_sub(frames as u32);
            mixer::mix_voice(out, bytes, &mut voice);
            v.pos = voice.pos;
            v.playing = voice.playing;
        }
        if let Some(r) = reverb {
            let started = std::time::Instant::now();
            let cpu = thread_cpu_ns();
            r.process(bus, out);
            stats.reverb_cpu_ns += thread_cpu_ns().saturating_sub(cpu);
            stats.reverb_ns += started.elapsed().as_nanos() as u64;
        }
        let sum: f32 = out.iter().map(|x| x * x).sum();
        stats.rms = (sum / out.len() as f32).sqrt();
        for f in out.chunks(2) {
            let a = f[0].abs().max(f.get(1).map_or(0.0, |x| x.abs()));
            stats.peak = stats.peak.max(a);
            if a > 1e-4 {
                stats.audible_frames += 1;
            }
        }
        stats.mixed_frames += frames as u64;
        // Telemetry above (peak) is before the limiter, so clipping shows in `--stats`.
        mixer::limit(out);
        if let Some(h) = &mut s.hash {
            h.block(out);
        }
        s.ring.push(out);
        if let Some(t) = &mut s.tap {
            t.push(out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sound that goes to another room and comes back before the fade is over turns round from the
    /// level it is at.
    #[test]
    fn a_change_of_room_turned_back_in_mid_fade_does_not_jump() {
        let fmt = Format {
            channels: 1,
            bits: 16,
            rate: 48_000,
        };
        let here = VoiceParams {
            gains: (1.0, 1.0),
            rate: 48_000,
            looping: true,
            send: 1.0,
            elsewhere: None,
        };
        let away = VoiceParams {
            elsewhere: Some(0.2),
            ..here
        };
        let mut v = EVoice::new(1, fmt, here);
        (v.playing, v.played) = (true, 1.0);
        let mut level = v.send_at(0);
        let mut mix = |v: &mut EVoice, samples: u32| {
            for i in 0..samples {
                let now = v.send_at(i as usize);
                let step = (now - level).abs();
                assert!(
                    step <= 0.81 / ROOM_FADE as f32,
                    "a step of {step} at sample {i}"
                );
                level = now;
            }
            v.room_fade.1 = v.room_fade.1.saturating_sub(samples);
            level
        };
        v.set_params(away);
        let half = mix(&mut v, ROOM_FADE / 2);
        assert!((half - 0.6).abs() < 0.01, "{half}");
        v.set_params(here);
        assert!(mix(&mut v, 10) < 0.61, "from where it was");
        assert_eq!(mix(&mut v, ROOM_FADE), 1.0, "and all the way back");
    }
}
