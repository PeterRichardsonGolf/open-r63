//! The pawn trace (`RS3_PAWN_TRACE=<file>[@<every>]`): every `every` frames (default 10), one
//! line per live pawn (an object whose class derives from `Pawn`) with its location, physics,
//! base, velocity, acceleration and collision size, read from the guest. For movement bugs
//! (a pawn stuck above the floor, a pawn walking into a wall) where the game's own dumps
//! (`dbgRainbow`) come too seldom and leave out the base. Read-only on the guest.
//!
//! The object table is scanned once a second for new pawns; each read checks that the object
//! still has the class it was found with.
//!
//! With the trace on, `ULevel::MoveActor` and `ULevel::FarMoveActor` (through `ULevel`'s
//! vtable) are watched too: a call that lifts a traced pawn more than [`LIFT`] units logs a
//! `lift` line with the caller chain (return addresses from the frame-pointer chain), to name
//! the code that moved it. A crouch test move (`FarMoveActor` from `APawn::Crouch` or
//! `UnCrouch`) that ends away from its target logs a `crouch-move` block with the nested
//! `FindSpot`, `CheckSlice` and `EncroachingWorldGeometry` calls, their results and the actor
//! they hit (`docs/re/reachable-crouch-test.md`). An assert in `AR6Pawn::PickActorAdjust`
//! prints its inputs to stderr before the original assert runs. The hooks only look and then
//! run the original.

use std::collections::HashMap;
use std::io::Write;

use x86_jit::Machine;

/// `AActor` fields (1.60 layout: `UObject` is 0x2c bytes).
const PHYSICS: u32 = 0x2c;
const COLLISION_RADIUS: u32 = 0xf8;
const COLLISION_HEIGHT: u32 = 0xfc;
const BASE: u32 = 0x15c;
const LOCATION: u32 = 0x234;
/// `AActor::Rotation` (an `FRotator` of three ints: pitch, yaw, roll) sits after `Location`.
const ROTATION: u32 = 0x240;
const VELOCITY: u32 = 0x24c;
const ACCELERATION: u32 = 0x258;
/// `UObject::Class`, `UObject::Name`, `UField::SuperField`.
const CLASS: u32 = 0x24;
const NAME: u32 = 0x20;
const SUPER: u32 = 0x2c;

const RESCAN_FRAMES: u64 = 60;

/// A move that raises a pawn by more than this is logged with its callers.
const LIFT: f32 = 20.0;
/// `ULevel`'s vtable (for `UObject`) and its `MoveActor` (+0x98) and `FarMoveActor` (+0x9c)
/// slots, build 412: RVAs in Engine.dll, and the functions they must hold.
const LEVEL_VTABLE: u32 = 0x23_8570;
const MOVE_ACTOR_SLOT: u32 = 0x98;
const FAR_MOVE_ACTOR_SLOT: u32 = 0x9c;
const MOVE_ACTOR: u32 = 0xb_9750;
const FAR_MOVE_ACTOR: u32 = 0xb_93e0;
/// `FindSpot` (+0xb8), `CheckSlice` (+0xbc) and `EncroachingWorldGeometry` (+0xd0).
const FIND_SPOT_SLOT: u32 = 0xb8;
const CHECK_SLICE_SLOT: u32 = 0xbc;
const ENCROACHING_SLOT: u32 = 0xd0;
const FIND_SPOT: u32 = 0xb_9020;
const CHECK_SLICE: u32 = 0xb_8b30;
const ENCROACHING: u32 = 0xb_6d60;
/// `APawn::Crouch` and `APawn::UnCrouch` (Engine.dll RVAs): a `FarMoveActor` returning into
/// this range is a crouch test move.
const CROUCH_CODE: std::ops::Range<u32> = 0xe_5de0..0xe_6280;

/// A watched call in flight, finished by the return thunk.
struct Pending {
    ret: u32,
    what: &'static str,
    actor: u32,
    /// `FarMoveActor`'s target; `FindSpot`/`CheckSlice`'s location pointer; the
    /// `FCheckResult` of `EncroachingWorldGeometry`.
    arg: [f32; 3],
    ptr: u32,
    line: String,
}

/// The watch's state, kept on the machine for the hooks.
struct MoveWatch {
    move_actor: u32,
    far_move_actor: u32,
    pawns: std::collections::HashSet<u32>,
    frame: u64,
    lines: Vec<String>,
    find_spot: u32,
    check_slice: u32,
    encroaching: u32,
    ret_thunk: u32,
    pending: Vec<Pending>,
    /// Lines of the crouch test move in flight, kept only if it ends somewhere other than asked.
    crouch_lines: Vec<String>,
    engine: u32,
}

/// The caller chain at a hooked entry: the return address, then each frame's return address
/// up the EBP chain (stops at a pointer that cannot be read).
fn callers(m: &Machine) -> Vec<u32> {
    let c = m.cpu();
    let mut out = Vec::new();
    if let Ok(r) = m.mem().read_u32(c.gpr[4]) {
        out.push(r);
    }
    let mut bp = c.gpr[5];
    for _ in 0..12 {
        let (Ok(next), Ok(ret)) = (m.mem().read_u32(bp), m.mem().read_u32(bp.wrapping_add(4))) else {
            break;
        };
        out.push(ret);
        if next <= bp {
            break;
        }
        bp = next;
    }
    out
}

fn f32_at(m: &Machine, a: u32) -> f32 {
    f32::from_bits(m.mem().read_u32(a).unwrap_or(0))
}

fn log_lift(m: &mut Machine, what: &str, actor: u32, dz: f32, to: [f32; 3]) {
    let chain = callers(m);
    let from = [f32_at(m, actor + LOCATION), f32_at(m, actor + LOCATION + 4), f32_at(m, actor + LOCATION + 8)];
    if let Some(w) = m.ext_mut::<MoveWatch>() {
        let chain: Vec<String> = chain.iter().map(|a| format!("{a:08x}")).collect();
        w.lines.push(format!(
            "{} lift {what} actor {actor:08x} dz {dz:.2} from {:.2} {:.2} {:.2} to {:.2} {:.2} {:.2} callers {}",
            w.frame,
            from[0],
            from[1],
            from[2],
            to[0],
            to[1],
            to[2],
            chain.join(" ")
        ));
    }
}

/// `ULevel::MoveActor(this, Actor, FVector Delta, FRotator, FCheckResult&, ...)`.
fn move_actor_hook(m: &mut Machine) -> Result<x86_jit::HostRet, x86_jit::ExecError> {
    let actor = m.arg(0)?;
    let Some((original, watched)) = m.ext::<MoveWatch>().map(|w| (w.move_actor, w.pawns.contains(&actor)))
    else {
        return Err(x86_jit::ExecError::Host("move watch: no state".into()));
    };
    if watched {
        let d = [f32::from_bits(m.arg(1)?), f32::from_bits(m.arg(2)?), f32::from_bits(m.arg(3)?)];
        if d[2] > LIFT {
            let to = [
                f32_at(m, actor + LOCATION) + d[0],
                f32_at(m, actor + LOCATION + 4) + d[1],
                f32_at(m, actor + LOCATION + 8) + d[2],
            ];
            log_lift(m, "MoveActor", actor, d[2], to);
        }
    }
    m.cpu_mut().eip = original;
    Ok(x86_jit::HostRet::Jump)
}

/// `ULevel::FarMoveActor(this, Actor, FVector DestLocation, ...)`.
fn far_move_actor_hook(m: &mut Machine) -> Result<x86_jit::HostRet, x86_jit::ExecError> {
    let actor = m.arg(0)?;
    let Some((original, watched)) =
        m.ext::<MoveWatch>().map(|w| (w.far_move_actor, w.pawns.contains(&actor)))
    else {
        return Err(x86_jit::ExecError::Host("move watch: no state".into()));
    };
    if watched {
        let to = [f32::from_bits(m.arg(1)?), f32::from_bits(m.arg(2)?), f32::from_bits(m.arg(3)?)];
        let dz = to[2] - f32_at(m, actor + LOCATION + 8);
        if dz > LIFT {
            log_lift(m, "FarMoveActor", actor, dz, to);
        }
        let ret = m.mem().read_u32(m.cpu().gpr[4])?;
        let engine = m.ext::<MoveWatch>().map_or(0, |w| w.engine);
        if CROUCH_CODE.contains(&ret.wrapping_sub(engine)) {
            let line = format!(
                "far from {} req {:.2} {:.2} {:.2} at {:.2} {:.2} {:.2} col {:.2} {:.2} flags {} {} {} {}",
                if ret.wrapping_sub(engine) < 0xe_5f90 { "Crouch" } else { "UnCrouch" },
                to[0],
                to[1],
                to[2],
                f32_at(m, actor + LOCATION),
                f32_at(m, actor + LOCATION + 4),
                f32_at(m, actor + LOCATION + 8),
                f32_at(m, actor + COLLISION_RADIUS),
                f32_at(m, actor + COLLISION_HEIGHT),
                m.arg(4)?,
                m.arg(5)?,
                m.arg(6)?,
                m.arg(7)?,
            );
            watch_return(m, "FarMoveActor", actor, to, 0, line)?;
        }
    }
    m.cpu_mut().eip = original;
    Ok(x86_jit::HostRet::Jump)
}

/// Swaps the current call's return address for the return thunk.
fn watch_return(
    m: &mut Machine,
    what: &'static str,
    actor: u32,
    arg: [f32; 3],
    ptr: u32,
    line: String,
) -> Result<(), x86_jit::ExecError> {
    let esp = m.cpu().gpr[4];
    let ret = m.mem().read_u32(esp)?;
    let Some(thunk) = m.ext::<MoveWatch>().map(|w| w.ret_thunk) else { return Ok(()) };
    m.mem_mut().write_u32(esp, thunk)?;
    if let Some(w) = m.ext_mut::<MoveWatch>() {
        w.pending.push(Pending { ret, what, actor, arg, ptr, line });
    }
    Ok(())
}

fn in_crouch_move(m: &Machine) -> bool {
    m.ext::<MoveWatch>().is_some_and(|w| w.pending.iter().any(|p| p.what == "FarMoveActor"))
}

/// `ULevel::FindSpot(this, FVector Extent, FVector& Location, int bCheckActors, AActor*)`.
fn find_spot_hook(m: &mut Machine) -> Result<x86_jit::HostRet, x86_jit::ExecError> {
    let original = m.ext::<MoveWatch>().map_or(0, |w| w.find_spot);
    if in_crouch_move(m) {
        let ext = [f32::from_bits(m.arg(0)?), f32::from_bits(m.arg(1)?), f32::from_bits(m.arg(2)?)];
        let loc = m.arg(3)?;
        let line = format!(
            "  FindSpot ext {:.2} {:.2} {:.2} at {:.3} {:.3} {:.3} actors {}",
            ext[0],
            ext[1],
            ext[2],
            f32_at(m, loc),
            f32_at(m, loc + 4),
            f32_at(m, loc + 8),
            m.arg(4)?
        );
        watch_return(m, "FindSpot", m.arg(5)?, ext, loc, line)?;
    }
    m.cpu_mut().eip = original;
    Ok(x86_jit::HostRet::Jump)
}

/// `ULevel::CheckSlice(this, FVector& Location, FVector Extent, int& bReady, AActor*)`.
fn check_slice_hook(m: &mut Machine) -> Result<x86_jit::HostRet, x86_jit::ExecError> {
    let original = m.ext::<MoveWatch>().map_or(0, |w| w.check_slice);
    if in_crouch_move(m) {
        let loc = m.arg(0)?;
        let line = format!(
            "  CheckSlice at {:.3} {:.3} {:.3} ext {:.2} {:.2} {:.2}",
            f32_at(m, loc),
            f32_at(m, loc + 4),
            f32_at(m, loc + 8),
            f32::from_bits(m.arg(1)?),
            f32::from_bits(m.arg(2)?),
            f32::from_bits(m.arg(3)?)
        );
        watch_return(m, "CheckSlice", m.arg(5)?, [0.0; 3], loc, line)?;
    }
    m.cpu_mut().eip = original;
    Ok(x86_jit::HostRet::Jump)
}

/// `ULevel::EncroachingWorldGeometry(this, FCheckResult&, FVector Location, FVector Extent,
/// DWORD, ALevelInfo*, AActor*)`.
fn encroaching_hook(m: &mut Machine) -> Result<x86_jit::HostRet, x86_jit::ExecError> {
    let original = m.ext::<MoveWatch>().map_or(0, |w| w.encroaching);
    if in_crouch_move(m) {
        let a: Vec<f32> = (1..7).map(|i| f32::from_bits(m.arg(i).unwrap_or(0))).collect();
        let line = format!(
            "  Encroaching at {:.3} {:.3} {:.3} ext {:.2} {:.2} {:.2}",
            a[0], a[1], a[2], a[3], a[4], a[5]
        );
        watch_return(m, "Encroaching", m.arg(9)?, [0.0; 3], m.arg(0)?, line)?;
    }
    m.cpu_mut().eip = original;
    Ok(x86_jit::HostRet::Jump)
}

/// Where every watched call returns: logs its result, then goes on to the real caller.
fn watch_ret_hook(m: &mut Machine) -> Result<x86_jit::HostRet, x86_jit::ExecError> {
    let eax = m.cpu().gpr[0];
    let Some(p) = m.ext_mut::<MoveWatch>().and_then(|w| w.pending.pop()) else {
        return Err(x86_jit::ExecError::Host("move watch: return with nothing pending".into()));
    };
    let loc = |m: &Machine, a: u32| [f32_at(m, a), f32_at(m, a + 4), f32_at(m, a + 8)];
    let line = match p.what {
        "FarMoveActor" => {
            let now = loc(m, p.actor + LOCATION);
            format!(
                "{} -> {eax} now {:.3} {:.3} {:.3} col {:.2} {:.2}",
                p.line,
                now[0],
                now[1],
                now[2],
                f32_at(m, p.actor + COLLISION_RADIUS),
                f32_at(m, p.actor + COLLISION_HEIGHT)
            )
        }
        "Encroaching" => {
            let h = p.ptr;
            let hit_actor = m.mem().read_u32(h + 4).unwrap_or(0);
            let (l, n) = (loc(m, h + 8), loc(m, h + 0x14));
            format!(
                "{} -> {eax} hit {{{{N:{hit_actor:08x}}}}} at {:.3} {:.3} {:.3} normal {:.3} {:.3} {:.3} time {:.3} item {}",
                p.line,
                l[0],
                l[1],
                l[2],
                n[0],
                n[1],
                n[2],
                f32_at(m, h + 0x24),
                m.mem().read_u32(h + 0x28).unwrap_or(0) as i32
            )
        }
        _ => {
            let l = loc(m, p.ptr);
            format!("{} -> {eax} loc {:.3} {:.3} {:.3}", p.line, l[0], l[1], l[2])
        }
    };
    let now = [f32_at(m, p.actor + LOCATION), f32_at(m, p.actor + LOCATION + 4), f32_at(m, p.actor + LOCATION + 8)];
    let chain: Vec<String> = callers(m).iter().map(|a| format!("{a:08x}")).collect();
    if let Some(w) = m.ext_mut::<MoveWatch>() {
        w.crouch_lines.push(line);
        if p.what == "FarMoveActor" {
            let lines = std::mem::take(&mut w.crouch_lines);
            if now != p.arg {
                w.lines.push(format!(
                    "{} crouch-move actor {:08x} ended away from its target; caller {:08x} up {}",
                    w.frame,
                    p.actor,
                    p.ret,
                    chain.join(" ")
                ));
                w.lines.extend(lines);
            }
        }
    }
    m.cpu_mut().eip = p.ret;
    Ok(x86_jit::HostRet::Jump)
}

/// Points `ULevel`'s `MoveActor` and `FarMoveActor` slots at the watch hooks when both hold
/// build 412's functions. Returns whether they were installed.
fn install_move_watch(m: &mut Machine) -> bool {
    let Some(engine) = m.module_handle(Some("engine.dll")) else { return false };
    let vt = engine + LEVEL_VTABLE;
    let (Ok(mv), Ok(far)) =
        (m.mem().read_u32(vt + MOVE_ACTOR_SLOT), m.mem().read_u32(vt + FAR_MOVE_ACTOR_SLOT))
    else {
        return false;
    };
    if mv != engine + MOVE_ACTOR || far != engine + FAR_MOVE_ACTOR {
        eprintln!("[pawn-trace] ULevel's vtable is not build 412's: no move watch");
        return false;
    }
    let slot = |m: &Machine, s: u32| m.mem().read_u32(vt + s).unwrap_or(0);
    let (fs, cs, en) = (slot(m, FIND_SPOT_SLOT), slot(m, CHECK_SLICE_SLOT), slot(m, ENCROACHING_SLOT));
    if fs != engine + FIND_SPOT || cs != engine + CHECK_SLICE || en != engine + ENCROACHING {
        eprintln!("[pawn-trace] ULevel's FindSpot/CheckSlice/Encroaching slots are not build 412's");
        return false;
    }
    let hook_mv = m.register_host("rs3", "MoveWatch_MoveActor", move_actor_hook);
    let hook_far = m.register_host("rs3", "MoveWatch_FarMoveActor", far_move_actor_hook);
    let hook_fs = m.register_host("rs3", "MoveWatch_FindSpot", find_spot_hook);
    let hook_cs = m.register_host("rs3", "MoveWatch_CheckSlice", check_slice_hook);
    let hook_en = m.register_host("rs3", "MoveWatch_Encroaching", encroaching_hook);
    let ret_thunk = m.register_host("rs3", "MoveWatch_Return", watch_ret_hook);
    m.set_ext(MoveWatch {
        move_actor: mv,
        far_move_actor: far,
        pawns: Default::default(),
        frame: 0,
        lines: Vec::new(),
        find_spot: fs,
        check_slice: cs,
        encroaching: en,
        ret_thunk,
        pending: Vec::new(),
        crouch_lines: Vec::new(),
        engine,
    });
    let ok = m.mem_mut().write_u32(vt + MOVE_ACTOR_SLOT, hook_mv).is_ok()
        && m.mem_mut().write_u32(vt + FAR_MOVE_ACTOR_SLOT, hook_far).is_ok()
        && m.mem_mut().write_u32(vt + FIND_SPOT_SLOT, hook_fs).is_ok()
        && m.mem_mut().write_u32(vt + CHECK_SLICE_SLOT, hook_cs).is_ok()
        && m.mem_mut().write_u32(vt + ENCROACHING_SLOT, hook_en).is_ok();
    let bases: Vec<String> = ["core.dll", "engine.dll", "r6engine.dll", "r6game.dll"]
        .iter()
        .filter_map(|d| m.module_handle(Some(d)).map(|b| format!("{d}={b:08x}")))
        .collect();
    eprintln!("[pawn-trace] move watch {} ({})", if ok { "on" } else { "failed" }, bases.join(" "));
    ok
}

/// R6Engine.dll's import slot for `appFailAssert` (build 412) and `PickActorAdjust`'s range.
const R6_IAT_FAIL_ASSERT: u32 = 0x4_9028;
const PICK_ACTOR_ADJUST: std::ops::Range<u32> = 0x2_6140..0x2_6800;
/// `AController::Destination`.
const DESTINATION: u32 = 0x480;
const CONTROLLER: u32 = 0x4ec;

struct AssertProbe {
    original: u32,
    r6engine: u32,
}

/// Wraps R6Engine's `appFailAssert` import: an assert inside `AR6Pawn::PickActorAdjust`
/// (lines 979/980, an exact touch) prints the pawn, the bumped actor and the destination with
/// their exact bits, then the original assert runs.
fn install_assert_probe(m: &mut Machine, r6: u32) {
    let Ok(original) = m.mem().read_u32(r6 + R6_IAT_FAIL_ASSERT) else { return };
    let hook = m.register_host("rs3", "PawnTrace_FailAssert", fail_assert_hook);
    m.set_ext(AssertProbe { original, r6engine: r6 });
    if m.mem_mut().write_u32(r6 + R6_IAT_FAIL_ASSERT, hook).is_ok() {
        m.forget_translations();
        eprintln!("[pawn-trace] PickActorAdjust assert probe on");
    }
}

fn fail_assert_hook(m: &mut Machine) -> Result<x86_jit::HostRet, x86_jit::ExecError> {
    let Some((original, r6)) = m.ext::<AssertProbe>().map(|p| (p.original, p.r6engine)) else {
        return Err(x86_jit::ExecError::Host("assert probe: no state".into()));
    };
    let ret = m.mem().read_u32(m.cpu().gpr[4])?;
    if PICK_ACTOR_ADJUST.contains(&ret.wrapping_sub(r6)) {
        let (pawn, ebp) = (m.cpu().gpr[6], m.cpu().gpr[5]);
        let other = m.mem().read_u32(ebp + 8).unwrap_or(0);
        let ctrl = m.mem().read_u32(pawn + CONTROLLER).unwrap_or(0);
        let v = |m: &Machine, a: u32| {
            let b: Vec<u32> = (0..3).map(|i| m.mem().read_u32(a + 4 * i).unwrap_or(0)).collect();
            format!(
                "{} {} {} ({:08x} {:08x} {:08x})",
                f32::from_bits(b[0]),
                f32::from_bits(b[1]),
                f32::from_bits(b[2]),
                b[0],
                b[1],
                b[2]
            )
        };
        eprintln!(
            "[pawn-trace] PickActorAdjust assert line {}: pawn {pawn:08x} class {:08x} loc {} radius {} | other {other:08x} class {:08x} loc {} radius {} physics {} | destination {}",
            m.arg(2)?,
            m.mem().read_u32(pawn + CLASS).unwrap_or(0),
            v(m, pawn + LOCATION),
            f32_at(m, pawn + COLLISION_RADIUS),
            m.mem().read_u32(other + CLASS).unwrap_or(0),
            v(m, other + LOCATION),
            f32_at(m, other + COLLISION_RADIUS),
            m.mem().read_u8(other + PHYSICS).unwrap_or(0),
            if ctrl == 0 { "none".into() } else { v(m, ctrl + DESTINATION) },
        );
    }
    m.cpu_mut().eip = original;
    Ok(x86_jit::HostRet::Jump)
}

/// One pawn's trace line. Rotation is the raw `FRotator` ints (65536 per turn).
#[allow(clippy::too_many_arguments)]
fn trace_line(
    frame: u64,
    name: &str,
    loc: [f32; 3],
    rot: [i32; 3],
    physics: u8,
    base: &str,
    vel: [f32; 3],
    acc: [f32; 3],
    col: (f32, f32),
    obj: u32,
) -> String {
    format!(
        "{frame} {name} loc {:.2} {:.2} {:.2} rot=({},{},{}) phys {physics} base {base} vel=({:.1},{:.1},{:.1}) acc {:.1} {:.1} {:.1} col {:.0} {:.0} obj {obj:08x}",
        loc[0], loc[1], loc[2], rot[0], rot[1], rot[2], vel[0], vel[1], vel[2], acc[0], acc[1], acc[2], col.0, col.1
    )
}

pub struct PawnTrace {
    out: std::io::BufWriter<std::fs::File>,
    every: u64,
    /// (object, class) of each pawn found.
    pawns: Vec<(u32, u32)>,
    is_pawn: HashMap<u32, bool>,
    names: HashMap<u32, String>,
    last_scan: Option<u64>,
    watch_tried: bool,
    assert_tried: bool,
}

/// `<file>[@<every>]`.
fn parse(spec: &str) -> (String, u64) {
    match spec.rsplit_once('@') {
        Some((f, n)) if n.parse::<u64>().is_ok_and(|n| n > 0) => (f.to_owned(), n.parse().unwrap()),
        _ => (spec.to_owned(), 10),
    }
}

impl PawnTrace {
    /// From `RS3_PAWN_TRACE`; `None` when unset or the file cannot be made.
    pub fn from_env() -> Option<PawnTrace> {
        let spec = std::env::var("RS3_PAWN_TRACE").ok()?;
        let (file, every) = parse(&spec);
        match std::fs::File::create(&file) {
            Ok(f) => {
                eprintln!("[pawn-trace] every {every} frames to {file}");
                Some(PawnTrace {
                    out: std::io::BufWriter::new(f),
                    every,
                    pawns: Vec::new(),
                    is_pawn: HashMap::new(),
                    names: HashMap::new(),
                    last_scan: None,
                    watch_tried: false,
                    assert_tried: false,
                })
            }
            Err(e) => {
                eprintln!("[pawn-trace] {file}: {e}");
                None
            }
        }
    }

    fn name(&mut self, m: &mut Machine, get_entry: u32, obj: u32) -> String {
        let Ok(index) = m.mem().read_u32(obj + NAME) else { return "?".into() };
        if let Some(n) = self.names.get(&index) {
            return n.clone();
        }
        let n = m
            .call(get_entry, &[index])
            .ok()
            .filter(|&e| e != 0)
            .and_then(|e| win_api::read_wstr(m, e + 0xc).ok())
            .unwrap_or_else(|| "?".into());
        self.names.insert(index, n.clone());
        n
    }

    /// Whether `class` is `Pawn` or derives from it.
    fn derives_from_pawn(&mut self, m: &mut Machine, get_entry: u32, class: u32) -> bool {
        if let Some(&v) = self.is_pawn.get(&class) {
            return v;
        }
        let mut c = class;
        let mut v = false;
        for _ in 0..32 {
            if c == 0 {
                break;
            }
            if self.name(m, get_entry, c) == "Pawn" {
                v = true;
                break;
            }
            c = m.mem().read_u32(c + SUPER).unwrap_or(0);
        }
        self.is_pawn.insert(class, v);
        v
    }

    fn scan(&mut self, m: &mut Machine, get_entry: u32, array: u32) {
        self.pawns.clear();
        let Some(data) = m.mem().read_u32(array).ok().filter(|&p| p != 0) else { return };
        let count = m.mem().read_u32(array + 4).unwrap_or(0).min(1 << 20);
        for i in 0..count {
            let Some(p) = m.mem().read_u32(data + 4 * i).ok().filter(|&p| p != 0) else { continue };
            let Some(class) = m.mem().read_u32(p + CLASS).ok().filter(|&c| c != 0) else { continue };
            if self.derives_from_pawn(m, get_entry, class) {
                self.pawns.push((p, class));
            }
        }
    }

    pub fn after_frame(&mut self, m: &mut Machine, frame: u64) {
        if !self.assert_tried && let Some(r6) = m.module_handle(Some("r6engine.dll")) {
            self.assert_tried = true;
            install_assert_probe(m, r6);
        }
        if !self.watch_tried && m.module_handle(Some("engine.dll")).is_some() {
            self.watch_tried = true;
            install_move_watch(m);
        }
        let lines = m.ext_mut::<MoveWatch>().map(|w| {
            w.frame = frame + 1;
            std::mem::take(&mut w.lines)
        });
        if let Some(lines) = lines {
            let get_entry = m
                .module_handle(Some("core.dll"))
                .and_then(|c| m.get_proc_address(c, "?GetEntry@FName@@SAPAUFNameEntry@@H@Z"));
            for mut l in lines {
                while let Some(i) = l.find("{{N:") {
                    let obj = u32::from_str_radix(&l[i + 4..i + 12], 16).unwrap_or(0);
                    let name = match (get_entry, obj) {
                        (_, 0) => "None".to_owned(),
                        (Some(g), o) => {
                            let class = m.mem().read_u32(o + CLASS).unwrap_or(0);
                            format!("{}({})", self.name(m, g, o), self.name(m, g, class))
                        }
                        (None, o) => format!("{o:08x}"),
                    };
                    l.replace_range(i..i + 14, &name);
                }
                let _ = writeln!(self.out, "{l}");
            }
        }
        if !frame.is_multiple_of(self.every) {
            return;
        }
        let Some(core) = m.module_handle(Some("core.dll")) else { return };
        let Some(array) = m.get_proc_address(core, "?GObjObjects@UObject@@0V?$TArray@PAVUObject@@@@A")
        else {
            return;
        };
        let Some(get_entry) = m.get_proc_address(core, "?GetEntry@FName@@SAPAUFNameEntry@@H@Z") else {
            return;
        };
        if self.last_scan.is_none_or(|s| frame >= s + RESCAN_FRAMES) {
            self.scan(m, get_entry, array);
            self.last_scan = Some(frame);
            let pawns: std::collections::HashSet<u32> = self.pawns.iter().map(|&(p, _)| p).collect();
            if let Some(w) = m.ext_mut::<MoveWatch>() {
                w.pawns = pawns;
            }
        }
        let pawns = self.pawns.clone();
        for (p, class) in pawns {
            if m.mem().read_u32(p + CLASS).ok() != Some(class) {
                continue;
            }
            let f = |m: &Machine, off: u32| f32::from_bits(m.mem().read_u32(p + off).unwrap_or(0));
            let v3 = |m: &Machine, off: u32| [f(m, off), f(m, off + 4), f(m, off + 8)];
            let (loc, vel, acc) = (v3(m, LOCATION), v3(m, VELOCITY), v3(m, ACCELERATION));
            let physics = m.mem().read_u8(p + PHYSICS).unwrap_or(0);
            let (radius, height) = (f(m, COLLISION_RADIUS), f(m, COLLISION_HEIGHT));
            let base = m.mem().read_u32(p + BASE).unwrap_or(0);
            let name = self.name(m, get_entry, p);
            let base_name = if base == 0 { "None".to_owned() } else { self.name(m, get_entry, base) };
            let rot = [0, 4, 8].map(|o| m.mem().read_u32(p + ROTATION + o).unwrap_or(0) as i32);
            let line = trace_line(frame, &name, loc, rot, physics, &base_name, vel, acc, (radius, height), p);
            let _ = writeln!(self.out, "{line}");
        }
        let _ = self.out.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::{parse, trace_line};

    #[test]
    fn trace_line_has_rotation_and_velocity() {
        let l = trace_line(10, "Rainbow_0", [1.0, 2.0, 3.0], [-100, 16384, 0], 1, "None", [4.0, 5.0, 6.5], [0.0; 3], (34.0, 80.0), 0xabc);
        assert!(l.contains("rot=(-100,16384,0)"), "{l}");
        assert!(l.contains("vel=(4.0,5.0,6.5)"), "{l}");
        assert!(l.starts_with("10 Rainbow_0 loc 1.00 2.00 3.00 "), "{l}");
    }

    #[test]
    fn the_spec_is_a_file_and_an_optional_frame_step() {
        assert_eq!(parse("/tmp/p.txt"), ("/tmp/p.txt".into(), 10));
        assert_eq!(parse("/tmp/p.txt@2"), ("/tmp/p.txt".into(), 2));
        assert_eq!(parse("/tmp/p@x"), ("/tmp/p@x".into(), 10));
        assert_eq!(parse("p.txt@0"), ("p.txt@0".into(), 10));
    }
}
