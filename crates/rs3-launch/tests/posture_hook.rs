//! The posture the controller hook publishes, read from a synthetic controller and pawn laid out
//! like 1.60: `AController::Pawn` at +0x3d8, and in the pawn `APawn`'s bit field dword at +0x3e0
//! with `bIsCrouched` at bit 5 and `m_bIsProne` at bit 9.

use guest_mem::{GuestMemory, Prot};
use rs3_launch::aim;
use rs3_pad::mapper::PostureSnap;
use x86_jit::Machine;

const BASE: u32 = 0x1000_0000;
const DATA: u32 = 0x2000_0000;
const CTRL: u32 = DATA + 0x100;
const PAWN: u32 = DATA + 0x1000;

/// mov ecx, CTRL; push dt; call UpdateReticule (at +0x33298); ret.
fn caller() -> (u32, Vec<u8>) {
    let start = BASE + 0x33298 - 10;
    let mut c = vec![0xB9];
    c.extend(CTRL.to_le_bytes());
    c.push(0x68);
    c.extend(0.016f32.to_bits().to_le_bytes());
    c.push(0xE8);
    c.extend((BASE + 0x31010).wrapping_sub(BASE + 0x33298 + 5).to_le_bytes());
    c.push(0xC3);
    (start, c)
}

#[test]
fn the_hook_publishes_the_pawn_posture_each_controller_tick() {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(BASE, 0x4_0000, Prot::RWX).unwrap();
    mem.map(DATA, 0x2000, Prot::RW).unwrap();
    // The native does nothing: it targets nobody and returns.
    mem.write_bytes(BASE + 0x31010, &[0xC2, 0x04, 0x00]).unwrap();
    let (start, code) = caller();
    mem.write_bytes(start, &code).unwrap();
    let mut m = Machine::new(mem).unwrap();
    assert!(aim::hook_reticle(&mut m, BASE).unwrap());

    // No pawn (menus, dead): unknown.
    m.mem_mut().write_u32(CTRL + 0x3d8, 0).unwrap();
    m.call(start, &[]).unwrap();
    assert_eq!(aim::posture_now(), None);

    m.mem_mut().write_u32(CTRL + 0x3d8, PAWN).unwrap();
    for (flags, want) in [
        (0u32, PostureSnap::default()),
        (1 << 5, PostureSnap { crouched: true, prone: false }),
        (1 << 9, PostureSnap { crouched: false, prone: true }),
        // Other bits of the dword (bCanWalk and friends) change nothing.
        (!((1 << 5) | (1 << 9)), PostureSnap::default()),
    ] {
        m.mem_mut().write_u32(PAWN + 0x3e0, flags).unwrap();
        m.call(start, &[]).unwrap();
        assert_eq!(aim::posture_now(), Some(want), "flags {flags:#x}");
    }

    // A stale reading is not used.
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert_eq!(aim::posture_now(), None);
}
