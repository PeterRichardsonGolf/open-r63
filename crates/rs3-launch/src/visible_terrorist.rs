//! A terrorist AI without a pawn no longer crashes `CallVisibleTerrorist`.
//!
//! `AR6TerroristAI::execCallVisibleTerrorist` (R6Engine.dll build 412) walks the level's
//! controller list and, for every other terrorist AI, calls `APawn::IsAlive` on its `m_pawn`
//! (+0x5b0) with no check that there is one. A terrorist AI can outlive its pawn: Twi's Tango AI
//! (Community Edition pack) keeps ticking with `Pawn` None ("Accessed None" in its `Tick`), and
//! the next terrorist to call for help then read address 0x3a2 and took the game down
//! (2026-11-29, Safe House). The guard points that one call (`call [IsAlive]` at +0x3de88) at the
//! host: no pawn counts as not alive, so the loop moves on as it does for a dead terrorist; a
//! pawn goes to the real `IsAlive`. `RS3_VISIBLE_TERRORIST_FIX=0` keeps 1.60's behaviour.

use x86_jit::{ExecError, HostRet, Machine};

/// R6Engine.dll build 412 RVAs: the `call dword [IsAlive]` inside `execCallVisibleTerrorist`,
/// and the import slot it goes through.
const SITE: u32 = 0x3_de88;
const SLOT: u32 = 0x4_95f4;

/// The real `IsAlive` and how many pawnless terrorist AIs were skipped.
struct Guard {
    is_alive: u32,
    skipped: u64,
}

/// Installs the guard on R6Engine.dll at `base`. `Ok(false)`: not build 412's code, unchanged.
pub fn install(m: &mut Machine, base: u32) -> Result<bool, ExecError> {
    if std::env::var("RS3_VISIBLE_TERRORIST_FIX").as_deref() == Ok("0") {
        return Ok(false);
    }
    install_at(m, base + SITE, base + SLOT)
}

/// Points the 6-byte `call dword [slot]` at `site` at the guard. `Ok(false)` when the bytes at
/// `site` are not that call.
pub fn install_at(m: &mut Machine, site: u32, slot: u32) -> Result<bool, ExecError> {
    let mut call = [0u8; 6];
    m.mem().read_bytes(site, &mut call)?;
    if call[..2] != [0xFF, 0x15] || u32::from_le_bytes([call[2], call[3], call[4], call[5]]) != slot {
        return Ok(false);
    }
    let is_alive = m.mem().read_u32(slot)?;
    m.set_ext(Guard { is_alive, skipped: 0 });
    let hook = m.register_host("rs3", "VisibleTerroristIsAlive", is_alive_guarded);
    // call rel32 hook; nop
    let rel = hook.wrapping_sub(site.wrapping_add(5));
    let mut patch = vec![0xE8];
    patch.extend(rel.to_le_bytes());
    patch.push(0x90);
    m.mem_mut().write_bytes(site, &patch)?;
    m.forget_translations();
    Ok(true)
}

/// Pawnless terrorist AIs the guard skipped (`live.json` `visible_terrorist_skipped`).
pub fn skipped(m: &Machine) -> u64 {
    m.ext::<Guard>().map_or(0, |g| g.skipped)
}

/// Stands in for `APawn::IsAlive` (thiscall, no arguments): 0 for no pawn, else the real answer.
fn is_alive_guarded(m: &mut Machine) -> Result<HostRet, ExecError> {
    let pawn = m.cpu().gpr[1];
    let g = m.ext_mut::<Guard>().expect("installed with the hook");
    if pawn == 0 {
        g.skipped += 1;
        m.cpu_mut().gpr[0] = 0;
        return Ok(HostRet::Ret);
    }
    let f = g.is_alive;
    let r = m.call_this(f, pawn, &[])?;
    m.cpu_mut().gpr[0] = r;
    Ok(HostRet::Ret)
}
