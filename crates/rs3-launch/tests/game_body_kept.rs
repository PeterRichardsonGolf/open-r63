//! The player dies and the physics of the body fails: the body stays, his team keeps its men, and he takes over another team.
//! Report of 2026-12-30: a deadly fall from a ladder on Embassy left the player without a body, his team as four empty rows, and
//! "next team" without an effect. Game-gated; the original's own files.

mod common;

use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use rs3_launch::devenv::guest_reflect::Reflect;
use rs3_launch::hle::detour;
use x86_jit::{ExecError, HostRet, Machine};

/// Engine.dll build 412: the check of one step of the body physics (the bodies, their count), and in a body one part of its force.
const CHECK: u32 = 0x5_e800;
const FORCE: u32 = 0xc0;
const PHYSICS: u32 = 0x2c;
const KARMA_RAGDOLL: u8 = 14;

/// How many steps are still to fail, and where the check goes on.
static FAIL: AtomicU32 = AtomicU32::new(0);
static ON: AtomicU32 = AtomicU32::new(0);

fn break_a_force(m: &mut Machine) -> Result<HostRet, ExecError> {
    let esp = m.cpu().gpr[4];
    if m.mem().read_u32(esp + 8)? > 0 && FAIL.try_update(SeqCst, SeqCst, |n| n.checked_sub(1)).is_ok() {
        let body = m.mem().read_u32(m.mem().read_u32(esp + 4)?)?;
        m.mem_mut().write_u32(body + FORCE, f32::INFINITY.to_bits())?;
    }
    Ok(detour::pass(m, ON.load(SeqCst)))
}

#[derive(Debug, Default, Clone)]
struct Seen {
    /// The dead body took to the physics.
    ragdoll: bool,
    /// After the errors: the player still has that body, and his team its men.
    pawn: bool,
    men: usize,
    /// Where the body is, before and after.
    at: [Option<[f32; 3]>; 2],
    /// Bodies that the fix has kept: the error was in his body.
    kept: u64,
    /// After "next team": the player's man, and whether it is another one that lives.
    taken: bool,
}

fn look(m: &mut Machine, r: &Reflect) -> Option<(u32, u32, usize, bool)> {
    let (pc, class) = r.objects_of_class(m, "R6PlayerController").into_iter().next()?;
    let get = |m: &mut Machine, obj: u32, class: u32, name: &str| {
        let p = r.find_property(m, class, name)?;
        m.mem().read_u32(obj + p.offset).ok()
    };
    let pawn = get(m, pc, class, "Pawn")?;
    let team = get(m, pc, class, "m_TeamManager").filter(|&t| t != 0)?;
    let tc = r.class_of(m, team)?;
    let p = r.find_property(m, tc, "m_Team")?;
    let men = (0..4).filter(|i| m.mem().read_u32(team + p.offset + 4 * i).is_ok_and(|v| v != 0)).count();
    let lives = pawn != 0 && {
        let c = r.class_of(m, pawn)?;
        let h = r.find_property(m, c, "m_eHealth")?;
        m.mem().read_u8(pawn + h.offset).ok()? < 2
    };
    Some((pc, pawn, men, lives))
}

fn die(name: &str, errors: u32) -> Option<Seen> {
    if let Some(why) = common::skip_reason(false) {
        common::skipped(name, &why);
        return None;
    }
    let script = "10 map Bank plan Banking House/Mission/BNK_MISSION.pln\n1590 console Suicide\n2000 console NextTeam\n2200 quit\n";
    let seen = Arc::new(Mutex::new(Seen::default()));
    let (s, mut dead, mut hooked) = (seen.clone(), 0u32, false);
    let probe = rs3_launch::FrameProbe::new(move |frame, m| {
        if !hooked && frame >= 1500 {
            let engine = m.module_handle(Some("engine.dll")).unwrap();
            ON.store(detour::entry(m, engine + CHECK, "TestBreakForce", break_a_force).unwrap().original, SeqCst);
            // Here, where this game is the only one that runs.
            FAIL.store(0, SeqCst);
            hooked = true;
        }
        if ![1580, 1640, 1990, 2190].contains(&frame) {
            return;
        }
        let r = Reflect::new(m).unwrap();
        let Some((_, pawn, men, lives)) = look(m, &r) else { return };
        let mut s = s.lock().unwrap();
        let place = |m: &mut Machine| {
            let c = r.class_of(m, dead)?;
            let at = r.find_struct(m, c, "Location")?;
            r.read_vec3(m, dead, at)
        };
        match frame {
            1580 => dead = pawn,
            1640 => {
                s.ragdoll = m.mem().read_u8(dead + PHYSICS).unwrap() == KARMA_RAGDOLL;
                s.at[0] = place(m);
                FAIL.store(errors, SeqCst);
            }
            1990 => {
                (s.pawn, s.men) = (pawn == dead, men);
                if pawn == dead {
                    s.at[1] = place(m);
                }
                assert_eq!(FAIL.load(SeqCst), 0, "the error was made");
            }
            _ => {
                s.taken = lives && pawn != dead;
                s.kept = rs3_launch::bodykeep::kept(m).unwrap_or(0);
            }
        }
    });
    let run = common::run_probe(name, script, false, (640, 480), &[], None, probe);
    let seen = seen.lock().unwrap().clone();
    eprintln!("{name}: {} errors in the log, {seen:?}", run.lines("SimError").len());
    Some(seen)
}

fn stays(seen: &Seen) {
    assert!(seen.ragdoll, "the body took to the physics: {seen:?}");
    assert!(seen.pawn && seen.men > 0, "the body and the team are there: {seen:?}");
    let [Some(a), Some(b)] = seen.at else { panic!("no place: {seen:?}") };
    assert!(b.iter().all(|v| v.is_finite()) && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 200.0), "he lies where he fell: {seen:?}");
    assert!(seen.taken, "the player has a man of another team: {seen:?}");
}

/// Without an error: what the others are measured against.
#[test]
fn a_dead_player_takes_over_the_next_team() {
    let Some(seen) = die("body-kept-none", 0) else { return };
    stays(&seen);
}

/// One error is all there can be: the game lets the body lie still after it.
#[test]
fn a_body_whose_physics_fails_stays() {
    let Some(seen) = die("body-kept-once", 1) else { return };
    stays(&seen);
    assert_eq!(seen.kept, 1, "the error was in his body: {seen:?}");
}
