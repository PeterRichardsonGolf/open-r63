//! Finding a Steam Controller on Linux without SDL: USB ids, and whether its hidraw node can
//! be opened (it cannot without a udev rule, and SDL then falls back to a plain mouse and
//! keyboard).

use std::path::{Path, PathBuf};

pub const VALVE_VENDOR: u16 = 0x28DE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Wired,
    Bluetooth,
    /// The Puck: a wireless receiver.
    Puck,
    /// Steam Input's virtual pad. Steam owns the trackpads and gyro, and this is not the pad.
    SteamVirtual,
    /// Any other pad that SDL knows.
    Gamepad,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Wired => "wired",
            Kind::Bluetooth => "Bluetooth",
            Kind::Puck => "Puck receiver",
            Kind::SteamVirtual => "Steam Input virtual pad",
            Kind::Gamepad => "gamepad",
        }
    }

    /// The pad itself and not Steam's copy: the only kind with grips and two trackpads.
    pub fn is_steam_controller(self) -> bool {
        matches!(self, Kind::Wired | Kind::Bluetooth | Kind::Puck)
    }
}

/// Classifies a USB vendor and product id.
pub fn classify(vendor: u16, product: u16) -> Option<Kind> {
    if vendor != VALVE_VENDOR {
        return None;
    }
    match product {
        0x1302 => Some(Kind::Wired),
        0x1303 => Some(Kind::Bluetooth),
        0x1304 | 0x1305 => Some(Kind::Puck),
        0x11FF => Some(Kind::SteamVirtual),
        _ => None,
    }
}

/// The kind of a pad that SDL lists: what [`classify`] knows, else [`Kind::Gamepad`].
pub fn kind_of(vendor: u16, product: u16) -> Kind {
    classify(vendor, product).unwrap_or(Kind::Gamepad)
}

/// Parses a uevent `HID_ID=BBBB:VVVVVVVV:PPPPPPPP` value into (bus, vendor, product).
pub fn parse_hid_id(v: &str) -> Option<(u16, u16, u16)> {
    let mut it = v.trim().split(':');
    let bus = u32::from_str_radix(it.next()?, 16).ok()?;
    let vendor = u32::from_str_radix(it.next()?, 16).ok()?;
    let product = u32::from_str_radix(it.next()?, 16).ok()?;
    if it.next().is_some() {
        return None;
    }
    Some((
        u16::try_from(bus).ok()?,
        u16::try_from(vendor).ok()?,
        u16::try_from(product).ok()?,
    ))
}

/// A Steam Controller hidraw node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HidrawPad {
    pub node: PathBuf,
    pub kind: Kind,
}

/// Lists Steam Controller hidraw nodes: reads `<sys>/class/hidraw/*/device/uevent` and names
/// the node `<dev>/<hidrawN>`. Both roots are parameters so tests can use a fake tree.
pub fn scan_hidraw(sys: &Path, dev: &Path) -> Vec<HidrawPad> {
    let Ok(rd) = std::fs::read_dir(sys.join("class/hidraw")) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in rd.flatten() {
        let Ok(text) = std::fs::read_to_string(entry.path().join("device/uevent")) else {
            continue;
        };
        let Some(id) = text.lines().find_map(|l| l.strip_prefix("HID_ID=")) else {
            continue;
        };
        let Some((_, vendor, product)) = parse_hid_id(id) else {
            continue;
        };
        if let Some(kind) = classify(vendor, product) {
            found.push(HidrawPad {
                node: dev.join(entry.file_name()),
                kind,
            });
        }
    }
    found.sort_by(|a, b| a.node.cmp(&b.node));
    found
}

/// Whether the node opens read-write, as SDL's HIDAPI driver needs.
pub fn openable(node: &Path) -> bool {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(node)
        .is_ok()
}

/// What the machine offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Presence {
    None,
    /// Only Steam's virtual pad: Steam Input is driving the real one.
    SteamVirtualOnly,
    /// A real pad that this user can open.
    Ready(Kind),
    /// A real pad that this user cannot open (needs the udev rule).
    Blocked(Kind, PathBuf),
}

impl Presence {
    /// Whether opening SDL is worth its cost now. `SdlPad::open` initialises SDL and enumerates
    /// every device, which blocks the calling thread for about 200 ms; with no Steam Controller
    /// on the machine that is pure stall.
    pub fn worth_opening(&self) -> bool {
        !matches!(self, Presence::None | Presence::SteamVirtualOnly)
    }
}

/// Decides from the scan, with `can_open` standing in for [`openable`].
pub fn presence(pads: &[HidrawPad], can_open: impl Fn(&Path) -> bool) -> Presence {
    let mut blocked = None;
    let mut virt = false;
    for p in pads {
        match p.kind {
            Kind::SteamVirtual => virt = true,
            kind if can_open(&p.node) => return Presence::Ready(kind),
            kind => blocked = blocked.or(Some((kind, p.node.clone()))),
        }
    }
    match (blocked, virt) {
        (Some((k, n)), _) => Presence::Blocked(k, n),
        (None, true) => Presence::SteamVirtualOnly,
        (None, false) => Presence::None,
    }
}

/// Scans the real system.
pub fn detect() -> Presence {
    presence(&scan_hidraw(Path::new("/sys"), Path::new("/dev")), openable)
}

/// For a pad that the game does not get, or gets only as Steam's copy.
pub const TAKEOVER_ADVICE: &str = "The game cannot take over the pad itself, so its trackpads and \
     gyro may not work. If Steam is running: open the game's Properties in Steam, go to Controller, \
     and choose \"Disable Steam Input\".";

/// The line to show the player, if there is something to tell them.
pub fn advice(p: &Presence) -> Option<String> {
    match p {
        Presence::None => None,
        Presence::Ready(_) => None,
        Presence::SteamVirtualOnly => Some(
            "Steam Controller: Steam Input is driving the pad (virtual pad only), so the \
             trackpads and gyro are Steam's. Turn Steam Input off for this game to use them."
                .into(),
        ),
        Presence::Blocked(k, n) => Some(format!(
            "Steam Controller ({}) found at {} but this user cannot open it. Install \
             70-rs3-steam-controller.rules (in the release folder, or tools/udev in the \
             source) into /etc/udev/rules.d, run \
             `udevadm control --reload && udevadm trigger`, and replug the pad.",
            k.label(),
            n.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_known_ids() {
        assert_eq!(classify(0x28DE, 0x1302), Some(Kind::Wired));
        assert_eq!(classify(0x28DE, 0x1303), Some(Kind::Bluetooth));
        assert_eq!(classify(0x28DE, 0x1304), Some(Kind::Puck));
        assert_eq!(classify(0x28DE, 0x1305), Some(Kind::Puck));
        assert_eq!(classify(0x28DE, 0x11FF), Some(Kind::SteamVirtual));
        assert_eq!(classify(0x28DE, 0x1142), None, "an older Valve device");
        assert_eq!(classify(0x045E, 0x1302), None, "wrong vendor");
    }

    #[test]
    fn every_other_pad_is_a_gamepad() {
        assert_eq!(kind_of(0x28DE, 0x1304), Kind::Puck);
        assert_eq!(kind_of(0x28DE, 0x11FF), Kind::SteamVirtual);
        for (v, p) in [(0x045E, 0x028E), (0x2DC8, 0x3106), (0x054C, 0x0CE6)] {
            assert_eq!(kind_of(v, p), Kind::Gamepad);
        }
        assert!(Kind::Bluetooth.is_steam_controller());
        assert!(!Kind::Gamepad.is_steam_controller() && !Kind::SteamVirtual.is_steam_controller());
    }

    #[test]
    fn parses_hid_ids() {
        assert_eq!(
            parse_hid_id("0005:000028DE:00001303\n"),
            Some((5, 0x28DE, 0x1303))
        );
        assert_eq!(
            parse_hid_id("0018:000004F3:000031C0"),
            Some((0x18, 0x4F3, 0x31C0))
        );
        assert_eq!(parse_hid_id("garbage"), None);
        assert_eq!(parse_hid_id("1:2"), None);
        assert_eq!(parse_hid_id("1:2:3:4"), None);
        assert_eq!(
            parse_hid_id("0005:00128DE0:00001303"),
            None,
            "id above 16 bits"
        );
    }

    fn fake_sys(entries: &[(&str, &str)]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for (node, id) in entries {
            let p = d.path().join("class/hidraw").join(node).join("device");
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(
                p.join("uevent"),
                format!("DRIVER=hid\nHID_ID={id}\nHID_NAME=x\n"),
            )
            .unwrap();
        }
        d
    }

    #[test]
    fn scan_picks_only_steam_controllers() {
        let sys = fake_sys(&[
            ("hidraw0", "0018:000004F3:000031C0"),
            ("hidraw1", "0005:000028DE:00001303"),
            ("hidraw2", "0003:000028DE:000011FF"),
        ]);
        let pads = scan_hidraw(sys.path(), Path::new("/dev"));
        assert_eq!(
            pads,
            vec![
                HidrawPad {
                    node: "/dev/hidraw1".into(),
                    kind: Kind::Bluetooth
                },
                HidrawPad {
                    node: "/dev/hidraw2".into(),
                    kind: Kind::SteamVirtual
                },
            ]
        );
    }

    #[test]
    fn scan_of_a_missing_tree_is_empty() {
        assert!(scan_hidraw(Path::new("/nonexistent-sys"), Path::new("/dev")).is_empty());
    }

    fn pad(n: &str, kind: Kind) -> HidrawPad {
        HidrawPad {
            node: n.into(),
            kind,
        }
    }

    #[test]
    fn opening_sdl_is_skipped_when_no_real_pad_is_there() {
        assert!(!Presence::None.worth_opening());
        assert!(!Presence::SteamVirtualOnly.worth_opening());
        assert!(Presence::Ready(Kind::Wired).worth_opening());
        assert!(Presence::Blocked(Kind::Wired, PathBuf::from("/dev/hidraw1")).worth_opening());
    }

    #[test]
    fn presence_covers_each_case() {
        let yes = |_: &Path| true;
        let no = |_: &Path| false;
        assert_eq!(presence(&[], yes), Presence::None);
        assert_eq!(
            presence(&[pad("/dev/hidraw1", Kind::Wired)], yes),
            Presence::Ready(Kind::Wired)
        );
        assert_eq!(
            presence(&[pad("/dev/hidraw1", Kind::Wired)], no),
            Presence::Blocked(Kind::Wired, "/dev/hidraw1".into())
        );
        assert_eq!(
            presence(&[pad("/dev/hidraw3", Kind::SteamVirtual)], yes),
            Presence::SteamVirtualOnly
        );
        // A real pad that opens wins over a virtual one.
        assert_eq!(
            presence(
                &[
                    pad("/dev/hidraw1", Kind::SteamVirtual),
                    pad("/dev/hidraw2", Kind::Puck)
                ],
                yes
            ),
            Presence::Ready(Kind::Puck)
        );
        // Blocked beats virtual-only: the player has a real fixable problem.
        assert!(matches!(
            presence(
                &[
                    pad("/dev/hidraw1", Kind::SteamVirtual),
                    pad("/dev/hidraw2", Kind::Puck)
                ],
                no
            ),
            Presence::Blocked(Kind::Puck, _)
        ));
    }

    #[test]
    fn advice_only_when_there_is_something_to_fix() {
        assert_eq!(advice(&Presence::None), None);
        assert_eq!(advice(&Presence::Ready(Kind::Wired)), None);
        assert!(
            advice(&Presence::SteamVirtualOnly)
                .unwrap()
                .contains("Steam Input")
        );
        let a = advice(&Presence::Blocked(Kind::Wired, "/dev/hidraw4".into())).unwrap();
        assert!(a.contains("/dev/hidraw4") && a.contains("udev"));
    }

    #[test]
    fn openable_reflects_the_file() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("node");
        std::fs::write(&f, b"").unwrap();
        assert!(openable(&f));
        assert!(!openable(&d.path().join("missing")));
    }
}
