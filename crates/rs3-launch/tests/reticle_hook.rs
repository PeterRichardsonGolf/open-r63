//! The reticle hook on synthetic code laid out like 1.60 R6Engine.dll: an exec thunk whose
//! `call` at +0x33298 reaches `UpdateReticule` at +0x31010 (thiscall, one float, `ret 4`).
//! The fake native sets the controller fields the way the real one does: with no target, the
//! lock and current reticle positions sit at the centre; with a target, they move toward it.

use guest_mem::{GuestMemory, Prot};
use rs3_launch::aim;
use x86_jit::Machine;

const BASE: u32 = 0x1000_0000;
const DATA: u32 = 0x2000_0000;
const CTRL: u32 = DATA + 0x100;
const MODE: u32 = DATA; // 0: no target this tick, 1: a target
const TARGET: u32 = 0x8b0;
const AIM_HEAD: u32 = 0x918;
const LOCK_X: u32 = 0x86c;
const CUR_X: u32 = 0x874;

/// `mov dword [ecx+off], imm32`.
fn store(code: &mut Vec<u8>, off: u32, v: u32) {
    code.extend([0xC7, 0x81]);
    code.extend(off.to_le_bytes());
    code.extend(v.to_le_bytes());
}

fn fake_native() -> Vec<u8> {
    let f = |x: f32| x.to_bits();
    let mut c = vec![0xA1];
    c.extend(MODE.to_le_bytes()); // mov eax, [MODE]
    c.extend([0x85, 0xC0, 0x75, 0x00]); // test eax, eax; jnz target (patched below)
    let jnz = c.len() - 1;
    store(&mut c, TARGET, 0);
    for (off, v) in [(LOCK_X, 320.0), (LOCK_X + 4, 240.0), (CUR_X, 320.0), (CUR_X + 4, 240.0)] {
        store(&mut c, off, f(v));
    }
    c.extend([0xC2, 0x04, 0x00]); // ret 4
    c[jnz] = (c.len() - jnz - 1) as u8;
    store(&mut c, TARGET, 0x1234);
    store(&mut c, AIM_HEAD, f(7.0));
    for (off, v) in [(LOCK_X, 500.0), (LOCK_X + 4, 100.0), (CUR_X, 400.0), (CUR_X + 4, 200.0)] {
        store(&mut c, off, f(v));
    }
    c.extend([0xC2, 0x04, 0x00]);
    c
}

/// mov ecx, CTRL; push dt; call UpdateReticule (at +0x33298); ret.
fn caller() -> (u32, Vec<u8>) {
    let start = BASE + 0x33298 - 10;
    let mut c = vec![0xB9];
    c.extend(CTRL.to_le_bytes());
    c.push(0x68);
    c.extend(0.016f32.to_bits().to_le_bytes());
    c.push(0xE8);
    let rel = (BASE + 0x31010).wrapping_sub(BASE + 0x33298 + 5);
    c.extend(rel.to_le_bytes());
    c.push(0xC3);
    (start, c)
}

fn machine() -> (Machine, u32) {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(BASE, 0x4_0000, Prot::RWX).unwrap();
    mem.map(DATA, 0x2000, Prot::RW).unwrap();
    mem.write_bytes(BASE + 0x31010, &fake_native()).unwrap();
    let (start, c) = caller();
    mem.write_bytes(start, &c).unwrap();
    (Machine::new(mem).unwrap(), start)
}

fn f32_at(m: &Machine, a: u32) -> f32 {
    f32::from_bits(m.mem().read_u32(a).unwrap())
}

#[test]
fn with_a_target_the_reticle_stays_where_it_rested_and_the_target_is_kept() {
    let (mut m, start) = machine();
    assert!(aim::hook_reticle(&mut m, BASE).unwrap());
    m.mem_mut().write_u32(MODE, 0).unwrap();
    m.call(start, &[]).unwrap();
    m.mem_mut().write_u32(MODE, 1).unwrap();
    m.call(start, &[]).unwrap();
    // Bullets still go to the target...
    assert_eq!(m.mem().read_u32(CTRL + TARGET).unwrap(), 0x1234);
    assert_eq!(f32_at(&m, CTRL + AIM_HEAD), 7.0);
    assert_eq!(aim::reticle_stats(&m), Some((2, 1)));
    // ...while the reticle (current and lock) stays at the rest position.
    for (off, v) in [(LOCK_X, 320.0), (LOCK_X + 4, 240.0), (CUR_X, 320.0), (CUR_X + 4, 240.0)] {
        assert_eq!(f32_at(&m, CTRL + off), v, "field +{off:#x}");
    }
}

#[test]
fn before_any_rest_position_is_known_the_native_is_left_alone() {
    let (mut m, start) = machine();
    assert!(aim::hook_reticle(&mut m, BASE).unwrap());
    m.mem_mut().write_u32(MODE, 1).unwrap();
    m.call(start, &[]).unwrap();
    assert_eq!(f32_at(&m, CTRL + CUR_X), 400.0);
}

#[test]
fn the_watch_only_hook_changes_nothing() {
    let (mut m, start) = machine();
    assert!(aim::hook_watch_only(&mut m, BASE).unwrap());
    // A crouched pawn, which the full hook would tell the pad about.
    m.mem_mut().write_u32(CTRL + 0x3d8, DATA + 0x1000).unwrap();
    m.mem_mut().write_u32(DATA + 0x1000 + 0x3e0, u32::MAX).unwrap();
    for mode in [0, 1] {
        m.mem_mut().write_u32(MODE, mode).unwrap();
        m.call(start, &[]).unwrap();
    }
    assert_eq!(f32_at(&m, CTRL + LOCK_X), 500.0);
    assert_eq!(f32_at(&m, CTRL + CUR_X), 400.0);
    assert_eq!(aim::posture_now(), None);
    assert_eq!((aim::reticle_stats(&m), aim::lock_stats(&m)), (None, None), "no `aim` in live.json");
}

#[test]
fn other_code_at_the_call_site_is_not_patched() {
    let (mut m, _) = machine();
    m.mem_mut().write_bytes(BASE + 0x33298, &[0x90; 5]).unwrap();
    assert!(!aim::hook_reticle(&mut m, BASE).unwrap());
    assert_eq!(m.mem().read_u32(BASE + 0x33299).unwrap(), 0x9090_9090);
}
