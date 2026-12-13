//! A Rainbow AI operator whose controller is in a moving, following or room-clearing state but
//! whose pawn has not gone anywhere: the `rainbow_stuck` event. A play report (2026-11-28) said
//! that team members get stuck more in doors since the ECT patch
//! (`ECTFixAI`) went in. The engine does not say why a pawn is stationary, so once a pawn has been in
//! a moving state for [`STUCK_AFTER`] without leaving a [`RADIUS`] circle the host records what
//! the controller was doing, the nearest door and what the patch had in flight for that member.
//!
//! Which states count as moving: the stock `R6RainbowAI` and ECT movement states, plus any state
//! whose name suggests movement (`state` in the event says what it really was). Holding states
//! (`HoldPosition`, `WaitForTeam`, sniping) are not moving. Rate limited per pawn ([`REPEAT`]) and
//! per call.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// A pawn that stayed within this many units of where it was first seen...
pub const RADIUS: f32 = 50.0;
/// ...for this long, in moving states, is stuck.
pub const STUCK_AFTER: Duration = Duration::from_secs(4);
/// One event per pawn this often while it stays stuck.
pub const REPEAT: Duration = Duration::from_secs(30);
/// Events per call (the scan is once a second).
pub const MAX_PER_CALL: usize = 8;

/// Stock `R6RainbowAI` and ECT states that mean "going somewhere or clearing a room".
const STOCK_MOVING: [&str; 10] = [
    "FollowLeader",
    "TeamMoveTo",
    "RoomEntry",
    "LeadRoomEntry",
    "PerformAction",
    "FindPathToTarget",
    "Patrol",
    "WaitForPaceMember",
    "LockPickDoor",
    "BumpBackUp",
];
/// Substrings of a (mod) state name that suggest movement.
const HINTS: [&str; 8] = ["move", "moving", "follow", "path", "room", "entry", "approach", "clear"];

/// Whether a controller state name is a moving or pathing state.
pub fn is_moving_state(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    STOCK_MOVING.iter().any(|s| s.eq_ignore_ascii_case(name)) || HINTS.iter().any(|h| l.contains(h))
}

struct Anchor {
    pos: [f32; 3],
    since: Instant,
    reported: Option<Instant>,
}

/// Per-pawn positions between scans.
#[derive(Default)]
pub struct StuckTracker {
    anchors: HashMap<u32, Anchor>,
}

impl StuckTracker {
    /// Records the pawn's position and whether its controller is in a moving state. Returns the
    /// seconds it has been moving-but-stationary when that is an event to report now.
    pub fn observe(&mut self, obj: u32, pos: [f32; 3], moving: bool, now: Instant) -> Option<f64> {
        let a = self.anchors.entry(obj).or_insert(Anchor { pos, since: now, reported: None });
        let d = super::rainbow_hit::distance(a.pos, pos);
        if d >= RADIUS || !moving {
            *a = Anchor { pos, since: now, reported: None };
            return None;
        }
        let held = now.saturating_duration_since(a.since);
        if held < STUCK_AFTER || a.reported.is_some_and(|t| now.saturating_duration_since(t) < REPEAT) {
            return None;
        }
        a.reported = Some(now);
        Some(held.as_secs_f64())
    }

    /// Forgets pawns no longer in `live`.
    pub fn retain(&mut self, live: &[u32]) {
        self.anchors.retain(|o, _| live.contains(o));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: [f32; 3] = [100.0, 200.0, 300.0];

    #[test]
    fn moving_states_are_the_stock_ones_and_name_hints() {
        for s in ["FollowLeader", "teammoveto", "RoomEntry", "LeadRoomEntry", "ClearingRoom"] {
            assert!(is_moving_state(s), "{s}");
        }
        for s in ["HoldPosition", "WaitForTeam", "SnipeUntilGoCode", "Dead", "PauseSniping"] {
            assert!(!is_moving_state(s), "{s}");
        }
    }

    #[test]
    fn a_pawn_that_stays_put_in_a_moving_state_for_five_seconds_is_reported_once_then_every_thirty() {
        let mut t = StuckTracker::default();
        let t0 = Instant::now();
        assert_eq!(t.observe(1, P, true, t0), None);
        assert_eq!(t.observe(1, [P[0] + 10.0, P[1], P[2]], true, t0 + Duration::from_secs(3)), None, "not yet");
        let s = t.observe(1, P, true, t0 + Duration::from_secs(6)).expect("stuck");
        assert!((s - 6.0).abs() < 0.01);
        assert_eq!(t.observe(1, P, true, t0 + Duration::from_secs(7)), None, "rate limited");
        assert_eq!(t.observe(1, P, true, t0 + Duration::from_secs(20)), None);
        assert!(t.observe(1, P, true, t0 + Duration::from_secs(37)).is_some(), "again after the repeat time");
    }

    #[test]
    fn moving_away_or_leaving_the_moving_state_restarts_the_clock() {
        let mut t = StuckTracker::default();
        let t0 = Instant::now();
        t.observe(1, P, true, t0);
        assert_eq!(t.observe(1, [P[0] + 80.0, P[1], P[2]], true, t0 + Duration::from_secs(6)), None, "it moved");
        assert_eq!(t.observe(1, [P[0] + 80.0, P[1], P[2]], false, t0 + Duration::from_secs(8)), None, "attacking: standing is fine");
        assert_eq!(t.observe(1, [P[0] + 80.0, P[1], P[2]], true, t0 + Duration::from_secs(11)), None, "the clock restarted at 8 s");
        assert!(t.observe(1, [P[0] + 80.0, P[1], P[2]], true, t0 + Duration::from_secs(14)).is_some());
    }

    #[test]
    fn a_gone_pawn_is_forgotten() {
        let mut t = StuckTracker::default();
        let t0 = Instant::now();
        t.observe(1, P, true, t0);
        t.retain(&[]);
        assert_eq!(t.observe(1, P, true, t0 + Duration::from_secs(9)), None, "a new baseline for a reused address");
    }
}
