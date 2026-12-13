//! A rose's pick flick against the game's input order.
//!
//! The game reads the mouse queue before the key queue within one tick, so a flick sent in the
//! same frame as the rose's key down arrives before the rose is open: the pick is lost (a headless
//! run of the Steam Controller's go-code rose: key down and a 40 count flick in one frame, the key
//! up 15 frames later, `NoItemSelected choice=-1`; the same flick one frame later: `choice=2`).
//! A finger that lands on the left pad already in a sector, or a stick already held when LB or RB
//! passes the hold time, opens the rose with a pick to make in that very frame.

use rs3_pad::keys::Key;
use rs3_pad::layout::Btn;
use rs3_pad::mapper::{Mapper, MapperCfg, PadState};
use rs3_pad::trackpad::Touch;
use rs3_pad::Out;

fn key_ev(k: Key, down: bool) -> Out {
    let (vk, scan) = k.codes();
    Out::Key { vk, scan, down }
}

/// Our overhaul profile as far as the roses go: the go rose on `=` (the left pad opens
/// it), the team rose on F7, and the rose cancel on F9.
fn mapper() -> Mapper {
    let mut cfg = MapperCfg::default();
    cfg.layout = cfg.layout.with_mods(
        "[Engine.Input]\nEquals=SmartGoRose\nF7=SmartTeamRose\nF9=SmartRoseCancel\nF5=SmartCommand\n",
    );
    assert!(cfg.layout.rose.is_some() && cfg.layout.team_rose.is_some());
    Mapper::new(cfg)
}

/// The left pad touched at `deg` degrees (0 up, clockwise) and radius `r`.
fn pad(deg: f32, r: f32) -> PadState {
    let a = deg.to_radians();
    PadState {
        left_pad: Touch { down: true, x: 0.5 + r / 2.0 * a.sin(), y: 0.5 - r / 2.0 * a.cos() },
        ..PadState::default()
    }
}

const DT: f32 = 1.0 / 60.0;

/// One update per frame; each frame's events, in order.
fn frames(m: &mut Mapper, states: &[PadState]) -> Vec<Vec<Out>> {
    states
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let s = PadState { now: (i + 1) as f64 * f64::from(DT), ..s.clone() };
            m.update(&s, DT)
        })
        .collect()
}

fn has_delta(ev: &[Out]) -> bool {
    ev.iter().any(|e| matches!(e, Out::MouseDelta { .. }))
}

fn delta_sum(ev: &[Vec<Out>]) -> (i32, i32) {
    ev.iter().flatten().fold((0, 0), |(x, y), e| match e {
        Out::MouseDelta { dx, dy } => (x + dx, y + dy),
        _ => (x, y),
    })
}

#[test]
fn a_finger_landing_in_a_sector_opens_the_rose_a_frame_before_it_picks() {
    // Bottom of the pad (180 degrees): the go rose's bottom entry.
    let mut m = mapper();
    let mut states = vec![pad(180.0, 0.8); 6];
    states.extend(vec![PadState::default(); 3]);
    let ev = frames(&mut m, &states);
    let open = ev.iter().position(|f| f.contains(&key_ev(Key::Equals, true))).expect("the rose key goes down");
    assert!(!has_delta(&ev[open]), "no flick in the frame of the key down, the game reads the mouse first: {:?}", ev[open]);
    let flick = ev.iter().position(|f| has_delta(f)).expect("the pick is sent");
    assert!(flick > open && flick <= open + 2, "the flick follows within a frame or two: open {open}, flick {flick}");
    let (dx, dy) = delta_sum(&ev);
    assert!(dx.abs() < 5 && dy > 20, "one flick down, the bottom entry: ({dx}, {dy})");
}

#[test]
fn a_lift_in_the_frame_after_the_landing_still_gets_its_pick_before_the_key_up() {
    // A quick touch: down for two frames, then lifted. The pick must reach the game before the
    // key goes up, or the rose closes with nothing highlighted.
    let mut m = mapper();
    let states = [pad(180.0, 0.8), pad(180.0, 0.8), PadState::default(), PadState::default(), PadState::default()];
    let ev = frames(&mut m, &states);
    let flat: Vec<&Out> = ev.iter().flatten().collect();
    let up = flat.iter().position(|e| **e == key_ev(Key::Equals, false)).expect("the key goes up");
    let flick = flat.iter().position(|e| matches!(e, Out::MouseDelta { .. })).expect("a pick was sent");
    let down = flat.iter().position(|e| **e == key_ev(Key::Equals, true)).expect("the key went down");
    assert!(down < flick && flick < up, "down {down}, flick {flick}, up {up}: {flat:?}");
}

#[test]
fn a_flick_made_later_is_unchanged_one_flick_in_the_frame_it_is_made() {
    // The finger lands in the centre, the rose is open, then it slides to the right: that flick
    // goes out in its own frame, as before.
    let mut m = mapper();
    let mut states = vec![pad(0.0, 0.0); 5];
    states.extend(vec![pad(90.0, 0.8); 3]);
    states.extend(vec![PadState::default(); 2]);
    let ev = frames(&mut m, &states);
    let flick = ev.iter().position(|f| has_delta(f)).expect("the pick is sent");
    assert_eq!(flick, 5, "the frame the finger reached the sector: {ev:?}");
    let (dx, dy) = delta_sum(&ev);
    assert!(dx > 20 && dy.abs() < 5, "right: ({dx}, {dy})");
}

#[test]
fn a_held_stick_at_the_lb_hold_time_opens_the_team_rose_a_frame_before_it_picks() {
    // LB goes down, the right stick is pushed up before the hold time ends: at the hold time the
    // team rose key goes down with the pick already to make.
    let mut m = mapper();
    let mut out = Vec::new();
    let mut t = 0.0;
    let mut open_at = None;
    for i in 0..60 {
        t += f64::from(DT);
        let down = i < 40;
        let s = PadState {
            buttons: if down { Btn::LShoulder.bit() } else { 0 },
            edges: match i {
                0 => vec![(Btn::LShoulder, true, t)],
                40 => vec![(Btn::LShoulder, false, t)],
                _ => vec![],
            },
            ry: if (3..40).contains(&i) { -1.0 } else { 0.0 },
            now: t,
            ..PadState::default()
        };
        let ev = m.update(&s, DT);
        if ev.contains(&key_ev(Key::F7, true)) {
            open_at = Some(i);
            assert!(!has_delta(&ev), "no flick with the team rose key down: {ev:?}");
        }
        out.push(ev);
    }
    let open = open_at.expect("the team rose opened");
    // (Before the rose opens the stick is the look, which moves the mouse too.)
    let flick = out.iter().skip(open).position(|f| has_delta(f)).expect("the pick is sent") + open;
    assert!(flick > open && flick <= open + 2, "open {open}, flick {flick}");
}

/// A submenu entry's key up: the script hides the rose and shows it again on the submenu one tick
/// later, so the rose-open mask reads 0 for exactly one frame (a headless run: `mask 1 -> 0` then
/// `0 -> 1` 30 ms apart). The rose is still open; B must cancel it, not change posture.
#[test]
fn a_one_frame_gap_in_the_rose_mask_after_the_release_does_not_hide_a_kept_open_submenu() {
    let mut m = mapper();
    let mut out: Vec<(usize, Out)> = Vec::new();
    for i in 0..60usize {
        let t = (i + 1) as f64 * f64::from(DT);
        // The finger is down for frames 0..=10 (the lift is frame 11), B pressed at frame 40.
        let touching = i <= 10;
        let mut s = if touching { pad(90.0, 0.8) } else { PadState::default() };
        s.now = t;
        // The mask: rose open from frame 2, hidden for one frame right after the lift, then open.
        s.rose_mask = Some(if (2..=11).contains(&i) || i >= 13 { 1 } else { 0 });
        if i == 40 {
            s.buttons = Btn::East.bit();
            s.edges = vec![(Btn::East, true, t)];
        }
        if i == 41 {
            s.edges = vec![(Btn::East, false, t)];
        }
        out.extend(m.update(&s, DT).into_iter().map(|e| (i, e)));
    }
    let cancel = out.iter().find(|(_, e)| *e == key_ev(Key::F9, true));
    assert!(cancel.is_some_and(|(i, _)| *i >= 40), "B cancels the kept rose: {out:?}");
    assert!(!out.iter().any(|(_, e)| matches!(e, Out::Key { vk, .. } if *vk == Key::X.codes().0)), "B is not posture: {out:?}");
}

/// The finger touches again on the kept submenu: it points and fires there (the key goes down and
/// up again), it is not refused for "a rose is open".
#[test]
fn a_new_touch_takes_over_the_kept_go_rose_submenu_and_picks_in_it() {
    let mut m = mapper();
    let mut out: Vec<(usize, Out)> = Vec::new();
    for i in 0..80usize {
        let t = (i + 1) as f64 * f64::from(DT);
        let mut s = if i <= 10 {
            pad(90.0, 0.8)
        } else if (40..=50).contains(&i) {
            pad(0.0, 0.8)
        } else {
            PadState::default()
        };
        s.now = t;
        s.rose_mask = Some(if (2..=11).contains(&i) || (13..=51).contains(&i) { 1 } else { 0 });
        out.extend(m.update(&s, DT).into_iter().map(|e| (i, e)));
    }
    let downs = out.iter().filter(|(_, e)| *e == key_ev(Key::Equals, true)).count();
    assert_eq!(downs, 2, "the second touch presses the rose key again: {out:?}");
    assert!(out.iter().any(|(i, e)| *i >= 40 && matches!(e, Out::MouseDelta { dy, .. } if *dy < 0)), "and picks up: {out:?}");
    assert!(out.iter().any(|(i, e)| *i >= 50 && *e == key_ev(Key::Equals, false)), "the lift fires: {out:?}");
}
