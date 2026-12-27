//! DirectSound 8 and EAX for translated guest code: host COM objects over a Rust mixing
//! [`engine::Engine`] (48 kHz stereo `f32`). Buffer data is copied to the engine on `Unlock`.
//!
//! Time comes from one of two places:
//! - **Real time** ([`install_realtime`]): the audio device's callback renders the engine on
//!   its own thread and clock, so a slow game frame never starves the output and play cursors
//!   move as on real hardware.
//! - **Frames** ([`install`], tests and headless runs): [`pump`] renders a span of host time
//!   into a [`Sink`]; the launcher calls it once per frame, and `GetCurrentPosition` pumps up
//!   to "now" so a game polling the cursor sees it move.

pub mod eax;
pub mod engine;
pub mod mixer;
pub mod reverb;
mod objects;
mod rooms;
pub mod sink;

use std::time::{Duration, Instant};

use x86_jit::Machine;

pub use rooms::{LevelId, RoomFinder, set_room_finder};
pub use sink::{CpalOutput, CpalSink, NullSink, Sink, WavFile, WavRecorder, write_wav};

/// Mixed output kept for marks: the last 10 s.
pub const RING_FRAMES: usize = mixer::RATE as usize * 10;

use engine::{IdMap, VoiceParams};
use mixer::Format;
use objects::{DSBCAPS_CTRL3D, DSBCAPS_LOCSOFTWARE, DSBSTATUS_LOCSOFTWARE};

/// One DirectSound buffer.
#[derive(Debug, Clone)]
pub(crate) struct Buf {
    pub ptr: u32,
    pub len: u32,
    pub fmt: Format,
    pub flags: u32,
    pub primary: bool,
    /// Play position and playing live in the engine; this is how it was last played.
    pub looping: bool,
    pub volume: i32,
    pub pan: i32,
    /// `SetFrequency` (0: the format's rate).
    pub freq: u32,
    pub pos3d: [f32; 3],
    pub min_dist: f32,
    pub max_dist: f32,
    /// DS3DMODE_NORMAL 0, HEADRELATIVE 1, DISABLE 2.
    pub mode3d: u32,
    /// Where a deferred buffer's voice was put when its resources were last acquired
    /// (`DSBSTATUS_LOCHARDWARE` or `DSBSTATUS_LOCSOFTWARE`; 0: not yet, or not deferred).
    pub place: u32,
    /// The voice at `place` has started, so the place goes when the voice ends
    /// ([`objects::voice_playing`]). Until then it is only acquired, and waits for `Play`.
    pub started: bool,
    /// Duplicates share their parent's memory and never free it.
    pub shared: bool,
    /// The EAX 3 `Room` send in millibels (EAX 3's default 0).
    pub eax_room: i32,
    /// The room it was found in (`None`: unknown), and the position that was looked up (`None`:
    /// not yet).
    pub room: Option<u32>,
    pub room_at: Option<[f32; 3]>,
    /// The parameters last pushed to the engine (`None`: push the next ones whatever they are).
    pub pushed: Option<VoiceParams>,
}

/// The largest coordinate and factor taken from the game: far past any map, and small enough that no
/// product of them in the 3D gains overflows.
const FAR: f32 = 1e12;

/// Cleans a number the game hands in for the 3D gains: within `lo..=hi`, and `old` in place of one
/// that is not finite. Everything the game sets on a 3D buffer or the listener comes through here
/// ([`Buf::clean`], [`Listener::clean`]).
fn clean(v: f32, old: f32, lo: f32, hi: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { old }
}

fn clean_vec(v: [f32; 3], old: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| clean(v[i], old[i], -FAR, FAR))
}

impl Buf {
    /// Cleans the 3D values just set; `old` are the position and distances before.
    fn clean(&mut self, old: ([f32; 3], f32, f32)) {
        self.pos3d = clean_vec(self.pos3d, old.0);
        self.min_dist = clean(self.min_dist, old.1, 0.0, f32::MAX);
        self.max_dist = clean(self.max_dist, old.2, 0.0, f32::MAX);
    }

    /// 3D processing applies: its gains follow the listener.
    fn three_d(&self) -> bool {
        self.flags & DSBCAPS_CTRL3D != 0 && self.mode3d != 2
    }

    /// Feeds the EAX reverb: a secondary buffer created with `DSBCAPS_CTRL3D`. A 2D buffer (the
    /// sound DLL's music, ambience and dialog streams, flags 0x80e8) stays dry, and a 3D buffer
    /// keeps its send in `DS3DMODE_DISABLE`, as DSOAL's buffer setup does: only buffers without
    /// CTRL3D get their effect slots cleared, the 3D mode never touches them.
    /// A voice the game puts in software, when it creates the buffer or later, stays dry too: an EAX
    /// card echoed only its own voices, and the sound DLL sets no `Room` on a software one
    /// (docs/re/eax-sound-dll.md).
    fn reverb_source(&self) -> bool {
        self.flags & (DSBCAPS_CTRL3D | DSBCAPS_LOCSOFTWARE) == DSBCAPS_CTRL3D
            && !self.primary
            && self.place != DSBSTATUS_LOCSOFTWARE
    }

    /// The reverb send while a listener block is set (0: none).
    fn send(&self) -> f32 {
        if self.reverb_source() {
            eax::mb_to_gain(self.eax_room)
        } else {
            0.0
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Listener {
    pub pos: [f32; 3],
    pub front: [f32; 3],
    pub top: [f32; 3],
    pub rolloff: f32,
    pub distance_factor: f32,
}

impl Listener {
    /// Cleans the values just set; `old` is the listener before.
    fn clean(&mut self, old: &Self) {
        self.pos = clean_vec(self.pos, old.pos);
        self.front = clean_vec(self.front, old.front);
        self.top = clean_vec(self.top, old.top);
        self.rolloff = clean(self.rolloff, old.rolloff, 0.0, FAR);
        self.distance_factor = clean(self.distance_factor, old.distance_factor, 0.0, FAR);
    }

    /// The same listener to the bit (a change of any bit changes 3D gains).
    fn same(&self, o: &Self) -> bool {
        let bits = |l: &Self| {
            let mut w = [0u32; 11];
            for (i, x) in l.pos.iter().chain(&l.front).chain(&l.top).enumerate() {
                w[i] = x.to_bits();
            }
            w[9] = l.rolloff.to_bits();
            w[10] = l.distance_factor.to_bits();
            w
        };
        bits(self) == bits(o)
    }
}

impl Default for Listener {
    fn default() -> Self {
        Self {
            pos: [0.0; 3],
            front: [0.0, 0.0, 1.0],
            top: [0.0, 1.0, 0.0],
            rolloff: 1.0,
            distance_factor: 1.0,
        }
    }
}

/// Telemetry.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stats {
    pub buffers: usize,
    pub playing: usize,
    pub mixed_frames: u64,
    /// RMS of the last mixed span.
    pub rms: f32,
    /// Largest sample over the whole run, and frames with any sound in them.
    pub peak: f32,
    pub audible_frames: u64,
    /// Frames the sink had to make up with silence (after audio started), and the gaps.
    pub underruns: u64,
    pub dropouts: u64,
}

pub(crate) struct DsState {
    pub buffers: IdMap<Buf>,
    pub next_id: u32,
    /// Change it through [`set_listener`]: 3D gains are resynced when it moves.
    pub listener: Listener,
    /// The listener changed since 3D gains were last pushed. Every other input to a voice's
    /// parameters is a buffer change, pushed at once ([`sync_voice`]), so while this is clear
    /// the engine holds the current parameters of every voice.
    pub listener_moved: bool,
    /// Scratch: parameters to push in one engine lock, and the frame-mode mix buffer.
    pub pending: Vec<(u32, VoiceParams)>,
    pub mix_buf: Vec<f32>,
    pub sink: Box<dyn Sink>,
    /// The audio clock: frames mixed against real time since `epoch` (the remainder of a
    /// frame carries over, so frequent pumps lose nothing).
    pub epoch: Instant,
    pub clock_frames: u64,
    pub stats: Stats,
    /// Output latency target ([`sink::next_target`]) and when the last game frame ended.
    pub target: usize,
    pub last_frame: Option<Instant>,
    /// Telemetry: EAX `Set` calls by (property set GUID's first word, id): count, last data.
    pub eax: std::collections::BTreeMap<(u32, u32), (u64, Vec<u32>)>,
    /// Whether we tell the game EAX is there (`eax` setting; false greys its box).
    pub eax_offered: bool,
    /// The EAX 3 listener block the game last set, decoded and as words (for `Get`).
    pub eax_listener: Option<(eax::Listener3, [u32; 28])>,
    /// Which room each sound is in (`eax_rooms` setting; `None`: every sound counts as in the
    /// listener's).
    pub rooms: Option<rooms::Rooms>,
    /// Every buffer's data and play state, mixed here.
    pub engine: engine::Engine,
    /// The device renders the engine on its own clock; `pump` doesn't.
    pub realtime: bool,
    /// Tests: [`pump_now`] never mixes, so only [`pump`] moves the audio clock.
    pub frozen: bool,
}

pub(crate) fn st(m: &mut Machine) -> &mut DsState {
    m.ext_mut::<DsState>().expect("dsound installed")
}

/// Installs `dsound.dll!DirectSoundCreate8` (and `DirectSoundCreate`) and `eax.dll`'s
/// `EAXDirectSoundCreate8`/`EAXDirectSoundCreate` (ordinals 6 and 5), all returning our device.
pub fn install(m: &mut Machine, sink: Box<dyn Sink>) {
    install_with(m, sink, engine::Engine::new(), false);
}

/// As [`install`] (frame mode), over a given engine (the caller keeps a handle, e.g. to tap
/// its output).
pub fn install_engine(m: &mut Machine, sink: Box<dyn Sink>, engine: engine::Engine) {
    install_with(m, sink, engine, false);
}

/// As [`install`], with a device already rendering `engine` on its own clock (see
/// [`sink::CpalOutput`]): nothing is mixed per frame.
pub fn install_realtime(m: &mut Machine, engine: engine::Engine) {
    install_with(m, Box::new(NullSink::default()), engine, true);
}

fn install_with(m: &mut Machine, sink: Box<dyn Sink>, engine: engine::Engine, realtime: bool) {
    win_api::set_wave_sink(
        m,
        Box::new(WaveVoices {
            engine: engine.clone(),
            next: 0,
            fmts: std::collections::HashMap::new(),
        }),
    );
    m.set_ext(DsState {
        buffers: IdMap::default(),
        next_id: 1,
        listener: Listener::default(),
        listener_moved: false,
        pending: Vec::new(),
        mix_buf: Vec::new(),
        sink,
        epoch: Instant::now(),
        clock_frames: 0,
        stats: Stats::default(),
        target: sink::TARGET_FRAMES,
        last_frame: None,
        eax: std::collections::BTreeMap::new(),
        eax_offered: true,
        eax_listener: None,
        rooms: None,
        engine,
        realtime,
        frozen: false,
    });
    for (dll, name) in [
        ("dsound.dll", "DirectSoundCreate8"),
        ("dsound.dll", "DirectSoundCreate"),
        ("eax.dll", "#6"),
        ("eax.dll", "#5"),
        ("eax.dll", "EAXDirectSoundCreate8"),
        ("eax.dll", "EAXDirectSoundCreate"),
    ] {
        m.register_host(dll, name, objects::direct_sound_create8);
    }
}

/// `waveOut*` voices (winmm) on the engine: ids above the DirectSound buffers' (which count up
/// from 1), one voice per wave buffer, removed when it finishes or is stopped.
struct WaveVoices {
    engine: engine::Engine,
    next: u32,
    fmts: std::collections::HashMap<u32, Format>,
}

impl win_api::WaveSink for WaveVoices {
    fn start(&mut self, fmt: win_api::WaveFormat, data: &[u8], gains: (f32, f32)) -> u32 {
        self.next = self.next.wrapping_add(1) | 0x8000_0000;
        let id = self.next;
        let f = Format {
            channels: fmt.channels,
            bits: fmt.bits,
            rate: fmt.rate,
        };
        if data.is_empty() {
            // Nothing to play: no voice, so it is finished at once (the mixer never ends an
            // empty one).
            return id;
        }
        self.engine.add_voice(id, f, data.len());
        self.engine.write(id, 0, data);
        self.engine.set_params(
            id,
            VoiceParams {
                gains,
                rate: fmt.rate,
                looping: false,
                send: 0.0,
                elsewhere: None,
            },
        );
        self.engine.play(id);
        self.fmts.insert(id, f);
        id
    }

    fn finished(&mut self, voice: u32) -> bool {
        !self.fmts.contains_key(&voice) || !self.engine.playing(voice)
    }

    fn position(&mut self, voice: u32) -> u32 {
        let fb = self.fmts.get(&voice).map_or(0, Format::frame_bytes);
        (self.engine.pos(voice) as u32).saturating_mul(fb)
    }

    fn stop(&mut self, voice: u32) {
        self.engine.stop(voice);
        self.engine.remove_voice(voice);
        self.fmts.remove(&voice);
    }

    fn set_gains(&mut self, voice: u32, gains: (f32, f32)) {
        if let Some(mut p) = self.engine.params(voice) {
            p.gains = gains;
            self.engine.set_params(voice, p);
        }
    }
}

/// Whether we offer EAX to the game (`eax` setting): false answers `QuerySupport` "not
/// supported" for every EAX property set, as a card without EAX does.
pub fn set_eax_offered(m: &mut Machine, on: bool) {
    st(m).eax_offered = on;
}

/// The EAX 3 listener block the game set, if any.
pub fn eax_listener(m: &Machine) -> Option<eax::Listener3> {
    m.ext::<DsState>().and_then(|s| s.eax_listener.map(|(l, _)| l))
}

/// The reverb send of each buffer that sends (3D secondary buffers, by id) while a listener
/// block is set; empty otherwise (telemetry and tests).
pub fn eax_sends(m: &Machine) -> Vec<f32> {
    let Some(s) = m.ext::<DsState>().filter(|s| s.eax_listener.is_some()) else { return Vec::new() };
    let send = |id: u32, b: &Buf| {
        // A voice that ended has no place, also before `objects::voice_playing` takes it away.
        let ended = b.started && !s.engine.playing(id);
        if ended { Buf { place: 0, ..b.clone() }.send() } else { b.send() }
    };
    let mut v: Vec<_> = s.buffers.iter().map(|(&id, b)| (id, send(id, b))).filter(|e| e.1 > 0.0).collect();
    v.sort_by_key(|e| e.0);
    v.into_iter().map(|e| e.1).collect()
}

/// The DirectSound listener's position, in the units and axes the game gives it.
pub fn listener_position(m: &Machine) -> Option<[f32; 3]> {
    m.ext::<DsState>().map(|s| s.listener.pos)
}

/// A playing 3D buffer, for tests and diagnostics.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Voice3d {
    pub id: u32,
    /// Its DirectSound position (relative to the listener in `DS3DMODE_HEADRELATIVE`, 1).
    pub pos: [f32; 3],
    pub mode: u32,
    /// The room it was found in ([`set_room_finder`]).
    pub room: Option<u32>,
    /// Where it was when that was looked up: less than the finder's step from `pos` at the end of
    /// a frame.
    pub room_at: Option<[f32; 3]>,
}

/// The playing 3D buffers now, by id.
pub fn playing_3d(m: &Machine) -> Vec<Voice3d> {
    let Some(s) = m.ext::<DsState>() else {
        return Vec::new();
    };
    let mut v: Vec<_> = s
        .buffers
        .iter()
        .filter(|&(&id, b)| b.reverb_source() && s.engine.playing(id))
        .map(|(&id, b)| Voice3d {
            id,
            pos: b.pos3d,
            mode: b.mode3d,
            room: b.room,
            room_at: b.room_at,
        })
        .collect();
    v.sort_by_key(|e| e.id);
    v
}

/// EAX as the game uses it now (telemetry: `live.json` `audio.eax`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EaxStatus {
    /// We offer EAX (`eax` setting).
    pub offered: bool,
    /// The game set a listener block (its EAX box is ticked).
    pub enabled: bool,
    pub environment: u32,
    pub decay_time: f32,
    pub room: i32,
    /// Buffers with a send above zero, playing or not (3D secondary buffers only).
    pub voices_sending: usize,
    /// Playing voices mixed into the reverb now (the send in the engine's own parameters, above
    /// zero), 3D buffers and 2D buffers. 2D is 0 unless 2D buffers leak into the reverb again.
    pub playing_sending_3d: usize,
    pub playing_sending_2d: usize,
    /// A room finder is set (`eax_rooms`), the listener's room, and the playing voices mixed into
    /// the reverb now by where they are: in the listener's room, in another one, unknown.
    pub rooms: bool,
    pub listener_room: Option<u32>,
    pub playing_same_room: usize,
    pub playing_other_room: usize,
    pub playing_unknown_room: usize,
    /// Rooms looked up so far and the time that took, microseconds, with the gains recomputed for
    /// a change of room.
    pub room_lookups: u64,
    pub room_us: u64,
    /// The most of it in one frame.
    pub room_frame_us_max: u64,
    /// Listener blocks set so far.
    pub listener_sets: u64,
    /// Time in the reverb so far, microseconds: wall time, and the rendering thread's CPU time
    /// (0 where the platform has no thread clock). Wall far above CPU: the thread was preempted.
    pub reverb_us: u64,
    pub reverb_cpu_us: u64,
}

/// EAX as the game uses it now.
pub fn eax_status(m: &Machine) -> EaxStatus {
    let Some(s) = m.ext::<DsState>() else { return EaxStatus::default() };
    let l = s.eax_listener.map(|(l, _)| l);
    let (mut p3, mut p2) = (0, 0);
    let here = s.rooms.as_ref().and_then(|r| r.listener);
    let mut relations = [0; 3];
    for (&id, b) in &s.buffers {
        if s.engine.params(id).is_some_and(|p| p.reverb_gain() > 0.0) && s.engine.playing(id) {
            if b.flags & DSBCAPS_CTRL3D != 0 {
                p3 += 1
            } else {
                p2 += 1
            }
            if s.rooms.is_some() {
                relations[rooms::relation(b, here) as usize] += 1;
            }
        }
    }
    EaxStatus {
        offered: s.eax_offered,
        enabled: l.is_some(),
        environment: l.map_or(0, |l| l.environment),
        decay_time: l.map_or(0.0, |l| l.decay_time),
        room: l.map_or(0, |l| l.room),
        voices_sending: eax_sends(m).len(),
        playing_sending_3d: p3,
        playing_sending_2d: p2,
        rooms: s.rooms.is_some(),
        listener_room: here,
        playing_same_room: relations[rooms::Relation::Same as usize],
        playing_other_room: relations[rooms::Relation::Other as usize],
        playing_unknown_room: relations[rooms::Relation::Unknown as usize],
        room_lookups: s.rooms.as_ref().map_or(0, |r| r.lookups),
        room_us: s.rooms.as_ref().map_or(0, |r| r.ns / 1000),
        room_frame_us_max: s.rooms.as_ref().map_or(0, |r| r.frame_ns_max / 1000),
        listener_sets: s.eax.get(&(eax::LISTENER3, eax::LISTENER_ALL)).map_or(0, |e| e.0),
        reverb_us: s.engine.stats().reverb_ns / 1000,
        reverb_cpu_us: s.engine.stats().reverb_cpu_ns / 1000,
    }
}

/// After the listener block changes: every buffer's parameters are recomputed, and the ones
/// that changed are pushed to the engine under one lock.
pub(crate) fn sync_all(s: &mut DsState) {
    sync_where(s, |_| true);
}

/// Recomputes the parameters of the buffers `which` picks and pushes the changed ones under one
/// engine lock (the list is kept between calls: no allocation once it has grown).
fn sync_where(s: &mut DsState, which: impl Fn(&Buf) -> bool) {
    let DsState {
        buffers,
        listener,
        pending,
        engine,
        eax_listener,
        rooms,
        ..
    } = s;
    let block = eax_listener.as_ref().map(|(l, _)| l);
    let here = rooms.as_ref().and_then(|r| r.listener);
    pending.clear();
    for (&id, b) in buffers.iter_mut().filter(|(_, b)| which(b)) {
        let p = voice_params(b, listener, block, here);
        if b.pushed.is_none_or(|q| !q.same(&p)) {
            b.pushed = Some(p);
            pending.push((id, p));
        }
    }
    engine.set_params_many(pending);
}

/// [`sync_where`] for the buffers `ids`.
fn sync_voices(s: &mut DsState, here: Option<u32>, ids: &[u32]) {
    let block = s.eax_listener.as_ref().map(|(l, _)| l);
    s.pending.clear();
    for &id in ids {
        let Some(b) = s.buffers.get_mut(&id) else {
            continue;
        };
        let p = voice_params(b, &s.listener, block, here);
        if b.pushed.is_none_or(|q| !q.same(&p)) {
            b.pushed = Some(p);
            s.pending.push((id, p));
        }
    }
    s.engine.set_params_many(&s.pending);
}

/// Telemetry: each EAX property the game set, as `set id: count, last data words`.
pub fn eax_summary(m: &Machine) -> Vec<String> {
    m.ext::<DsState>().map_or_else(Vec::new, |s| {
        s.eax
            .iter()
            .map(|((set, id), (n, words))| {
                let w: Vec<String> = words.iter().map(|w| format!("{w:08x}")).collect();
                format!("{set:08x} {id:#x}: {n} x, last [{}]", w.join(" "))
            })
            .collect()
    })
}

/// Telemetry so far.
pub fn stats(m: &Machine) -> Stats {
    m.ext::<DsState>().map_or_else(Stats::default, |s| {
        let mut st = s.stats;
        let e = s.engine.stats();
        st.mixed_frames = e.mixed_frames;
        st.rms = e.rms;
        st.peak = e.peak;
        st.audible_frames = e.audible_frames;
        st.buffers = s.buffers.len();
        st.playing = s.buffers.keys().filter(|&&id| s.engine.playing(id)).count();
        st
    })
}

/// A buffer's parameters (volume, pan, 3D against the listener, frequency, looping, and the
/// reverb send while the game has set a listener block; `here`: the listener's room).
fn voice_params(
    b: &Buf,
    l: &Listener,
    block: Option<&eax::Listener3>,
    here: Option<u32>,
) -> VoiceParams {
    let elsewhere = block.is_some() && rooms::relation(b, here) == rooms::Relation::Other;
    let send = block.map_or(0.0, |block| wet_gain(b, l, block));
    VoiceParams {
        send,
        elsewhere: elsewhere.then(|| other_room_gain(b, l).min(send)),
        gains: gains(b, l),
        rate: if b.freq == 0 { b.fmt.rate } else { b.freq },
        looping: b.looping,
    }
}

/// Gives a voice that still plays its new looping and parameters; false if it does not play.
pub(crate) fn play_on(s: &mut DsState, id: u32, looping: bool) -> bool {
    let here = s.rooms.as_ref().and_then(|r| r.listener);
    let Some(b) = s.buffers.get_mut(&id) else { return false };
    b.looping = looping;
    let p = voice_params(b, &s.listener, s.eax_listener.as_ref().map(|(l, _)| l), here);
    let plays = s.engine.set_params_if_playing(id, p);
    if plays {
        b.pushed = Some(p);
    }
    plays
}

/// Pushes one buffer's parameters to the engine, unless they are the ones it already has.
pub(crate) fn sync_voice(s: &mut DsState, id: u32) {
    if let Some(b) = s.buffers.get_mut(&id) {
        let here = s.rooms.as_ref().and_then(|r| r.listener);
        let p = voice_params(
            b,
            &s.listener,
            s.eax_listener.as_ref().map(|(l, _)| l),
            here,
        );
        if b.pushed.is_none_or(|q| !q.same(&p)) {
            b.pushed = Some(p);
            s.engine.set_params(id, p);
        }
    }
}

/// Sets the listener; a change of any bit marks the 3D gains for a resync.
pub(crate) fn set_listener(s: &mut DsState, f: impl FnOnce(&mut Listener)) {
    let mut l = s.listener;
    f(&mut l);
    l.clean(&s.listener);
    if !l.same(&s.listener) {
        s.listener = l;
        s.listener_moved = true;
    }
}

/// After the listener moved: pushes the parameters of every 3D buffer that changed, under one
/// engine lock. (Other buffers' parameters don't depend on the listener.)
fn sync_listener(s: &mut DsState) {
    if !s.listener_moved {
        return;
    }
    s.listener_moved = false;
    sync_where(s, Buf::three_d);
}

/// Tests: stops the calls that mix up to "now" (`Play`, `Stop`, `GetStatus`,
/// `GetCurrentPosition`, [`pump_now`], [`end_frame`]) from mixing, so a scene mixes only by
/// [`pump`]'s exact frame counts however long it takes in wall time.
pub fn freeze_clock(m: &mut Machine) {
    if m.ext::<DsState>().is_some() {
        st(m).frozen = true;
    }
}

/// The output latency target now, in frames at the mix rate (0 before install).
pub fn latency_target(m: &Machine) -> usize {
    m.ext::<DsState>().map_or(0, |s| s.target)
}

/// Mixes up to "now" (host time since the last pump).
pub fn pump_now(m: &mut Machine) {
    if m.ext::<DsState>().is_none_or(|s| s.realtime || s.frozen) {
        return;
    }
    let s = st(m);
    let target = (s.epoch.elapsed().as_secs_f64() * f64::from(mixer::RATE)) as u64;
    if target <= s.clock_frames {
        return;
    }
    // A long stall (a map load) is not caught up: at most 250 ms is mixed, the rest skipped.
    let max = u64::from(mixer::RATE) / 4;
    if target - s.clock_frames > max {
        s.clock_frames = target - max;
    }
    let n = target - s.clock_frames;
    s.clock_frames = target;
    mix(m, n as usize);
}

/// End of a game frame: the rooms of the listener and of moved sounds are looked up, the output
/// latency target follows the frame's length (audio is mixed once per frame, so the queue must
/// last until the next), then mixes up to now.
pub fn end_frame(m: &mut Machine) {
    if m.ext::<DsState>().is_none() {
        return;
    }
    rooms::frame(m);
    let s = st(m);
    if s.realtime {
        // 3D gains follow the listener once a game tick, as the game sets positions.
        sync_listener(s);
        return;
    }
    let now = Instant::now();
    if let Some(prev) = s.last_frame {
        let frames = (now - prev).as_secs_f64() * f64::from(mixer::RATE);
        s.target = sink::next_target(s.target, frames as usize);
        let t = s.target;
        s.sink.set_target(t);
    }
    s.last_frame = Some(now);
    pump_now(m);
}

/// Mixes `dt` of audio (at most 250 ms at a time) from every playing buffer into the sink and
/// advances their cursors.
pub fn pump(m: &mut Machine, dt: Duration) {
    if m.ext::<DsState>().is_none_or(|s| s.realtime) {
        return;
    }
    let frames = (dt.as_secs_f64().min(0.25) * f64::from(mixer::RATE)) as usize;
    // Explicit time counts against the clock too (tests run ahead of real time).
    st(m).clock_frames += frames as u64;
    mix(m, frames);
}

/// Renders `frames` of the engine into the sink (frame mode).
fn mix(m: &mut Machine, frames: usize) {
    if frames == 0 {
        return;
    }
    let s = st(m);
    sync_listener(s);
    let mut out = std::mem::take(&mut s.mix_buf);
    out.resize(2 * frames, 0.0);
    s.engine.render(&mut out);
    s.sink.push(&out);
    s.mix_buf = out;
    s.stats.underruns = s.sink.underruns();
    s.stats.dropouts = s.sink.dropouts();
}

/// The last [`RING_FRAMES`] of mixed output (interleaved stereo, oldest first).
pub fn recent_audio(m: &Machine) -> Vec<f32> {
    m.ext::<DsState>()
        .map_or_else(Vec::new, |s| s.engine.recent())
}

/// The speed of sound in m/s, for the reverb send's automatic decay.
const SPEED_OF_SOUND: f32 = 343.3;

/// A 3D buffer against the listener: the vector to it, its distance, and the distance clamped
/// to its minimum and maximum (what the attenuation uses), with the minimum.
fn geometry(b: &Buf, l: &Listener) -> ([f32; 3], f32, f32, f32) {
    let rel = if b.mode3d == 1 {
        b.pos3d
    } else {
        [
            b.pos3d[0] - l.pos[0],
            b.pos3d[1] - l.pos[1],
            b.pos3d[2] - l.pos[2],
        ]
    };
    let d = (rel[0] * rel[0] + rel[1] * rel[1] + rel[2] * rel[2]).sqrt();
    let min = b.min_dist.max(1e-3);
    (rel, d, d.clamp(min, b.max_dist.max(min)), min)
}

/// The gain of a buffer into the reverb (0 if it does not send): its volume and its EAX `Room`,
/// and for a 3D buffer the listener block's room rolloff and the automatic send decay. Neither
/// the pan nor the dry distance attenuation applies, as in DSOAL on OpenAL Soft (how the
/// community pack renders the original): a distant source keeps most of its reverb.
/// - Room rolloff: inverse distance like the dry path, with the block's `RoomRolloffFactor`
///   (0 in the blocks the game sets: no attenuation).
/// - Automatic send decay (EFX): of the level the dry path lost to distance, the wet gets back
///   what is left after the sound travelled past the minimum distance in a room that loses
///   60 dB in DecayTime. That path is the true distance (not clamped to the maximum, so a source
///   beyond it keeps losing reverb) less the minimum, scaled like the dry falloff by the DS3D
///   rolloff factor, in metres (the DS3D distance factor is metres per unit).
fn wet_gain(b: &Buf, l: &Listener, block: &eax::Listener3) -> f32 {
    let send = mixer::gain_db(b.volume) * b.send();
    if send == 0.0 || !b.three_d() {
        return send;
    }
    let (_, d, dc, min) = geometry(b, l);
    let inverse = |rolloff: f32| min / (min + rolloff * (dc - min));
    let dry = inverse(l.rolloff);
    let metres = (d - min).max(0.0) * l.rolloff * l.distance_factor;
    let travelled = metres / (block.decay_time * SPEED_OF_SOUND);
    let auto = dry + (1.0 - dry) * 0.001f32.powf(travelled);
    send * inverse(block.room_rolloff) * auto
}

/// How far below its own dry level a sound in another room than the listener sends: 10 dB.
const OTHER_ROOM: f32 = 0.316_227_77;

/// The gain into the reverb of a buffer in another room than the listener: its dry level without
/// pan and direction (so it falls with distance) and its EAX `Room`, 10 dB down. The caller keeps
/// it at or below [`wet_gain`], which a room rolloff or a short decay can take lower.
fn other_room_gain(b: &Buf, l: &Listener) -> f32 {
    let (_, _, dc, min) = geometry(b, l);
    mixer::gain_db(b.volume) * b.send() * (min / (min + l.rolloff * (dc - min))) * OTHER_ROOM
}

/// Left/right gains of a buffer: volume, pan, and (3D buffers) distance and direction.
fn gains(b: &Buf, l: &Listener) -> (f32, f32) {
    let vol = mixer::gain_db(b.volume);
    let (pl, pr) = mixer::pan_gains(b.pan);
    if !b.three_d() {
        return (vol * pl, vol * pr);
    }
    let (rel, d, dc, min) = geometry(b, l);
    let att = min / (min + l.rolloff * (dc - min));
    // Direction: the component along the listener's right (up x front, left-handed).
    let (f, t) = (l.front, l.top);
    let right = [
        t[1] * f[2] - t[2] * f[1],
        t[2] * f[0] - t[0] * f[2],
        t[0] * f[1] - t[1] * f[0],
    ];
    let p = if d > 1e-3 {
        ((rel[0] * right[0] + rel[1] * right[1] + rel[2] * right[2]) / d).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let (gl, gr) = (
        ((1.0 - p) / 2.0).sqrt() * std::f32::consts::SQRT_2,
        ((1.0 + p) / 2.0).sqrt() * std::f32::consts::SQRT_2,
    );
    (vol * pl * att * gl.min(1.0), vol * pr * att * gr.min(1.0))
}
