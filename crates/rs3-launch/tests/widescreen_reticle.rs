//! The widescreen reticle hooks on synthetic code laid out like 1.60 build 412 (headers with
//! build 412's numbers; code built with the assembler, `nop`s between):
//! - Engine.dll: `UCanvas::execUseVirtualSize`'s tail, whose `call` at +0x8a7c2 reaches
//!   `UCanvas::UseVirtualSize` at +0x89fd0 (thiscall, `bUse, X, Y`, `ret 0xc`) with the script
//!   frame in ESI;
//! - R6Weapons.dll: the weapon code whose `call` at +0x4269 reaches
//!   `AR6Reticule::UpdateReticule` at +0x3d70 (thiscall, `controller, accuracy`, `ret 8`).
//!
//! The fakes do what the natives do to the fields the hooks read: `UseVirtualSize` resets the
//! canvas stretch to 1, and `UpdateReticule` copies the controller's current reticle position
//! into the reticle's offsets. Class names come from a fake `FName::GetEntry`.

mod synth412;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use rs3_launch::reticle;
use synth412::{asm, header, nops};
use x86_jit::Machine;

const ENGINE: u32 = 0x1000_0000;
const R6W: u32 = 0x1100_0000;
const DATA: u32 = 0x2000_0000;

const USE_VSIZE: u32 = ENGINE + 0x89fd0;
/// `execUseVirtualSize`'s entry, and where the test enters it (the stretch between is `nop`s).
const EXEC_ENTRY: u32 = ENGINE + 0x8a700;
const EXEC_START: u32 = ENGINE + 0x8a780;
const VSIZE_CALL: u32 = ENGINE + 0x8a7c2;
const GET_ENTRY: u32 = ENGINE + 0x1000;
const UPDATE: u32 = R6W + 0x3d70;
/// `AR6Weapons::TickAuthoritative`'s entry, and where the test enters it.
const TICK_ENTRY: u32 = R6W + 0x4030;
const WEAPON_START: u32 = R6W + 0x4240;
const UPDATE_CALL: u32 = R6W + 0x4269;

/// Inputs of one `UseVirtualSize` call: bUse, X, Y.
const ARG_USE: u32 = DATA;
const ARG_X: u32 = DATA + 4;
const ARG_Y: u32 = DATA + 8;
const FRAME: u32 = DATA + 0x100;
const OBJ: u32 = DATA + 0x200;
const WEAPON: u32 = DATA + 0x300;
const CANVAS: u32 = DATA + 0x600;
const VIEWPORT: u32 = DATA + 0x800;
const CTRL: u32 = DATA + 0x900;
const CLASSES: u32 = DATA + 0x2000;
const NAMES: u32 = DATA + 0x4000;

const STRETCH_X: u32 = 0x94;
const STRETCH_Y: u32 = 0x98;
const OFFSET_X: u32 = 0x3a8;
const OFFSET_Y: u32 = 0x3ac;
const CUR_X: u32 = 0x874;
const CUR_Y: u32 = 0x878;

/// Class names by name index (index 0 unused).
const CLASS_NAMES: [&str; 6] = [
    "None",
    "R6WithWeaponDotReticule",
    "R6WithWeaponReticule",
    "R6Reticule",
    "R6CrossReticule",
    "R6CircleReticule",
];

/// A class's address: one per name index.
fn class(i: u32) -> u32 {
    CLASSES + i * 0x100
}

/// Each class's super class (by name index; 0: none).
const SUPERS: [u32; 6] = [0, 2, 3, 0, 3, 3];

fn f(x: f32) -> u32 {
    x.to_bits()
}

/// `nop`s until the code `a` holds (assembled at `start`) reaches `to`.
fn pad_to(a: &mut CodeAssembler, start: u32, to: u32) {
    while (a.assemble(u64::from(start)).unwrap().len() as u32) < to - start {
        a.nop().unwrap();
    }
}

/// `execUseVirtualSize`'s tail: the three arguments in its frame, the script frame in ESI and
/// the canvas in EDI, then build 412's instructions from +0x8a7b4 through the call (to `target`)
/// and the load after it. `y_from` is the frame slot the third argument is loaded from.
fn exec_tail_with(target: u32, y_from: i32) -> Vec<u8> {
    asm(EXEC_START, |a| {
        a.push(ebp).unwrap();
        a.mov(ebp, esp).unwrap();
        a.sub(esp, 0x20).unwrap();
        a.mov(esi, FRAME).unwrap();
        a.mov(edi, CANVAS).unwrap();
        for (from, disp) in [(ARG_USE, -0x18), (ARG_X, -0x14), (ARG_Y, 8)] {
            a.mov(eax, dword_ptr(from)).unwrap();
            a.mov(dword_ptr(ebp + disp), eax).unwrap();
        }
        pad_to(a, EXEC_START, ENGINE + 0x8a7b4);
        a.mov(eax, dword_ptr(ebp + 8)).unwrap();
        a.mov(ecx, dword_ptr(ebp + y_from)).unwrap();
        a.mov(edx, dword_ptr(ebp - 0x18)).unwrap();
        a.push(eax).unwrap();
        a.push(ecx).unwrap();
        a.push(edx).unwrap();
        a.mov(ecx, edi).unwrap();
        a.call(u64::from(target)).unwrap();
        a.mov(ecx, dword_ptr(ebp - 0xc)).unwrap();
        a.pop(edi).unwrap();
        a.pop(esi).unwrap();
        // The synthetic frame has no saved EDI/ESI: undo the two pops' effect on ESP and leave.
        a.mov(esp, ebp).unwrap();
        a.pop(ebp).unwrap();
        a.ret().unwrap();
    })
}

fn exec_tail() -> Vec<u8> {
    exec_tail_with(USE_VSIZE, -0x14)
}

/// The fake `UseVirtualSize`: the stretch back to 1, `ret 0xc`.
fn fake_use_vsize() -> Vec<u8> {
    asm(USE_VSIZE, |a| {
        for off in [STRETCH_X, STRETCH_Y] {
            a.mov(dword_ptr(ecx + off as i32), f(1.0)).unwrap();
        }
        a.ret_1(0xc).unwrap();
    })
}

/// The fake `FName::GetEntry(index)` (cdecl): `NAMES + index * 0x100`.
fn fake_get_entry() -> Vec<u8> {
    asm(GET_ENTRY, |a| {
        a.mov(eax, dword_ptr(esp + 4)).unwrap();
        a.shl(eax, 8).unwrap();
        a.add(eax, NAMES).unwrap();
        a.ret().unwrap();
    })
}

/// The fake `AR6Reticule::UpdateReticule(controller, accuracy)`: offsets from the controller.
fn fake_update() -> Vec<u8> {
    asm(UPDATE, |a| {
        a.mov(eax, dword_ptr(esp + 4)).unwrap();
        for (from, to) in [(CUR_X, OFFSET_X), (CUR_Y, OFFSET_Y)] {
            a.mov(edx, dword_ptr(eax + from as i32)).unwrap();
            a.mov(dword_ptr(ecx + to as i32), edx).unwrap();
        }
        a.ret_1(8).unwrap();
    })
}

/// The weapon code: ESI the weapon, EDI the controller, then build 412's instructions from
/// +0x4257 through the call (to `target`); the `je` lands on a `ret` at +0x426e. `instance` is
/// the weapon field the reticle is read from.
fn weapon_code_with(target: u32, instance: i32) -> Vec<u8> {
    asm(WEAPON_START, |a| {
        let mut out = a.create_label();
        a.mov(esi, WEAPON).unwrap();
        a.mov(edi, CTRL).unwrap();
        pad_to(a, WEAPON_START, R6W + 0x4257);
        a.mov(ecx, dword_ptr(esi + instance)).unwrap();
        a.test(ecx, ecx).unwrap();
        a.je(out).unwrap();
        a.mov(edx, dword_ptr(esi + 0x578)).unwrap();
        a.push(edx).unwrap();
        a.push(edi).unwrap();
        a.call(u64::from(target)).unwrap();
        a.set_label(&mut out).unwrap();
        a.ret().unwrap();
    })
}

fn weapon_code() -> Vec<u8> {
    weapon_code_with(UPDATE, 0x598)
}

fn machine() -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(ENGINE, 0x9_0000, Prot::RWX).unwrap();
    mem.map(R6W, 0x1_0000, Prot::RWX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    header(&mut mem, ENGINE, "Engine.dll");
    header(&mut mem, R6W, "R6Weapons.dll");
    nops(&mut mem, EXEC_ENTRY, EXEC_START);
    nops(&mut mem, TICK_ENTRY, WEAPON_START);
    mem.write_bytes(USE_VSIZE, &fake_use_vsize()).unwrap();
    mem.write_bytes(EXEC_START, &exec_tail()).unwrap();
    mem.write_bytes(GET_ENTRY, &fake_get_entry()).unwrap();
    mem.write_bytes(UPDATE, &fake_update()).unwrap();
    mem.write_bytes(WEAPON_START, &weapon_code()).unwrap();
    for (i, name) in CLASS_NAMES.iter().enumerate() {
        let i = i as u32;
        // UObject::Name, UField::SuperField.
        mem.write_u32(class(i) + 0x20, i).unwrap();
        let sup = SUPERS[i as usize];
        mem.write_u32(class(i) + 0x2c, if sup == 0 { 0 } else { class(sup) }).unwrap();
        let wide: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        mem.write_bytes(NAMES + i * 0x100 + 0xc, &wide).unwrap();
    }
    mem.write_u32(FRAME + 8, OBJ).unwrap();
    mem.write_u32(CANVAS + 0x7c, VIEWPORT).unwrap();
    mem.write_u32(VIEWPORT + 0xa4, 1920).unwrap();
    mem.write_u32(VIEWPORT + 0xa8, 1080).unwrap();
    mem.write_u32(WEAPON + 0x598, OBJ).unwrap();
    mem.write_u32(WEAPON + 0x578, f(0.5)).unwrap();
    mem.write_u32(CTRL + CUR_X, f(960.0)).unwrap();
    mem.write_u32(CTRL + CUR_Y, f(540.0)).unwrap();
    Machine::new(mem).unwrap()
}

fn f32_at(m: &Machine, a: u32) -> f32 {
    f32::from_bits(m.mem().read_u32(a).unwrap())
}

fn set_class(m: &mut Machine, i: u32) {
    m.mem_mut().write_u32(OBJ + 0x24, class(i)).unwrap();
}

/// One `UseVirtualSize(b_use, 0, 0)` through the exec tail.
fn draw(m: &mut Machine, b_use: bool) {
    m.mem_mut().write_u32(ARG_USE, u32::from(b_use)).unwrap();
    m.mem_mut().write_u32(ARG_X, 0).unwrap();
    m.mem_mut().write_u32(ARG_Y, 0).unwrap();
    m.mem_mut().write_u32(CANVAS + STRETCH_X, f(7.0)).unwrap();
    m.mem_mut().write_u32(CANVAS + STRETCH_Y, f(7.0)).unwrap();
    m.call(EXEC_START, &[0]).unwrap();
}

fn update(m: &mut Machine) {
    m.call(WEAPON_START, &[]).unwrap();
}

fn installed() -> Machine {
    let mut m = machine();
    assert!(reticle::install(&mut m, ENGINE, R6W, GET_ENTRY).unwrap());
    m
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn a_weapon_reticle_draw_takes_the_hud_scale() {
    let mut m = installed();
    set_class(&mut m, 1); // R6WithWeaponDotReticule, a subclass of R6WithWeaponReticule
    draw(&mut m, false);
    assert_eq!(f32_at(&m, CANVAS + STRETCH_X), 2.25);
    assert_eq!(f32_at(&m, CANVAS + STRETCH_Y), 2.25);
    assert_eq!(reticle::stats(&m).unwrap().draws, 1);
}

#[test]
fn a_virtual_size_draw_and_other_objects_keep_the_engine_stretch() {
    let mut m = installed();
    set_class(&mut m, 1);
    draw(&mut m, true);
    assert_eq!(f32_at(&m, CANVAS + STRETCH_X), 1.0, "UseVirtualSize(true): the engine's own");
    set_class(&mut m, 5); // R6CircleReticule: an optic reticle
    draw(&mut m, false);
    assert_eq!(f32_at(&m, CANVAS + STRETCH_X), 1.0);
    assert_eq!(reticle::stats(&m).unwrap().draws, 0);
}

#[test]
fn before_any_reticle_draw_the_offsets_stay_in_pixels() {
    let mut m = installed();
    set_class(&mut m, 2);
    update(&mut m);
    assert_eq!((f32_at(&m, OBJ + OFFSET_X), f32_at(&m, OBJ + OFFSET_Y)), (960.0, 540.0));
}

#[test]
fn after_a_draw_the_weapon_offsets_are_in_hud_units() {
    let mut m = installed();
    set_class(&mut m, 2);
    draw(&mut m, false);
    update(&mut m);
    // 960 / 2.25 - (1920 / 640 + 0.5), 540 / 2.25 - (1080 / 480 + 0.5).
    let (x, y) = (f32_at(&m, OBJ + OFFSET_X), f32_at(&m, OBJ + OFFSET_Y));
    assert!(close(x, 960.0 / 2.25 - 3.5) && close(y, 237.25), "{x} {y}");
    assert_eq!(reticle::stats(&m).unwrap().updates, 1);
    // The controller keeps pixels: auto-aim and the firing direction read it.
    assert_eq!(f32_at(&m, CTRL + CUR_X), 960.0);
}

#[test]
fn the_cross_reticle_has_no_centre_nudge() {
    let mut m = installed();
    set_class(&mut m, 4);
    draw(&mut m, false);
    update(&mut m);
    let (x, y) = (f32_at(&m, OBJ + OFFSET_X), f32_at(&m, OBJ + OFFSET_Y));
    assert!(close(x, 960.0 / 2.25) && close(y, 240.0), "{x} {y}");
}

#[test]
fn a_zero_controller_position_means_the_viewport_centre() {
    let mut m = installed();
    set_class(&mut m, 2);
    draw(&mut m, false);
    m.mem_mut().write_u32(CTRL + CUR_X, 0).unwrap();
    m.mem_mut().write_u32(CTRL + CUR_Y, 0).unwrap();
    update(&mut m);
    let (x, y) = (f32_at(&m, OBJ + OFFSET_X), f32_at(&m, OBJ + OFFSET_Y));
    assert!(close(x, 960.0 / 2.25 - 3.5) && close(y, 237.25), "{x} {y}");
}

#[test]
fn another_reticle_class_keeps_its_pixel_offsets() {
    let mut m = installed();
    set_class(&mut m, 2);
    draw(&mut m, false);
    set_class(&mut m, 5);
    update(&mut m);
    assert_eq!((f32_at(&m, OBJ + OFFSET_X), f32_at(&m, OBJ + OFFSET_Y)), (960.0, 540.0));
    assert_eq!(reticle::stats(&m).unwrap().updates, 0);
}

/// The two call sites' bytes.
fn calls(m: &Machine) -> Vec<u8> {
    let mut v = vec![0u8; 10];
    m.mem().read_bytes(VSIZE_CALL, &mut v[..5]).unwrap();
    m.mem().read_bytes(UPDATE_CALL, &mut v[5..]).unwrap();
    v
}

/// A change made to a test machine before the hook is installed.
type Change = Box<dyn Fn(&mut Machine)>;

#[test]
fn other_code_at_either_site_or_another_build_installs_nothing() {
    let changes: [(&str, Change); 6] = [
        ("Engine's header", Box::new(|m: &mut Machine| synth412::restamp(m.mem_mut(), ENGINE))),
        ("R6Weapons' header", Box::new(|m: &mut Machine| synth412::restamp(m.mem_mut(), R6W))),
        ("UseVirtualSize elsewhere", Box::new(|m: &mut Machine| m.mem_mut().write_bytes(EXEC_START, &exec_tail_with(USE_VSIZE + 0x10, -0x14)).unwrap())),
        ("another frame slot", Box::new(|m: &mut Machine| m.mem_mut().write_bytes(EXEC_START, &exec_tail_with(USE_VSIZE, -0x10)).unwrap())),
        ("UpdateReticule elsewhere", Box::new(|m: &mut Machine| m.mem_mut().write_bytes(WEAPON_START, &weapon_code_with(UPDATE + 0x10, 0x598)).unwrap())),
        ("another weapon field", Box::new(|m: &mut Machine| m.mem_mut().write_bytes(WEAPON_START, &weapon_code_with(UPDATE, 0x59c)).unwrap())),
    ];
    for (what, change) in &changes {
        let mut m = machine();
        change(&mut m);
        let before = calls(&m);
        assert!(!reticle::install(&mut m, ENGINE, R6W, GET_ENTRY).unwrap(), "{what}");
        assert!(reticle::stats(&m).is_none(), "{what}");
        assert_eq!(calls(&m), before, "{what}: both calls left alone");
    }
}
