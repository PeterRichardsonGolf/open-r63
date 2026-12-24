//! `APawn::Reachable` (Engine.dll build 412, +0xebe70) run translated on a synthetic pawn
//! that can crouch, against a fake level. With PHYS_None the reachability test itself is
//! skipped, so all that runs is the crouch test around it: `Crouch(1)`, then `UnCrouch(1)`,
//! two `ULevel::FarMoveActor` test moves (level vtable +0x9c).
//!
//! In a game, `FarMoveActor` runs `FindSpot` on the crouched spot. When the crouched box is
//! wider than the standing one (ECT's pawns: crouch radius 37 against 36) and the pawn
//! stands within a unit of a wall, the crouched box overlaps the wall and `FindSpot` places
//! it higher instead of lower. `UnCrouch` then raises the pawn by the full height difference
//! from there, so the test leaves the pawn above the floor. The fake level's `FarMoveActor`
//! does what `FindSpot` did in an observer run: a crouch move (down, checked) ends 16.6
//! above the asked spot. Game-gated: the code under test is the player's own `Engine.dll`.

use std::path::PathBuf;

use guest_mem::{GuestMemory, Prot};
use win_api::ProcessConfig;
use x86_jit::{ExecError, HostRet, Machine};

const DATA: u32 = 0x0100_0000;
const DATA_LEN: u32 = 0x1_0000;
const STACK: u32 = 0x0200_0000;
const STACK_LEN: u32 = 0x1_0000;

const PAWN: u32 = DATA + 0x1000;
const LEVEL: u32 = DATA + 0x2000;
const LEVEL_VTABLE: u32 = DATA + 0x3000;
const PAWN_VTABLE: u32 = DATA + 0x4000;
const DEFAULTS: u32 = DATA + 0x5000;
const VOLUME: u32 = DATA + 0x6000;
const STUBS: u32 = DATA + 0x7000;
const CLASS: u32 = DATA + 0x8000;

/// RVAs in Engine.dll build 412.
const REACHABLE: u32 = 0xe_be70;
const IAT_IS_A: u32 = 0x22_902c;
const IAT_GET_CLASS: u32 = 0x22_926c;
const IAT_GET_DEFAULT_OBJECT: u32 = 0x22_927c;
const IAT_FAIL_ASSERT: u32 = 0x22_918c;
const IAT_VECTOR0: u32 = 0x22_917c;

/// Fields the crouch test reads (1.60 layout).
const CLASS_FIELD: u32 = 0x24;
const COLLISION_RADIUS: u32 = 0xf8;
const COLLISION_HEIGHT: u32 = 0xfc;
const PHYSICS_VOLUME: u32 = 0x164;
const LOCATION: u32 = 0x234;
const XLEVEL: u32 = 0x328;
const PAWN_FLAGS: u32 = 0x3e0;
const CROUCH_HEIGHT: u32 = 0x454;
const CROUCH_RADIUS: u32 = 0x458;
/// `bCanCrouch`.
const CAN_CROUCH: u32 = 0x80;

const START: [f32; 3] = [-1210.21, -1646.35, 53.65];
/// How far above the asked spot the fake `FindSpot` leaves a crouch move.
const WALL_LIFT: f32 = 16.608;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let g = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"));
    g.join("system/Engine.dll").is_file().then_some(g)
}

/// The fake level's behaviour and what it saw.
#[derive(Default)]
struct Level {
    /// A checked move down ends this far above the asked spot (FindSpot beside a wall).
    wall_lift: f32,
    /// A checked move up fails (no room to stand).
    no_room_up: bool,
    /// (asked z, bNoCheck, result) per call.
    calls: Vec<(f32, u32, u32)>,
}

fn f32_at(m: &Machine, a: u32) -> f32 {
    f32::from_bits(m.mem().read_u32(a).unwrap())
}

fn put_f32(m: &mut Machine, a: u32, v: f32) {
    m.mem_mut().write_u32(a, v.to_bits()).unwrap();
}

/// `ULevel::FarMoveActor(Actor, FVector, bTest, bNoCheck, bAttachedMove, bExtraNoCheck)`,
/// thiscall, `ret 0x20`.
fn far_move_actor(m: &mut Machine) -> Result<HostRet, ExecError> {
    let actor = m.arg(0)?;
    let to = [f32::from_bits(m.arg(1)?), f32::from_bits(m.arg(2)?), f32::from_bits(m.arg(3)?)];
    let no_check = m.arg(5)?;
    let z = f32_at(m, actor + LOCATION + 8);
    let level = m.ext::<Level>().expect("level");
    let (lift, no_room_up) = (level.wall_lift, level.no_room_up);
    let (result, end_z) = if no_check != 0 {
        (1, to[2])
    } else if to[2] < z {
        (1, to[2] + lift)
    } else if no_room_up {
        (0, z)
    } else {
        (1, to[2])
    };
    if result == 1 {
        put_f32(m, actor + LOCATION, to[0]);
        put_f32(m, actor + LOCATION + 4, to[1]);
        put_f32(m, actor + LOCATION + 8, end_z);
    }
    m.ext_mut::<Level>().expect("level").calls.push((to[2], no_check, result));
    m.set_eax(result);
    Ok(HostRet::RetN(0x20))
}

fn stubs() -> Vec<u8> {
    let mut c = Vec::new();
    // +0x00: UObject::IsA (thiscall, 1 arg): no.
    c.extend([0x31, 0xC0, 0xC2, 0x04, 0x00]); // xor eax, eax; ret 4
    c.resize(0x10, 0xCC);
    // +0x10: UObject::GetClass: returns the object's class field.
    c.extend([0x8B, 0x41, 0x24, 0xC3]);
    c.resize(0x20, 0xCC);
    // +0x20: UClass::GetDefaultObject: returns DEFAULTS.
    c.push(0xB8);
    c.extend(DEFAULTS.to_le_bytes());
    c.push(0xC3);
    c.resize(0x30, 0xCC);
    // +0x30: the pawn's vtable +0x18c (thiscall, an FVector by value): ret 0xc
    c.extend([0xC2, 0x0C, 0x00]);
    c.resize(0x40, 0xCC);
    // +0x40: appFailAssert: int3 (a failed check stops the run)
    c.push(0xCC);
    c.resize(0x50, 0);
    // +0x50: FVector0, zeros.
    c.resize(0x60, 0);
    c
}

struct Run {
    end: [f32; 3],
    size: (f32, f32),
    calls: Vec<(f32, u32, u32)>,
}

/// Runs `Reachable` once for a standing pawn (radius 36, height 80, crouch 37 x 60) at
/// `START`, with or without the crouch-test fix.
fn reachable(game: &std::path::Path, level: Level, fix: bool) -> Run {
    reachable_n(game, level, fix, 1)
}

/// As [`reachable`], `times` tests in a row (an AI asks several per tick).
fn reachable_n(game: &std::path::Path, level: Level, fix: bool, times: usize) -> Run {
    // The backend the game itself would pick (native by default on Linux x86-64, `RS3_EXEC=jit` or
    // a machine that refuses native: the JIT) runs the original; natively, one identity guest at a
    // time in this process.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    let choice = rs3_launch::backend::choice_from_env(Default::default());
    let probe = if choice == rs3_launch::backend::Choice::Jit { Ok(()) } else { x86_jit::native::probe() };
    let native = rs3_launch::backend::pick(choice, probe).0 == x86_jit::ExecMode::Native;
    let bytes = std::fs::read(game.join("system/Engine.dll")).unwrap();
    let mut mem = if native { GuestMemory::new_identity() } else { GuestMemory::new() }.unwrap();
    let img = pe_loader::load_image(&mut mem, "Engine.dll", &bytes).unwrap();
    mem.map(DATA, DATA_LEN, Prot::RWX).unwrap();
    mem.map(STACK, STACK_LEN, Prot::RW).unwrap();
    let mut m = if native { Machine::new_native(mem) } else { Machine::new(mem) }.unwrap();
    let dir = root().join(".run/tests/reachable-crouch");
    let _ = std::fs::create_dir_all(&dir);
    win_api::install(&mut m, ProcessConfig::new(game, &dir));
    let base = img.base;
    m.mem_mut().write_bytes(STUBS, &stubs()).unwrap();
    for (iat, stub) in [
        (IAT_IS_A, 0x00),
        (IAT_GET_CLASS, 0x10),
        (IAT_GET_DEFAULT_OBJECT, 0x20),
        (IAT_FAIL_ASSERT, 0x40),
        (IAT_VECTOR0, 0x50),
    ] {
        m.mem_mut().write_u32(base + iat, STUBS + stub).unwrap();
    }
    m.set_ext(level);
    let far = m.register_host("test", "FarMoveActor", far_move_actor);
    m.mem_mut().write_u32(LEVEL_VTABLE + 0x9c, far).unwrap();
    m.mem_mut().write_u32(LEVEL, LEVEL_VTABLE).unwrap();
    m.mem_mut().write_u32(PAWN_VTABLE + 0x18c, STUBS + 0x30).unwrap();

    m.mem_mut().write_u32(PAWN, PAWN_VTABLE).unwrap();
    m.mem_mut().write_u32(PAWN + CLASS_FIELD, CLASS).unwrap();
    put_f32(&mut m, PAWN + COLLISION_RADIUS, 36.0);
    put_f32(&mut m, PAWN + COLLISION_HEIGHT, 80.0);
    put_f32(&mut m, PAWN + CROUCH_RADIUS, 37.0);
    put_f32(&mut m, PAWN + CROUCH_HEIGHT, 60.0);
    for (i, v) in START.iter().enumerate() {
        put_f32(&mut m, PAWN + LOCATION + 4 * i as u32, *v);
    }
    m.mem_mut().write_u32(PAWN + PHYSICS_VOLUME, VOLUME).unwrap();
    m.mem_mut().write_u32(PAWN + XLEVEL, LEVEL).unwrap();
    m.mem_mut().write_u32(PAWN + PAWN_FLAGS, CAN_CROUCH).unwrap();
    put_f32(&mut m, DEFAULTS + COLLISION_RADIUS, 36.0);
    put_f32(&mut m, DEFAULTS + COLLISION_HEIGHT, 80.0);

    if fix {
        assert!(rs3_launch::crouchtest::install(&mut m, base).unwrap(), "Engine.dll is build 412");
    }
    let c = m.cpu_mut();
    c.gpr[4] = STACK + 0x8000;
    c.fpu.cw = 0x027f;
    let dest = [-1300.0f32, -1646.35, 53.65];
    for _ in 0..times {
        let r = m
            .call_this(base + REACHABLE, PAWN, &[dest[0].to_bits(), dest[1].to_bits(), dest[2].to_bits(), 0])
            .unwrap();
        assert_eq!(r, 0, "PHYS_None reaches nothing");
    }
    let end = [f32_at(&m, PAWN + LOCATION), f32_at(&m, PAWN + LOCATION + 4), f32_at(&m, PAWN + LOCATION + 8)];
    let size = (f32_at(&m, PAWN + COLLISION_RADIUS), f32_at(&m, PAWN + COLLISION_HEIGHT));
    let calls = std::mem::take(&mut m.ext_mut::<Level>().unwrap().calls);
    Run { end, size, calls }
}

/// What 1.60 does: crouch down 20 (lifted 16.6 by the wall), stand up 20, so the pawn ends
/// 16.6 above where it stood. Two such tests in one tick (pointReachable, then a path
/// search) make the +40 seen on stuck squad members.
#[test]
fn the_original_crouch_test_beside_a_wall_leaves_the_pawn_higher() {
    let Some(g) = game() else { return };
    let run = reachable(&g, Level { wall_lift: WALL_LIFT, ..Level::default() }, false);
    assert_eq!(run.calls.len(), 2, "Crouch and UnCrouch each move once: {:?}", run.calls);
    assert!((run.end[2] - (START[2] + WALL_LIFT)).abs() < 0.01, "ended at {:?}", run.end);
    assert_eq!(run.size, (36.0, 80.0));
}

#[test]
fn with_the_fix_the_crouch_test_beside_a_wall_leaves_the_pawn_where_it_stood() {
    let Some(g) = game() else { return };
    let run = reachable(&g, Level { wall_lift: WALL_LIFT, ..Level::default() }, true);
    assert_eq!(run.end, START, "moves: {:?}", run.calls);
    assert_eq!(run.size, (36.0, 80.0));
}

/// No wall: the two moves undo each other and the fix adds no third one.
#[test]
fn with_the_fix_a_clean_crouch_test_moves_the_pawn_only_twice() {
    let Some(g) = game() else { return };
    for fix in [false, true] {
        let run = reachable(&g, Level::default(), fix);
        assert_eq!(run.end, START, "fix {fix}: {:?}", run.calls);
        assert_eq!(run.calls.len(), 2, "fix {fix}: {:?}", run.calls);
        assert_eq!(run.size, (36.0, 80.0), "fix {fix}");
    }
}

/// No room to stand back up: 1.60 leaves the pawn crouched-size and 20 down (without
/// `bIsCrouched`); the fix restores its size and spot.
#[test]
fn with_the_fix_a_failed_uncrouch_restores_size_and_spot() {
    let Some(g) = game() else { return };
    let original = reachable(&g, Level { no_room_up: true, ..Level::default() }, false);
    assert_eq!(original.size, (37.0, 60.0), "1.60 keeps the crouched size");
    assert!((original.end[2] - (START[2] - 20.0)).abs() < 0.01, "1.60 ends at {:?}", original.end);
    let fixed = reachable(&g, Level { no_room_up: true, ..Level::default() }, true);
    assert_eq!(fixed.end, START, "moves: {:?}", fixed.calls);
    assert_eq!(fixed.size, (36.0, 80.0));
}

/// The lifts add up: a pawn standing beside a crate side, asked a few tests in a row (an ECT
/// squad member asks up to 14 a tick), climbs the crate's height on 1.60. This is how squad
/// members end up on top of crates. With the fix it stays on the floor.
#[test]
fn repeated_crouch_tests_beside_a_wall_climb_it_unless_fixed() {
    let Some(g) = game() else { return };
    let original = reachable_n(&g, Level { wall_lift: WALL_LIFT, ..Level::default() }, false, 7);
    assert!(
        (original.end[2] - (START[2] + 7.0 * WALL_LIFT)).abs() < 0.05,
        "1.60 climbs 7 x 16.6: ended at {:?}",
        original.end
    );
    let fixed = reachable_n(&g, Level { wall_lift: WALL_LIFT, ..Level::default() }, true, 7);
    assert_eq!(fixed.end, START);
}
