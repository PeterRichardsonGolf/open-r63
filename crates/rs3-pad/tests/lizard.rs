//! Finding the pad's own input devices (its "lizard mode" keyboard and mouse) in sysfs.

use std::path::{Path, PathBuf};

use rs3_pad::lizard::pad_event_nodes;

/// `<sys>/class/input/<event>/device/device/uevent` holding `HID_ID=<id>`.
fn event(sys: &Path, name: &str, hid_id: Option<&str>) {
    let input = sys.join("class/input").join(name).join("device");
    let hid = input.join("device");
    std::fs::create_dir_all(&hid).unwrap();
    if let Some(id) = hid_id {
        std::fs::write(hid.join("uevent"), format!("DRIVER=hid-steam\nHID_ID={id}\n")).unwrap();
    }
}

#[test]
fn only_a_real_valve_pads_event_nodes_are_found() {
    let d = tempfile::tempdir().unwrap();
    let sys = d.path();
    event(sys, "event15", Some("0005:000028DE:00001303")); // lizard keyboard/mouse
    event(sys, "event16", Some("0005:000028DE:00001303")); // hid-steam gamepad
    event(sys, "event3", Some("0018:000004F3:000031C0")); // a laptop touchpad
    event(sys, "event9", Some("0003:000028DE:000011FF")); // Steam Input's virtual pad
    event(sys, "event2", None); // a non-HID device (power button)
    std::fs::create_dir_all(sys.join("class/input/mouse0")).unwrap(); // not an event node
    assert_eq!(
        pad_event_nodes(sys, Path::new("/dev/input")),
        vec![
            PathBuf::from("/dev/input/event15"),
            PathBuf::from("/dev/input/event16")
        ]
    );
}

#[test]
fn no_sysfs_means_no_nodes() {
    assert!(pad_event_nodes(Path::new("/nonexistent"), Path::new("/dev/input")).is_empty());
}
