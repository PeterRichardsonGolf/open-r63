//! winmm `waveOut*`: PCM buffers played through a host [`WaveSink`] (the launcher plugs in the
//! DirectSound mixer's engine, so wave output shares the one audio device and its capture).
//! The community DLL mods (R6HitMarker, R6ArcadeAudio, R6IntelTask) play their cues here: all
//! three import `waveOutOpen/PrepareHeader/Write/UnprepareHeader/Reset/Close`, open with
//! `WAVE_MAPPER` and `CALLBACK_NULL`, and poll `WAVEHDR.dwFlags` for `WHDR_DONE`.
//!
//! Without a sink (no audio engine installed) `waveOutOpen` fails with `MMSYSERR_NODRIVER`,
//! which those mods handle by staying silent.
//!
//! Model: each device has a FIFO of headers. Only the front one plays; when the sink reports it
//! finished (checked by every wave call and by [`fire_wave`], once a frame on the game thread),
//! it gets `WHDR_DONE`, its callback is queued and the next one starts, so streamed buffers can
//! gap by up to a frame. Callbacks never run inside a wave call (no re-entry): `fire_wave`
//! delivers them: `CALLBACK_FUNCTION` as a guest call, `CALLBACK_EVENT` as `SetEvent`,
//! `CALLBACK_WINDOW` as a posted message. `CALLBACK_THREAD` is refused (`MMSYSERR_NOTSUPPORTED`).

use std::collections::{BTreeMap, VecDeque};

use x86_jit::{ExecError, HostRet, Machine};

const WINMM: &str = "winmm.dll";
const MMSYSERR_BADDEVICEID: u32 = 2;
const MMSYSERR_NOTSUPPORTED: u32 = 8;
const MMSYSERR_NODRIVER: u32 = 6;
const MMSYSERR_INVALHANDLE: u32 = 5;
const MMSYSERR_INVALPARAM: u32 = 11;
const WAVERR_BADFORMAT: u32 = 32;
const WAVERR_STILLPLAYING: u32 = 33;
const WAVERR_UNPREPARED: u32 = 34;

const WAVE_FORMAT_QUERY: u32 = 1;
const CALLBACK_TYPEMASK: u32 = 0x7_0000;
const CALLBACK_WINDOW: u32 = 0x1_0000;
const CALLBACK_THREAD: u32 = 0x2_0000;
const CALLBACK_FUNCTION: u32 = 0x3_0000;
const CALLBACK_EVENT: u32 = 0x5_0000;
const WOM_OPEN: u32 = 0x3BB;
const WOM_CLOSE: u32 = 0x3BC;
const WOM_DONE: u32 = 0x3BD;

const WHDR_DONE: u32 = 1;
const WHDR_PREPARED: u32 = 2;
const WHDR_INQUEUE: u32 = 0x10;
/// A guest buffer larger than this is refused (`MMSYSERR_INVALPARAM`).
const MAX_BUFFER: u32 = 64 << 20;

const TIME_MS: u32 = 1;
const TIME_SAMPLES: u32 = 2;
const TIME_BYTES: u32 = 4;

/// A PCM format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaveFormat {
    pub channels: u16,
    pub bits: u16,
    pub rate: u32,
}

impl WaveFormat {
    pub fn block_align(&self) -> u32 {
        u32::from(self.channels) * u32::from(self.bits / 8)
    }
}

/// The host side of wave output. A voice is one buffer being played.
pub trait WaveSink {
    /// Starts playing `data` (whole frames of `fmt`) now, with left/right gains; returns a
    /// voice id.
    fn start(&mut self, fmt: WaveFormat, data: &[u8], gains: (f32, f32)) -> u32;
    /// The voice has played to its end (or is gone).
    fn finished(&mut self, voice: u32) -> bool;
    /// Bytes of its data played so far.
    fn position(&mut self, voice: u32) -> u32;
    /// Stops and forgets the voice.
    fn stop(&mut self, voice: u32);
    fn set_gains(&mut self, voice: u32, gains: (f32, f32));
}

/// Telemetry (`live.json` audio section, `waveout`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WaveStats {
    pub opens: u64,
    /// Opens refused (no sink, bad format, unsupported callback).
    pub refused: u64,
    pub open_devices: u32,
    pub writes: u64,
    pub bytes: u64,
    /// Buffers played to the end.
    pub done: u64,
    /// Buffers flushed by `waveOutReset`.
    pub reset: u64,
    /// A device's queue ran dry after it had played (for streamed output this is an underrun;
    /// for one-shot cues it is just the end of the cue).
    pub underruns: u64,
    /// Buffers waiting or playing now.
    pub queued: u32,
    /// Last format opened.
    pub last_format: Option<WaveFormat>,
}

struct Pending {
    hdr: u32,
    data: Vec<u8>,
    voice: Option<u32>,
}

struct Dev {
    fmt: WaveFormat,
    cb_type: u32,
    cb: u32,
    inst: u32,
    /// `dwVolume`: low word left, high word right.
    volume: u32,
    queue: VecDeque<Pending>,
    /// Bytes of buffers already finished.
    played: u64,
    /// Played something, and the queue has not been refilled since it ran dry.
    had_audio: bool,
}

impl Dev {
    fn gains(&self) -> (f32, f32) {
        (
            (self.volume & 0xFFFF) as f32 / 65535.0,
            (self.volume >> 16) as f32 / 65535.0,
        )
    }
}

/// A callback to deliver: (device handle, message, hdr, device snapshot).
struct Cb {
    hwo: u32,
    msg: u32,
    hdr: u32,
    cb_type: u32,
    cb: u32,
    inst: u32,
}

#[derive(Default)]
struct WaveState {
    sink: Option<Box<dyn WaveSink>>,
    devs: BTreeMap<u32, Dev>,
    next: u32,
    cbs: Vec<Cb>,
    stats: WaveStats,
}

/// Plugs in the audio output for `waveOut*` (see [`WaveSink`]).
pub fn set_wave_sink(m: &mut Machine, sink: Box<dyn WaveSink>) {
    if m.ext::<WaveState>().is_none() {
        m.set_ext(WaveState::default());
    }
    m.ext_mut::<WaveState>().expect("just set").sink = Some(sink);
}

/// Telemetry so far.
pub fn wave_stats(m: &Machine) -> WaveStats {
    m.ext::<WaveState>().map_or_else(WaveStats::default, |s| {
        let mut st = s.stats;
        st.open_devices = s.devs.len() as u32;
        st.queued = s.devs.values().map(|d| d.queue.len() as u32).sum();
        st
    })
}

pub(crate) const FUNCTIONS: &[(&str, &str, x86_jit::HostFn)] = &[
    (WINMM, "waveOutGetNumDevs", get_num_devs),
    (WINMM, "waveOutGetDevCapsA", get_dev_caps_a),
    (WINMM, "waveOutGetDevCapsW", get_dev_caps_w),
    (WINMM, "waveOutOpen", wave_out_open),
    (WINMM, "waveOutPrepareHeader", prepare_header),
    (WINMM, "waveOutWrite", write),
    (WINMM, "waveOutUnprepareHeader", unprepare_header),
    (WINMM, "waveOutReset", reset),
    (WINMM, "waveOutClose", close),
    (WINMM, "waveOutGetPosition", get_position),
    (WINMM, "waveOutSetVolume", set_volume),
    (WINMM, "waveOutGetVolume", get_volume),
    (WINMM, "waveOutPause", pause),
    (WINMM, "waveOutRestart", pause),
];

fn ret(m: &mut Machine, v: u32, args: u32) -> Result<HostRet, ExecError> {
    m.set_eax(v);
    Ok(HostRet::RetN(4 * args))
}

fn has_sink(m: &Machine) -> bool {
    m.ext::<WaveState>().is_some_and(|s| s.sink.is_some())
}

/// Runs `f` on the wave state, or answers `none` when there is none.
fn with_state<R>(m: &mut Machine, none: R, f: impl FnOnce(&mut Machine, &mut WaveState) -> R) -> R {
    if m.ext::<WaveState>().is_none() {
        return none;
    }
    m.with_ext::<WaveState, R>(f)
}

/// Finished buffers get `WHDR_DONE` and the next one starts; callbacks are queued.
fn poll(m: &mut Machine, s: &mut WaveState) -> Result<(), ExecError> {
    let WaveState {
        sink, devs, cbs, stats, ..
    } = s;
    let Some(sink) = sink.as_mut() else {
        return Ok(());
    };
    for (&hwo, d) in devs.iter_mut() {
        while let Some(front) = d.queue.front() {
            match front.voice {
                Some(v) if sink.finished(v) => {}
                Some(_) => break,
                None => {
                    let gains = d.gains();
                    let f = d.queue.front_mut().expect("checked");
                    f.voice = Some(sink.start(d.fmt, &f.data, gains));
                    break;
                }
            }
            let p = d.queue.pop_front().expect("checked");
            sink.stop(p.voice.expect("finished voices exist"));
            d.played += p.data.len() as u64;
            stats.done += 1;
            let flags = m.mem().read_u32(p.hdr + 16)?;
            m.mem_mut()
                .write_u32(p.hdr + 16, (flags & !WHDR_INQUEUE) | WHDR_DONE)?;
            cbs.push(Cb {
                hwo,
                msg: WOM_DONE,
                hdr: p.hdr,
                cb_type: d.cb_type,
                cb: d.cb,
                inst: d.inst,
            });
            if d.queue.is_empty() {
                stats.underruns += 1;
                d.had_audio = false;
            }
        }
    }
    Ok(())
}

/// Called once a frame on the game thread, like [`crate::fire_timers`]: finishes played
/// buffers and delivers the queued `WOM_*` callbacks.
pub fn fire_wave(m: &mut Machine) -> Result<(), ExecError> {
    if m.ext::<WaveState>().is_none() {
        return Ok(());
    }
    m.with_ext::<WaveState, _>(poll)?;
    let cbs = std::mem::take(&mut m.ext_mut::<WaveState>().expect("checked").cbs);
    for c in cbs {
        deliver(m, &c)?;
    }
    Ok(())
}

fn deliver(m: &mut Machine, c: &Cb) -> Result<(), ExecError> {
    match c.cb_type {
        CALLBACK_FUNCTION if c.cb != 0 => {
            m.call(c.cb, &[c.hwo, c.msg, c.inst, c.hdr, 0])?;
        }
        CALLBACK_EVENT => {
            crate::kernel32::sync::signal_event(m, c.cb);
        }
        CALLBACK_WINDOW => crate::state_mut(m).window.queue.push_back(crate::window::Msg {
            hwnd: c.cb,
            msg: c.msg,
            wparam: c.hwo,
            lparam: c.hdr,
        }),
        _ => {}
    }
    Ok(())
}

fn get_num_devs(m: &mut Machine) -> Result<HostRet, ExecError> {
    let n = u32::from(has_sink(m));
    ret(m, n, 0)
}

/// Fills a `WAVEOUTCAPS` (A: `szPname` is 32 bytes; W: 32 wide chars) for the one device.
fn dev_caps(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (id, p, cb) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    if !has_sink(m) {
        return ret(m, MMSYSERR_NODRIVER, 3);
    }
    if id != 0 && id != u32::MAX {
        return ret(m, MMSYSERR_BADDEVICEID, 3);
    }
    let name = b"RS3 Audio";
    let mut caps = vec![0u8; if wide { 84 } else { 52 }];
    caps[4..8].copy_from_slice(&0x0100u32.to_le_bytes()); // vDriverVersion
    let name_len = if wide {
        for (i, &c) in name.iter().enumerate() {
            caps[8 + 2 * i] = c;
        }
        64
    } else {
        caps[8..8 + name.len()].copy_from_slice(name);
        32
    };
    let at = 8 + name_len;
    // Every 8/16-bit mono/stereo rate from 11.025 to 44.1 kHz (WAVE_FORMAT_*).
    caps[at..at + 4].copy_from_slice(&0x000F_FFFFu32.to_le_bytes());
    caps[at + 4..at + 6].copy_from_slice(&2u16.to_le_bytes()); // wChannels
    caps[at + 8..at + 12].copy_from_slice(&0x38u32.to_le_bytes()); // VOLUME | LRVOLUME | SAMPLEACCURATE
    let n = (cb as usize).min(caps.len());
    m.mem_mut().write_bytes(p, &caps[..n])?;
    ret(m, 0, 3)
}

fn get_dev_caps_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    dev_caps(m, false)
}

fn get_dev_caps_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    dev_caps(m, true)
}

/// Reads a `WAVEFORMATEX` (or `WAVEFORMATEXTENSIBLE` carrying PCM); `None` when it is not
/// 8/16-bit mono/stereo PCM.
fn read_format(m: &Machine, p: u32) -> Result<Option<WaveFormat>, ExecError> {
    let tag = m.mem().read_u16(p)?;
    let (channels, rate) = (m.mem().read_u16(p + 2)?, m.mem().read_u32(p + 4)?);
    let (align, bits) = (m.mem().read_u16(p + 12)?, m.mem().read_u16(p + 14)?);
    let pcm = match tag {
        1 => true,
        // WAVE_FORMAT_EXTENSIBLE: cbSize >= 22, SubFormat's first word is the PCM tag.
        0xFFFE => m.mem().read_u16(p + 16)? >= 22 && m.mem().read_u16(p + 24)? == 1,
        _ => false,
    };
    let f = WaveFormat { channels, bits, rate };
    let ok = pcm
        && (1..=2).contains(&channels)
        && matches!(bits, 8 | 16)
        && (1000..=192_000).contains(&rate)
        && u32::from(align) == f.block_align();
    Ok(ok.then_some(f))
}

/// `MMRESULT waveOutOpen(LPHWAVEOUT, UINT dev, LPCWAVEFORMATEX, DWORD_PTR cb, DWORD_PTR inst,
/// DWORD flags)`
fn wave_out_open(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (out, dev, pwfx, cb, inst, flags) =
        (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?, m.arg(4)?, m.arg(5)?);
    let refuse = |m: &mut Machine, r: u32| {
        if let Some(s) = m.ext_mut::<WaveState>() {
            s.stats.refused += 1;
        }
        ret(m, r, 6)
    };
    if !has_sink(m) {
        // No sink: nothing to count into either.
        if out != 0 && flags & WAVE_FORMAT_QUERY == 0 {
            m.mem_mut().write_u32(out, 0)?;
        }
        return ret(m, MMSYSERR_NODRIVER, 6);
    }
    if dev != 0 && dev != u32::MAX {
        return refuse(m, MMSYSERR_BADDEVICEID);
    }
    if pwfx == 0 {
        return refuse(m, MMSYSERR_INVALPARAM);
    }
    let Some(fmt) = read_format(m, pwfx)? else {
        return refuse(m, WAVERR_BADFORMAT);
    };
    if flags & WAVE_FORMAT_QUERY != 0 {
        return ret(m, 0, 6);
    }
    let cb_type = flags & CALLBACK_TYPEMASK;
    if out == 0 {
        return refuse(m, MMSYSERR_INVALPARAM);
    }
    if cb_type == CALLBACK_THREAD || !matches!(cb_type, 0 | CALLBACK_WINDOW | CALLBACK_FUNCTION | CALLBACK_EVENT)
    {
        return refuse(m, MMSYSERR_NOTSUPPORTED);
    }
    let s = m.ext_mut::<WaveState>().expect("has a sink");
    s.next = s.next.max(0x5E00_0000) + 1;
    let hwo = s.next;
    s.devs.insert(
        hwo,
        Dev {
            fmt,
            cb_type,
            cb,
            inst,
            volume: 0xFFFF_FFFF,
            queue: VecDeque::new(),
            played: 0,
            had_audio: false,
        },
    );
    s.stats.opens += 1;
    s.stats.last_format = Some(fmt);
    s.cbs.push(Cb {
        hwo,
        msg: WOM_OPEN,
        hdr: 0,
        cb_type,
        cb,
        inst,
    });
    m.mem_mut().write_u32(out, hwo)?;
    ret(m, 0, 6)
}

/// The device behind `hwo`, after finishing played buffers: runs `f` on it.
fn with_dev(
    m: &mut Machine,
    args: u32,
    f: impl FnOnce(&mut Machine, &mut WaveState, u32) -> Result<u32, ExecError>,
) -> Result<HostRet, ExecError> {
    let hwo = m.arg(0)?;
    let r = with_state(m, Ok(MMSYSERR_INVALHANDLE), |m, s| {
        if !s.devs.contains_key(&hwo) {
            return Ok(MMSYSERR_INVALHANDLE);
        }
        poll(m, s)?;
        f(m, s, hwo)
    })?;
    ret(m, r, args)
}

/// `MMRESULT waveOutPrepareHeader(HWAVEOUT, LPWAVEHDR, UINT)`
fn prepare_header(m: &mut Machine) -> Result<HostRet, ExecError> {
    let hdr = m.arg(1)?;
    with_dev(m, 3, |m, _, _| {
        if hdr == 0 {
            return Ok(MMSYSERR_INVALPARAM);
        }
        let flags = m.mem().read_u32(hdr + 16)?;
        m.mem_mut()
            .write_u32(hdr + 16, (flags & !(WHDR_DONE | WHDR_INQUEUE)) | WHDR_PREPARED)?;
        Ok(0)
    })
}

/// `MMRESULT waveOutUnprepareHeader(HWAVEOUT, LPWAVEHDR, UINT)`
fn unprepare_header(m: &mut Machine) -> Result<HostRet, ExecError> {
    let hdr = m.arg(1)?;
    with_dev(m, 3, |m, _, _| {
        if hdr == 0 {
            return Ok(MMSYSERR_INVALPARAM);
        }
        let flags = m.mem().read_u32(hdr + 16)?;
        if flags & WHDR_INQUEUE != 0 {
            return Ok(WAVERR_STILLPLAYING);
        }
        m.mem_mut().write_u32(hdr + 16, flags & !(WHDR_PREPARED | WHDR_DONE))?;
        Ok(0)
    })
}

/// `MMRESULT waveOutWrite(HWAVEOUT, LPWAVEHDR, UINT)`
fn write(m: &mut Machine) -> Result<HostRet, ExecError> {
    let hdr = m.arg(1)?;
    with_dev(m, 3, |m, s, hwo| {
        if hdr == 0 {
            return Ok(MMSYSERR_INVALPARAM);
        }
        let flags = m.mem().read_u32(hdr + 16)?;
        if flags & WHDR_PREPARED == 0 {
            return Ok(WAVERR_UNPREPARED);
        }
        if flags & WHDR_INQUEUE != 0 {
            return Ok(WAVERR_STILLPLAYING);
        }
        let (data, len) = (m.mem().read_u32(hdr)?, m.mem().read_u32(hdr + 4)?);
        if len > MAX_BUFFER {
            return Ok(MMSYSERR_INVALPARAM);
        }
        let d = s.devs.get_mut(&hwo).expect("checked by with_dev");
        // Whole frames only; the guest's memory is copied now.
        let len = len - len % d.fmt.block_align();
        let mut bytes = vec![0u8; len as usize];
        m.mem().read_bytes(data, &mut bytes)?;
        m.mem_mut()
            .write_u32(hdr + 16, (flags & !WHDR_DONE) | WHDR_INQUEUE)?;
        d.queue.push_back(Pending {
            hdr,
            data: bytes,
            voice: None,
        });
        d.had_audio = true;
        s.stats.writes += 1;
        s.stats.bytes += u64::from(len);
        // Start it now when it is the front of an idle queue.
        poll(m, s)?;
        Ok(0)
    })
}

/// `MMRESULT waveOutReset(HWAVEOUT)`: stops playing; every queued buffer is returned done.
fn reset(m: &mut Machine) -> Result<HostRet, ExecError> {
    with_dev(m, 1, |m, s, hwo| {
        let WaveState { sink, devs, cbs, stats, .. } = s;
        let d = devs.get_mut(&hwo).expect("checked by with_dev");
        while let Some(p) = d.queue.pop_front() {
            if let (Some(v), Some(sink)) = (p.voice, sink.as_mut()) {
                sink.stop(v);
            }
            let flags = m.mem().read_u32(p.hdr + 16)?;
            m.mem_mut()
                .write_u32(p.hdr + 16, (flags & !WHDR_INQUEUE) | WHDR_DONE)?;
            stats.reset += 1;
            cbs.push(Cb {
                hwo,
                msg: WOM_DONE,
                hdr: p.hdr,
                cb_type: d.cb_type,
                cb: d.cb,
                inst: d.inst,
            });
        }
        d.had_audio = false;
        Ok(0)
    })
}

/// `MMRESULT waveOutClose(HWAVEOUT)`: `WAVERR_STILLPLAYING` while buffers are queued.
fn close(m: &mut Machine) -> Result<HostRet, ExecError> {
    with_dev(m, 1, |_, s, hwo| {
        if !s.devs[&hwo].queue.is_empty() {
            return Ok(WAVERR_STILLPLAYING);
        }
        let d = s.devs.remove(&hwo).expect("checked by with_dev");
        s.cbs.push(Cb {
            hwo,
            msg: WOM_CLOSE,
            hdr: 0,
            cb_type: d.cb_type,
            cb: d.cb,
            inst: d.inst,
        });
        Ok(0)
    })
}

/// `MMRESULT waveOutGetPosition(HWAVEOUT, LPMMTIME, UINT)`: in samples or milliseconds when
/// asked, else bytes (as Windows does for other types).
fn get_position(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (p, cb) = (m.arg(1)?, m.arg(2)?);
    with_dev(m, 3, |m, s, hwo| {
        if p == 0 || cb < 12 {
            return Ok(MMSYSERR_INVALPARAM);
        }
        let WaveState { sink, devs, .. } = s;
        let d = &devs[&hwo];
        let mut bytes = d.played;
        if let (Some(f), Some(sink)) = (d.queue.front(), sink.as_mut())
            && let Some(v) = f.voice
        {
            bytes += u64::from(sink.position(v));
        }
        let ty = m.mem().read_u32(p)?;
        let ba = u64::from(d.fmt.block_align().max(1));
        let (ty, v) = match ty {
            TIME_SAMPLES => (TIME_SAMPLES, bytes / ba),
            TIME_MS => (TIME_MS, bytes / ba * 1000 / u64::from(d.fmt.rate)),
            _ => (TIME_BYTES, bytes),
        };
        m.mem_mut().write_u32(p, ty)?;
        m.mem_mut().write_u32(p + 4, v as u32)?;
        Ok(0)
    })
}

/// `MMRESULT waveOutSetVolume(HWAVEOUT, DWORD)`: low word left, high word right.
fn set_volume(m: &mut Machine) -> Result<HostRet, ExecError> {
    let v = m.arg(1)?;
    with_dev(m, 2, |_, s, hwo| {
        let WaveState { sink, devs, .. } = s;
        let d = devs.get_mut(&hwo).expect("checked by with_dev");
        d.volume = v;
        if let (Some(f), Some(sink)) = (d.queue.front(), sink.as_mut())
            && let Some(id) = f.voice
        {
            sink.set_gains(id, d.gains());
        }
        Ok(0)
    })
}

/// `MMRESULT waveOutGetVolume(HWAVEOUT, LPDWORD)`
fn get_volume(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(1)?;
    with_dev(m, 2, |m, s, hwo| {
        if p == 0 {
            return Ok(MMSYSERR_INVALPARAM);
        }
        m.mem_mut().write_u32(p, s.devs[&hwo].volume)?;
        Ok(0)
    })
}

/// `waveOutPause` / `waveOutRestart`: not supported (the buffer plays on); the mods never
/// call them. An unknown handle still answers `MMSYSERR_INVALHANDLE`.
fn pause(m: &mut Machine) -> Result<HostRet, ExecError> {
    with_dev(m, 1, |_, _, _| Ok(MMSYSERR_NOTSUPPORTED))
}
