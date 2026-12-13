//! Reachable's crouch test puts the pawn back where it was.
//!
//! `APawn::Reachable` (Engine.dll) asks whether a pawn that can crouch would get there
//! crouched: it calls `Crouch(1)`, runs the reachability test, then `UnCrouch(1)`. Both are
//! test moves through `ULevel::FarMoveActor`, and the code counts on the second undoing the
//! first. It does not when the crouched box is wider than the standing one (ECT's pawns:
//! crouch radius 37 against 36, 36 against 35) and the pawn stands within a unit of a wall:
//! the crouched box overlaps the wall, `FarMoveActor`'s `FindSpot` places it higher instead
//! of 20 lower, and `UnCrouch` then raises the pawn the full 20 from there. Each such test
//! leaves the pawn up to 20 above the floor; two in one tick (a `pointReachable`, then a
//! path search) leave it 40 up, where walking finds no floor and the AI no path. When there
//! is no room to stand back up, 1.60 instead leaves the pawn crouched-size and 20 down.
//!
//! The fix wraps the two calls inside `Reachable`: before `Crouch` it notes the pawn's spot
//! and collision size, and after `UnCrouch` it restores whichever of them changed (size by
//! `AActor::SetCollisionSize`, spot by a no-check test `FarMoveActor`, as `walkReachable`
//! restores its own start). A test that undid itself is left alone. `RS3_CROUCH_TEST_FIX=0`
//! keeps 1.60's behaviour. Notes: `docs/re/reachable-crouch-test.md`.

use std::sync::atomic::{AtomicU64, Ordering};

use x86_jit::{ExecError, HostRet, Machine};

/// Engine.dll build 412 RVAs: `Reachable`'s call to `Crouch(1)` and to `UnCrouch(1)`, the two
/// functions, and `AActor::SetCollisionSize`.
const CROUCH_CALL: u32 = 0xe_beb3;
const UNCROUCH_CALL: u32 = 0xe_bf8c;
const CROUCH: u32 = 0xe_5de0;
const UNCROUCH: u32 = 0xe_5f90;
const SET_COLLISION_SIZE: u32 = 0x7_8660;
/// The RVA of `SetCollisionSize`'s exception handler: its entry sets up a frame, then an
/// exception record that names the handler (checked decoded, [`is_412`]).
const SET_COLLISION_SIZE_HANDLER: u32 = 0x20_f1c0;
/// `ULevel::FarMoveActor`'s slot in the level's vtable.
const FAR_MOVE_ACTOR_SLOT: u32 = 0x9c;

/// `AActor` fields (1.60 layout).
const COLLISION_RADIUS: u32 = 0xf8;
const COLLISION_HEIGHT: u32 = 0xfc;
const LOCATION: u32 = 0x234;
const XLEVEL: u32 = 0x328;

/// Crouch tests that had to be put back, since start.
static RESTORED: AtomicU64 = AtomicU64::new(0);

/// How many crouch tests the fix has put back.
pub fn restored() -> u64 {
    RESTORED.load(Ordering::Relaxed)
}

/// A pawn's spot and size before a crouch test.
#[derive(Clone, Copy)]
struct Before {
    pawn: u32,
    location: [u32; 3],
    size: [u32; 2],
}

struct CrouchTest {
    crouch: u32,
    uncrouch: u32,
    set_collision_size: u32,
    open: Vec<Before>,
}

/// Whether Engine.dll at `engine` is build 412's (its header) with `Reachable`'s two calls to
/// `Crouch` and `UnCrouch` where build 412 has them, and `SetCollisionSize`'s entry as above.
fn is_412(m: &Machine, engine: u32) -> bool {
    use crate::hle::identity::{instructions, shape};
    use iced_x86::Register::{EBP, ESP};
    if !crate::hle::identity::image_is_412(m, engine, "Engine.dll") {
        return false;
    }
    let calls = |site: u32, target: u32| {
        instructions(m, engine + site, 1).is_some_and(|i| shape::call(&i[0], engine + target))
    };
    let head = instructions(m, engine + SET_COLLISION_SIZE, 4).is_some_and(|i| {
        shape::push_reg(&i[0], EBP)
            && shape::mov_reg(&i[1], EBP, ESP)
            && shape::push_imm(&i[2], u32::MAX)
            && shape::push_imm(&i[3], engine + SET_COLLISION_SIZE_HANDLER)
    });
    calls(CROUCH_CALL, CROUCH) && calls(UNCROUCH_CALL, UNCROUCH) && head
}

/// Points `APawn::Reachable`'s calls to `Crouch` and `UnCrouch` at the host. Returns
/// whether Engine.dll is build 412's (`Ok(false)`: nothing changed).
pub fn install(m: &mut Machine, engine: u32) -> Result<bool, ExecError> {
    if !is_412(m, engine) {
        return Ok(false);
    }
    m.set_ext(CrouchTest {
        crouch: engine + CROUCH,
        uncrouch: engine + UNCROUCH,
        set_collision_size: engine + SET_COLLISION_SIZE,
        open: Vec::new(),
    });
    for (site, name, f) in [
        (CROUCH_CALL, "ReachableCrouch", crouch as x86_jit::HostFn),
        (UNCROUCH_CALL, "ReachableUnCrouch", uncrouch as x86_jit::HostFn),
    ] {
        let hook = m.register_host("rs3", name, f);
        let site = engine + site;
        let rel = hook.wrapping_sub(site.wrapping_add(5));
        m.mem_mut().write_bytes(site + 1, &rel.to_le_bytes())?;
    }
    // The call sites may already be translated.
    m.forget_translations();
    Ok(true)
}

fn read3(m: &Machine, a: u32) -> Result<[u32; 3], ExecError> {
    Ok([m.mem().read_u32(a)?, m.mem().read_u32(a + 4)?, m.mem().read_u32(a + 8)?])
}

/// Stands in for `Reachable`'s `Crouch(1)` (thiscall, `ret 4`): notes the spot, then crouches.
fn crouch(m: &mut Machine) -> Result<HostRet, ExecError> {
    let pawn = m.cpu().gpr[1];
    let arg = m.arg(0)?;
    let before = Before {
        pawn,
        location: read3(m, pawn + LOCATION)?,
        size: [m.mem().read_u32(pawn + COLLISION_RADIUS)?, m.mem().read_u32(pawn + COLLISION_HEIGHT)?],
    };
    let t = m.ext_mut::<CrouchTest>().expect("installed with the hooks");
    // A test that never reached its UnCrouch (an unwind) leaves nothing to restore.
    t.open.retain(|b| b.pawn != pawn);
    t.open.push(before);
    let f = t.crouch;
    m.call_this(f, pawn, &[arg])?;
    Ok(HostRet::RetN(4))
}

/// Stands in for `Reachable`'s `UnCrouch(1)` (thiscall, `ret 4`): stands up, then restores the
/// size and spot noted before the crouch if they changed.
fn uncrouch(m: &mut Machine) -> Result<HostRet, ExecError> {
    let pawn = m.cpu().gpr[1];
    let arg = m.arg(0)?;
    let (f, set_size) = {
        let t = m.ext::<CrouchTest>().expect("installed with the hooks");
        (t.uncrouch, t.set_collision_size)
    };
    m.call_this(f, pawn, &[arg])?;
    let t = m.ext_mut::<CrouchTest>().expect("installed with the hooks");
    let Some(i) = t.open.iter().rposition(|b| b.pawn == pawn) else {
        return Ok(HostRet::RetN(4));
    };
    let before = t.open.remove(i);
    let size = [m.mem().read_u32(pawn + COLLISION_RADIUS)?, m.mem().read_u32(pawn + COLLISION_HEIGHT)?];
    let moved = read3(m, pawn + LOCATION)? != before.location;
    if size != before.size {
        m.call_this(set_size, pawn, &before.size)?;
    }
    if moved {
        let level = m.mem().read_u32(pawn + XLEVEL)?;
        let far = m.mem().read_u32(m.mem().read_u32(level)? + FAR_MOVE_ACTOR_SLOT)?;
        let [x, y, z] = before.location;
        // bTest, bNoCheck: back to a spot the pawn held, as walkReachable restores its start.
        m.call_this(far, level, &[pawn, x, y, z, 1, 1, 0, 0])?;
    }
    if moved || size != before.size {
        let n = RESTORED.fetch_add(1, Ordering::Relaxed) + 1;
        if n == 1 || n.is_power_of_two() {
            eprintln!("[crouch-test] put a pawn back after Reachable's crouch test ({n} so far)");
        }
    }
    Ok(HostRet::RetN(4))
}
