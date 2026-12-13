//! The input-script format.

use rs3_launch::Script;
use win_api::window::HostEvent;

#[test]
fn script_lines_become_events_and_shots() {
    let s = Script::parse(
        "# comment\n\
         10 move 100 200\n\
         20 click 550 323   # OPTIONS\n\
         30 key 0x1B down\n\
         31 key 27 up\n\
         40 shot main_menu\n\
         50 quit\n",
    )
    .unwrap();
    assert_eq!(
        s.events,
        vec![
            (10, HostEvent::MouseMove { x: 100, y: 200 }),
            (20, HostEvent::MouseMove { x: 550, y: 323 }),
            (
                22,
                HostEvent::MouseButton {
                    button: 0,
                    down: true
                }
            ),
            (
                24,
                HostEvent::MouseButton {
                    button: 0,
                    down: false
                }
            ),
            (
                30,
                HostEvent::Key {
                    vk: 0x1B,
                    scan: 0x01,
                    down: true
                }
            ),
            (
                31,
                HostEvent::Key {
                    vk: 0x1B,
                    scan: 0x01,
                    down: false
                }
            ),
            (50, HostEvent::Close),
        ]
    );
    assert_eq!(s.shots, vec![(40, "main_menu".to_owned())]);
    assert_eq!(s.last_frame(), 50);
}

#[test]
fn bad_lines_name_their_line_number() {
    let e = Script::parse("10 move 1 2\n20 jump 3\n").unwrap_err();
    assert!(e.contains("line 2"), "{e}");
    assert!(Script::parse("x click 1 2").is_err());
}

#[test]
fn cursor_targets_convert_to_host_movement() {
    let s = Script::parse("10 move 190 232\n20 click 550 323\n").unwrap();
    // The menu cursor starts at the centre and moves half a pixel per host pixel.
    let host = s.host_events((320, 240), 0.5);
    assert_eq!(host[0], (10, HostEvent::MouseMove { x: 60, y: 224 }));
    assert_eq!(host[1], (20, HostEvent::MouseMove { x: 780, y: 406 }));
    assert_eq!(
        host[2],
        (
            22,
            HostEvent::MouseButton {
                button: 0,
                down: true
            }
        )
    );
}

#[test]
fn a_bigger_host_window_aims_the_same() {
    use rs3_launch::{Backend, PlayConfig};
    let s = Script::parse("10 move 190 232\n20 click 550 323\n").unwrap();
    let events = |w, h| {
        let mut c = PlayConfig::new("game", "overlay");
        c.backend = Backend::Headless(w, h);
        c.add_script(&s);
        c.events
    };
    assert_eq!(events(1920, 1080), events(640, 480));
    assert_eq!(events(1920, 1080)[0], (10, HostEvent::MouseMove { x: 60, y: 224 }));
}

#[test]
fn raw_lines_round_trip() {
    use rs3_launch::script::format_event;
    let evs = [
        HostEvent::MouseMove { x: 900, y: -4 },
        HostEvent::MouseDelta { dx: -3, dy: 7 },
        HostEvent::MouseButton {
            button: 1,
            down: true,
        },
        HostEvent::MouseButton {
            button: 1,
            down: false,
        },
        HostEvent::Wheel(-240),
        HostEvent::Char('é'),
        HostEvent::Focus(false),
        HostEvent::Key {
            vk: 0x70,
            scan: 0x3B,
            down: true,
        },
        HostEvent::Close,
    ];
    let mut text = String::from("# window 1280x960\n");
    for (i, e) in evs.iter().enumerate() {
        text.push_str(&format_event(i as u64 * 3, e).expect("recordable"));
        text.push('\n');
    }
    let s = Script::parse(&text).unwrap();
    assert_eq!(s.window, Some((1280, 960)));
    let want: Vec<(u64, HostEvent)> = evs
        .iter()
        .enumerate()
        .map(|(i, e)| (i as u64 * 3, *e))
        .collect();
    assert_eq!(s.raw, want);
    assert!(s.events.is_empty(), "raw lines are never gain-scaled");
    assert_eq!(format_event(0, &HostEvent::Resize { w: 1, h: 1 }), None);
    assert_eq!(format_event(0, &HostEvent::Minimized(true)), None);
}

#[test]
fn console_line_types_the_command() {
    let s = Script::parse("100 console god\n").unwrap();
    let key = |vk, scan, down| HostEvent::Key { vk, scan, down };
    let tilde = |down| key(0xC0, 0x29, down);
    let shift = |down| key(0x10, 0x2A, down);
    let enter = |down| key(0x0D, 0x1C, down);
    // 1.60 Console: the press that opens it sets bIgnoreKeys, which drops typed characters until
    // the next key press; Shift is that press. Enter runs the line and leaves the console open.
    assert_eq!(
        s.events,
        vec![
            (100, tilde(true)),
            (101, tilde(false)),
            (102, shift(true)),
            (103, shift(false)),
            (104, HostEvent::Char('g')),
            (105, HostEvent::Char('o')),
            (106, HostEvent::Char('d')),
            (107, enter(true)),
            (108, enter(false)),
            (109, tilde(true)),
            (110, tilde(false)),
        ]
    );
    assert_eq!(s.last_frame(), 110);
}

#[test]
fn console_line_keeps_spaces_and_drops_comments() {
    let s = Script::parse("7 console  CallTerro 2   # the second group\n").unwrap();
    let typed: String = s
        .events
        .iter()
        .filter_map(|(_, e)| match e {
            HostEvent::Char(c) => Some(*c),
            _ => None,
        })
        .collect();
    assert_eq!(typed, "CallTerro 2");
    assert!(Script::parse("7 console\n").unwrap_err().contains("line 1"));
    assert!(Script::parse("7 console   # nothing\n").is_err());
}

#[test]
fn missions_chain_with_leaves_in_between() {
    use rs3_launch::mapstart::Chain;
    let s = Script::parse(
        "0 map Embassy plan a.pln\n\
         3000 leave\n\
         3600 map Penthouse game hunt\n\
         7000 leave 5\n\
         7600 map Embassy\n\
         9000 quit\n",
    )
    .unwrap();
    // The first map keeps its own field (the config's `map_start`); the rest chain after it.
    assert_eq!(s.map.as_ref().map(|m| m.map.as_str()), Some("Embassy"));
    let kinds: Vec<String> = s
        .chain
        .iter()
        .map(|c| match c {
            Chain::Leave { frame, to } => format!("leave {frame} {to}"),
            Chain::Map(m) => format!("map {} {}", m.frame, m.map),
        })
        .collect();
    assert_eq!(kinds, ["leave 3000 5", "map 3600 Penthouse", "leave 7000 5", "map 7600 Embassy"]);
    assert_eq!(s.last_frame(), 9000);
    assert!(Script::parse("0 leave 99\n").is_err(), "a leave goes to a step the console knows");
}
