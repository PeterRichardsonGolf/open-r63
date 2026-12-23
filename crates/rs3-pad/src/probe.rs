//! The pure parts of the probe (`examples/probe.rs`): whose a mouse or key event is, by what
//! Windows says about it, and which step of a run a person is at.

use crate::detect::{Kind, classify};

/// Where an event of Windows' raw input came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// No device at all: a program made it (`SendInput`).
    Program,
    /// The mouse or the keyboard that a Steam Controller itself is, or Steam's virtual pad.
    Pad(Kind),
    /// Any other device, with its vendor and product id if its path has them.
    Device(Option<(u16, u16)>),
}

impl Origin {
    /// By the event's device handle and that device's path.
    pub fn of(handle: usize, path: &str) -> Self {
        if handle == 0 {
            return Self::Program;
        }
        let ids = ids_in_path(path);
        match ids.and_then(|(v, p)| classify(v, p)) {
            Some(kind) => Self::Pad(kind),
            None => Self::Device(ids),
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Program => "a program, no device".into(),
            Self::Pad(kind) => format!("the Steam Controller itself ({})", kind.label()),
            Self::Device(Some((v, p))) => format!("device {v:04x}:{p:04x}"),
            Self::Device(None) => "device without ids".into(),
        }
    }
}

/// The vendor and product id in the path of a Windows HID device. USB paths have
/// `VID_28DE&PID_1304`, Bluetooth ones `VID&0228de_PID&1303` (the id's source comes first).
pub fn ids_in_path(path: &str) -> Option<(u16, u16)> {
    let path = path.to_ascii_uppercase();
    let id = |name: &str| {
        let (_, rest) = path.split_once(name)?;
        let digits = rest.strip_prefix(['_', '&'])?;
        let end = digits.find(|c: char| !c.is_ascii_hexdigit());
        let digits = &digits[..end.unwrap_or(digits.len())];
        u16::from_str_radix(&digits[digits.len().saturating_sub(4)..], 16).ok()
    };
    Some((id("VID")?, id("PID")?))
}

/// What a low-level hook's flags say about who made the event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Injected {
    No,
    Yes,
    /// By a program with fewer rights than ours.
    LowerRights,
}

impl Injected {
    /// From `MSLLHOOKSTRUCT::flags`.
    pub fn of_mouse(flags: u32) -> Self {
        Self::of(flags, 0x01, 0x02)
    }

    /// From `KBDLLHOOKSTRUCT::flags`, whose bits are others than the mouse's.
    pub fn of_key(flags: u32) -> Self {
        Self::of(flags, 0x10, 0x02)
    }

    fn of(flags: u32, injected: u32, lower: u32) -> Self {
        if flags & lower != 0 {
            Self::LowerRights
        } else if flags & injected != 0 {
            Self::Yes
        } else {
            Self::No
        }
    }
}

/// One thing that a person is asked to do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Step {
    pub secs: f32,
    pub say: &'static str,
    /// Whether the probe has the pads open in this step.
    pub open: bool,
}

/// The step at `t` seconds and the seconds that are left of it. `None`: the run is over.
pub fn step_at(steps: &[Step], t: f32) -> Option<(usize, f32)> {
    let mut end = 0.0;
    for (i, step) in steps.iter().enumerate() {
        end += step.secs;
        if t < end {
            return Some((i, end - t));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_of_usb_and_bluetooth_paths() {
        for (path, ids) in [
            (
                r"\\?\HID#VID_28DE&PID_1304&MI_02&Col01#8&0&0&0000#{0}",
                (0x28DE, 0x1304),
            ),
            (
                r"\\?\hid#vid_045e&pid_028e&ig_00#8&0&0&0000#{0}",
                (0x045E, 0x028E),
            ),
            (
                r"\\?\HID#{00001812-0000-1000-8000-00805f9b34fb}_Dev_VID&0228de_PID&1303_REV&0001#9&0#{0}",
                (0x28DE, 0x1303),
            ),
            (
                r"\\?\HID#{00001124-0000-1000-8000-00805f9b34fb}_VID&0002054c_PID&0ce6#8&0#{0}",
                (0x054C, 0x0CE6),
            ),
        ] {
            assert_eq!(ids_in_path(path), Some(ids), "{path}");
        }
        for path in [
            "",
            r"\\?\ACPI#PNP0303#4&0&0#{0}",
            r"\\?\HID#VID_28DE#8",
            r"\\?\HID#VID_&PID_1304",
        ] {
            assert_eq!(ids_in_path(path), None, "{path}");
        }
    }

    #[test]
    fn an_event_without_a_device_was_made_by_a_program() {
        assert_eq!(Origin::of(0, ""), Origin::Program);
        assert_eq!(Origin::Program.label(), "a program, no device");
    }

    #[test]
    fn the_pads_own_mouse_is_told_from_a_real_one() {
        let pad = Origin::of(7, r"\\?\HID#VID_28DE&PID_1304&MI_03&Col01#8&0#{0}");
        assert_eq!(pad, Origin::Pad(Kind::Puck));
        assert_eq!(pad.label(), "the Steam Controller itself (Puck receiver)");
        let mouse = Origin::of(7, r"\\?\HID#VID_046D&PID_C08B&MI_00#8&0#{0}");
        assert_eq!(mouse, Origin::Device(Some((0x046D, 0xC08B))));
        assert_eq!(mouse.label(), "device 046d:c08b");
        let laptop = Origin::of(7, r"\\?\ACPI#PNP0303#4&0&0#{0}");
        assert_eq!(laptop, Origin::Device(None));
        assert_eq!(laptop.label(), "device without ids");
    }

    #[test]
    fn injected_bits_differ_for_mouse_and_keys() {
        assert_eq!(Injected::of_mouse(0), Injected::No);
        assert_eq!(Injected::of_mouse(0x01), Injected::Yes);
        assert_eq!(Injected::of_mouse(0x03), Injected::LowerRights);
        // Of a key, 0x01 is "extended", 0x20 is Alt and 0x80 is "let go".
        assert_eq!(Injected::of_key(0xA1), Injected::No);
        assert_eq!(Injected::of_key(0x90), Injected::Yes);
        assert_eq!(Injected::of_key(0x12), Injected::LowerRights);
    }

    #[test]
    fn steps_follow_each_other_and_end() {
        let step = |secs, say| Step {
            secs,
            say,
            open: true,
        };
        let steps = [step(4.0, "a"), step(2.0, "b")];
        assert_eq!(step_at(&steps, 0.0), Some((0, 4.0)));
        assert_eq!(step_at(&steps, 3.0), Some((0, 1.0)));
        assert_eq!(step_at(&steps, 4.0), Some((1, 2.0)));
        assert_eq!(step_at(&steps, 6.0), None);
        assert_eq!(step_at(&[], 0.0), None);
    }
}
