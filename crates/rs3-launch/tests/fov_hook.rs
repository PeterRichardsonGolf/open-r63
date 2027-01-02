//! The horizontal-FOV setting on synthetic guest memory laid out like 1.60: a player
//! controller whose class holds the default properties, and the `Canvas.DrawActor` default
//! display-FOV load in `Engine.dll` (a header with build 412's numbers; code built with the
//! assembler).

mod synth412;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use rs3_launch::fov;
use x86_jit::Machine;

const DATA: u32 = 0x2000_0000;
const CTRL: u32 = DATA + 0x1000;
const CLASS: u32 = DATA + 0x2000;
const DEFAULTS: u32 = DATA + 0x3000;
const OTHER_CLASS: u32 = DATA + 0x4000;
const OTHER_CTRL: u32 = DATA + 0x5000;
const FOV_ANGLE: u32 = 0x3b0;
const DESIRED: u32 = 0x560;
const DEFAULT: u32 = 0x564;

fn machine() -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(DATA, 0x10000, Prot::RW).unwrap();
    Machine::new(mem).unwrap()
}

fn put(m: &mut Machine, at: u32, v: f32) {
    m.mem_mut().write_u32(at, v.to_bits()).unwrap();
}

fn get(m: &Machine, at: u32) -> f32 {
    f32::from_bits(m.mem().read_u32(at).unwrap())
}

/// A controller of class `CLASS` whose defaults and fields all hold `v` (a 90-degree game).
fn controller(m: &mut Machine, v: f32) {
    m.mem_mut().write_u32(CTRL + 0x24, CLASS).unwrap();
    m.mem_mut().write_u32(CLASS + 0x4dc, DEFAULTS).unwrap();
    m.mem_mut().write_u32(CLASS + 0x4e0, 0xa90).unwrap();
    for (inst, def) in [(FOV_ANGLE, FOV_ANGLE), (DESIRED, DESIRED), (DEFAULT, DEFAULT)] {
        put(m, CTRL + inst, v);
        put(m, DEFAULTS + def, v);
    }
}

#[test]
fn the_effective_fov_is_clamped_and_zero_means_untouched() {
    assert_eq!(fov::target_degrees(0), None);
    assert_eq!(fov::target_degrees(106), Some(106.0));
    assert_eq!(fov::target_degrees(65), Some(65.0));
    assert_eq!(fov::target_degrees(140), Some(140.0));
}

#[test]
fn auto_keeps_the_vertical_view_of_4_3() {
    let near = |a: Option<f32>, b: f32| assert!((a.unwrap() - b).abs() < 0.01, "{a:?} against {b}");
    near(fov::auto_degrees(1024, 768), 90.0);
    near(fov::auto_degrees(1920, 1080), 106.26);
    near(fov::auto_degrees(1280, 800), 100.39);
    near(fov::auto_degrees(3440, 1440), 121.66);
    near(fov::auto_degrees(2100, 900), 120.51);
    near(fov::auto_degrees(1280, 1024), 86.31);
    assert_eq!(fov::auto_degrees(0, 1080), None);
    assert_eq!(fov::target_degrees(fov::AUTO), None, "not one degree");
    assert_eq!(fov::target_degrees(fov::AUTO_UNLESS_MOD), None, "nor two");
}

#[test]
fn auto_waits_for_a_screen_and_follows_its_shape() {
    let mut m = machine();
    controller(&mut m, 90.0);
    fov::init(&mut m, fov::AUTO);
    assert!(fov::is_on(&m));
    fov::on_controller_tick(&mut m, CTRL).unwrap();
    assert_eq!(get(&m, CTRL + DESIRED), 90.0, "no size is known");
    let wide = fov::auto_degrees(1920, 1080).unwrap();
    fov::follow(&mut m, 1920, 1080);
    fov::on_controller_tick(&mut m, CTRL).unwrap();
    assert_eq!((get(&m, CTRL + FOV_ANGLE), get(&m, DEFAULTS + DESIRED)), (wide, wide));
    // The window gets another shape: the view follows, and the game's own value stays known.
    fov::follow(&mut m, 1024, 768);
    fov::on_controller_tick(&mut m, CTRL).unwrap();
    assert_eq!((get(&m, CTRL + FOV_ANGLE), get(&m, DEFAULTS + DESIRED)), (90.0, 90.0));
    let s = fov::stats(&m).unwrap();
    assert_eq!((s.auto, s.target, s.vanilla), (true, 90.0, Some(90.0)));
    // A number is not moved by a size.
    let mut m = machine();
    fov::init(&mut m, 110);
    fov::follow(&mut m, 1920, 1080);
    assert_eq!(fov::stats(&m).unwrap().target, 110.0);
}

/// A new player's `auto-unless-mod`: a mod's controller class with a view of its own keeps it, whenever the mod sets it;
/// the game's 90 and our own numbers are no mod's.
#[test]
fn a_mods_class_default_stays_with_auto_unless_mod() {
    let screens = |m: &mut Machine, w, h| {
        fov::follow(m, w, h);
        fov::on_controller_tick(m, CTRL).unwrap();
    };
    let all = |m: &Machine| [CTRL + FOV_ANGLE, CTRL + DESIRED, CTRL + DEFAULT, DEFAULTS + DESIRED, DEFAULTS + DEFAULT].map(|at| get(m, at));
    let wide = fov::auto_degrees(1920, 1080).unwrap();
    // The mod's from the start, at every shape of the screen.
    let mut m = machine();
    controller(&mut m, 100.0);
    fov::init(&mut m, fov::AUTO_UNLESS_MOD);
    for (w, h) in [(1920, 1080), (3440, 1440), (1024, 768)] {
        screens(&mut m, w, h);
        assert_eq!(all(&m), [100.0; 5]);
    }
    let s = fov::stats(&m).unwrap();
    assert_eq!((s.auto, s.of_mod, s.vanilla, s.patches, s.view), (true, Some(100.0), None, 0, 100.0));
    // `auto` was asked for: it wins.
    let mut m = machine();
    controller(&mut m, 100.0);
    fov::init(&mut m, fov::AUTO);
    screens(&mut m, 1920, 1080);
    assert_eq!(all(&m), [wide; 5]);
    assert_eq!(fov::stats(&m).unwrap().of_mod, None);
    // The game's own 90 is replaced, and ours follows the screen, back to a shape it had before too.
    let mut m = machine();
    controller(&mut m, 90.0);
    fov::init(&mut m, fov::AUTO_UNLESS_MOD);
    for (w, h) in [(1920, 1080), (1280, 1024), (3440, 1440), (1920, 1080)] {
        screens(&mut m, w, h);
        assert_eq!(all(&m), [fov::auto_degrees(w, h).unwrap(); 5], "{w}x{h}");
    }
    // Two shapes between two ticks.
    fov::follow(&mut m, 1280, 800);
    screens(&mut m, 1024, 768);
    assert_eq!(all(&m), [90.0; 5]);
    let s = fov::stats(&m).unwrap();
    assert_eq!((s.of_mod, s.vanilla), (None, Some(90.0)));
    // A mod's script sets one later.
    screens(&mut m, 1920, 1080);
    for at in [DEFAULTS + DESIRED, DEFAULTS + DEFAULT] {
        put(&mut m, at, 110.0);
    }
    screens(&mut m, 1920, 1080);
    assert_eq!((get(&m, DEFAULTS + DESIRED), fov::stats(&m).unwrap().of_mod), (110.0, Some(110.0)));
    // The mod's is by chance what this screen would get, in both places or in one: it is the mod's at the next shape too.
    for both in [true, false] {
        let mut m = machine();
        controller(&mut m, 90.0);
        put(&mut m, DEFAULTS + DESIRED, wide);
        if both {
            put(&mut m, DEFAULTS + DEFAULT, wide);
        }
        let before = all(&m);
        fov::init(&mut m, fov::AUTO_UNLESS_MOD);
        for (w, h) in [(1920, 1080), (3440, 1440)] {
            screens(&mut m, w, h);
            assert_eq!((all(&m), fov::stats(&m).unwrap().of_mod), (before, Some(wide)), "{both} {w}x{h}");
        }
    }
}

/// A class that took over a number of ours from its parent, seen first when the screen has another shape: the game's own
/// value stays the one of before.
#[test]
fn a_number_of_ours_in_a_new_class_is_not_the_games() {
    let mut m = machine();
    controller(&mut m, 90.0);
    fov::init(&mut m, fov::AUTO);
    fov::follow(&mut m, 1920, 1080);
    fov::on_controller_tick(&mut m, CTRL).unwrap();
    m.mem_mut().write_u32(OTHER_CTRL + 0x24, OTHER_CLASS).unwrap();
    m.mem_mut().write_u32(OTHER_CLASS + 0x4dc, DEFAULTS).unwrap();
    m.mem_mut().write_u32(OTHER_CLASS + 0x4e0, 0xa90).unwrap();
    fov::follow(&mut m, 3440, 1440);
    fov::on_controller_tick(&mut m, OTHER_CTRL).unwrap();
    assert_eq!(get(&m, DEFAULTS + DESIRED), fov::auto_degrees(3440, 1440).unwrap());
    assert_eq!(fov::stats(&m).unwrap().vanilla, Some(90.0));
}

#[test]
fn with_auto_the_weapon_is_widened_like_the_view() {
    let (mut m, start) = draw_machine(CTRL);
    controller(&mut m, 90.0);
    fov::init(&mut m, fov::AUTO);
    fov::follow(&mut m, 1920, 1080);
    assert!(fov::hook_draw_actor(&mut m, ENGINE).unwrap());
    end_at_site(&mut m);
    fov::on_controller_tick(&mut m, CTRL).unwrap();
    m.call(start, &[]).unwrap();
    assert_eq!(f32::from_bits(m.cpu().gpr[0]), fov::auto_degrees(1920, 1080).unwrap());
}

#[test]
fn a_zoomed_weapon_keeps_the_vanilla_view_model_size() {
    // Vanilla 90, set 110: unzoomed, the weapon is drawn at 90 as it always was; at 2x zoom the
    // view FOV is 55 and the weapon's is 45, the same ratio.
    assert!((fov::weapon_fov(110.0, 90.0, 110.0) - 90.0).abs() < 1e-4);
    assert!((fov::weapon_fov(55.0, 90.0, 110.0) - 45.0).abs() < 1e-4);
    // No change when the setting equals the game's own.
    assert_eq!(fov::weapon_fov(70.0, 90.0, 90.0), 70.0);
}

#[test]
fn the_controller_and_its_class_defaults_take_the_setting() {
    let mut m = machine();
    controller(&mut m, 90.0);
    fov::init(&mut m, 110);
    fov::on_controller_tick(&mut m, CTRL).unwrap();
    for at in [DESIRED, DEFAULT] {
        assert_eq!(get(&m, DEFAULTS + at), 110.0, "default +{at:#x}");
        assert_eq!(get(&m, CTRL + at), 110.0, "field +{at:#x}");
    }
    assert_eq!(get(&m, CTRL + FOV_ANGLE), 110.0);
    let s = fov::stats(&m).unwrap();
    assert_eq!((s.target, s.vanilla), (110.0, Some(90.0)));
}

#[test]
fn zoom_stays_relative_to_the_new_base() {
    // The game zooms with `DefaultFOV = default.DesiredFOV / zoom`: after the patch that is
    // 110 / 2, and later ticks leave it alone.
    let mut m = machine();
    controller(&mut m, 90.0);
    fov::init(&mut m, 110);
    fov::on_controller_tick(&mut m, CTRL).unwrap();
    let zoomed = get(&m, DEFAULTS + DESIRED) / 2.0;
    put(&mut m, CTRL + DEFAULT, zoomed);
    put(&mut m, CTRL + DESIRED, zoomed);
    put(&mut m, CTRL + FOV_ANGLE, zoomed);
    fov::on_controller_tick(&mut m, CTRL).unwrap();
    assert_eq!(get(&m, CTRL + DEFAULT), 55.0);
    assert_eq!(get(&m, CTRL + FOV_ANGLE), 55.0);
}

#[test]
fn a_zoom_that_lands_on_the_old_default_is_not_rewritten() {
    // 140 / 1.5555 is about 90, the vanilla value: only the tick that patches the class may
    // rewrite fields.
    let mut m = machine();
    controller(&mut m, 90.0);
    fov::init(&mut m, 140);
    fov::on_controller_tick(&mut m, CTRL).unwrap();
    put(&mut m, CTRL + DEFAULT, 90.0);
    put(&mut m, CTRL + FOV_ANGLE, 90.0);
    fov::on_controller_tick(&mut m, CTRL).unwrap();
    assert_eq!(get(&m, CTRL + DEFAULT), 90.0);
}

#[test]
fn a_script_that_resets_the_class_default_is_overridden_again() {
    // A mod's script (OpenRVS) can write the class default at any time; the setting wins.
    let mut m = machine();
    controller(&mut m, 90.0);
    fov::init(&mut m, 100);
    fov::on_controller_tick(&mut m, CTRL).unwrap();
    put(&mut m, DEFAULTS + DESIRED, 106.0);
    put(&mut m, DEFAULTS + DEFAULT, 106.0);
    put(&mut m, CTRL + DESIRED, 106.0);
    put(&mut m, CTRL + DEFAULT, 106.0);
    put(&mut m, CTRL + FOV_ANGLE, 106.0);
    fov::on_controller_tick(&mut m, CTRL).unwrap();
    assert_eq!(get(&m, DEFAULTS + DESIRED), 100.0);
    assert_eq!(get(&m, CTRL + DESIRED), 100.0);
    assert_eq!(fov::stats(&m).unwrap().vanilla, Some(106.0));
}

#[test]
fn a_game_without_the_setting_is_not_touched() {
    let mut m = machine();
    controller(&mut m, 90.0);
    fov::on_controller_tick(&mut m, CTRL).unwrap();
    assert_eq!(get(&m, CTRL + DESIRED), 90.0);
    assert!(fov::stats(&m).is_none());
}

#[test]
fn a_class_too_small_to_hold_the_fields_is_left_alone() {
    let mut m = machine();
    controller(&mut m, 90.0);
    m.mem_mut().write_u32(CLASS + 0x4e0, 0x4ec).unwrap();
    fov::init(&mut m, 110);
    fov::on_controller_tick(&mut m, CTRL).unwrap();
    assert_eq!(get(&m, CTRL + DESIRED), 90.0);
}

// --- the weapon view model ---

const ENGINE: u32 = 0x1000_0000;
/// Engine.dll `UCanvas::execDrawActor`'s entry, and the default display FOV's load in it: the
/// viewport actor's FOV angle at +0x88cdb, after the loads of the viewport and its actor and
/// before one more pointer load. `nop`s from the entry.
const EXEC_DRAW_ACTOR: u32 = ENGINE + 0x88c50;
const SITE: u32 = ENGINE + 0x88cdb;

fn draw_site(at: u32, fov_field: i32) -> Vec<u8> {
    synth412::asm(at, |a| {
        a.mov(ecx, dword_ptr(edi + 0x7c)).unwrap();
        a.mov(edx, dword_ptr(ecx + 0x34)).unwrap();
        a.mov(eax, dword_ptr(edx + fov_field)).unwrap();
        a.mov(ecx, dword_ptr(esi + 8)).unwrap();
    })
}

/// mov edx, ACTOR; jmp site. Leaves the FOV in EAX once `end_at_site` put a `ret` after it.
fn draw_machine(actor: u32) -> (Machine, u32) {
    let mut m = machine();
    m.mem_mut().map(ENGINE, 0x10_0000, Prot::RWX).unwrap();
    synth412::header(m.mem_mut(), ENGINE, "Engine.dll");
    synth412::nops(m.mem_mut(), EXEC_DRAW_ACTOR, SITE - 6);
    m.mem_mut().write_bytes(SITE - 6, &draw_site(SITE - 6, FOV_ANGLE as i32)).unwrap();
    let start = ENGINE + 0x1000;
    synth412::put(m.mem_mut(), start, |a| {
        a.mov(edx, actor).unwrap();
        a.jmp(u64::from(SITE)).unwrap();
    });
    (m, start)
}

/// A `ret` right after the six site bytes, where the real code goes on with the call's setup.
fn end_at_site(m: &mut Machine) {
    synth412::put(m.mem_mut(), SITE + 6, |a| a.ret().unwrap());
}

#[test]
fn the_weapon_is_drawn_at_the_vanilla_fov_scaled_with_zoom() {
    let (mut m, start) = draw_machine(CTRL);
    controller(&mut m, 90.0);
    fov::init(&mut m, 110);
    assert!(fov::hook_draw_actor(&mut m, ENGINE).unwrap());
    end_at_site(&mut m);
    fov::on_controller_tick(&mut m, CTRL).unwrap();
    m.call(start, &[]).unwrap();
    assert!((f32::from_bits(m.cpu().gpr[0]) - 90.0).abs() < 1e-3);
    // Zoomed 2x: the view is 55 degrees, the weapon 45.
    put(&mut m, CTRL + FOV_ANGLE, 55.0);
    m.call(start, &[]).unwrap();
    assert!((f32::from_bits(m.cpu().gpr[0]) - 45.0).abs() < 1e-3);
}

#[test]
fn another_viewport_actor_keeps_its_own_fov() {
    // Menus draw actors through the same call with a controller the setting never patched.
    let (mut m, start) = draw_machine(OTHER_CTRL);
    controller(&mut m, 90.0);
    m.mem_mut().write_u32(OTHER_CTRL + 0x24, OTHER_CLASS).unwrap();
    put(&mut m, OTHER_CTRL + FOV_ANGLE, 90.0);
    fov::init(&mut m, 110);
    assert!(fov::hook_draw_actor(&mut m, ENGINE).unwrap());
    end_at_site(&mut m);
    fov::on_controller_tick(&mut m, CTRL).unwrap();
    m.call(start, &[]).unwrap();
    assert_eq!(f32::from_bits(m.cpu().gpr[0]), 90.0);
}

/// A change made to a test machine before the hook is installed.
type Change = Box<dyn Fn(&mut Machine)>;

#[test]
fn other_code_at_the_draw_site_or_another_build_is_not_patched() {
    let changes: [(&str, Change); 3] = [
        ("nops", Box::new(|m: &mut Machine| m.mem_mut().write_bytes(SITE, &[0x90; 6]).unwrap())),
        ("another field", Box::new(|m: &mut Machine| m.mem_mut().write_bytes(SITE - 6, &draw_site(SITE - 6, 0x3b4)).unwrap())),
        ("another header", Box::new(|m: &mut Machine| synth412::restamp(m.mem_mut(), ENGINE))),
    ];
    for (what, change) in &changes {
        let (mut m, _) = draw_machine(CTRL);
        change(&mut m);
        let mut before = [0u8; 6];
        m.mem().read_bytes(SITE, &mut before).unwrap();
        fov::init(&mut m, 110);
        assert!(!fov::hook_draw_actor(&mut m, ENGINE).unwrap(), "{what}");
        let mut after = [0u8; 6];
        m.mem().read_bytes(SITE, &mut after).unwrap();
        assert_eq!(after, before, "{what}");
    }
}
