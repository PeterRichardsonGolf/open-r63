//! SDL's virtual joysticks, for tests: a pad that nobody has to hold. SDL has to run.

use std::sync::atomic::{AtomicBool, Ordering};

use sdl3_sys::joystick as joy;

/// Ids of a virtual pad: vendor and product.
pub type Ids = (u16, u16);
/// No product that is sold, so that a real pad on the test machine can be told apart.
pub const XBOX: Ids = (0x045E, 0xFFFE);
pub const XBOX_2: Ids = (0x045E, 0xFFFD);
pub const STEAM: Ids = (0x28DE, 0x1302);
/// Type and ids of a pad that nobody takes for an Xbox pad.
pub const SONY: Ids = (0x054C, 0x0CE6);
pub const COPY: Ids = (0x28DE, 0x11FF);

/// Hides the pads that are plugged into the test machine. Call it before SDL starts.
pub fn hide_real_pads() {
    let ours: Vec<String> = [XBOX, XBOX_2, STEAM, SONY, COPY]
        .iter()
        .map(|(v, p)| format!("{v:#06x}/{p:#06x}"))
        .collect();
    sdl3::hint::set("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", &ours.join(","));
}

/// Whether the gyro of a [`VirtualPad::with_gyro`] is switched on.
static GYRO: AtomicBool = AtomicBool::new(false);

pub fn gyro_is_on() -> bool {
    GYRO.load(Ordering::Relaxed)
}

unsafe extern "C" fn switch_gyro(_: *mut std::ffi::c_void, on: bool) -> bool {
    GYRO.store(on, Ordering::Relaxed);
    true
}

/// A plugged-in pad. Dropping it does not unplug it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VirtualPad(joy::SDL_JoystickID);

impl VirtualPad {
    pub fn plug(ids: Ids) -> Self {
        Self::attach(ids, &[])
    }

    /// One with a gyro, see [`gyro_is_on`].
    pub fn with_gyro(ids: Ids) -> Self {
        let gyro = joy::SDL_VirtualJoystickSensorDesc {
            r#type: sdl3_sys::sensor::SDL_SENSOR_GYRO,
            rate: 250.0,
        };
        Self::attach(ids, &[gyro])
    }

    fn attach((vendor, product): Ids, sensors: &[joy::SDL_VirtualJoystickSensorDesc]) -> Self {
        let desc = joy::SDL_VirtualJoystickDesc {
            r#type: joy::SDL_JOYSTICK_TYPE_GAMEPAD.0 as u16,
            vendor_id: vendor,
            product_id: product,
            naxes: 6,
            nbuttons: 18,
            name: c"virtual pad".as_ptr(),
            nsensors: sensors.len() as u16,
            sensors: sensors.as_ptr(),
            SetSensorsEnabled: Some(switch_gyro),
            ..Default::default()
        };
        // SAFETY: `desc` outlives the call; SDL copies it.
        let id = unsafe { joy::SDL_AttachVirtualJoystick(&desc) };
        assert_ne!(id.0, 0, "virtual pad attached");
        Self(id)
    }

    pub fn id(self) -> u32 {
        self.0.0
    }

    pub fn unplug(self) {
        // SAFETY: a virtual pad of ours.
        unsafe { joy::SDL_DetachVirtualJoystick(self.0) };
    }

    /// Whether a reader has it open.
    pub fn is_open(self) -> bool {
        // SAFETY: SDL has a handle only for a pad that is open.
        unsafe { !joy::SDL_GetJoystickFromID(self.0).is_null() }
    }

    /// Presses a button or lets it go, by SDL's number.
    pub fn press(self, button: i32, down: bool) {
        // SAFETY: SDL checks the handle, which is live as long as the pad is open.
        unsafe {
            let handle = joy::SDL_GetJoystickFromID(self.0);
            assert!(joy::SDL_SetJoystickVirtualButton(handle, button, down));
            joy::SDL_UpdateJoysticks();
        }
    }

    /// Moves an axis, by SDL's number: 2 and 3 are the right stick, 4 and 5 the triggers.
    pub fn axis(self, axis: i32, to: f32) {
        let raw = if axis < 4 { to } else { to * 2.0 - 1.0 };
        // SAFETY: as in `press`.
        unsafe {
            let handle = joy::SDL_GetJoystickFromID(self.0);
            let raw = (raw * 32767.0) as i16;
            assert!(joy::SDL_SetJoystickVirtualAxis(handle, axis, raw));
            joy::SDL_UpdateJoysticks();
        }
    }
}
