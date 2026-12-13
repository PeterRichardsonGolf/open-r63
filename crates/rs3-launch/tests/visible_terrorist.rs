//! `AR6TerroristAI::execCallVisibleTerrorist` (R6Engine.dll build 412) walks the level's
//! controllers and calls `APawn::IsAlive` on each other terrorist AI's pawn without checking it
//! is there. A terrorist AI whose pawn was destroyed (Twi's Tango AI keeps ticking without one)
//! crashed the game (2026-11-29, Safe House). The guard sends that call through the host: a
//! missing pawn counts as not alive, so the loop moves on as for a dead terrorist.
//!
//! The first two tests run the guard on synthetic guest code with the same instruction shape as
//! the call site (the pawn loaded, then `IsAlive` called through its import); the last checks the
//! real DLL's bytes (game-gated).

use std::path::PathBuf;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use rs3_launch::visible_terrorist;
use x86_jit::{ExecError, Machine};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;
/// The import slot the call goes through, and the stand-in `IsAlive` it points at.
const SLOT: u32 = DATA;
const IS_ALIVE: u32 = CODE + 0x800;
/// A controller whose `m_pawn` (+0x5b0) is set per test, and a pawn whose health byte
/// (+0x3a2, what 1.60's `IsAlive` reads) is 1.
const CONTROLLER: u32 = DATA + 0x1000;
const PAWN: u32 = DATA + 0x2000;

fn machine() -> (Machine, u32) {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1000, Prot::RWX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    // The site: the pawn into ECX, the call through SLOT, a return.
    let mut a = CodeAssembler::new(32).unwrap();
    a.mov(ecx, dword_ptr(esi + 0x5b0)).unwrap();
    let mut site = a.create_label();
    a.set_label(&mut site).unwrap();
    a.call(dword_ptr(SLOT)).unwrap();
    a.ret().unwrap();
    let r = a
        .assemble_options(u64::from(CODE), iced_x86::BlockEncoderOptions::RETURN_NEW_INSTRUCTION_OFFSETS)
        .unwrap();
    m.mem_mut().write_bytes(CODE, r.inner.code_buffer.as_slice()).unwrap();
    let site = r.label_ip(&site).unwrap() as u32;
    // The IsAlive stand-in: returns the pawn's health byte.
    let mut b = CodeAssembler::new(32).unwrap();
    b.movzx(eax, byte_ptr(ecx + 0x3a2)).unwrap();
    b.ret().unwrap();
    let code = b.assemble(u64::from(IS_ALIVE)).unwrap();
    m.mem_mut().write_bytes(IS_ALIVE, &code).unwrap();
    m.mem_mut().write_u32(SLOT, IS_ALIVE).unwrap();
    m.mem_mut().write_bytes(PAWN + 0x3a2, &[1]).unwrap();
    m.cpu_mut().gpr[6] = CONTROLLER;
    (m, site)
}

#[test]
fn a_terrorist_ai_without_a_pawn_counts_as_not_alive() {
    let (mut m, site) = machine();
    m.mem_mut().write_u32(CONTROLLER + 0x5b0, 0).unwrap();
    // Unguarded: the null pawn faults, as in the crash.
    assert!(matches!(m.call(CODE, &[]), Err(ExecError::PageFault { .. })));
    assert!(visible_terrorist::install_at(&mut m, site, SLOT).unwrap());
    m.cpu_mut().gpr[6] = CONTROLLER;
    assert_eq!(m.call(CODE, &[]), Ok(0));
    assert_eq!(visible_terrorist::skipped(&m), 1);
}

#[test]
fn a_terrorist_ai_with_a_pawn_still_asks_is_alive() {
    let (mut m, site) = machine();
    m.mem_mut().write_u32(CONTROLLER + 0x5b0, PAWN).unwrap();
    assert!(visible_terrorist::install_at(&mut m, site, SLOT).unwrap());
    assert_eq!(m.call(CODE, &[]), Ok(1));
    m.mem_mut().write_bytes(PAWN + 0x3a2, &[0]).unwrap();
    assert_eq!(m.call(CODE, &[]), Ok(0));
    assert_eq!(visible_terrorist::skipped(&m), 0);
}

#[test]
fn a_site_that_is_not_the_expected_call_is_left_alone() {
    let (mut m, site) = machine();
    assert!(!visible_terrorist::install_at(&mut m, site, SLOT + 4).unwrap());
    let mut now = [0u8; 6];
    m.mem().read_bytes(site, &mut now).unwrap();
    assert_eq!(now[..2], [0xFF, 0x15], "unchanged");
}

#[test]
fn build_412_has_the_call_site() {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return;
    }
    let game = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../game"));
    let Ok(bytes) = std::fs::read(game.join("system/R6Engine.dll")) else { return };
    let mut mem = GuestMemory::new().unwrap();
    let img = pe_loader::load_image(&mut mem, "R6Engine.dll", &bytes).unwrap();
    let mut m = Machine::new(mem).unwrap();
    assert!(visible_terrorist::install(&mut m, img.base).unwrap(), "build 412's call site");
}
