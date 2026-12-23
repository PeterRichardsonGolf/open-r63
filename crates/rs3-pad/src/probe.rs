//! The pure parts of the probe (`examples/probe.rs`): whose a mouse or key event is, by what
//! Windows says about it, which step of a run a person is at, and what was seen in each step. What
//! was not measured is called "unknown" there, never 0.

use std::collections::BTreeMap;

use crate::detect::{Kind, classify};

/// Where an event of Windows' raw input came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// The device handle is 0. Events that a program makes (`SendInput`) are like that.
    NoDevice,
    /// Windows does not give the device's path.
    Unknown,
    /// The mouse or the keyboard that a Steam Controller itself is, or Steam's virtual pad.
    Pad(Kind),
    /// Any other device, with its vendor and product id if its path has them.
    Device(Option<(u16, u16)>),
}

impl Origin {
    /// By the event's device handle and that device's path, if it can be read.
    pub fn of(handle: usize, path: Option<&str>) -> Self {
        if handle == 0 {
            return Self::NoDevice;
        }
        let Some(path) = path else {
            return Self::Unknown;
        };
        let ids = ids_in_path(path);
        match ids.and_then(|(v, p)| classify(v, p)) {
            Some(kind) => Self::Pad(kind),
            None => Self::Device(ids),
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::NoDevice => "no device (handle 0)".into(),
            Self::Unknown => "unknown device".into(),
            Self::Pad(Kind::SteamVirtual) => "Steam's virtual pad (28de:11ff)".into(),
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

/// One thing that a mouse or a keyboard did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Move(i32, i32),
    /// The button flags of raw input, or the message of a hook.
    Button(u32),
    Wheel(i16),
    /// The wheel sideways.
    SideWheel(i16),
    Key {
        vk: u32,
        scan: u32,
        down: bool,
    },
}

impl Act {
    /// Everything that is in one raw mouse event: `lLastX`, `lLastY`, `usButtonFlags` and
    /// `usButtonData`. An event with nothing in it is a move by nothing.
    pub fn of_raw_mouse(x: i32, y: i32, flags: u16, data: u16) -> Vec<Self> {
        // RI_MOUSE_WHEEL and RI_MOUSE_HWHEEL.
        const WHEEL: u16 = 0x0400;
        const SIDE: u16 = 0x0800;
        let buttons = flags & !(WHEEL | SIDE);
        let mut all = Vec::new();
        if x != 0 || y != 0 || flags == 0 {
            all.push(Self::Move(x, y));
        }
        if buttons != 0 {
            all.push(Self::Button(buttons.into()));
        }
        if flags & WHEEL != 0 {
            all.push(Self::Wheel(data as i16));
        }
        if flags & SIDE != 0 {
            all.push(Self::SideWheel(data as i16));
        }
        all
    }

    /// Its kind and the rest, for the log.
    pub fn text(self) -> (&'static str, String) {
        match self {
            Self::Move(x, y) => ("move", format!("{x},{y}")),
            Self::Button(b) => ("button", format!("{b:#x}")),
            Self::Wheel(d) => ("wheel", d.to_string()),
            Self::SideWheel(d) => ("side wheel", d.to_string()),
            Self::Key { vk, scan, down } => {
                let way = if down { "down" } else { "up" };
                ("key", format!("{vk:#04x} scan {scan:#04x} {way}"))
            }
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

const fn step(secs: f32, open: bool, say: &'static str) -> Step {
    Step { secs, say, open }
}

/// First with the pad only listed, so that what it does to the desktop by itself is seen too.
pub const WITH_PAD: [Step; 12] = [
    step(
        5.0,
        false,
        "Take the Steam Controller in your hands.\nDo not press anything yet.",
    ),
    step(6.0, false, "Move your thumb around on the RIGHT trackpad."),
    step(4.0, false, "Push the D-pad up, down, left, right."),
    step(4.0, true, "Hands still. Do not touch anything."),
    step(6.0, true, "Move your thumb around on the RIGHT trackpad."),
    step(5.0, true, "Move your thumb around on the LEFT trackpad."),
    step(5.0, true, "Turn the LEFT stick in circles."),
    step(5.0, true, "Turn the RIGHT stick in circles."),
    step(
        7.0,
        true,
        "Press the four GRIP buttons on the back, one after the other.",
    ),
    step(5.0, true, "Push the D-pad up, down, left, right."),
    step(6.0, true, "Press A, B, X, Y, one after the other."),
    step(
        6.0,
        true,
        "Pull the left trigger, then the right trigger.\nThen press LB and RB.",
    ),
];

/// The real mouse and keyboard, with the pads open all the time.
pub const WITH_MOUSE: [Step; 8] = [
    step(
        5.0,
        true,
        "Put the Steam Controller down.\nTake the real mouse and keyboard.",
    ),
    step(8.0, true, "Move the MOUSE around."),
    step(6.0, true, "Click the left, then the right mouse button."),
    step(6.0, true, "Turn the mouse wheel up and down."),
    step(8.0, true, "Press W, A, S, D, one after the other."),
    step(6.0, true, "Hold W down until the next text comes."),
    step(6.0, true, "Let go of all keys. Hands still."),
    step(
        10.0,
        true,
        "Move the mouse with one hand and your thumb\non the RIGHT trackpad with the other.",
    ),
];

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

/// How a pad is to the probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadIs {
    /// Listed, and `SDL_OpenGamepad` was not called.
    Closed,
    Open,
    Failed,
    Gone,
}

impl PadIs {
    fn label(self) -> &'static str {
        match self {
            Self::Closed => "closed",
            Self::Open => "open",
            Self::Failed => "failed to open",
            Self::Gone => "gone",
        }
    }
}

/// What the line of a step says about the pads. `wanted`: the step has them open.
pub fn pad_note(wanted: bool, pads: &[PadIs]) -> &'static str {
    if !wanted {
        "pad closed"
    } else if pads.contains(&PadIs::Open) {
        "pad open"
    } else if pads.contains(&PadIs::Failed) {
        "pad NOT open, it failed"
    } else {
        "pad NOT open, none is listed"
    }
}

/// One pad in one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PadSeen {
    pub is: PadIs,
    /// SDL's updates and the gyro reports. `None`: it was not open, so they are not known.
    pub reports: Option<(u32, u32)>,
}

/// Mouse events and keys.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub mouse: u32,
    pub keys: u32,
}

impl Counts {
    pub fn add(&mut self, act: Act) {
        match act {
            Act::Key { .. } => self.keys += 1,
            _ => self.mouse += 1,
        }
    }
}

/// What was seen in one step.
#[derive(Debug, Clone, Default)]
pub struct StepSeen {
    pub reached: bool,
    /// Seconds that the window was in front. Nothing is measured in the others.
    pub front: f32,
    /// By SDL's number of the pad.
    pub pads: BTreeMap<u32, PadSeen>,
    pub raw: Counts,
    /// Raw events that came and could not be read.
    pub unread: u32,
    pub hook: Counts,
    /// Whether the mouse hook and the key hook were there.
    pub hooked: (bool, bool),
    /// How often each kind of event came, by who made it.
    pub who: BTreeMap<String, u32>,
}

impl StepSeen {
    /// Adds what a pad did since the last time.
    pub fn pad(&mut self, id: u32, is: PadIs, reports: Option<(u32, u32)>) {
        let pad = self.pads.entry(id).or_insert(PadSeen { is, reports: None });
        pad.is = is;
        if let Some((updates, gyro)) = reports {
            let old = pad.reports.unwrap_or_default();
            pad.reports = Some((old.0 + updates, old.1 + gyro));
        }
    }

    fn lines(&self) -> Vec<String> {
        if !self.reached {
            return vec!["not reached: unknown".into()];
        }
        let mut lines = vec![format!("reached, {:.1} s in front", self.front)];
        if self.pads.is_empty() {
            lines.push("no pad was listed".into());
        }
        for (id, pad) in &self.pads {
            let reports = match pad.reports {
                Some((updates, gyro)) => format!("{updates} updates, {gyro} gyro reports"),
                None => "updates unknown".into(),
            };
            lines.push(format!("pad {id}: {}, {reports}", pad.is.label()));
        }
        let (raw, hook) = (self.raw, self.hook);
        let number = |n: u32, known: bool| match (n, known) {
            (0, false) => "unknown".to_string(),
            _ => n.to_string(),
        };
        let front = self.front > 0.0;
        lines.push(if front || raw != Counts::default() {
            let all = self.unread == 0;
            let more = match self.unread {
                0 => String::new(),
                n => format!(" ({n} events could not be read)"),
            };
            let (mouse, keys) = (number(raw.mouse, all), number(raw.keys, all));
            format!("raw input: mouse {mouse}, keys {keys}{more}")
        } else {
            "raw input: unknown".into()
        });
        // Windows drops a slow hook without a word, so raw events alone mean that the hook is gone
        // or was never there, not that nothing came.
        let came = raw.mouse + raw.keys + self.unread > 0;
        let none = hook == Counts::default();
        lines.push(
            if none && (came || !front || self.hooked == (false, false)) {
                "hook: unknown".into()
            } else {
                let mouse = number(hook.mouse, self.hooked.0 && raw.mouse + self.unread == 0);
                let keys = number(hook.keys, self.hooked.1 && raw.keys + self.unread == 0);
                format!("hook: mouse {mouse}, keys {keys}")
            },
        );
        lines.extend(self.who.iter().map(|(who, n)| format!("{n} x {who}")));
        lines
    }
}

/// The end of the log: one block for each step.
pub fn summary(steps: &[Step], seen: &[StepSeen]) -> Vec<String> {
    let mut all = Vec::new();
    for (i, (step, seen)) in steps.iter().zip(seen).enumerate() {
        all.push(format!("step {}: {}", i + 1, step.say.replace('\n', " ")));
        all.extend(seen.lines().iter().map(|line| format!("  {line}")));
    }
    all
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
    fn an_event_without_a_device_says_no_more_than_that() {
        assert_eq!(Origin::of(0, None), Origin::NoDevice);
        assert_eq!(Origin::NoDevice.label(), "no device (handle 0)");
        assert_eq!(Origin::of(7, None).label(), "unknown device");
    }

    #[test]
    fn steams_virtual_pad_is_not_called_the_pad_itself() {
        let pad = Origin::of(7, Some(r"\\?\HID#VID_28DE&PID_11FF&IG_00#8&0#{0}"));
        assert_eq!(pad, Origin::Pad(Kind::SteamVirtual));
        assert_eq!(pad.label(), "Steam's virtual pad (28de:11ff)");
    }

    #[test]
    fn the_pads_own_mouse_is_told_from_a_real_one() {
        let pad = Origin::of(7, Some(r"\\?\HID#VID_28DE&PID_1304&MI_03&Col01#8&0#{0}"));
        assert_eq!(pad, Origin::Pad(Kind::Puck));
        assert_eq!(pad.label(), "the Steam Controller itself (Puck receiver)");
        let mouse = Origin::of(7, Some(r"\\?\HID#VID_046D&PID_C08B&MI_00#8&0#{0}"));
        assert_eq!(mouse, Origin::Device(Some((0x046D, 0xC08B))));
        assert_eq!(mouse.label(), "device 046d:c08b");
        let laptop = Origin::of(7, Some(r"\\?\ACPI#PNP0303#4&0&0#{0}"));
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

    #[test]
    fn a_button_and_the_wheel_in_one_event_are_both_kept() {
        let parts = Act::of_raw_mouse(3, 0, 0x0401, 120);
        let all = [Act::Move(3, 0), Act::Button(0x01), Act::Wheel(120)];
        assert_eq!(parts, all);
        assert_eq!(Act::of_raw_mouse(0, 0, 0x0400, 0xFF88), [Act::Wheel(-120)]);
        assert_eq!(Act::of_raw_mouse(0, 0, 0x0800, 120), [Act::SideWheel(120)]);
        assert_eq!(Act::of_raw_mouse(0, 0, 0, 0), [Act::Move(0, 0)]);
    }

    #[test]
    fn a_step_says_how_its_pads_are() {
        assert_eq!(pad_note(false, &[]), "pad closed");
        assert_eq!(pad_note(false, &[PadIs::Closed]), "pad closed");
        assert_eq!(pad_note(true, &[PadIs::Failed, PadIs::Open]), "pad open");
        assert_eq!(pad_note(true, &[PadIs::Failed]), "pad NOT open, it failed");
        assert_eq!(pad_note(true, &[]), "pad NOT open, none is listed");
    }

    const ONE: [Step; 1] = [Step {
        secs: 6.0,
        say: "Move\nit.",
        open: true,
    }];

    /// A step that was measured in full: in front, with both hooks.
    fn measured() -> StepSeen {
        StepSeen {
            reached: true,
            front: 6.0,
            hooked: (true, true),
            ..StepSeen::default()
        }
    }

    fn block(seen: StepSeen) -> Vec<String> {
        summary(&ONE, &[seen])
    }

    #[test]
    fn a_step_in_which_nothing_came_has_zeros() {
        let mut seen = measured();
        seen.pad(1, PadIs::Open, Some((0, 0)));
        assert_eq!(
            block(seen),
            [
                "step 1: Move it.",
                "  reached, 6.0 s in front",
                "  pad 1: open, 0 updates, 0 gyro reports",
                "  raw input: mouse 0, keys 0",
                "  hook: mouse 0, keys 0",
            ]
        );
    }

    #[test]
    fn a_step_that_was_not_reached_has_no_zeros() {
        let lines = block(StepSeen::default());
        assert_eq!(lines, ["step 1: Move it.", "  not reached: unknown"]);
    }

    #[test]
    fn a_step_that_was_never_in_front_has_no_zeros() {
        let lines = block(StepSeen {
            front: 0.0,
            ..measured()
        });
        assert_eq!(lines[1], "  reached, 0.0 s in front");
        assert_eq!(lines[2], "  no pad was listed");
        assert_eq!(lines[3], "  raw input: unknown");
        assert_eq!(lines[4], "  hook: unknown");
    }

    #[test]
    fn a_hook_that_saw_nothing_of_the_raw_events_is_unknown() {
        let raw = Counts { mouse: 5, keys: 0 };
        let lines = block(StepSeen { raw, ..measured() });
        assert_eq!(lines[3], "  raw input: mouse 5, keys 0");
        assert_eq!(lines[4], "  hook: unknown");
        // One of the two only.
        let raw = Counts { mouse: 5, keys: 2 };
        let hook = Counts { mouse: 5, keys: 0 };
        let lines = block(StepSeen {
            raw,
            hook,
            ..measured()
        });
        assert_eq!(lines[4], "  hook: mouse 5, keys unknown");
    }

    #[test]
    fn a_hook_that_was_not_there_is_unknown() {
        let hooked = (true, false);
        let lines = block(StepSeen {
            hooked,
            ..measured()
        });
        assert_eq!(lines[4], "  hook: mouse 0, keys unknown");
    }

    #[test]
    fn raw_events_that_cannot_be_read_are_no_zeros() {
        let lines = block(StepSeen {
            unread: 3,
            ..measured()
        });
        assert_eq!(
            lines[3],
            "  raw input: mouse unknown, keys unknown (3 events could not be read)"
        );
        assert_eq!(lines[4], "  hook: unknown");
    }

    #[test]
    fn the_pads_of_a_step_and_who_made_the_events() {
        let mut seen = measured();
        // Opened within the step, then pulled out.
        seen.pad(1, PadIs::Closed, None);
        seen.pad(1, PadIs::Open, Some((3, 1)));
        seen.pad(1, PadIs::Open, Some((4, 1)));
        seen.pad(1, PadIs::Gone, None);
        seen.pad(2, PadIs::Closed, None);
        seen.pad(3, PadIs::Failed, None);
        seen.who.insert("move: somebody".into(), 7);
        let lines = block(seen);
        assert_eq!(
            lines[2..5],
            [
                "  pad 1: gone, 7 updates, 2 gyro reports",
                "  pad 2: closed, updates unknown",
                "  pad 3: failed to open, updates unknown",
            ]
        );
        assert_eq!(lines[7], "  7 x move: somebody");
    }

    #[test]
    fn the_pad_is_closed_in_the_first_three_steps_only() {
        let open: Vec<bool> = WITH_PAD.iter().map(|s| s.open).collect();
        assert_eq!(open[..3], [false; 3]);
        assert!(open.len() > 3 && open[3..].iter().all(|o| *o));
        assert!(WITH_MOUSE.iter().all(|s| s.open));
    }
}
