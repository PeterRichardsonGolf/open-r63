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
}

impl LizardGrab {
    /// Grabs every node [`pad_event_nodes`] finds on this system. Nodes that can't be opened
    /// or grabbed are skipped (the pad still works, with lizard input leaking through).
    pub fn grab() -> Self {
        #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
        let mut g = Self::default();
        #[cfg(target_os = "linux")]
        for node in pad_event_nodes(Path::new("/sys"), Path::new("/dev/input")) {
            use std::os::fd::AsRawFd;
            let Ok(f) = std::fs::OpenOptions::new().read(true).open(&node) else {
                continue;
            };
            // SAFETY: `f` is an open evdev node; EVIOCGRAB takes an int by value.
            let r = unsafe { sys::ioctl(f.as_raw_fd(), sys::EVIOCGRAB, 1 as std::os::raw::c_int) };
            if r == 0 {
                g.files.push(f);
            }
        }
        g
    }

    /// Nodes held.
    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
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
