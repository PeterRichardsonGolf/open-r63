//! Which room each sound is in, against the listener's: a sound in another room gets less of the
//! listener's reverb. What a room is comes from outside: the
//! launcher gives a function that names the room at a DirectSound position.

use std::time::Instant;

use x86_jit::Machine;

use crate::{Buf, DsState, st};

/// Names the room at a DirectSound position; `None` where it is not known.
pub type RoomFinder = Box<dyn FnMut(&Machine, [f32; 3]) -> Option<u32>>;

/// Identifies the level the rooms are of; `None` while there is none. It must differ for a level
/// with other rooms even when that level is at the same address as the one before.
pub type LevelId = Box<dyn FnMut(&Machine) -> Option<u64>>;

pub(crate) struct Rooms {
    find: RoomFinder,
    level_id: LevelId,
    /// The level every room found so far is of.
    level: Option<u64>,
    /// A playing sound is looked up again once it is this far from where it last was.
    step: f32,
    /// The listener's room, looked up once a frame.
    pub listener: Option<u32>,
    /// The sounds playing (those that ended since the last frame too): the game keeps hundreds
    /// of buffers and plays a few, so a frame looks at these only.
    playing: Vec<u32>,
    /// Telemetry: lookups so far, the time of all this (with the gains recomputed for it), that
    /// time in the frame so far, and the most one frame took.
    pub lookups: u64,
    pub ns: u64,
    frame_ns: u64,
    pub frame_ns_max: u64,
}

/// Where a sound is against the listener.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Relation {
    Same,
    Other,
    Unknown,
}

/// The relation of `b`'s room to the listener's room `here`.
pub(crate) fn relation(b: &Buf, here: Option<u32>) -> Relation {
    match (b.room.filter(|_| in_world(b)), here) {
        (Some(a), Some(b)) if a == b => Relation::Same,
        (Some(_), Some(_)) => Relation::Other,
        _ => Relation::Unknown,
    }
}

/// The buffer has a place in the world (`DS3DMODE_NORMAL`: not relative to the listener, and 3D
/// not disabled) and sends to the reverb.
fn in_world(b: &Buf) -> bool {
    b.reverb_source() && b.mode3d == 0
}

/// Turns room-aware echo on: `find` names the room at a position, and a playing sound is looked up
/// when it starts and each time it has moved `step` units since. When `level_id` changes, every
/// room found so far is forgotten and found again. Nothing is looked up while the game has no
/// reverb set. Without a finder every sound counts as in the listener's room.
pub fn set_room_finder(m: &mut Machine, step: f32, level_id: LevelId, find: RoomFinder) {
    let s = st(m);
    // Those that play already are among all of them; the next frame drops the rest.
    let playing = s.buffers.keys().copied().collect();
    s.rooms = Some(Rooms {
        find,
        level_id,
        level: None,
        step,
        listener: None,
        playing,
        lookups: 0,
        ns: 0,
        frame_ns: 0,
        frame_ns_max: 0,
    });
}

/// Runs `f` with the rooms taken out of the state, while the game has a reverb set. Without one
/// nothing is kept, so the rooms are found again when it is back.
fn with_rooms(m: &mut Machine, f: impl FnOnce(&mut Machine, &mut Rooms)) {
    let Some(s) = m.ext_mut::<DsState>() else {
        return;
    };
    let Some(mut r) = s.rooms.take() else { return };
    if s.eax_listener.is_none() {
        if r.level.take().is_some() {
            forget(s, &mut r);
        }
        s.engine.retain_playing(&mut r.playing);
        s.rooms = Some(r);
        return;
    }
    let started = Instant::now();
    f(m, &mut r);
    let ns = started.elapsed().as_nanos() as u64;
    r.ns += ns;
    r.frame_ns += ns;
    st(m).rooms = Some(r);
}

/// Forgets every room found: the listener's and the sounds'.
fn forget(s: &mut DsState, r: &mut Rooms) {
    r.listener = None;
    for b in s.buffers.values_mut() {
        (b.room, b.room_at) = (None, None);
    }
}

/// Looks up the room of buffer `id` where it is now. Whether it changed.
fn locate(m: &mut Machine, r: &mut Rooms, id: u32) -> bool {
    let Some(at) = st(m)
        .buffers
        .get(&id)
        .filter(|b| in_world(b))
        .map(|b| b.pos3d)
    else {
        return false;
    };
    let room = (r.find)(m, at);
    r.lookups += 1;
    st(m).buffers.get_mut(&id).is_some_and(|b| {
        b.room_at = Some(at);
        std::mem::replace(&mut b.room, room) != room
    })
}

/// Finds the rooms of the listener and of the playing sounds that moved or have none yet, after
/// forgetting those of another level. Whether any room changed.
fn refresh(m: &mut Machine, r: &mut Rooms) -> bool {
    let level = (r.level_id)(m);
    let mut changed = level != r.level;
    if changed {
        r.level = level;
        forget(st(m), r);
    }
    let at = st(m).listener.pos;
    let here = (r.find)(m, at);
    r.lookups += 1;
    changed |= here != r.listener;
    r.listener = here;
    st(m).engine.retain_playing(&mut r.playing);
    for k in 0..r.playing.len() {
        let id = r.playing[k];
        if st(m)
            .buffers
            .get(&id)
            .is_some_and(|b| in_world(b) && moved(b, r.step))
        {
            changed |= locate(m, r, id);
        }
    }
    changed
}

/// A buffer is about to start: its room, wherever it was before. The first sound of another level
/// has every room found again.
pub(crate) fn starting(m: &mut Machine, id: u32) {
    with_rooms(m, |m, r| {
        if (r.level_id)(m) != r.level && refresh(m, r) {
            crate::sync_voices(st(m), r.listener, &r.playing);
        }
        locate(m, r, id);
    });
    if let Some(r) = &mut st(m).rooms
        && !r.playing.contains(&id)
    {
        r.playing.push(id);
    }
}

/// Once a frame: the rooms that are due. The playing sounds whose echo this changes get their new
/// parameters here, so that its time counts too; the others get theirs when they start.
pub(crate) fn frame(m: &mut Machine) {
    with_rooms(m, |m, r| {
        if refresh(m, r) {
            crate::sync_voices(st(m), r.listener, &r.playing);
        }
    });
    if let Some(r) = &mut st(m).rooms {
        r.frame_ns_max = r.frame_ns_max.max(std::mem::take(&mut r.frame_ns));
    }
}

/// `b` is `step` or more from where its room was last looked up, or it never was.
fn moved(b: &Buf, step: f32) -> bool {
    b.room_at.is_none_or(|a| {
        let d: f32 = a.iter().zip(&b.pos3d).map(|(a, p)| (a - p) * (a - p)).sum();
        d >= step * step
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The game never takes its listener block away today, so this is from the inside.
    #[test]
    fn nothing_is_kept_while_there_is_no_listener_block() {
        let mut m = Machine::new(guest_mem::GuestMemory::new().unwrap()).unwrap();
        crate::install(&mut m, Box::new(crate::NullSink::default()));
        set_room_finder(&mut m, 1.0, Box::new(|_| Some(1)), Box::new(|_, _| Some(3)));
        let block = (crate::eax::Listener3::from_words(&[0; 28]), [0; 28]);
        let listener = |m: &mut Machine| {
            frame(m);
            st(m).rooms.as_ref().unwrap().listener
        };
        st(&mut m).eax_listener = Some(block);
        assert_eq!(listener(&mut m), Some(3));
        st(&mut m).eax_listener = None;
        assert_eq!(listener(&mut m), None, "the block went away");
        st(&mut m).eax_listener = Some(block);
        assert_eq!(listener(&mut m), Some(3), "it is back");
    }
}
