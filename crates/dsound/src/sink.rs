//! Where mixed audio goes: a [`Sink`] takes interleaved 48 kHz stereo `f32`.

/// An audio output.
pub trait Sink {
    /// Queues `samples` (interleaved stereo at [`crate::mixer::RATE`]).
    fn push(&mut self, samples: &[f32]);
    /// Frames the output had to fill with silence since audio first arrived.
    fn underruns(&self) -> u64 {
        0
    }
    /// Gaps: times the output ran dry while playing (each audible as a dropout).
    fn dropouts(&self) -> u64 {
        0
    }
    /// Sets the latency target ([`next_target`]).
    fn set_target(&mut self, _frames: usize) {}
}

/// The audio thread's side of the output queue: drains it into the device buffer and counts
/// what it had to make up with silence. Nothing counts until the first audio arrives (boot),
/// and a run of empty callbacks is one gap. A gap fades out from the last sample, and audio
/// after a gap fades back in, over [`FADE_FRAMES`], so a gap is a short dip, not a click.
#[derive(Debug, Clone, Copy)]
pub struct Output {
    pub underrun_frames: u64,
    pub dropouts: u64,
    started: bool,
    dry: bool,
    last: [f32; 2],
    fade_out: usize,
    fade_in: usize,
}

/// 2 ms at the mix rate.
pub const FADE_FRAMES: usize = crate::mixer::RATE as usize / 500;

impl Default for Output {
    fn default() -> Self {
        Self {
            underrun_frames: 0,
            dropouts: 0,
            started: false,
            dry: false,
            last: [0.0; 2],
            fade_out: 0,
            fade_in: FADE_FRAMES,
        }
    }
}

impl Output {
    /// Fills `out` (interleaved stereo) from `q`, fading where it runs out.
    pub fn drain(&mut self, q: &mut std::collections::VecDeque<f32>, out: &mut [f32]) {
        let mut short = 0u64;
        for f in out.chunks_mut(2) {
            if q.len() >= 2 {
                let (l, r) = (q.pop_front().unwrap_or(0.0), q.pop_front().unwrap_or(0.0));
                self.started = true;
                if self.dry {
                    self.dry = false;
                    self.fade_in = 0;
                }
                let g = if self.fade_in < FADE_FRAMES {
                    self.fade_in += 1;
                    self.fade_in as f32 / FADE_FRAMES as f32
                } else {
                    1.0
                };
                self.last = [l * g, r * g];
                self.fade_out = FADE_FRAMES;
                f[0] = self.last[0];
                if f.len() > 1 {
                    f[1] = self.last[1];
                }
            } else {
                short += f.len() as u64;
                let g = if self.fade_out > 0 {
                    self.fade_out -= 1;
                    self.fade_out as f32 / FADE_FRAMES as f32
                } else {
                    0.0
                };
                f[0] = self.last[0] * g;
                if f.len() > 1 {
                    f[1] = self.last[1] * g;
                }
            }
        }
        if short > 0 && self.started {
            self.underrun_frames += short / 2;
            if !self.dry {
                self.dropouts += 1;
                self.dry = true;
            }
        }
    }
}

/// Discards audio (tests, headless runs, no device). Keeps a count for telemetry.
#[derive(Debug, Default)]
pub struct NullSink {
    pub frames: u64,
}

impl Sink for NullSink {
    fn push(&mut self, samples: &[f32]) {
        self.frames += samples.len() as u64 / 2;
    }
}

/// Least output latency (frames queued for the audio thread), and the slack allowed above the
/// target before old audio is dropped.
pub const TARGET_FRAMES: usize = crate::mixer::RATE as usize / 20; // 50 ms
pub const SLACK_FRAMES: usize = crate::mixer::RATE as usize / 10; // 100 ms
/// Most output latency the target grows to.
pub const MAX_TARGET_FRAMES: usize = crate::mixer::RATE as usize * 2 / 5; // 400 ms

/// The latency target after a game frame that took `frames` (at the mix rate): enough to
/// cover 1.5x the slowest recent frame (audio is mixed once per frame, so the output must
/// last until the next one), shrinking by 1/64 per frame when frames speed up again; never
/// below [`TARGET_FRAMES`] or above [`MAX_TARGET_FRAMES`].
pub fn next_target(prev: usize, frames: usize) -> usize {
    let want = (frames * 3 / 2).min(MAX_TARGET_FRAMES);
    want.max(prev - prev / 64)
        .clamp(TARGET_FRAMES, MAX_TARGET_FRAMES)
}

/// Appends `samples` (interleaved stereo) to the output queue with the default target.
pub fn enqueue(q: &mut std::collections::VecDeque<f32>, samples: &[f32]) {
    enqueue_to(q, samples, TARGET_FRAMES);
}

/// Appends `samples` to the output queue; when it holds more than `target` plus slack (the
/// game ran ahead, e.g. catching up after a hitch), the oldest audio is dropped down to
/// `target`, so latency returns to it instead of staying high.
pub fn enqueue_to(q: &mut std::collections::VecDeque<f32>, samples: &[f32], target: usize) {
    q.extend(samples.iter().copied());
    let high = target + target.max(SLACK_FRAMES);
    if q.len() > 2 * high {
        let drop = q.len() - 2 * target;
        q.drain(..drop);
    }
}

/// The host's default audio output, through cpal. The mixer pushes into a shared queue that
/// the audio thread drains ([`Output`]); when the queue runs dry it plays silence and counts it.
pub struct CpalSink {
    _stream: cpal::Stream,
    queue: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<f32>>>,
    output: std::sync::Arc<std::sync::Mutex<Output>>,
    target: usize,
}

impl CpalSink {
    /// Opens the default output device at 48 kHz stereo `f32`.
    pub fn open() -> Result<Self, String> {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or("no audio output device")?;
        let config = cpal::StreamConfig {
            channels: 2,
            sample_rate: crate::mixer::RATE,
            buffer_size: cpal::BufferSize::Default,
        };
        let queue = std::sync::Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new()));
        let output = std::sync::Arc::new(std::sync::Mutex::new(Output::default()));
        let (q, o) = (queue.clone(), output.clone());
        let stream = device
            .build_output_stream(
                config,
                move |out: &mut [f32], _| {
                    let mut q = q.lock().unwrap_or_else(|p| p.into_inner());
                    o.lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .drain(&mut q, out);
                },
                |e| eprintln!("[dsound] audio output error: {e}"),
                None,
            )
            .map_err(|e| format!("audio output: {e}"))?;
        stream.play().map_err(|e| format!("audio output: {e}"))?;
        Ok(Self {
            _stream: stream,
            queue,
            output,
            target: TARGET_FRAMES,
        })
    }
}

impl Sink for CpalSink {
    fn push(&mut self, samples: &[f32]) {
        let mut q = self.queue.lock().unwrap_or_else(|p| p.into_inner());
        enqueue_to(&mut q, samples, self.target);
    }

    fn underruns(&self) -> u64 {
        self.output.lock().map_or(0, |o| o.underrun_frames)
    }

    fn dropouts(&self) -> u64 {
        self.output.lock().map_or(0, |o| o.dropouts)
    }

    fn set_target(&mut self, frames: usize) {
        self.target = frames;
    }
}

/// The host's default audio output, rendering a mixing [`crate::engine::Engine`] from its own
/// callback thread: audio runs on the device's clock whatever the game's frame rate.
pub struct CpalOutput {
    _stream: cpal::Stream,
}

impl CpalOutput {
    /// Opens the default output device at 48 kHz stereo `f32` and starts rendering `engine`.
    pub fn open(engine: crate::engine::Engine) -> Result<Self, String> {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or("no audio output device")?;
        let config = cpal::StreamConfig {
            channels: 2,
            sample_rate: crate::mixer::RATE,
            buffer_size: cpal::BufferSize::Default,
        };
        let stream = device
            .build_output_stream(
                config,
                move |out: &mut [f32], _| engine.render(out),
                |e| eprintln!("[dsound] audio output error: {e}"),
                None,
            )
            .map_err(|e| format!("audio output: {e}"))?;
        stream.play().map_err(|e| format!("audio output: {e}"))?;
        Ok(Self { _stream: stream })
    }
}

/// The last `frames` stereo frames pushed, oldest dropped first (marks keep recent audio).
#[derive(Debug, Clone)]
pub struct Ring {
    frames: usize,
    q: std::collections::VecDeque<f32>,
}

impl Ring {
    pub fn new(frames: usize) -> Self {
        Self {
            frames,
            q: std::collections::VecDeque::with_capacity(frames * 2),
        }
    }

    pub fn push(&mut self, samples: &[f32]) {
        let cap = self.frames * 2;
        let skip = samples.len().saturating_sub(cap);
        // Room first: past its capacity the queue would allocate, on the audio thread.
        let over = (self.q.len() + samples.len() - skip).saturating_sub(cap);
        self.q.drain(..over);
        self.q.extend(&samples[skip..]);
    }

    /// Interleaved, oldest first.
    pub fn snapshot(&self) -> Vec<f32> {
        self.q.iter().copied().collect()
    }
}

/// The 44-byte header of a 16-bit stereo WAV at the mix rate holding `data` bytes.
fn wav_header(data: u32) -> Vec<u8> {
    let rate = crate::mixer::RATE;
    let mut h = Vec::with_capacity(44);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(36 + data).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    for v in [16u32, 0x0002_0001, rate, rate * 4, 0x0010_0004] {
        h.extend_from_slice(&v.to_le_bytes());
    }
    h.extend_from_slice(b"data");
    h.extend_from_slice(&data.to_le_bytes());
    h
}

fn to_i16(x: f32) -> i16 {
    (x.clamp(-1.0, 1.0) * 32767.0) as i16
}

/// Writes interleaved stereo `samples` as a 16-bit WAV at the mix rate.
pub fn write_wav(path: &std::path::Path, samples: &[f32]) -> std::io::Result<()> {
    let mut b = wav_header((samples.len() * 2) as u32);
    for &x in samples {
        b.extend_from_slice(&to_i16(x).to_le_bytes());
    }
    std::fs::write(path, b)
}

/// A 16-bit stereo WAV file at the mix rate, written as audio arrives; the header's sizes are
/// filled in when it is dropped. `Send`, so the audio thread can own it.
pub struct WavFile {
    file: std::io::BufWriter<std::fs::File>,
    samples: u32,
}

impl WavFile {
    pub fn create(path: &std::path::Path) -> std::io::Result<Self> {
        use std::io::Write;
        let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
        file.write_all(&wav_header(0))?;
        Ok(Self { file, samples: 0 })
    }

    pub fn push(&mut self, samples: &[f32]) {
        use std::io::Write;
        for &x in samples {
            let _ = self.file.write_all(&to_i16(x).to_le_bytes());
        }
        self.samples = self.samples.saturating_add(samples.len() as u32);
    }
}

impl Drop for WavFile {
    fn drop(&mut self) {
        use std::io::{Seek, SeekFrom, Write};
        let data = self.samples.saturating_mul(2);
        let _ = self.file.flush();
        let f = self.file.get_mut();
        let _ = f.seek(SeekFrom::Start(4));
        let _ = f.write_all(&(36 + data).to_le_bytes());
        let _ = f.seek(SeekFrom::Start(40));
        let _ = f.write_all(&data.to_le_bytes());
    }
}

/// Passes audio on to another sink and writes it to a 16-bit stereo WAV file as well (what
/// the player heard, for diagnosis). The header is finished when the recorder is dropped.
pub struct WavRecorder {
    inner: Box<dyn Sink>,
    file: WavFile,
}

impl WavRecorder {
    pub fn new(inner: Box<dyn Sink>, path: &std::path::Path) -> std::io::Result<Self> {
        Ok(Self {
            inner,
            file: WavFile::create(path)?,
        })
    }
}

impl Sink for WavRecorder {
    fn push(&mut self, samples: &[f32]) {
        self.file.push(samples);
        self.inner.push(samples);
    }

    fn underruns(&self) -> u64 {
        self.inner.underruns()
    }

    fn dropouts(&self) -> u64 {
        self.inner.dropouts()
    }

    fn set_target(&mut self, frames: usize) {
        self.inner.set_target(frames);
    }
}
