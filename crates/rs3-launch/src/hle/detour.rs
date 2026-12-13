//! Detours: a host function run at a guest function's entry or at an instruction inside one, with
//! the displaced instructions kept in a small guest stub so the original still runs.
//!
//! The other hooks in this crate patch one `call` site or one instruction each. The widescreen
//! HUD (`hudwide`, a port of EnhancedRS3's `hud_widescreen.cpp`) hooks about twenty functions by
//! their entries, as EnhancedRS3 does with SafetyHook; this is that tool. It patches bytes, so
//! it works the same under every execution backend.
//!
//! - **Entry** ([`entry`]): the function's first instructions (whole ones, at least five bytes)
//!   become `jmp host`. The host function sees the function's own entry state: the return
//!   address at `[esp]`, the arguments above it, `ecx` for a thiscall. It ends with [`pass`] to
//!   run the original (after changing arguments, say), or returns to the caller itself with
//!   `HostRet::Ret` / `RetN`. `Detour::original` can also be called (`Machine::call`) from the
//!   host function: it is the unhooked function.
//! - **Mid** ([`mid`]): the instructions at a site become `jmp stub`; the stub is
//!   `pushfd; call host; popfd; <the displaced instructions>; jmp back`. The host function sees
//!   every register as at the site, except `esp`, which is eight lower ([`site_esp`]); it
//!   returns `HostRet::Ret`. The flags are saved round the call: the translator does not carry
//!   them across a `call` (a carry set before the site was gone after it without the save).
//!
//! Displaced instructions must be movable: a `call rel32` or `jmp rel32` is relocated; any other
//! branch or a `ret` among them refuses the detour and writes nothing. Nothing here knows whether
//! a later instruction of the function jumps back into the displaced bytes: callers check their
//! sites (`hle::identity`) before they install.

use iced_x86::{Decoder, DecoderOptions, FlowControl};
use x86_jit::{ExecError, HostFn, HostRet, Machine};

/// The most a stub needs: `pushfd`, a `call`, `popfd`, up to 20 bytes of displaced instructions, a `jmp`.
pub const STUB_MAX: usize = 32;

/// An installed entry detour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Detour {
    /// The hooked function.
    pub entry: u32,
    /// Guest code that runs the function as it was: the displaced instructions, then a jump to
    /// the rest.
    pub original: u32,
}

fn rel32(op: u8, from: u32, to: u32) -> [u8; 5] {
    let rel = to.wrapping_sub(from.wrapping_add(5)).to_le_bytes();
    [op, rel[0], rel[1], rel[2], rel[3]]
}

/// The whole instructions at `at` that cover at least five bytes, as they must read at `to`,
/// and their length at `at`.
fn displaced(m: &Machine, at: u32, to: u32) -> Result<(Vec<u8>, usize), ExecError> {
    let refuse = |why: &str| ExecError::Host(format!("detour at {at:#x}: {why}"));
    let mut bytes = [0u8; 24];
    m.mem().read_bytes(at, &mut bytes)?;
    let mut decoder = Decoder::with_ip(32, &bytes, u64::from(at), DecoderOptions::NONE);
    let (mut out, mut len) = (Vec::new(), 0usize);
    while len < 5 {
        let i = decoder.decode();
        if i.is_invalid() || len + i.len() > bytes.len() {
            return Err(refuse("an instruction that does not decode"));
        }
        let raw = &bytes[len..len + i.len()];
        match (i.flow_control(), raw[0]) {
            (FlowControl::Next | FlowControl::IndirectCall, _) => out.extend_from_slice(raw),
            (FlowControl::Call, 0xE8) | (FlowControl::UnconditionalBranch, 0xE9) => {
                let here = to.wrapping_add(out.len() as u32);
                out.extend(rel32(raw[0], here, i.near_branch32()));
            }
            _ => return Err(refuse("a branch or return that cannot be moved")),
        }
        len += i.len();
    }
    Ok((out, len))
}

/// `jmp to` at `at`, the rest of `len` bytes filled with `nop`.
fn patch_jmp(m: &mut Machine, at: u32, len: usize, to: u32) -> Result<(), ExecError> {
    let mut patch = vec![0x90u8; len];
    patch[..5].copy_from_slice(&rel32(0xE9, at, to));
    m.mem_mut().write_bytes(at, &patch)?;
    Ok(())
}

/// [`entry`] with the stub at `stub_at` (`STUB_MAX` bytes of executable guest memory).
pub fn entry_at(m: &mut Machine, at: u32, stub_at: u32, name: &str, host: HostFn) -> Result<Detour, ExecError> {
    let (mut stub, len) = displaced(m, at, stub_at)?;
    let here = stub_at.wrapping_add(stub.len() as u32);
    stub.extend(rel32(0xE9, here, at.wrapping_add(len as u32)));
    debug_assert!(stub.len() <= STUB_MAX);
    m.mem_mut().write_bytes(stub_at, &stub)?;
    let thunk = m.register_host("rs3", name, host);
    patch_jmp(m, at, len, thunk)?;
    m.forget_translations();
    Ok(Detour { entry: at, original: stub_at })
}

/// [`mid`] with the stub at `stub_at` (`STUB_MAX` bytes of executable guest memory).
pub fn mid_at(m: &mut Machine, at: u32, stub_at: u32, name: &str, host: HostFn) -> Result<u32, ExecError> {
    let (body, len) = displaced(m, at, stub_at.wrapping_add(7))?;
    let thunk = m.register_host("rs3", name, host);
    let mut stub = vec![0x9C]; // pushfd
    stub.extend(rel32(0xE8, stub_at.wrapping_add(1), thunk));
    stub.push(0x9D); // popfd
    stub.extend(body);
    let here = stub_at.wrapping_add(stub.len() as u32);
    stub.extend(rel32(0xE9, here, at.wrapping_add(len as u32)));
    debug_assert!(stub.len() <= STUB_MAX);
    m.mem_mut().write_bytes(stub_at, &stub)?;
    patch_jmp(m, at, len, stub_at)?;
    m.forget_translations();
    Ok(stub_at)
}

/// Runs `host` at the entry of the guest function at `at` (see the module's text). The stub
/// lives on the guest's process heap.
pub fn entry(m: &mut Machine, at: u32, name: &str, host: HostFn) -> Result<Detour, ExecError> {
    // Checked before the allocation, so a refused site leaves nothing behind.
    displaced(m, at, 0)?;
    let stub_at = win_api::alloc_guest(m, &[0xCC; STUB_MAX])?;
    entry_at(m, at, stub_at, name, host)
}

/// Runs `host` before the instructions at `at`, inside a function (see the module's text).
/// Returns the stub's address.
pub fn mid(m: &mut Machine, at: u32, name: &str, host: HostFn) -> Result<u32, ExecError> {
    displaced(m, at, 0)?;
    let stub_at = win_api::alloc_guest(m, &[0xCC; STUB_MAX])?;
    mid_at(m, at, stub_at, name, host)
}

/// A mid hook's view of the stack pointer at its site (the stub pushed the flags and the
/// `call`'s return address).
pub fn site_esp(m: &Machine) -> u32 {
    m.cpu().gpr[4].wrapping_add(8)
}

/// Ends an entry hook's host function by running the original: `Ok(detour::pass(m, original))`.
pub fn pass(m: &mut Machine, original: u32) -> HostRet {
    m.cpu_mut().eip = original;
    HostRet::Jump
}
