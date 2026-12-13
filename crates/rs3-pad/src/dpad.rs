//! The D-pad's job depends on the game state. Left and
//! right are plain taps (sniper control, skip waypoint), and zoom the map while it is up. Up and
//! down are items. With a door ahead a tap is one notch (up opens, down closes) and held for
//! [`HOLD_SECS`] it is the item: up is night vision. Down held is the map. Away
//! from a door both wait for the release or [`HOLD_SECS`]: a tap is the tap item ([`DpadAct::Press`]:
//! up cycles the team's ROE, down is team hold) and a hold is the item (up night vision, down the
//! map). Up never fires night vision on a tap. With the map up a tap does
//! nothing and a hold is still the item (down closes the map). View + up also opens the map.
//!
//! The door is read when the button goes down (what the player saw as they pressed) and the
//! notch is sent on release, once the press is known to be a tap and not a hold. A door that
//! goes away before the release still gets its notch: the player tapped at a door, so a tap that
//! began at a door is never the ROE item.
//!
//! Left and right are timed the same way: a tap, sent on release, is the button's own binding
//! (sniper control, skip waypoint); held for [`HOLD_SECS`] they are the previous and next team
//! ([`DpadAct::TeamSwitch`]). With the map up they are its zoom keys, held while the button is.
//!
//! Pure timing logic: the mapper feeds it edges and ticks, and carries out what it returns.

use crate::layout::Btn;

/// Held this long, up or down is its own binding (night vision, the map) and not a door tap.
pub const HOLD_SECS: f64 = 0.4;

/// What the mapper should do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DpadAct {
    /// Send that button's own binding as a press and release.
    Tap(Btn),
    /// Up or down tapped away from a door, on release: up cycles the ROE, down is team hold.
    Press(Btn),
    /// A hold reached [`HOLD_SECS`]: night vision for up, the map for down, with a haptic tick.
    Hold(Btn),
    /// One door notch, open or close.
    DoorStep { open: bool },
    /// The map's zoom key, held while the D-pad is.
    MapZoom { zoom_in: bool, down: bool },
    /// Left or right held for [`HOLD_SECS`]: the previous (left) or next (right) team, with a haptic tick.
    TeamSwitch { next: bool },
}

#[derive(Debug, Clone, Copy)]
enum Slot {
    /// Up or down is down and not yet a tap or a hold. `door`: a door was ahead at the press.
    /// `item`: away from a door, so a release before the hold is the tap item.
    Pending { since: f64, door: bool, item: bool },
    /// The hold fired: nothing more is sent, on release or otherwise.
    Fired,
    Zoom { zoom_in: bool },
}

#[derive(Debug, Default)]
pub struct DpadCtx {
    slots: [Option<Slot>; 4],
}

fn idx(b: Btn) -> Option<usize> {
    match b {
        Btn::DUp => Some(0),
        Btn::DDown => Some(1),
        Btn::DLeft => Some(2),
        Btn::DRight => Some(3),
        _ => None,
    }
}

const PADS: [Btn; 4] = [Btn::DUp, Btn::DDown, Btn::DLeft, Btn::DRight];

impl DpadCtx {
    /// Forgets every press in flight (a rose took the D-pad). A held map zoom is let go.
    pub fn reset(&mut self) -> Vec<DpadAct> {
        let mut out = Vec::new();
        for s in self.slots.iter_mut().filter_map(|s| s.take()) {
            if let Slot::Zoom { zoom_in } = s {
                out.push(DpadAct::MapZoom { zoom_in, down: false });
            }
        }
        out
    }

    /// A D-pad button went down or up at time `t`. `door`: a workable door is in reach (read on
    /// the press). `map`: the map is up (a door is not worked then).
    pub fn edge(&mut self, btn: Btn, down: bool, t: f64, door: bool, map: bool) -> Vec<DpadAct> {
        let Some(i) = idx(btn) else {
            return Vec::new();
        };
        if down {
            if i < 2 {
                self.slots[i] = Some(Slot::Pending { since: t, door: door && !map, item: !door && !map });
                return Vec::new();
            }
            if map {
                let zoom_in = btn == Btn::DRight;
                self.slots[i] = Some(Slot::Zoom { zoom_in });
                return vec![DpadAct::MapZoom { zoom_in, down: true }];
            }
            self.slots[i] = Some(Slot::Pending { since: t, door: false, item: false });
            return Vec::new();
        }
        match self.slots[i].take() {
            // The release can arrive in the same poll as the hold time: it is still a hold.
            Some(Slot::Pending { since, .. }) if t - since >= HOLD_SECS - 1e-9 => {
                if i >= 2 {
                    vec![DpadAct::TeamSwitch { next: btn == Btn::DRight }]
                } else {
                    vec![DpadAct::Hold(btn)]
                }
            }
            Some(Slot::Pending { .. }) if i >= 2 => vec![DpadAct::Tap(btn)],
            Some(Slot::Pending { item: true, .. }) => vec![DpadAct::Press(btn)],
            Some(Slot::Pending { door: true, .. }) => vec![DpadAct::DoorStep { open: btn == Btn::DUp }],
            Some(Slot::Zoom { zoom_in }) => vec![DpadAct::MapZoom { zoom_in, down: false }],
            _ => Vec::new(),
        }
    }

    /// Time passes: a press that reaches [`HOLD_SECS`] fires its own binding, once.
    pub fn tick(&mut self, now: f64) -> Vec<DpadAct> {
        let mut out = Vec::new();
        for (i, btn) in PADS.into_iter().enumerate() {
            if let Some(Slot::Pending { since, .. }) = self.slots[i]
                && now - since >= HOLD_SECS - 1e-9
            {
                self.slots[i] = Some(Slot::Fired);
                out.push(if i >= 2 { DpadAct::TeamSwitch { next: btn == Btn::DRight } } else { DpadAct::Hold(btn) });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tap_at_a_door_is_one_notch_on_release() {
        let mut d = DpadCtx::default();
        assert!(d.edge(Btn::DUp, true, 0.0, true, false).is_empty());
        assert!(d.tick(0.1).is_empty());
        assert_eq!(d.edge(Btn::DUp, false, 0.2, true, false), vec![DpadAct::DoorStep { open: true }]);
        d.edge(Btn::DDown, true, 1.0, true, false);
        assert_eq!(d.edge(Btn::DDown, false, 1.1, true, false), vec![DpadAct::DoorStep { open: false }]);
    }

    #[test]
    fn the_door_is_read_on_the_press() {
        let mut d = DpadCtx::default();
        d.edge(Btn::DUp, true, 0.0, true, false);
        assert_eq!(d.edge(Btn::DUp, false, 0.1, false, false), vec![DpadAct::DoorStep { open: true }]);
        // Away from a door at the press: the tap item (ROE), whatever is ahead at the release.
        d.edge(Btn::DUp, true, 1.0, false, false);
        assert_eq!(d.edge(Btn::DUp, false, 1.1, true, false), vec![DpadAct::Press(Btn::DUp)]);
    }

    #[test]
    fn a_d_pad_up_tap_away_from_a_door_cycles_roe() {
        let mut d = DpadCtx::default();
        assert!(d.edge(Btn::DUp, true, 0.0, false, false).is_empty(), "waits to tell tap from hold");
        assert!(d.tick(0.1).is_empty());
        assert_eq!(d.edge(Btn::DUp, false, 0.2, false, false), vec![DpadAct::Press(Btn::DUp)], "the tap item: ROE");
    }

    #[test]
    fn a_d_pad_up_hold_away_from_a_door_is_night_vision_once() {
        let mut d = DpadCtx::default();
        d.edge(Btn::DUp, true, 0.0, false, false);
        assert!(d.tick(HOLD_SECS - 0.02).is_empty());
        assert_eq!(d.tick(HOLD_SECS), vec![DpadAct::Hold(Btn::DUp)]);
        assert!(d.tick(HOLD_SECS + 1.0).is_empty(), "once");
        assert!(d.edge(Btn::DUp, false, 2.0, false, false).is_empty(), "nothing on release");
    }

    #[test]
    fn a_d_pad_up_tap_at_a_door_is_a_notch_never_roe() {
        let mut d = DpadCtx::default();
        d.edge(Btn::DUp, true, 0.0, true, false);
        assert_eq!(d.edge(Btn::DUp, false, 0.2, true, false), vec![DpadAct::DoorStep { open: true }]);
        // The door went away before the release: still the notch the player tapped, never ROE.
        d.edge(Btn::DUp, true, 1.0, true, false);
        assert_eq!(d.edge(Btn::DUp, false, 1.2, false, false), vec![DpadAct::DoorStep { open: true }]);
    }

    #[test]
    fn away_from_a_door_a_down_tap_is_team_hold_on_release() {
        let mut d = DpadCtx::default();
        assert!(d.edge(Btn::DDown, true, 0.0, false, false).is_empty(), "waits to tell tap from hold");
        assert!(d.tick(0.1).is_empty());
        assert_eq!(d.edge(Btn::DDown, false, 0.2, false, false), vec![DpadAct::Press(Btn::DDown)]);
    }

    #[test]
    fn away_from_a_door_a_down_hold_is_the_map_once_and_nothing_on_release() {
        let mut d = DpadCtx::default();
        d.edge(Btn::DDown, true, 0.0, false, false);
        assert!(d.tick(HOLD_SECS - 0.02).is_empty());
        assert_eq!(d.tick(HOLD_SECS), vec![DpadAct::Hold(Btn::DDown)]);
        assert!(d.tick(HOLD_SECS + 1.0).is_empty(), "once");
        assert!(d.edge(Btn::DDown, false, 2.0, false, false).is_empty());
    }

    #[test]
    fn left_and_right_tap_on_release_and_hold_for_the_team_switch() {
        let mut d = DpadCtx::default();
        for (b, next) in [(Btn::DLeft, false), (Btn::DRight, true)] {
            assert!(d.edge(b, true, 0.0, false, false).is_empty(), "waits to tell tap from hold: {b:?}");
            assert!(d.tick(0.1).is_empty());
            assert_eq!(d.edge(b, false, 0.2, false, false), vec![DpadAct::Tap(b)], "the tap on release: {b:?}");
            d.edge(b, true, 1.0, false, false);
            assert!(d.tick(1.0 + HOLD_SECS - 0.02).is_empty());
            assert_eq!(d.tick(1.0 + HOLD_SECS), vec![DpadAct::TeamSwitch { next }], "{b:?}");
            assert!(d.tick(2.0).is_empty(), "once");
            assert!(d.edge(b, false, 2.5, false, false).is_empty(), "nothing on release: {b:?}");
        }
    }

    #[test]
    fn a_tap_on_the_map_does_nothing() {
        let mut d = DpadCtx::default();
        for b in [Btn::DUp, Btn::DDown] {
            assert!(d.edge(b, true, 1.0, false, true).is_empty());
            assert!(d.edge(b, false, 1.1, false, true).is_empty(), "{b:?}");
            // A door on the map is not worked either.
            assert!(d.edge(b, true, 1.0, true, true).is_empty());
            assert!(d.edge(b, false, 1.1, true, true).is_empty(), "{b:?}");
        }
    }

    #[test]
    fn a_hold_fires_its_own_binding_once_at_the_hold_time() {
        for (door, map) in [(true, false), (false, true)] {
            let mut d = DpadCtx::default();
            d.edge(Btn::DDown, true, 0.0, door, map);
            assert!(d.tick(HOLD_SECS - 0.02).is_empty());
            assert_eq!(d.tick(HOLD_SECS), vec![DpadAct::Hold(Btn::DDown)]);
            assert!(d.tick(HOLD_SECS + 1.0).is_empty(), "once");
            assert!(d.edge(Btn::DDown, false, 2.0, door, map).is_empty(), "nothing on release");
        }
    }

    #[test]
    fn a_release_in_the_poll_of_the_hold_time_is_a_hold() {
        let mut d = DpadCtx::default();
        d.edge(Btn::DUp, true, 0.0, true, false);
        assert_eq!(d.edge(Btn::DUp, false, HOLD_SECS + 0.01, true, false), vec![DpadAct::Hold(Btn::DUp)]);
    }

    #[test]
    fn left_and_right_tap_on_the_release_at_a_door_too() {
        let mut d = DpadCtx::default();
        for b in [Btn::DLeft, Btn::DRight] {
            assert!(d.edge(b, true, 0.0, true, false).is_empty(), "{b:?}");
            assert_eq!(d.edge(b, false, 0.1, true, false), vec![DpadAct::Tap(b)], "{b:?}");
        }
    }

    #[test]
    fn on_the_map_left_and_right_zoom_while_held() {
        let mut d = DpadCtx::default();
        assert_eq!(
            d.edge(Btn::DRight, true, 0.0, false, true),
            vec![DpadAct::MapZoom { zoom_in: true, down: true }]
        );
        assert_eq!(
            d.edge(Btn::DRight, false, 0.5, false, true),
            vec![DpadAct::MapZoom { zoom_in: true, down: false }]
        );
        assert_eq!(
            d.edge(Btn::DLeft, true, 1.0, true, true),
            vec![DpadAct::MapZoom { zoom_in: false, down: true }]
        );
        d.edge(Btn::DLeft, false, 1.1, true, true);
    }

    #[test]
    fn a_reset_forgets_presses_and_lets_go_of_a_zoom() {
        let mut d = DpadCtx::default();
        d.edge(Btn::DUp, true, 0.0, true, false);
        d.edge(Btn::DRight, true, 0.0, false, true);
        assert_eq!(d.reset(), vec![DpadAct::MapZoom { zoom_in: true, down: false }]);
        assert!(d.tick(1.0).is_empty());
        assert!(d.edge(Btn::DUp, false, 1.1, true, false).is_empty());
    }
}
