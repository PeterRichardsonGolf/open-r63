//! `AR6Pawn::PickActorAdjust` (R6Engine.dll build 412, +0x26140) run translated on synthetic
//! pawns. It is what `R6AIController.NotifyBump` calls, and 1.60 asserts in it
//! (`fAdjustDistLeft>0.f`, `fAdjustDistRight>0.f`) when the bumped actor's offset across the
//! move direction is not inside the summed collision radii. The function first tests that
//! offset's absolute value against the radii and returns 1 when it is outside, so on the
//! original the asserts can only fire on an exact touch. Game-gated: the code under test is
//! the player's own `R6Engine.dll`.

use std::path::PathBuf;

use guest_mem::{GuestMemory, Prot};
use win_api::ProcessConfig;
use x86_jit::Machine;

const DATA: u32 = 0x0100_0000;
const DATA_LEN: u32 = 0x1_0000;
const STACK: u32 = 0x0200_0000;
const STACK_LEN: u32 = 0x1_0000;

const PAWN: u32 = DATA + 0x1000;
const OTHER: u32 = DATA + 0x2000;
const CONTROLLER: u32 = DATA + 0x3000;
const LEVEL: u32 = DATA + 0x4000;
const VTABLE: u32 = DATA + 0x5000;
const STUBS: u32 = DATA + 0x6000;
/// Set to 1 by the `appFailAssert` stub; the line number it was given goes next to it.
const FAILED: u32 = DATA + 0x7000;

/// RVAs in R6Engine.dll build 412.
const PICK_ACTOR_ADJUST: u32 = 0x26140;
const IAT_VECTOR_SIZE: u32 = 0x4900c;
const IAT_FAIL_ASSERT: u32 = 0x49028;
/// `FVector::FVector0` (data import): pointed at 12 zero bytes.
const IAT_VECTOR0: u32 = 0x490dc;

/// Actor and controller fields the function reads (1.60 layout).
const PHYSICS: u32 = 0x2c;
const COLLISION_RADIUS: u32 = 0xf8;
const COLLISION_HEIGHT: u32 = 0xfc;
const LOCATION: u32 = 0x234;
const XLEVEL: u32 = 0x328;
const CONTROLLER_FIELD: u32 = 0x4ec;
const DESTINATION: u32 = 0x480;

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
    g.join("system/R6Engine.dll").is_file().then_some(g)
}

/// Guest stubs for the two imports the no-overlap path can reach, and a level whose
/// `SingleLineCheck` (vtable +0xcc, thiscall, 8 argument words) hits nothing.
fn stubs() -> Vec<u8> {
    let mut c = Vec::new();
    // +0: FVector::Size (thiscall): sqrt(x*x + y*y + z*z)
    c.extend([0xD9, 0x01, 0xD8, 0xC8]); // fld [ecx]; fmul st0, st0
    c.extend([0xD9, 0x41, 0x04, 0xD8, 0xC8, 0xDE, 0xC1]); // fld [ecx+4]; fmul; faddp
    c.extend([0xD9, 0x41, 0x08, 0xD8, 0xC8, 0xDE, 0xC1]); // fld [ecx+8]; fmul; faddp
    c.extend([0xD9, 0xFA, 0xC3]); // fsqrt; ret
    while c.len() < 0x40 {
        c.push(0xCC);
    }
    // +0x40: appFailAssert(expr, file, line) (cdecl): FAILED = 1, FAILED+4 = line
    c.push(0xC7);
    c.push(0x05);
    c.extend(FAILED.to_le_bytes());
    c.extend(1u32.to_le_bytes()); // mov dword [FAILED], 1
    c.extend([0x8B, 0x44, 0x24, 0x0C]); // mov eax, [esp+0xc]
    c.push(0xA3);
    c.extend((FAILED + 4).to_le_bytes()); // mov [FAILED+4], eax
    c.push(0xC3);
    while c.len() < 0x80 {
        c.push(0xCC);
    }
    // +0x80: ULevel::SingleLineCheck: returns 1 (no hit), Hit untouched.
    c.extend([0xB8, 1, 0, 0, 0, 0xC2, 0x20, 0x00]); // mov eax, 1; ret 0x20
    // +0xc0: FVector0, zeros.
    c.resize(0xd0, 0);
    c
}

fn put_f32(m: &mut Machine, a: u32, v: f32) {
    m.mem_mut().write_u32(a, v.to_bits()).unwrap();
}

/// Runs PickActorAdjust for a pawn at the origin heading to `dest`, bumping `other`.
/// Returns (result, the assert line if one fired).
fn pick(game: &std::path::Path, dest: [f32; 2], other: [f32; 2], radii: (f32, f32)) -> (u32, Option<u32>) {
    pick_with(game, dest, other, radii, false)
}

/// As [`pick`], with or without the exact-touch fix.
fn pick_with(
    game: &std::path::Path,
    dest: [f32; 2],
    other: [f32; 2],
    radii: (f32, f32),
    fix: bool,
) -> (u32, Option<u32>) {
    let bytes = std::fs::read(game.join("system/R6Engine.dll")).unwrap();
    let mut mem = GuestMemory::new().unwrap();
    let img = pe_loader::load_image(&mut mem, "R6Engine.dll", &bytes).unwrap();
    mem.map(DATA, DATA_LEN, Prot::RWX).unwrap();
    mem.map(STACK, STACK_LEN, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    let dir = root().join(".run/tests/pick-actor-adjust");
    let _ = std::fs::create_dir_all(&dir);
    win_api::install(&mut m, ProcessConfig::new(game, &dir));
    let base = img.base;
    m.mem_mut().write_bytes(STUBS, &stubs()).unwrap();
    m.mem_mut().write_u32(base + IAT_VECTOR_SIZE, STUBS).unwrap();
    m.mem_mut().write_u32(base + IAT_FAIL_ASSERT, STUBS + 0x40).unwrap();
    m.mem_mut().write_u32(base + IAT_VECTOR0, STUBS + 0xc0).unwrap();
    m.mem_mut().write_u32(VTABLE + 0xcc, STUBS + 0x80).unwrap();
    m.mem_mut().write_u32(LEVEL, VTABLE).unwrap();

    m.mem_mut().write_u8(PAWN + PHYSICS, 1).unwrap(); // PHYS_Walking
    put_f32(&mut m, PAWN + COLLISION_RADIUS, radii.0);
    put_f32(&mut m, PAWN + COLLISION_HEIGHT, 80.0);
    m.mem_mut().write_u32(PAWN + XLEVEL, LEVEL).unwrap();
    m.mem_mut().write_u32(PAWN + CONTROLLER_FIELD, CONTROLLER).unwrap();
    put_f32(&mut m, CONTROLLER + DESTINATION, dest[0]);
    put_f32(&mut m, CONTROLLER + DESTINATION + 4, dest[1]);
    put_f32(&mut m, OTHER + COLLISION_RADIUS, radii.1);
    put_f32(&mut m, OTHER + LOCATION, other[0]);
    put_f32(&mut m, OTHER + LOCATION + 4, other[1]);

    if fix {
        assert!(rs3_launch::pickadjust::install(&mut m, base).unwrap(), "R6Engine.dll is build 412");
    }
    let c = m.cpu_mut();
    c.gpr[4] = STACK + 0x8000;
    c.fpu.cw = 0x027f; // 53-bit precision, round to nearest: how the game runs
    let r = m.call_this(base + PICK_ACTOR_ADJUST, PAWN, &[OTHER]).unwrap();
    let failed = m.mem().read_u32(FAILED).unwrap() == 1;
    (r, failed.then(|| m.mem().read_u32(FAILED + 4).unwrap()))
}

#[test]
fn an_actor_beyond_the_radii_on_either_side_returns_1_without_an_assert() {
    let Some(g) = game() else { return };
    // Heading +X; the other pawn 80 units to one side, radii 36 + 36 = 72.
    for side in [80.0f32, -80.0] {
        let (r, failed) = pick(&g, [100.0, 0.0], [10.0, side], (36.0, 36.0));
        assert_eq!(failed, None, "other at y = {side}: assert at line {failed:?}");
        assert_eq!(r, 1, "other at y = {side}");
    }
    // A diagonal heading, the other pawn well out to each side.
    for side in [1.0f32, -1.0] {
        let (r, failed) = pick(&g, [100.0, 100.0], [100.0 * side, -100.0 * side], (36.0, 60.0));
        assert_eq!(failed, None, "diagonal, side {side}: assert at line {failed:?}");
        assert_eq!(r, 1, "diagonal, side {side}");
    }
}

#[test]
fn an_actor_inside_the_radii_takes_the_adjust_path_without_an_assert() {
    let Some(g) = game() else { return };
    for side in [30.0f32, -30.0, 0.5, -0.5] {
        let (_, failed) = pick(&g, [100.0, 0.0], [50.0, side], (36.0, 36.0));
        assert_eq!(failed, None, "other at y = {side}: assert at line {failed:?}");
    }
}

/// What 1.60 does on an exact touch: the offset equals the summed radii, the outside test
/// (`|offset| > radii`) lets it through, and one side's room is zero. Line 979 is the left
/// assert, 980 the right one (the crash seen in an observer run).
#[test]
fn an_exact_touch_asserts_as_the_original_does() {
    let Some(g) = game() else { return };
    let (_, failed) = pick(&g, [100.0, 0.0], [10.0, -72.0], (36.0, 36.0));
    assert_eq!(failed, Some(980), "touching on the right");
    let (_, failed) = pick(&g, [100.0, 0.0], [10.0, 72.0], (36.0, 36.0));
    assert_eq!(failed, Some(979), "touching on the left");
}

/// With the fix an exact touch counts as not in the way (returns 1, as a hair further out
/// does) and nothing asserts; the other paths are unchanged.
#[test]
fn with_the_fix_an_exact_touch_returns_1_without_an_assert() {
    let Some(g) = game() else { return };
    for side in [-72.0f32, 72.0] {
        let (r, failed) = pick_with(&g, [100.0, 0.0], [10.0, side], (36.0, 36.0), true);
        assert_eq!(failed, None, "touching at y = {side}");
        assert_eq!(r, 1, "touching at y = {side}");
    }
    for side in [80.0f32, -80.0] {
        assert_eq!(pick_with(&g, [100.0, 0.0], [10.0, side], (36.0, 36.0), true), (1, None));
    }
    for side in [30.0f32, -30.0, 0.5, -0.5] {
        let fixed = pick_with(&g, [100.0, 0.0], [50.0, side], (36.0, 36.0), true);
        assert_eq!(fixed, pick(&g, [100.0, 0.0], [50.0, side], (36.0, 36.0)), "inside at y = {side}");
    }
}
