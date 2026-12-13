//! The gates of the game-code hooks outside the HLE ports (center optics, FOV, pick adjust,
//! widescreen reticle, HUD weapon-name fit): a module is build 412's by its PE header numbers
//! (`data/pe-identity-1.60.csv`), a site by its decoded instructions. No game bytes are kept.
//!
//! Game-gated: each hook goes in on the player's own modules, and not on the same modules with
//! another header. The pick-adjust fix also has a synthetic site here (the others' synthetic
//! rigs are in their own test files).

mod synth412;

use std::path::{Path, PathBuf};

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use rs3_launch::{center_optics, fov, hudfit, pickadjust, reticle};
use x86_jit::Machine;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let g = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    g.join("system/Engine.dll").is_file().then_some(g)
}

/// The player's `modules` mapped into one machine; their bases, in order.
fn load(game: &Path, modules: &[&str]) -> (Machine, Vec<u32>) {
    let mut mem = GuestMemory::new().unwrap();
    let bases = modules
        .iter()
        .map(|name| {
            let bytes = std::fs::read(game.join("system").join(name)).unwrap();
            pe_loader::load_image(&mut mem, name, &bytes).unwrap().base
        })
        .collect();
    (Machine::new(mem).unwrap(), bases)
}

/// Runs `install` on the player's `modules` as they are (it must go in), then once with each
/// module's header restamped (it must not).
fn gate(modules: &[&str], install: impl Fn(&mut Machine, &[u32]) -> bool) {
    let Some(g) = game() else { return };
    let (mut m, bases) = load(&g, modules);
    assert!(install(&mut m, &bases), "{modules:?}: build 412 as shipped");
    for (k, name) in modules.iter().enumerate() {
        let (mut m, bases) = load(&g, modules);
        synth412::restamp(m.mem_mut(), bases[k]);
        assert!(!install(&mut m, &bases), "{name} with another header");
    }
}

#[test]
fn center_optics_goes_in_on_build_412_only() {
    gate(&["Engine.dll", "D3DDrv.dll"], |m, b| center_optics::install(m, b[0], b[1], 0x1000, center_optics::CENTER).unwrap());
}

#[test]
fn the_fov_weapon_hook_goes_in_on_build_412_only() {
    gate(&["Engine.dll"], |m, b| fov::hook_draw_actor(m, b[0]).unwrap());
}

#[test]
fn the_pick_adjust_fix_goes_in_on_build_412_only() {
    gate(&["R6Engine.dll"], |m, b| pickadjust::install(m, b[0]).unwrap());
    // Once patched, the test is no longer build 412's: a second install refuses.
    let Some(g) = game() else { return };
    let (mut m, b) = load(&g, &["R6Engine.dll"]);
    assert!(pickadjust::install(&mut m, b[0]).unwrap());
    assert!(!pickadjust::install(&mut m, b[0]).unwrap(), "already patched");
}

#[test]
fn the_widescreen_reticle_goes_in_on_build_412_only() {
    gate(&["Engine.dll", "R6Weapons.dll"], |m, b| reticle::install(m, b[0], b[1], 0x1000).unwrap());
}

#[test]
fn the_hud_fit_goes_in_on_build_412_only() {
    gate(&["R6Game.dll", "Engine.dll"], |m, b| hudfit::install(m, b[0], b[1], 0x1000, 0x2000).unwrap());
}

// --- the pick-adjust site on synthetic code ---

const R6ENGINE: u32 = 0x1000_0000;
/// `AR6Pawn::PickActorAdjust`, its offset-against-radii test, the mask byte and the jump's target.
const PICK: u32 = R6ENGINE + 0x2_6140;
const TEST_AT: u32 = R6ENGINE + 0x2_62af;
const MASK_AT: u32 = R6ENGINE + 0x2_62b6;
const OUTSIDE: u32 = R6ENGINE + 0x2_6531;

/// R6Engine with build 412's header and the offset test: the x87 compare, its flags against
/// `mask`, and a branch to OUTSIDE (on zero, or on not zero with `jne`), `nop`s around it.
fn pick_machine(mask: i32, jne: bool) -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(R6ENGINE, 0x3_0000, Prot::RWX).unwrap();
    synth412::header(&mut mem, R6ENGINE, "R6Engine.dll");
    synth412::nops(&mut mem, PICK, OUTSIDE + 1);
    let n = synth412::put(&mut mem, TEST_AT, |a| {
        a.fcomp(dword_ptr(ebp - 0x30)).unwrap();
        a.fnstsw(ax).unwrap();
        a.test(ah, mask).unwrap();
        if jne {
            a.jne(u64::from(OUTSIDE)).unwrap();
        } else {
            a.je(u64::from(OUTSIDE)).unwrap();
        }
    });
    assert_eq!(n, 14, "the test's layout");
    Machine::new(mem).unwrap()
}

#[test]
fn the_pick_adjust_site_is_its_decoded_test() {
    let mut m = pick_machine(0x41, false);
    assert!(pickadjust::install(&mut m, R6ENGINE).unwrap());
    assert_eq!(m.mem().read_u8(MASK_AT).unwrap(), 0x01, "below, not below or equal");
    let refused: [(&str, Machine); 3] = [
        ("another mask", pick_machine(0x45, false)),
        ("another jump", pick_machine(0x41, true)),
        ("another header", {
            let mut m = pick_machine(0x41, false);
            synth412::restamp(m.mem_mut(), R6ENGINE);
            m
        }),
    ];
    for (what, mut m) in refused {
        let before = m.mem().read_u8(MASK_AT).unwrap();
        assert!(!pickadjust::install(&mut m, R6ENGINE).unwrap(), "{what}");
        assert_eq!(m.mem().read_u8(MASK_AT).unwrap(), before, "{what}");
    }
}

#[test]
fn the_crouch_test_fix_goes_in_on_build_412_only() {
    gate(&["Engine.dll"], |m, b| rs3_launch::crouchtest::install(m, b[0]).unwrap());
}

/// The OS layer the shadow probe's stubs need (they go in guest memory it allocates).
fn with_os(m: &mut Machine) {
    let dir = root().join(".run/tests/hook-gates");
    let _ = std::fs::create_dir_all(&dir);
    win_api::install(m, win_api::ProcessConfig::new(&dir, &dir));
}

#[test]
fn the_shadow_ablation_probe_goes_in_on_build_412_only() {
    let all = rs3_launch::hle::parse_shadow_ablate("attach,bsp,actor,get").unwrap();
    gate(&["Engine.dll"], |m, b| {
        with_os(m);
        rs3_launch::hle::ablate_shadow(m, b[0], &all).unwrap().len() == 4
    });
}

#[test]
fn reflection_finds_getentry_on_build_412s_core_only() {
    use rs3_launch::devenv::guest_reflect::{NAMES_RVA, names_on_412};
    let Some(g) = game() else { return };
    let (mut m, b) = load(&g, &["Core.dll"]);
    assert_eq!(names_on_412(&m, b[0]), Some(b[0] + NAMES_RVA), "build 412 as shipped");
    synth412::restamp(m.mem_mut(), b[0]);
    assert_eq!(names_on_412(&m, b[0]), None, "another header: reflection off");
}

// --- synthetic Engine and Core sites: the crouch test, the shadow probe, FName::GetEntry ---

const ENGINE: u32 = 0x1100_0000;
const CROUCH_CALL: u32 = ENGINE + 0xe_beb3;
const UNCROUCH_CALL: u32 = ENGINE + 0xe_bf8c;
const CROUCH: u32 = ENGINE + 0xe_5de0;
const UNCROUCH: u32 = ENGINE + 0xe_5f90;
const SET_COLLISION_SIZE: u32 = ENGINE + 0x7_8660;
const SET_COLLISION_SIZE_HANDLER: u32 = ENGINE + 0x20_f1c0;
/// The shadow probe's four entries: Attach, Bsp, Actor, Get.
const SHADOW_AT: [u32; 4] = [ENGINE + 0xf_b160, ENGINE + 0xc_ea90, ENGINE + 0x12_dfa0, ENGINE + 0x12_e6e0];

/// Engine with build 412's header, `Reachable`'s two calls, `SetCollisionSize`'s entry pushing
/// `handler`, and the shadow probe's entries (`Actor`'s with a frame instead when `actor_frame`).
fn engine_machine(handler: u32, actor_frame: bool) -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(ENGINE, 0x13_0000, Prot::RWX).unwrap();
    synth412::header(&mut mem, ENGINE, "Engine.dll");
    synth412::put(&mut mem, CROUCH_CALL, |a| a.call(u64::from(CROUCH)).unwrap());
    synth412::put(&mut mem, UNCROUCH_CALL, |a| a.call(u64::from(UNCROUCH)).unwrap());
    let frame = |a: &mut CodeAssembler| {
        a.push(ebp).unwrap();
        a.mov(ebp, esp).unwrap();
        a.push(-1).unwrap();
    };
    synth412::put(&mut mem, SET_COLLISION_SIZE, |a| {
        frame(a);
        a.push(handler).unwrap();
    });
    for (k, &at) in SHADOW_AT.iter().enumerate() {
        synth412::put(&mut mem, at, |a| {
            if k == 2 && !actor_frame {
                a.push(-1).unwrap();
                a.mov(eax, dword_ptr(0u32).fs()).unwrap();
            } else {
                frame(a);
            }
            a.ret().unwrap();
        });
    }
    let mut m = Machine::new(mem).unwrap();
    with_os(&mut m);
    m
}

#[test]
fn the_crouch_test_site_is_its_decoded_calls_and_entry() {
    let mut m = engine_machine(SET_COLLISION_SIZE_HANDLER, false);
    assert!(rs3_launch::crouchtest::install(&mut m, ENGINE).unwrap());
    let mut m = engine_machine(SET_COLLISION_SIZE_HANDLER + 0x10, false);
    assert!(!rs3_launch::crouchtest::install(&mut m, ENGINE).unwrap(), "another handler");
    let mut m = engine_machine(SET_COLLISION_SIZE_HANDLER, false);
    synth412::put(m.mem_mut(), CROUCH_CALL, |a| a.call(u64::from(CROUCH + 0x10)).unwrap());
    assert!(!rs3_launch::crouchtest::install(&mut m, ENGINE).unwrap(), "another callee");
    let mut m = engine_machine(SET_COLLISION_SIZE_HANDLER, false);
    synth412::restamp(m.mem_mut(), ENGINE);
    assert!(!rs3_launch::crouchtest::install(&mut m, ENGINE).unwrap(), "another header");
}

#[test]
fn the_shadow_probe_stubs_only_build_412s_entries() {
    let all = rs3_launch::hle::parse_shadow_ablate("attach,bsp,actor,get").unwrap();
    let mut m = engine_machine(SET_COLLISION_SIZE_HANDLER, false);
    assert_eq!(rs3_launch::hle::ablate_shadow(&mut m, ENGINE, &all).unwrap().len(), 4);
    let mut m = engine_machine(SET_COLLISION_SIZE_HANDLER, true);
    assert_eq!(rs3_launch::hle::ablate_shadow(&mut m, ENGINE, &all).unwrap().len(), 3, "Actor's entry differs");
    let mut m = engine_machine(SET_COLLISION_SIZE_HANDLER, false);
    synth412::restamp(m.mem_mut(), ENGINE);
    assert!(rs3_launch::hle::ablate_shadow(&mut m, ENGINE, &all).unwrap().is_empty(), "another header");
}

const CORE: u32 = 0x1010_0000;

/// Core with build 412's header and a `GetEntry` that reads `[names + index * scale]`.
fn core_machine(names: u32, scale: u32) -> Machine {
    use rs3_launch::devenv::guest_reflect::GET_ENTRY_RVA;
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CORE, 0x16_0000, Prot::RWX).unwrap();
    synth412::header(&mut mem, CORE, "Core.dll");
    synth412::put(&mut mem, CORE + GET_ENTRY_RVA, |a| {
        a.mov(eax, dword_ptr(esp + 4)).unwrap();
        a.mov(ecx, dword_ptr(names)).unwrap();
        a.mov(eax, dword_ptr(ecx + eax * scale)).unwrap();
        a.ret().unwrap();
    });
    Machine::new(mem).unwrap()
}

#[test]
fn getentry_is_found_by_core_identity_and_decoded_shape() {
    use rs3_launch::devenv::guest_reflect::{NAMES_RVA, names_on_412};
    let m = core_machine(CORE + NAMES_RVA, 4);
    assert_eq!(names_on_412(&m, CORE), Some(CORE + NAMES_RVA));
    assert_eq!(names_on_412(&core_machine(CORE + NAMES_RVA + 4, 4), CORE), None, "another array");
    assert_eq!(names_on_412(&core_machine(CORE + NAMES_RVA, 2), CORE), None, "another shape");
    let mut m = core_machine(CORE + NAMES_RVA, 4);
    synth412::restamp(m.mem_mut(), CORE);
    assert_eq!(names_on_412(&m, CORE), None, "another header: reflection off");
}
