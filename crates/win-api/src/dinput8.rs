//! dinput8.dll: the system keyboard and mouse, read from the game window's event stream
//! ([`crate::window::InputState`]).

use x86_jit::{ExecError, HostFn, HostRet, Machine};

use crate::com::{self, add_ref, no_interface, release};
use crate::{Entry, state, state_mut};

const DI_OK: u32 = 0;
const DIERR_DEVICENOTREG: u32 = 0x8004_0154;
const DIERR_NOTACQUIRED: u32 = 0x8007_000C;
const DIERR_INVALIDPARAM: u32 = 0x8007_0057;
const DI_BUFFEROVERFLOW: u32 = 1;
/// `{6F1D2B60-D5A0-11CF-BFC7-444553540000}` and `…61…`: mouse and keyboard, by the first dword.
const GUID_SYS_MOUSE: u32 = 0x6F1D_2B60;
const GUID_SYS_KEYBOARD: u32 = 0x6F1D_2B61;
const GUID_TAIL: [u8; 12] = [
    0xA0, 0xD5, 0xCF, 0x11, 0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const DIPROP_BUFFERSIZE: u32 = 1;

const KEYBOARD: u32 = 0;
const MOUSE: u32 = 1;

pub(crate) const FUNCTIONS: &[Entry] =
    &[("dinput8.dll", "DirectInput8Create", direct_input8_create)];

type Method = (&'static str, Option<HostFn>);

const DINPUT: &[Method] = &[
    ("QueryInterface", Some(no_interface)),
    ("AddRef", Some(add_ref)),
    ("Release", Some(release)),
    ("CreateDevice", Some(create_device)),
    ("EnumDevices", Some(enum_devices)),
    ("GetDeviceStatus", None),
    ("RunControlPanel", None),
    ("Initialize", None),
    ("FindDevice", None),
    ("EnumDevicesBySemantics", None),
    ("ConfigureDevices", None),
];

const DEVICE: &[Method] = &[
    ("QueryInterface", Some(no_interface)),
    ("AddRef", Some(add_ref)),
    ("Release", Some(release)),
    ("GetCapabilities", None),
    ("EnumObjects", None),
    ("GetProperty", None),
    ("SetProperty", Some(set_property)),
    ("Acquire", Some(acquire)),
    ("Unacquire", Some(unacquire)),
    ("GetDeviceState", Some(get_device_state)),
    ("GetDeviceData", Some(get_device_data)),
    ("SetDataFormat", Some(ok2)),
    ("SetEventNotification", Some(ok2)),
    ("SetCooperativeLevel", Some(ok3)),
    ("GetObjectInfo", None),
    ("GetDeviceInfo", None),
    ("RunControlPanel", None),
    ("Initialize", None),
    ("CreateEffect", None),
    ("EnumEffects", None),
    ("GetEffectInfo", None),
    ("GetForceFeedbackState", None),
    ("SendForceFeedbackCommand", None),
    ("EnumCreatedEffectObjects", None),
    ("Escape", None),
    ("Poll", Some(ok1)),
    ("SendDeviceData", None),
    ("EnumEffectsInFile", None),
    ("WriteEffectToFile", None),
    ("BuildActionMap", None),
    ("SetActionMap", None),
    ("GetImageInfo", None),
];

// Device data: kind, acquired, buffer size.
const D_KIND: u32 = 0;
const D_ACQUIRED: u32 = 4;
const D_BUFSIZE: u32 = 8;

fn ret(m: &mut Machine, v: u32, args: u32) -> Result<HostRet, ExecError> {
    m.set_eax(v);
    Ok(HostRet::RetN(4 * args))
}

fn ok1(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, DI_OK, 1)
}
fn ok2(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, DI_OK, 2)
}
fn ok3(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, DI_OK, 3)
}

/// `HRESULT DirectInput8Create(HINSTANCE, DWORD version, REFIID, LPVOID* out, LPUNKNOWN)`
fn direct_input8_create(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(3)?;
    let obj = com::new_object(m, "IDirectInput8", DINPUT, 0)?;
    m.mem_mut().write_u32(out, obj)?;
    ret(m, DI_OK, 5)
}

/// `HRESULT CreateDevice(this, REFGUID, LPDIRECTINPUTDEVICE8* out, LPUNKNOWN)`
fn create_device(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (g, out) = (m.arg(1)?, m.arg(2)?);
    let d1 = m.mem().read_u32(g)?;
    let mut tail = [0u8; 12];
    m.mem().read_bytes(g + 4, &mut tail)?;
    let kind = match d1 {
        GUID_SYS_KEYBOARD if tail == GUID_TAIL => KEYBOARD,
        GUID_SYS_MOUSE if tail == GUID_TAIL => MOUSE,
        _ => return ret(m, DIERR_DEVICENOTREG, 4),
    };
    let dev = com::new_object(m, "IDirectInputDevice8", DEVICE, 12)?;
    m.mem_mut()
        .write_u32(com::object_data(dev) + D_KIND, kind)?;
    m.mem_mut().write_u32(out, dev)?;
    ret(m, DI_OK, 4)
}

/// `HRESULT EnumDevices(this, DWORD type, LPDIENUMDEVICESCALLBACK, LPVOID, DWORD)`: the system
/// devices need no enumeration; reports none.
fn enum_devices(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, DI_OK, 5)
}

fn dev_field(m: &Machine, this: u32, off: u32) -> Result<u32, ExecError> {
    Ok(m.mem().read_u32(com::object_data(this) + off)?)
}

/// `HRESULT SetProperty(this, REFGUID prop, LPCDIPROPHEADER)`: records `DIPROP_BUFFERSIZE`.
fn set_property(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, prop, hdr) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    if prop == DIPROP_BUFFERSIZE {
        // DIPROPDWORD: header (16 bytes), then dwData.
        let size = m.mem().read_u32(hdr + 16)?;
        m.mem_mut()
            .write_u32(com::object_data(this) + D_BUFSIZE, size)?;
    }
    ret(m, DI_OK, 3)
}

fn set_acquired(m: &mut Machine, on: bool) -> Result<HostRet, ExecError> {
    let this = m.arg(0)?;
    m.mem_mut()
        .write_u32(com::object_data(this) + D_ACQUIRED, u32::from(on))?;
    if on {
        // Start from the current state: no stale movement.
        let input = &mut state_mut(m).window.input;
        input.mouse_dx = 0;
        input.mouse_dy = 0;
        input.wheel = 0;
        input.mouse_events.clear();
    }
    ret(m, DI_OK, 1)
}

/// `HRESULT Acquire(this)`
fn acquire(m: &mut Machine) -> Result<HostRet, ExecError> {
    set_acquired(m, true)
}

fn unacquire(m: &mut Machine) -> Result<HostRet, ExecError> {
    set_acquired(m, false)
}

/// `HRESULT GetDeviceState(this, DWORD size, LPVOID data)`: 256 key bytes, or
/// `DIMOUSESTATE`/`DIMOUSESTATE2` with movement since the last call.
fn get_device_state(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, size, data) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    if dev_field(m, this, D_ACQUIRED)? == 0 {
        return ret(m, DIERR_NOTACQUIRED, 3);
    }
    crate::window::pump_input(m);
    let bytes = if dev_field(m, this, D_KIND)? == KEYBOARD {
        if size != 256 {
            return ret(m, DIERR_INVALIDPARAM, 3);
        }
        let mut keys = state(m).window.input.keys;
        // The movies end at any key, and their loop never looks at the window's messages
        // (docs/re/movie-loop-1.60.md): the wish to close the window would wait for the end of the
        // last one. No key has the number 0, so nothing else takes this for a press.
        if state(m).window.wants_close() {
            keys[0] = 0x80;
        }
        keys.to_vec()
    } else {
        if size != 16 && size != 20 {
            return ret(m, DIERR_INVALIDPARAM, 3);
        }
        let input = &mut state_mut(m).window.input;
        let mut b = Vec::with_capacity(size as usize);
        b.extend(input.mouse_dx.to_le_bytes());
        b.extend(input.mouse_dy.to_le_bytes());
        b.extend(input.wheel.to_le_bytes());
        for i in 0..(size as usize - 12) {
            b.push(if input.buttons.get(i).copied().unwrap_or(false) {
                0x80
            } else {
                0
            });
        }
        input.mouse_dx = 0;
        input.mouse_dy = 0;
        input.wheel = 0;
        b
    };
    m.mem_mut().write_bytes(data, &bytes)?;
    ret(m, DI_OK, 3)
}

/// `HRESULT GetDeviceData(this, DWORD cbObjectData, LPDIDEVICEOBJECTDATA, LPDWORD inout,
/// DWORD flags)`: buffered keyboard events (scan code, 0x80/0) or mouse events (`DIMOFS_*`
/// offset; relative movement, or 0x80/0 for buttons).
fn get_device_data(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, cb, out, inout, flags) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?, m.arg(4)?);
    if dev_field(m, this, D_ACQUIRED)? == 0 {
        return ret(m, DIERR_NOTACQUIRED, 5);
    }
    crate::window::pump_input(m);
    let want = m.mem().read_u32(inout)?;
    let peek = flags & 1 != 0; // DIGDD_PEEK
    fn take<T: Copy>(q: &mut std::collections::VecDeque<T>, n: usize, keep: bool) -> Vec<T> {
        let n = q.len().min(n);
        if keep {
            q.iter().take(n).copied().collect()
        } else {
            q.drain(..n).collect()
        }
    }
    let keep = peek || out == 0;
    let keyboard = dev_field(m, this, D_KIND)? == KEYBOARD;
    let input = &mut state_mut(m).window.input;
    let (events, overflow): (Vec<(u32, u32)>, bool) = if keyboard {
        let e = take(&mut input.key_events, want as usize, keep)
            .into_iter()
            .map(|(scan, down)| {
                (
                    u32::from(crate::window::dik(scan)),
                    if down { 0x80 } else { 0 },
                )
            })
            .collect();
        (e, input.key_events.len() > 64)
    } else {
        let e = take(&mut input.mouse_events, want as usize, keep);
        (e, input.mouse_events.len() > 256)
    };
    if out != 0 {
        let ticks = crate::kernel32::time::tick_ms(m);
        for (i, &(ofs, data)) in events.iter().enumerate() {
            let at = out + cb * i as u32;
            m.mem_mut().write_bytes(at, &vec![0u8; cb as usize])?;
            m.mem_mut().write_u32(at, ofs)?;
            m.mem_mut().write_u32(at + 4, data)?;
            m.mem_mut().write_u32(at + 8, ticks)?;
            m.mem_mut().write_u32(at + 12, i as u32)?;
        }
    }
    m.mem_mut().write_u32(inout, events.len() as u32)?;
    ret(m, if overflow { DI_BUFFEROVERFLOW } else { DI_OK }, 5)
}
