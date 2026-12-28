//! `IDirectSound8`, `IDirectSoundBuffer8`, `IDirectSound3DBuffer`, `IDirectSound3DListener` and
//! `IKsPropertySet` (EAX) as host COM objects. Object data: the buffer id (0 for the device).

use win_api::com::{self, add_ref, no_interface, release};
use x86_jit::{ExecError, HostFn, HostRet, Machine};

use crate::mixer::Format;
use crate::{Buf, st};

type Method = (&'static str, Option<HostFn>);

const DS_OK: u32 = 0;
const DSERR_INVALIDPARAM: u32 = 0x8007_0057;
const E_NOINTERFACE: u32 = 0x8000_4002;
const DSBCAPS_PRIMARYBUFFER: u32 = 0x1;
pub(crate) const DSBCAPS_CTRL3D: u32 = 0x10;
/// The voice is in software for good.
pub(crate) const DSBCAPS_LOCSOFTWARE: u32 = 0x8;
/// The voice's place is chosen when its resources are acquired, not at creation.
const DSBCAPS_LOCDEFER: u32 = 0x4_0000;
const DSBPLAY_LOCHARDWARE: u32 = 0x2;
const DSBPLAY_LOCSOFTWARE: u32 = 0x4;
const DSBSTATUS_LOCHARDWARE: u32 = 0x8;
pub(crate) const DSBSTATUS_LOCSOFTWARE: u32 = 0x10;
const DSBLOCK_FROMWRITECURSOR: u32 = 0x1;
const DSBLOCK_ENTIREBUFFER: u32 = 0x2;
const DSBPLAY_LOOPING: u32 = 0x1;

// Interface ids, by their first dword.
const IID_DIRECTSOUND3DBUFFER: u32 = 0x279A_FA86;
const IID_DIRECTSOUND3DLISTENER: u32 = 0x279A_FA84;
const IID_DIRECTSOUNDBUFFER: u32 = 0x279A_FA85;
const IID_DIRECTSOUNDBUFFER8: u32 = 0x6825_A449;
const IID_KSPROPERTYSET: u32 = 0x31EF_AC30;

fn ret(m: &mut Machine, v: u32, args: u32) -> Result<HostRet, ExecError> {
    m.set_eax(v);
    Ok(HostRet::RetN(4 * args))
}

macro_rules! ok_n {
    ($($name:ident = $n:expr;)*) => {$(
        fn $name(m: &mut Machine) -> Result<HostRet, ExecError> {
            ret(m, DS_OK, $n)
        }
    )*};
}
ok_n! {
    ok1 = 1; ok2 = 2; ok3 = 3; ok4 = 4; ok5 = 5;
}

fn id_of(m: &Machine, this: u32) -> Result<u32, ExecError> {
    Ok(m.mem().read_u32(com::object_data(this))?)
}

fn buf(m: &mut Machine, this: u32) -> Result<(u32, Buf), ExecError> {
    let id = id_of(m, this)?;
    st(m)
        .buffers
        .get(&id)
        .cloned()
        .map(|b| (id, b))
        .ok_or_else(|| ExecError::Host(format!("not a DirectSound buffer: 0x{this:08x}")))
}

/// Changes a buffer's parameters; the engine gets the result at once.
fn update(m: &mut Machine, this: u32, f: impl FnOnce(&mut Buf)) -> Result<(), ExecError> {
    let id = id_of(m, this)?;
    if let Some(b) = st(m).buffers.get_mut(&id) {
        let old = (b.pos3d, b.min_dist, b.max_dist);
        f(b);
        b.clean(old);
    }
    crate::sync_voice(st(m), id);
    Ok(())
}

fn new_iface(
    m: &mut Machine,
    iface: &'static str,
    methods: &[Method],
    id: u32,
) -> Result<u32, ExecError> {
    let obj = com::new_object(m, iface, methods, 4)?;
    m.mem_mut().write_u32(com::object_data(obj), id)?;
    Ok(obj)
}

// ---------------------------------------------------------------- IDirectSound8

const DIRECTSOUND8: &[Method] = &[
    ("QueryInterface", Some(no_interface)),
    ("AddRef", Some(add_ref)),
    ("Release", Some(release)),
    ("CreateSoundBuffer", Some(create_sound_buffer)),
    ("GetCaps", Some(ds_get_caps)),
    ("DuplicateSoundBuffer", Some(duplicate_sound_buffer)),
    ("SetCooperativeLevel", Some(ok3)),
    ("Compact", Some(ok1)),
    ("GetSpeakerConfig", Some(get_speaker_config)),
    ("SetSpeakerConfig", Some(ok2)),
    ("Initialize", Some(ok2)),
    ("VerifyCertification", Some(verify_certification)),
];

/// `HRESULT DirectSoundCreate8(LPCGUID, LPDIRECTSOUND8*, LPUNKNOWN)` (and the EAX creators).
pub(crate) fn direct_sound_create8(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(1)?;
    let ds = new_iface(m, "IDirectSound8", DIRECTSOUND8, 0)?;
    m.mem_mut().write_u32(out, ds)?;
    ret(m, DS_OK, 3)
}

fn read_format(m: &Machine, wfx: u32) -> Result<Format, ExecError> {
    if wfx == 0 {
        return Ok(Format {
            channels: 2,
            bits: 16,
            rate: 22050,
        });
    }
    Ok(Format {
        channels: m.mem().read_u16(wfx + 2)?.max(1),
        rate: m.mem().read_u32(wfx + 4)?,
        bits: m.mem().read_u16(wfx + 14)?,
    })
}

/// `RS3_TRACE_DSOUND` is set (read once).
fn trace_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("RS3_TRACE_DSOUND").is_some())
}

/// `CreateSoundBuffer(this, LPCDSBUFFERDESC, LPDIRECTSOUNDBUFFER*, LPUNKNOWN)`
fn create_sound_buffer(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (desc, out) = (m.arg(1)?, m.arg(2)?);
    let flags = m.mem().read_u32(desc + 4)?;
    let len = m.mem().read_u32(desc + 8)?;
    let wfx = m.mem().read_u32(desc + 16)?;
    let primary = flags & DSBCAPS_PRIMARYBUFFER != 0;
    if !primary && len == 0 {
        return ret(m, DSERR_INVALIDPARAM, 4);
    }
    let fmt = read_format(m, wfx)?;
    let ptr = if primary {
        0
    } else {
        win_api::alloc_guest(m, &vec![0u8; len as usize])?
    };
    let b = Buf {
        ptr,
        len: if primary { 0 } else { len },
        fmt,
        flags,
        primary,
        looping: false,
        volume: 0,
        pan: 0,
        freq: 0,
        pos3d: [0.0; 3],
        min_dist: 1.0,
        max_dist: 1.0e9,
        mode3d: 0,
        place: 0,
        started: false,
        shared: false,
        pushed: None,
        eax_room: 0,
        room: None,
        room_at: None,
    };
    let s = st(m);
    let id = s.next_id;
    s.next_id += 1;
    if trace_on() {
        eprintln!(
            "[dsound] CreateSoundBuffer id={id} primary={} flags={:#x} len={} {}ch {}Hz {}bit",
            b.primary, b.flags, b.len, b.fmt.channels, b.fmt.rate, b.fmt.bits
        );
    }
    if !b.primary {
        s.engine.add_voice(id, b.fmt, b.len as usize);
    }
    s.buffers.insert(id, b);
    crate::sync_voice(s, id);
    let obj = new_iface(m, "IDirectSoundBuffer8", BUFFER, id)?;
    m.mem_mut().write_u32(out, obj)?;
    ret(m, DS_OK, 4)
}

/// `DuplicateSoundBuffer(this, LPDIRECTSOUNDBUFFER, LPDIRECTSOUNDBUFFER*)`: shares the
/// original's memory, with its own play state.
fn duplicate_sound_buffer(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (orig, out) = (m.arg(1)?, m.arg(2)?);
    let (orig_id, mut b) = buf(m, orig)?;
    b.shared = true;
    b.looping = false;
    (b.place, b.started) = (0, false);
    // The engine copies the parent's parameters; push this one's whatever they are.
    b.pushed = None;
    b.room_at = None;
    let s = st(m);
    let id = s.next_id;
    s.next_id += 1;
    s.engine.share_voice(id, orig_id);
    s.buffers.insert(id, b);
    crate::sync_voice(s, id);
    let obj = new_iface(m, "IDirectSoundBuffer8", BUFFER, id)?;
    m.mem_mut().write_u32(out, obj)?;
    ret(m, DS_OK, 3)
}

/// `GetCaps(this, LPDSCAPS)`: a software mixer with plenty of 3D voices.
fn ds_get_caps(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(1)?;
    let size = m.mem().read_u32(out)?.clamp(4, 96);
    m.mem_mut()
        .write_bytes(out + 4, &vec![0u8; size as usize - 4])?;
    // dwFlags: CONTINUOUSRATE | PRIMARY/SECONDARY MONO STEREO 8BIT 16BIT.
    m.mem_mut().write_u32(
        out + 4,
        0x10 | 0x1 | 0x2 | 0x4 | 0x8 | 0x100 | 0x200 | 0x400 | 0x800,
    )?;
    for (off, v) in [
        (8, 100),
        (12, 100_000),
        (16, 0),
        (20, 64),
        (24, 64),
        (28, 64),
        (32, 64),
        (36, 64),
        (40, 64),
    ] {
        if off + 4 <= size {
            m.mem_mut().write_u32(out + off, v)?;
        }
    }
    ret(m, DS_OK, 2)
}

fn get_speaker_config(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(1)?;
    m.mem_mut().write_u32(out, 4)?; // DSSPEAKER_STEREO
    ret(m, DS_OK, 2)
}

fn verify_certification(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(1)?;
    m.mem_mut().write_u32(out, 0)?; // DS_CERTIFIED
    ret(m, DS_OK, 2)
}

// ---------------------------------------------------------------- IDirectSoundBuffer8

const BUFFER: &[Method] = &[
    ("QueryInterface", Some(buffer_query_interface)),
    ("AddRef", Some(add_ref)),
    ("Release", Some(buffer_release)),
    ("GetCaps", Some(buffer_get_caps)),
    ("GetCurrentPosition", Some(get_current_position)),
    ("GetFormat", Some(get_format)),
    ("GetVolume", Some(get_volume)),
    ("GetPan", Some(get_pan)),
    ("GetFrequency", Some(get_frequency)),
    ("GetStatus", Some(get_status)),
    ("Initialize", Some(ok3)),
    ("Lock", Some(lock)),
    ("Play", Some(play)),
    ("SetCurrentPosition", Some(set_current_position)),
    ("SetFormat", Some(set_format)),
    ("SetVolume", Some(set_volume)),
    ("SetPan", Some(set_pan)),
    ("SetFrequency", Some(set_frequency)),
    ("Stop", Some(stop)),
    ("Unlock", Some(unlock)),
    ("Restore", Some(ok1)),
    ("SetFX", Some(set_fx)),
    ("AcquireResources", Some(acquire_resources)),
    ("GetObjectInPath", None),
];

/// `QueryInterface(this, REFIID, LPVOID*)`: the buffer's 3D, listener (primary), EAX property
/// set, or buffer interfaces, as separate objects over the same buffer.
fn buffer_query_interface(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, iid, out) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let want = m.mem().read_u32(iid)?;
    let (id, b) = buf(m, this)?;
    let obj = match want {
        IID_DIRECTSOUNDBUFFER | IID_DIRECTSOUNDBUFFER8 => {
            let n = m.mem().read_u32(this + 4)? + 1;
            m.mem_mut().write_u32(this + 4, n)?;
            this
        }
        IID_DIRECTSOUND3DBUFFER if b.flags & DSBCAPS_CTRL3D != 0 && !b.primary => {
            new_iface(m, "IDirectSound3DBuffer", BUFFER3D, id)?
        }
        IID_DIRECTSOUND3DLISTENER if b.primary => {
            new_iface(m, "IDirectSound3DListener", LISTENER, id)?
        }
        IID_KSPROPERTYSET => new_iface(m, "IKsPropertySet", KSPROPERTYSET, id)?,
        _ => {
            m.mem_mut().write_u32(out, 0)?;
            return ret(m, E_NOINTERFACE, 3);
        }
    };
    m.mem_mut().write_u32(out, obj)?;
    ret(m, DS_OK, 3)
}

/// `ULONG Release(this)`: the last reference frees the buffer (and its memory, unless it is a
/// duplicate's).
fn buffer_release(m: &mut Machine) -> Result<HostRet, ExecError> {
    let this = m.arg(0)?;
    if m.mem().read_u32(this + 4)? == 1 {
        let id = id_of(m, this)?;
        st(m).engine.remove_voice(id);
        if let Some(b) = st(m).buffers.remove(&id)
            && !b.shared
            && b.ptr != 0
            && !st(m).buffers.values().any(|o| o.ptr == b.ptr)
        {
            win_api::free_guest(m, b.ptr)?;
        }
    }
    release(m)
}

/// `GetCaps(this, LPDSBCAPS)`: size, flags, buffer bytes.
fn buffer_get_caps(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, out) = (m.arg(0)?, m.arg(1)?);
    let (_, b) = buf(m, this)?;
    for (i, v) in [20, b.flags | 0x8, b.len, 0, 0].into_iter().enumerate() {
        m.mem_mut().write_u32(out + 4 * i as u32, v)?;
    }
    ret(m, DS_OK, 2)
}

/// `GetCurrentPosition(this, LPDWORD play, LPDWORD write)`: mixes up to now first.
fn get_current_position(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, play, write) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    crate::pump_now(m);
    let (id, b) = buf(m, this)?;
    let fb = b.fmt.frame_bytes().max(1);
    let p = if b.len == 0 {
        0
    } else {
        ((st(m).engine.pos(id) as u32) * fb) % b.len
    };
    // The write cursor runs ~10 ms ahead of the play cursor.
    let ahead = (b.fmt.rate / 100) * fb;
    let w = if b.len == 0 { 0 } else { (p + ahead) % b.len };
    if play != 0 {
        m.mem_mut().write_u32(play, p)?;
    }
    if write != 0 {
        m.mem_mut().write_u32(write, w)?;
    }
    ret(m, DS_OK, 3)
}

/// `GetFormat(this, LPWAVEFORMATEX, DWORD size, LPDWORD written)`
fn get_format(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, out, size, written) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let (_, b) = buf(m, this)?;
    let f = b.fmt;
    let block = f.frame_bytes() as u16;
    let mut w = 1u16.to_le_bytes().to_vec();
    w.extend(f.channels.to_le_bytes());
    w.extend(f.rate.to_le_bytes());
    w.extend((f.rate * u32::from(block)).to_le_bytes());
    w.extend(block.to_le_bytes());
    w.extend(f.bits.to_le_bytes());
    w.extend(0u16.to_le_bytes());
    if out != 0 {
        let n = (size as usize).min(w.len());
        m.mem_mut().write_bytes(out, &w[..n])?;
    }
    if written != 0 {
        m.mem_mut().write_u32(written, w.len() as u32)?;
    }
    ret(m, DS_OK, 4)
}

fn get_volume(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, out) = (m.arg(0)?, m.arg(1)?);
    let (_, b) = buf(m, this)?;
    m.mem_mut().write_u32(out, b.volume as u32)?;
    ret(m, DS_OK, 2)
}

fn get_pan(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, out) = (m.arg(0)?, m.arg(1)?);
    let (_, b) = buf(m, this)?;
    m.mem_mut().write_u32(out, b.pan as u32)?;
    ret(m, DS_OK, 2)
}

fn get_frequency(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, out) = (m.arg(0)?, m.arg(1)?);
    let (_, b) = buf(m, this)?;
    let f = if b.freq == 0 { b.fmt.rate } else { b.freq };
    m.mem_mut().write_u32(out, f)?;
    ret(m, DS_OK, 2)
}

/// `GetStatus(this, LPDWORD)`: DSBSTATUS_PLAYING (1), LOOPING (4), and for a deferred buffer where
/// its voice is, LOCHARDWARE (8) or LOCSOFTWARE (0x10). The sound DLL reads that before each `Play`:
/// it sets the voice's EAX `Room` only when the voice is in hardware.
fn get_status(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, out) = (m.arg(0)?, m.arg(1)?);
    crate::pump_now(m);
    let id = id_of(m, this)?;
    let playing = voice_playing(m, id);
    let (_, b) = buf(m, this)?;
    let s = if playing {
        1 | if b.looping { 4 } else { 0 }
    } else {
        0
    };
    m.mem_mut().write_u32(out, s | b.place)?;
    ret(m, DS_OK, 2)
}

/// `Lock(this, offset, bytes, LPVOID* p1, LPDWORD s1, LPVOID* p2, LPDWORD s2, flags)`: guest
/// pointers into the buffer; a lock past the end wraps into a second region.
fn lock(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, offset, bytes) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let (p1, s1, p2, s2, flags) = (m.arg(3)?, m.arg(4)?, m.arg(5)?, m.arg(6)?, m.arg(7)?);
    let (id, b) = buf(m, this)?;
    if b.len == 0 {
        return ret(m, DSERR_INVALIDPARAM, 8);
    }
    let mut offset = offset;
    if flags & DSBLOCK_FROMWRITECURSOR != 0 {
        let fb = b.fmt.frame_bytes().max(1);
        let pos = st(m).engine.pos(id) as u32;
        offset = (pos * fb + (b.fmt.rate / 100) * fb) % b.len;
    }
    let bytes = if flags & DSBLOCK_ENTIREBUFFER != 0 {
        b.len
    } else {
        bytes.min(b.len)
    };
    let offset = offset % b.len;
    let first = bytes.min(b.len - offset);
    let second = bytes - first;
    m.mem_mut().write_u32(p1, b.ptr + offset)?;
    m.mem_mut().write_u32(s1, first)?;
    if p2 != 0 {
        m.mem_mut()
            .write_u32(p2, if second > 0 { b.ptr } else { 0 })?;
    }
    if s2 != 0 {
        m.mem_mut().write_u32(s2, second)?;
    }
    ret(m, DS_OK, 8)
}

/// `Unlock(this, p1, s1, p2, s2)`: the regions the game wrote reach the mixer's copy of the
/// buffer (the DirectSound contract: data is written between `Lock` and `Unlock`).
fn unlock(m: &mut Machine) -> Result<HostRet, ExecError> {
    let this = m.arg(0)?;
    let regions = [(m.arg(1)?, m.arg(2)?), (m.arg(3)?, m.arg(4)?)];
    let (id, b) = buf(m, this)?;
    for (p, n) in regions {
        if p == 0 || n == 0 || p < b.ptr || p - b.ptr >= b.len {
            continue;
        }
        let n = n.min(b.len - (p - b.ptr));
        let mut bytes = vec![0u8; n as usize];
        m.mem().read_bytes(p, &mut bytes)?;
        st(m).engine.write(id, (p - b.ptr) as usize, &bytes);
    }
    ret(m, DS_OK, 5)
}

/// Whether buffer `id` plays. A voice that has ended, by `Stop` or at the buffer's end, gives up its
/// place here: the calls that read or set the place ask this first, and [`crate::eax_sends`], which
/// changes nothing, leaves out the place of an ended voice itself.
fn voice_playing(m: &mut Machine, id: u32) -> bool {
    let s = st(m);
    let playing = s.engine.playing(id);
    if !playing
        && let Some(b) = s.buffers.get_mut(&id).filter(|b| b.started)
    {
        (b.place, b.started) = (0, false);
        crate::sync_voice(s, id);
    }
    playing
}

/// Puts a deferred buffer's voice where `flags` ask: DSBPLAY_LOCHARDWARE (2), DSBPLAY_LOCSOFTWARE
/// (4), or with neither where it is already, else in hardware.
fn acquire(b: &mut Buf, flags: u32) {
    if b.flags & DSBCAPS_LOCDEFER == 0 {
        return;
    }
    if flags & DSBPLAY_LOCSOFTWARE != 0 {
        b.place = DSBSTATUS_LOCSOFTWARE;
    } else if flags & DSBPLAY_LOCHARDWARE != 0 || b.place == 0 {
        b.place = DSBSTATUS_LOCHARDWARE;
    }
}

/// `AcquireResources(this, flags, effects, results)`: [`acquire`]. We mix every voice ourselves, so
/// there is always room. A playing voice stays where it is; any other is placed afresh.
fn acquire_resources(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, flags) = (m.arg(0)?, m.arg(1)?);
    crate::pump_now(m);
    let id = id_of(m, this)?;
    if !voice_playing(m, id) {
        update(m, this, |b| {
            b.place = 0;
            acquire(b, flags);
        })?;
    }
    ret(m, DS_OK, 4)
}

/// `Play(this, reserved, priority, flags)`
fn play(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, flags) = (m.arg(0)?, m.arg(3)?);
    crate::pump_now(m);
    let id = id_of(m, this)?;
    let looping = flags & DSBPLAY_LOOPING != 0;
    // A playing voice stays where it is; `Play` changes its looping only. The engine decides if it
    // still plays, for the audio thread may be ending it now.
    let plays = crate::play_on(st(m), id, looping);
    if !plays {
        voice_playing(m, id);
        if let Some(b) = st(m).buffers.get_mut(&id) {
            acquire(b, flags);
            b.started = true;
        }
        // After the place, which decides if the room matters, and before the parameters go to the
        // engine, so the sound starts with its own room's echo.
        crate::rooms::starting(m, id);
        crate::sync_voice(st(m), id);
    }
    if trace_on() {
        let (_, b) = buf(m, this)?;
        let sends = st(m).eax_listener.is_some() && b.send() > 0.0;
        eprintln!(
            "[dsound] Play id={id} looping={} at mixed_frames={} flags={:#x} place={:#x} mode3d={} room={} sends={sends} vol={} pos={:?}",
            looping,
            st(m).engine.stats().mixed_frames,
            b.flags,
            b.place,
            b.mode3d,
            b.eax_room,
            b.volume,
            b.pos3d
        );
    }
    if !plays {
        st(m).engine.play(id);
    }
    ret(m, DS_OK, 4)
}

fn stop(m: &mut Machine) -> Result<HostRet, ExecError> {
    let this = m.arg(0)?;
    crate::pump_now(m);
    let id = id_of(m, this)?;
    if trace_on() {
        eprintln!(
            "[dsound] Stop id={id} at mixed_frames={}",
            st(m).engine.stats().mixed_frames
        );
    }
    st(m).engine.stop(id);
    voice_playing(m, id);
    ret(m, DS_OK, 1)
}

/// `SetCurrentPosition(this, DWORD bytes)`
fn set_current_position(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, at) = (m.arg(0)?, m.arg(1)?);
    let (id, b) = buf(m, this)?;
    let frame = f64::from(at / b.fmt.frame_bytes().max(1));
    st(m).engine.set_pos(id, frame);
    ret(m, DS_OK, 2)
}

/// `SetFormat(this, LPCWAVEFORMATEX)`: the primary buffer's output format (we always mix at
/// 48 kHz stereo).
fn set_format(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, wfx) = (m.arg(0)?, m.arg(1)?);
    let f = read_format(m, wfx)?;
    update(m, this, |b| b.fmt = f)?;
    ret(m, DS_OK, 2)
}

fn set_volume(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, v) = (m.arg(0)?, m.arg(1)? as i32);
    update(m, this, |b| b.volume = v.clamp(-10000, 0))?;
    ret(m, DS_OK, 2)
}

fn set_pan(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, v) = (m.arg(0)?, m.arg(1)? as i32);
    update(m, this, |b| b.pan = v.clamp(-10000, 10000))?;
    ret(m, DS_OK, 2)
}

fn set_frequency(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, v) = (m.arg(0)?, m.arg(1)?);
    update(m, this, |b| b.freq = v)?;
    ret(m, DS_OK, 2)
}

/// `SetFX(this, count, LPDSEFFECTDESC, LPDWORD results)`: no DirectX Media effects.
fn set_fx(m: &mut Machine) -> Result<HostRet, ExecError> {
    let count = m.arg(1)?;
    ret(m, if count == 0 { DS_OK } else { E_NOINTERFACE }, 4)
}

// ---------------------------------------------------------------- 3D buffer

const BUFFER3D: &[Method] = &[
    ("QueryInterface", Some(no_interface)),
    ("AddRef", Some(add_ref)),
    ("Release", Some(release)),
    ("GetAllParameters", None),
    ("GetConeAngles", None),
    ("GetConeOrientation", None),
    ("GetConeOutsideVolume", None),
    ("GetMaxDistance", Some(get_max_distance)),
    ("GetMinDistance", Some(get_min_distance)),
    ("GetMode", Some(get_mode)),
    ("GetPosition", Some(get_position3d)),
    ("GetVelocity", Some(get_vector_zero)),
    ("SetAllParameters", Some(set_all_parameters3d)),
    ("SetConeAngles", Some(ok4)),
    ("SetConeOrientation", Some(ok5)),
    ("SetConeOutsideVolume", Some(ok3)),
    ("SetMaxDistance", Some(set_max_distance)),
    ("SetMinDistance", Some(set_min_distance)),
    ("SetMode", Some(set_mode)),
    ("SetPosition", Some(set_position3d)),
    ("SetVelocity", Some(ok5)),
];

fn float(m: &Machine, n: u32) -> Result<f32, ExecError> {
    Ok(f32::from_bits(m.arg(n)?))
}

fn write_vec(m: &mut Machine, p: u32, v: [f32; 3]) -> Result<(), ExecError> {
    for (i, x) in v.iter().enumerate() {
        m.mem_mut().write_u32(p + 4 * i as u32, x.to_bits())?;
    }
    Ok(())
}

fn read_vec(m: &Machine, p: u32) -> Result<[f32; 3], ExecError> {
    Ok([
        m.mem().read_f32(p)?,
        m.mem().read_f32(p + 4)?,
        m.mem().read_f32(p + 8)?,
    ])
}

/// `SetPosition(this, x, y, z, apply)`
fn set_position3d(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, v) = (m.arg(0)?, [float(m, 1)?, float(m, 2)?, float(m, 3)?]);
    update(m, this, |b| b.pos3d = v)?;
    ret(m, DS_OK, 5)
}

fn get_position3d(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, out) = (m.arg(0)?, m.arg(1)?);
    let (_, b) = buf(m, this)?;
    write_vec(m, out, b.pos3d)?;
    ret(m, DS_OK, 2)
}

fn get_vector_zero(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(1)?;
    write_vec(m, out, [0.0; 3])?;
    ret(m, DS_OK, 2)
}

fn set_min_distance(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, d) = (m.arg(0)?, float(m, 1)?);
    update(m, this, |b| b.min_dist = d)?;
    ret(m, DS_OK, 3)
}

fn set_max_distance(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, d) = (m.arg(0)?, float(m, 1)?);
    update(m, this, |b| b.max_dist = d)?;
    ret(m, DS_OK, 3)
}

fn get_min_distance(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, out) = (m.arg(0)?, m.arg(1)?);
    let (_, b) = buf(m, this)?;
    m.mem_mut().write_u32(out, b.min_dist.to_bits())?;
    ret(m, DS_OK, 2)
}

fn get_max_distance(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, out) = (m.arg(0)?, m.arg(1)?);
    let (_, b) = buf(m, this)?;
    m.mem_mut().write_u32(out, b.max_dist.to_bits())?;
    ret(m, DS_OK, 2)
}

fn set_mode(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, mode) = (m.arg(0)?, m.arg(1)?);
    update(m, this, |b| b.mode3d = mode)?;
    ret(m, DS_OK, 3)
}

fn get_mode(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, out) = (m.arg(0)?, m.arg(1)?);
    let (_, b) = buf(m, this)?;
    m.mem_mut().write_u32(out, b.mode3d)?;
    ret(m, DS_OK, 2)
}

/// `SetAllParameters(this, LPCDS3DBUFFER, apply)`: size 0, position 4, velocity 16, cone
/// angles 28/32, cone orientation 36, outside volume 48, min/max distance 52/56, mode 60.
fn set_all_parameters3d(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, p) = (m.arg(0)?, m.arg(1)?);
    let pos = read_vec(m, p + 4)?;
    // lConeOutsideVolume is at 48.
    let (min, max) = (m.mem().read_f32(p + 52)?, m.mem().read_f32(p + 56)?);
    let mode = m.mem().read_u32(p + 60)?;
    update(m, this, |b| {
        b.pos3d = pos;
        b.min_dist = min;
        b.max_dist = max;
        b.mode3d = mode;
    })?;
    ret(m, DS_OK, 3)
}

// ---------------------------------------------------------------- listener

const LISTENER: &[Method] = &[
    ("QueryInterface", Some(no_interface)),
    ("AddRef", Some(add_ref)),
    ("Release", Some(release)),
    ("GetAllParameters", None),
    ("GetDistanceFactor", None),
    ("GetDopplerFactor", None),
    ("GetOrientation", None),
    ("GetPosition", Some(listener_get_position)),
    ("GetRolloffFactor", None),
    ("GetVelocity", Some(get_vector_zero)),
    ("SetAllParameters", Some(listener_set_all)),
    ("SetDistanceFactor", Some(listener_set_distance_factor)),
    ("SetDopplerFactor", Some(ok3)),
    ("SetOrientation", Some(listener_set_orientation)),
    ("SetPosition", Some(listener_set_position)),
    ("SetRolloffFactor", Some(listener_set_rolloff)),
    ("SetVelocity", Some(ok5)),
    ("CommitDeferredSettings", Some(ok1)),
];

fn listener_set_position(m: &mut Machine) -> Result<HostRet, ExecError> {
    let v = [float(m, 1)?, float(m, 2)?, float(m, 3)?];
    crate::set_listener(st(m), |l| l.pos = v);
    ret(m, DS_OK, 5)
}

fn listener_get_position(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(1)?;
    let v = st(m).listener.pos;
    write_vec(m, out, v)?;
    ret(m, DS_OK, 2)
}

/// `SetOrientation(this, fx, fy, fz, tx, ty, tz, apply)`
fn listener_set_orientation(m: &mut Machine) -> Result<HostRet, ExecError> {
    let f = [float(m, 1)?, float(m, 2)?, float(m, 3)?];
    let t = [float(m, 4)?, float(m, 5)?, float(m, 6)?];
    crate::set_listener(st(m), |l| {
        l.front = f;
        l.top = t;
    });
    ret(m, DS_OK, 8)
}

fn listener_set_rolloff(m: &mut Machine) -> Result<HostRet, ExecError> {
    let r = float(m, 1)?;
    crate::set_listener(st(m), |l| l.rolloff = r);
    ret(m, DS_OK, 3)
}

fn listener_set_distance_factor(m: &mut Machine) -> Result<HostRet, ExecError> {
    let d = float(m, 1)?;
    crate::set_listener(st(m), |l| l.distance_factor = d);
    ret(m, DS_OK, 3)
}

/// `SetAllParameters(this, LPCDS3DLISTENER, apply)`: size, position, velocity, front, top,
/// distance, rolloff, doppler factors.
fn listener_set_all(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(1)?;
    let (pos, front, top) = (
        read_vec(m, p + 4)?,
        read_vec(m, p + 28)?,
        read_vec(m, p + 40)?,
    );
    let (dist, roll) = (m.mem().read_f32(p + 52)?, m.mem().read_f32(p + 56)?);
    crate::set_listener(st(m), |l| {
        l.pos = pos;
        l.front = front;
        l.top = top;
        l.distance_factor = dist;
        l.rolloff = roll;
    });
    ret(m, DS_OK, 3)
}

// ---------------------------------------------------------------- IKsPropertySet (EAX)

const KSPROPERTYSET: &[Method] = &[
    ("QueryInterface", Some(no_interface)),
    ("AddRef", Some(add_ref)),
    ("Release", Some(release)),
    ("Get", Some(ks_get)),
    ("Set", Some(ks_set)),
    ("QuerySupport", Some(ks_query_support)),
];

/// Whether `set` (a GUID's first dword) is one of the EAX property sets (1, 2 or 3).
fn is_eax_set(set: u32) -> bool {
    matches!(set, crate::eax::LISTENER3 | crate::eax::BUFFER3 | 0x0306_A6A8 | 0x0306_A6A7 | 0x4A4E_6FC1 | 0x4A4E_6FC0)
}

/// `Set(this, guid, id, inst, instlen, data, datalen)`: recorded for telemetry (which property
/// sets and values the game uses). EAX 3's listener block (id 1) becomes the engine's reverb;
/// a buffer's `Room` (id 7) its send.
fn ks_set(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, guid, id, data, len) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(5)?, m.arg(6)?);
    let prop = id & 0x7FFF_FFFF;
    let set3 = if guid == 0 { 0 } else { m.mem().read_u32(guid)? };
    if data != 0 && set3 == crate::eax::LISTENER3 && prop == crate::eax::LISTENER_ALL && len >= 112 {
        let mut words = [0u32; 28];
        for (k, w) in words.iter_mut().enumerate() {
            *w = m.mem().read_u32(data + 4 * k as u32)?;
        }
        let l = crate::eax::Listener3::from_words(&words);
        let s = st(m);
        s.eax_listener = Some((l, words));
        s.engine.set_reverb(Some(l));
        // Every send follows the block (it appears, and the 3D sends' decay follows DecayTime
        // and RoomRolloffFactor); only the buffers whose parameters changed are pushed.
        crate::sync_all(s);
    } else if data != 0 && set3 == crate::eax::BUFFER3 && prop == crate::eax::BUFFER_ROOM && len >= 4 {
        let room = m.mem().read_u32(data)? as i32;
        let buffer = id_of(m, this)?;
        let s = st(m);
        if let Some(b) = s.buffers.get_mut(&buffer) {
            b.eax_room = room.clamp(-10_000, 0);
        }
        crate::sync_voice(s, buffer);
    }
    let set = if guid == 0 {
        0
    } else {
        m.mem().read_u32(guid)?
    };
    let mut words = Vec::new();
    if data != 0 {
        for k in 0..(len / 4).min(18) {
            words.push(m.mem().read_u32(data + 4 * k)?);
        }
    }
    let e = crate::st(m).eax.entry((set, id)).or_default();
    e.0 += 1;
    e.1 = words;
    ret(m, DS_OK, 7)
}

/// `Get(this, guid, id, inst, instlen, data, datalen, LPULONG returned)`: the EAX 3 listener
/// block and a buffer's `Room` as last set; zeros for anything else.
fn ks_get(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, guid, id, data, len, returned) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(5)?, m.arg(6)?, m.arg(7)?);
    let set = if guid == 0 { 0 } else { m.mem().read_u32(guid)? };
    let prop = id & 0x7FFF_FFFF;
    if data != 0 {
        let mut bytes = vec![0u8; len.min(4096) as usize];
        if set == crate::eax::LISTENER3 && prop == crate::eax::LISTENER_ALL
            && let Some((_, words)) = st(m).eax_listener
        {
            let src: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            let n = bytes.len().min(src.len());
            bytes[..n].copy_from_slice(&src[..n]);
        } else if set == crate::eax::BUFFER3 && prop == crate::eax::BUFFER_ROOM {
            let buffer = id_of(m, this)?;
            let room = st(m).buffers.get(&buffer).map_or(0, |b| b.eax_room);
            let n = bytes.len().min(4);
            bytes[..n].copy_from_slice(&room.to_le_bytes()[..n]);
        }
        m.mem_mut().write_bytes(data, &bytes)?;
    }
    if returned != 0 {
        m.mem_mut().write_u32(returned, len)?;
    }
    ret(m, DS_OK, 8)
}

/// `QuerySupport(this, guid, id, PULONG support)`: get and set; for EAX's sets only while EAX
/// is offered (`eax` setting), else `E_NOTIMPL`, as on a card without EAX.
fn ks_query_support(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (guid, out) = (m.arg(1)?, m.arg(3)?);
    let set = if guid == 0 { 0 } else { m.mem().read_u32(guid)? };
    if is_eax_set(set) && !st(m).eax_offered {
        m.mem_mut().write_u32(out, 0)?;
        return ret(m, 0x8000_4001, 4);
    }
    m.mem_mut().write_u32(out, 3)?;
    ret(m, DS_OK, 4)
}
