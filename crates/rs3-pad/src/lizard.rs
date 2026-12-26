//! The pad's "lizard mode": with no game driving it, a Steam Controller also acts as a
//! keyboard and mouse (d-pad = arrow keys, a trackpad = mouse, the other = scroll wheel).
//! SDL reads the pad through its hidraw node, which nothing tells to leave lizard mode, so
//! every press arrived twice: our mapping and the pad's own keys (d-pad up also sent Up
//! arrow, which Raven Shield binds to "move forward").
//!
//! While the game holds the pad, [`LizardGrab`] grabs every evdev node of that pad
//! (`EVIOCGRAB`): the lizard keyboard and mouse reach neither the desktop nor the game, and
//! opening the kernel's own gamepad node makes `hid-steam` switch lizard mode off as well.
//! Dropping the grab (disconnect, exit) gives the desktop its mouse back.

use std::path::{Path, PathBuf};

use crate::detect::{Kind, classify, parse_hid_id};

/// The evdev nodes (`<dev>/eventN`) whose HID device is a real Valve pad (not Steam Input's
/// virtual one): reads `<sys>/class/input/eventN/device/device/uevent`.
pub fn pad_event_nodes(sys: &Path, dev: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(sys.join("class/input")) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("event"))
        .filter(|e| {
            let Ok(text) = std::fs::read_to_string(e.path().join("device/device/uevent")) else {
                return false;
            };
            text.lines()
                .find_map(|l| l.strip_prefix("HID_ID="))
                .and_then(parse_hid_id)
                .and_then(|(_, v, p)| classify(v, p))
                .is_some_and(|k| k != Kind::SteamVirtual)
        })
        .map(|e| dev.join(e.file_name()))
        .collect();
    found.sort();
    found
}

/// Exclusive grabs on the pad's evdev nodes, released when dropped.
#[derive(Debug, Default)]
pub struct LizardGrab {
    files: Vec<std::fs::File>,
}

#[cfg(target_os = "linux")]
mod sys {
    use std::os::raw::{c_int, c_ulong};
    unsafe extern "C" {
        pub fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    }
    /// `_IOW('E', 0x90, int)`
    pub const EVIOCGRAB: c_ulong = 0x4004_4590;
    /// `_IOR('E', 0x01, int)`. A node whose device is gone answers no call any more.
    pub const EVIOCGVERSION: c_ulong = 0x8004_4501;
    /// `_IOR('E', 0x18, [u8; KEYS])`
    pub const EVIOCGKEY: c_ulong = 0x8060_4518;
    pub const KEYS: usize = 0x60;
}

impl LizardGrab {
    /// Grabs every node [`pad_event_nodes`] finds on this system. Nodes that can't be opened
    /// or grabbed are skipped (the pad still works, with lizard input leaking through).
    pub fn grab() -> Self {
        let mut g = Self::default();
        g.grab_more();
        g
    }

    /// Grabs the nodes that are not held yet, and lets go of those whose pad is gone. What is held
    /// stays held all the time.
    pub fn grab_more(&mut self) {
        self.drop_dead();
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            for node in pad_event_nodes(Path::new("/sys"), Path::new("/dev/input")) {
                let Ok(f) = std::fs::OpenOptions::new().read(true).open(&node) else {
                    continue;
                };
                // A node that is held already answers EBUSY.
                // SAFETY: `f` is an open evdev node; EVIOCGRAB takes an int by value.
                let r =
                    unsafe { sys::ioctl(f.as_raw_fd(), sys::EVIOCGRAB, 1 as std::os::raw::c_int) };
                if r == 0 {
                    self.files.push(f);
                }
            }
        }
    }

    /// Lets go of the nodes whose pad is gone.
    pub fn drop_dead(&mut self) {
        #[cfg(target_os = "linux")]
        self.files.retain(|f| {
            use std::os::fd::AsRawFd;
            let mut version: std::os::raw::c_int = 0;
            // SAFETY: `f` is an open file; EVIOCGVERSION writes an int to `version`.
            unsafe { sys::ioctl(f.as_raw_fd(), sys::EVIOCGVERSION, &raw mut version) == 0 }
        });
    }

    /// Nodes held.
    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

/// Whether a key or a mouse button of a pad's lizard keyboard and mouse is down.
pub(crate) fn lizard_key_down() -> bool {
    #[cfg(target_os = "linux")]
    for node in pad_event_nodes(Path::new("/sys"), Path::new("/dev/input")) {
        use std::os::fd::AsRawFd;
        let Ok(f) = std::fs::OpenOptions::new().read(true).open(&node) else {
            continue;
        };
        let mut keys = [0u8; sys::KEYS];
        // SAFETY: `f` is an open evdev node; this EVIOCGKEY writes at most `KEYS` bytes.
        let r = unsafe { sys::ioctl(f.as_raw_fd(), sys::EVIOCGKEY, keys.as_mut_ptr()) };
        if r >= 0 && of_a_desktop(&keys) {
            return true;
        }
    }
    false
}

/// Whether one of these key bits is a keyboard's (below 0x100) or a mouse button's (0x110 to
/// 0x117). The pad's own buttons and touches are above and do not count.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn of_a_desktop(keys: &[u8]) -> bool {
    keys[..0x20].iter().any(|b| *b != 0) || keys[0x22] != 0
}

/// Keeps the lizard input of the menus' pads away while pads come and go.
#[derive(Debug, Default)]
pub struct LizardHold {
    grab: LizardGrab,
    /// The Steam Controllers that are connected.
    pads: Vec<u32>,
    /// When the next look for their nodes is due, and when the last one is.
    next: f64,
    until: f64,
    /// How often it looked.
    pub looks: u32,
}

/// The nodes of a pad that was just plugged in come one after the other, and the system lets us
/// open each a little later still: we look this long, this often.
pub const LOOK_FOR: f64 = 2.0;
pub const LOOK_EVERY: f64 = 0.25;
/// The same while a key is down.
const WAIT: f64 = 0.05;

impl LizardHold {
    /// Takes the numbers of the Steam Controllers that are to be held at `now` seconds; with none
    /// it lets go of everything. Returns whether it looked for their nodes now.
    pub fn keep(&mut self, now: f64, pads: &[u32]) -> bool {
        self.keep_unless(now, pads, lizard_key_down)
    }

    /// Nodes held.
    pub fn held(&self) -> usize {
        self.grab.len()
    }

    /// Takes nothing while a key is down: whoever saw the press (the desktop, when the click of a
    /// trackpad brought the window to the front) must see the release too, or it stays pressed.
    pub(crate) fn keep_unless(
        &mut self,
        now: f64,
        pads: &[u32],
        key_down: impl FnOnce() -> bool,
    ) -> bool {
        if pads.is_empty() {
            *self = Self {
                looks: self.looks,
                ..Self::default()
            };
            return false;
        }
        if self.pads != pads {
            // One came, or one went.
            self.pads = pads.to_vec();
            self.grab.drop_dead();
            self.next = now;
            self.until = now + LOOK_FOR;
        }
        if now < self.next || self.next > self.until {
            return false;
        }
        if key_down() {
            self.next = now + WAIT;
            self.until = now + LOOK_FOR;
            return false;
        }
        self.next = now + LOOK_EVERY;
        self.looks += 1;
        self.grab.grab_more();
        true
    }
}

impl Drop for LizardGrab {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        for f in &self.files {
            use std::os::fd::AsRawFd;
            // SAFETY: as in `grab`; closing would release it too, this just says so.
            unsafe { sys::ioctl(f.as_raw_fd(), sys::EVIOCGRAB, 0 as std::os::raw::c_int) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Looks every 10 ms from `from` to `to`, and returns how often it tried to grab.
    fn over(h: &mut LizardHold, from: f64, to: f64, pads: &[u32]) -> u32 {
        let before = h.looks;
        for i in 0..((to - from) * 100.0) as u32 {
            h.keep(from + f64::from(i) / 100.0, pads);
        }
        h.looks - before
    }

    #[test]
    fn every_steam_controller_that_comes_is_held() {
        let mut h = LizardHold::default();
        assert_eq!(over(&mut h, 0.0, 1.0, &[]), 0);
        h.keep(1.0, &[4]);
        assert_eq!(h.looks, 1, "at once");
        assert!(over(&mut h, 1.01, 3.5, &[4]) >= 7, "its nodes come later");
        assert_eq!(over(&mut h, 3.5, 60.0, &[4]), 0, "not for ever");
        // A second one.
        assert!(over(&mut h, 60.0, 63.0, &[4, 5]) >= 8);
        assert_eq!(over(&mut h, 63.0, 70.0, &[4, 5]), 0);
        // One goes, and comes back under another number.
        over(&mut h, 70.0, 74.0, &[5]);
        assert_eq!(over(&mut h, 74.0, 75.0, &[5]), 0);
        assert!(over(&mut h, 75.0, 78.0, &[5, 6]) >= 8);
        assert_eq!(over(&mut h, 78.0, 80.0, &[]), 0);
        assert!(over(&mut h, 80.0, 83.0, &[6]) >= 8);
    }

    /// A file that is no input device answers as one whose pad is gone does: with an error.
    #[cfg(target_os = "linux")]
    fn dead() -> std::fs::File {
        std::fs::File::open("/dev/null").unwrap()
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_pad_that_goes_leaves_nothing_behind() {
        let mut h = LizardHold::default();
        over(&mut h, 0.0, 3.0, &[4, 5]);
        h.grab.files.push(dead());
        // Even with a key down, when nothing new is taken.
        h.keep_unless(3.0, &[5], || true);
        assert!(h.grab.is_empty());
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn without_a_pad_to_hold_all_is_let_go() {
        let mut h = LizardHold::default();
        h.keep(0.0, &[4]);
        h.grab.files.push(dead());
        assert!(!h.keep(0.5, &[]));
        assert!(h.grab.is_empty());
        assert_eq!(over(&mut h, 0.5, 5.0, &[]), 0, "and not taken back");
        assert!(h.keep(5.0, &[4]), "at once");
    }

    #[test]
    fn it_waits_for_a_key_that_is_down() {
        let mut h = LizardHold::default();
        for i in 0..500 {
            assert!(!h.keep_unless(f64::from(i) / 100.0, &[4], || true));
        }
        assert_eq!(h.looks, 0);
        assert!((0..7).any(|i| h.keep_unless(5.0 + f64::from(i) / 100.0, &[4], || false)));
        assert!(over(&mut h, 5.1, 8.0, &[4]) >= 7, "and then as ever");
    }

    #[test]
    fn only_keys_of_a_desktop_count() {
        let with = |code: usize| {
            let mut keys = [0u8; 0x60];
            keys[code / 8] = 1 << (code % 8);
            of_a_desktop(&keys)
        };
        // Enter and the left mouse button; A and a touched trackpad.
        assert!(with(28) && with(0x110));
        assert!(!with(0x130) && !with(0x121) && !with(0x13D));
    }
}
