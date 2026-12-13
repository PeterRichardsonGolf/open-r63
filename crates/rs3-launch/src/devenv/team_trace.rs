//! The `team_trace` event: once a second, one event per Rainbow operator saying where it is, what
//! its controller is doing and who it follows, so a team that jams in a doorway (the "fatal
//! funnel") can be read back afterwards. The `rainbow_stuck` event fires only after 4 s on one
//! spot and only for the pawn that stopped; this one records the whole team's positions over time.
//!
//! Each event carries the fields of `rainbow_stuck` (state, position, destination, move target,
//! nearest door, nearest operator, last bump and by whom, ECT patch counters) plus:
//! - `pace`: the operator it follows (`m_PaceMember`): name, distance, position;
//! - `door_frame`: the door frame the pawn is nearest, and whether it is inside (see [`in_frame`]): the
//!   door's name and the pawn's flat distance to the door's plane (the line through its position
//!   along its width; the width and direction are those of the door's two doorway nodes
//!   `m_DoorActorA`/`B`, which sit 64 uu off the door on one side, 128 uu apart).
//!
//! Off by default (the cost is one flag test per scan). `RS3_TEAM_TRACE=1` turns it on from the
//! start; the control file takes `team trace on` and `team trace off` while a run is going.

use serde_json::{Value, json};
use x86_jit::Machine;

use super::guest_reflect::{PropKind, Reflect};
use super::rainbow_hit::{self, distance, prop};

/// A pawn closer than this (units, flat) to a door's plane segment is inside the frame: the leaf's
/// swing and the two pawns' collision cylinders (35 to 38 uu) meet there.
pub const FRAME_RADIUS: f32 = 48.0;
/// ...and no more than this above or below the nodes.
pub const FRAME_HEIGHT: f32 = 100.0;

/// Flat distance from `p` to the segment `a`..`b`, or `None` when the height differs by more than
/// [`FRAME_HEIGHT`] from the nearer end.
pub fn frame_distance(p: [f32; 3], a: [f32; 3], b: [f32; 3]) -> Option<f32> {
    let (abx, aby) = (b[0] - a[0], b[1] - a[1]);
    let len2 = abx * abx + aby * aby;
    let t = if len2 < 1e-6 { 0.0 } else { (((p[0] - a[0]) * abx + (p[1] - a[1]) * aby) / len2).clamp(0.0, 1.0) };
    let (cx, cy, cz) = (a[0] + abx * t, a[1] + aby * t, a[2] + (b[2] - a[2]) * t);
    if (p[2] - cz).abs() > FRAME_HEIGHT {
        return None;
    }
    Some(((p[0] - cx).powi(2) + (p[1] - cy).powi(2)).sqrt())
}

/// Whether `p` is inside the door frame of the segment `a`..`b`.
pub fn in_frame(p: [f32; 3], a: [f32; 3], b: [f32; 3]) -> bool {
    frame_distance(p, a, b).is_some_and(|d| d <= FRAME_RADIUS)
}

/// One door's frame: the door object and the two ends of its plane segment (the doorway nodes moved
/// onto the door's own position).
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub door: u32,
    pub a: [f32; 3],
    pub b: [f32; 3],
}

/// The frames of `doors` (`R6IORotatingDoor` objects); a door without both nodes has none.
pub fn frames(r: &Reflect, m: &mut Machine, doors: &[u32]) -> Vec<Frame> {
    let mut out = Vec::new();
    for &d in doors {
        let Some(c) = r.class_of(m, d) else { continue };
        let node = |m: &mut Machine, name: &str| {
            let p = prop(r, m, c, name, PropKind::Object)?;
            let n = r.read_ref(m, d, &p)?;
            let nc = r.class_of(m, n)?;
            let at = r.find_struct(m, nc, "Location")?;
            r.read_vec3(m, n, at)
        };
        let at = |m: &mut Machine| r.find_struct(m, c, "Location").and_then(|s| r.read_vec3(m, d, s));
        if let (Some(a), Some(b), Some(loc)) = (node(m, "m_DoorActorA"), node(m, "m_DoorActorB"), at(m)) {
            // The nodes sit off the door's plane: slide both onto it (flat only; they keep their height).
            let (dx, dy) = (loc[0] - (a[0] + b[0]) / 2.0, loc[1] - (a[1] + b[1]) / 2.0);
            out.push(Frame { door: d, a: [a[0] + dx, a[1] + dy, a[2]], b: [b[0] + dx, b[1] + dy, b[2]] });
        }
    }
    out
}

/// The `team_trace` event for the operator `obj`: [`rainbow_hit::stuck_fields`] plus the pace member
/// and the door frame the pawn is in. `doors` are the level's doors, `frames` theirs from [`frames`],
/// `mates` the operators.
pub fn describe(r: &Reflect, m: &mut Machine, obj: u32, class: u32, doors: &[u32], frames: &[Frame], mates: &[u32]) -> Value {
    let mut v = rainbow_hit::stuck_fields(r, m, obj, class, doors, mates);
    let at = |m: &mut Machine, o: u32| {
        let c = r.class_of(m, o)?;
        let s = r.find_struct(m, c, "Location")?;
        r.read_vec3(m, o, s)
    };
    let pos = at(m, obj);
    let controller = r.class_of(m, obj).and_then(|c| prop(r, m, c, "Controller", PropKind::Object)).and_then(|p| r.read_ref(m, obj, &p));
    let pace = controller.and_then(|c| {
        let cc = r.class_of(m, c)?;
        let p = prop(r, m, cc, "m_PaceMember", PropKind::Object)?;
        r.read_ref(m, c, &p)
    });
    v["pace"] = match (pace, pos) {
        (Some(p), Some(me)) => {
            let pp = at(m, p);
            json!({"name": r.object_name(m, p), "pos": pp, "distance": pp.map(|q| distance(me, q))})
        }
        _ => Value::Null,
    };
    v["door_frame"] = pos
        .and_then(|me| {
            frames
                .iter()
                .filter_map(|f| frame_distance(me, f.a, f.b).map(|d| (f.door, d)))
                .min_by(|x, y| x.1.total_cmp(&y.1))
        })
        .map_or(Value::Null, |(d, dist)| json!({"door": r.object_name(m, d), "distance": dist, "inside": dist <= FRAME_RADIUS}));
    // The level clock, so events can be laid against the game's log.
    let level_time = (|| {
        let c = r.class_of(m, obj)?;
        let lp = prop(r, m, c, "Level", PropKind::Object)?;
        let level = r.read_ref(m, obj, &lp)?;
        let lc = r.class_of(m, level)?;
        let np = prop(r, m, lc, "TimeSeconds", PropKind::Float)?;
        r.read_f32(m, level, &np)
    })();
    v["level_time"] = level_time.map_or(Value::Null, Into::into);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: [f32; 3] = [0.0, 0.0, 100.0];
    const B: [f32; 3] = [0.0, 120.0, 100.0];

    #[test]
    fn a_pawn_on_the_line_between_the_nodes_is_inside_the_frame() {
        assert!(in_frame([0.0, 60.0, 100.0], A, B));
        assert!(in_frame([30.0, 60.0, 100.0], A, B), "beside the line, within a pawn's width");
        assert!(in_frame([0.0, -20.0, 100.0], A, B), "just past an end node");
    }

    #[test]
    fn a_pawn_far_from_the_line_or_on_another_floor_is_not() {
        assert!(!in_frame([200.0, 60.0, 100.0], A, B));
        assert!(!in_frame([0.0, 300.0, 100.0], A, B));
        assert!(!in_frame([0.0, 60.0, 400.0], A, B), "the floor above");
        assert_eq!(frame_distance([0.0, 60.0, 400.0], A, B), None);
    }

    #[test]
    fn the_distance_is_to_the_nearest_point_of_the_segment() {
        let d = frame_distance([30.0, 150.0, 100.0], A, B).unwrap();
        assert!((d - (30.0f32.powi(2) + 30.0f32.powi(2)).sqrt()).abs() < 1e-3, "{d}");
        assert!(frame_distance([5.0, 5.0, 100.0], A, A).unwrap() < 8.0, "a degenerate segment is a point");
    }
}
