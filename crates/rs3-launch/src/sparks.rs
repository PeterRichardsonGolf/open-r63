//! The wall-hit spark timer across levels: EnhancedRS3's SparkThrottle (`spark_throttle.cpp`,
//! MIT). Build 412 Engine.dll's `AR6WallHit::SpawnEffects` throttles sparks with a static float
//! (the level time of the last spark) and a "seeded" bit, never reset when a new level loads: after
//! a long mission the next one shows no sparks until its clock passes the old time. Every
//! `UGameEngine::LoadMap` sets the float to -1 and the bit, so the first wall hit can spark.

use x86_jit::{ExecError, HostRet, Machine};

use crate::hle::identity;

const SPAWN_EFFECTS: &str = "?SpawnEffects@AR6WallHit@@UAEXXZ";
const LOAD_MAP: &str = "?LoadMap@UGameEngine@@UAEPAVULevel@@ABVFURL@@PAVUPendingLevel@@PBV?$TMap@VFString@@V1@@@AAVFString@@@Z";
/// In build 412's `SpawnEffects` (RVA 0x1782a0): the test of the "seeded" flag's low bit, and
/// the seeding stores of the timer and of the flag.
const FLAG_TEST: u32 = 0x17_85ce;
const TIMER_STORE: u32 = 0x17_85eb;
const SPAWN_EFFECTS_RVA: u32 = 0x17_82a0;

/// The timer's and the flag's values after a reset, given the flag's current value.
pub fn reset_values(flag: u32) -> (u32, u32) {
    ((-1.0f32).to_bits(), flag | 1)
}

struct Hook {
    timer: u32,
    flag: u32,
    original: u32,
    resets: u64,
    /// `RS3_SPARKS_RESET=0`: watch only (tests of the stock behaviour).
    on: bool,
}

/// The absolute operand of a `[disp32]` memory instruction.
fn abs(i: &iced_x86::Instruction) -> Option<u32> {
    (i.memory_base() == iced_x86::Register::None && i.memory_index() == iced_x86::Register::None)
        .then(|| i.memory_displacement32())
}

/// Finds the timer and flag in Engine.dll at `engine` and detours `UGameEngine::LoadMap`. False,
/// with nothing changed, unless the code is build 412's.
pub fn install(m: &mut Machine, engine: u32) -> Result<bool, ExecError> {
    use iced_x86::Mnemonic::{Fstp, Mov, Test};
    if !identity::image_is_412(m, engine, "Engine.dll") || m.get_proc_address(engine, SPAWN_EFFECTS) != Some(engine + SPAWN_EFFECTS_RVA) {
        return Ok(false);
    }
    let Some(load_map) = m.get_proc_address(engine, LOAD_MAP) else { return Ok(false) };
    let flag_test = identity::instructions(m, engine + FLAG_TEST, 1);
    let stores = identity::instructions(m, engine + TIMER_STORE, 2);
    let (Some(t), Some(st)) = (flag_test, stores) else { return Ok(false) };
    let (Some(flag), Some(timer), Some(flag2)) = (abs(&t[0]), abs(&st[0]), abs(&st[1])) else { return Ok(false) };
    if t[0].mnemonic() != Test || st[0].mnemonic() != Fstp || st[1].mnemonic() != Mov || flag != flag2 {
        return Ok(false);
    }
    let d = crate::hle::detour::entry(m, load_map, "SparkTimerReset", load_map_entry)?;
    let on = std::env::var("RS3_SPARKS_RESET").as_deref() != Ok("0");
    m.set_ext(Hook { timer, flag, original: d.original, resets: 0, on });
    Ok(true)
}

/// `UGameEngine::LoadMap` (thiscall): the reset, then the function.
fn load_map_entry(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (timer, flag, original, on) = {
        let h = m.ext::<Hook>().expect("installed with the detour");
        (h.timer, h.flag, h.original, h.on)
    };
    if on {
        let (t, f) = reset_values(m.mem().read_u32(flag)?);
        m.mem_mut().write_u32(timer, t)?;
        m.mem_mut().write_u32(flag, f)?;
        m.ext_mut::<Hook>().expect("installed").resets += 1;
    }
    Ok(crate::hle::detour::pass(m, original))
}

/// The spark timer's value (None before install).
pub fn timer(m: &Machine) -> Option<f32> {
    let h = m.ext::<Hook>()?;
    m.mem().read_u32(h.timer).ok().map(f32::from_bits)
}

/// Writes the spark timer (tests: the state a long mission leaves).
pub fn poke_timer(m: &mut Machine, v: f32) {
    if let Some(at) = m.ext::<Hook>().map(|h| h.timer) {
        let _ = m.mem_mut().write_u32(at, v.to_bits());
    }
}

/// Resets so far, if installed.
pub fn resets(m: &Machine) -> Option<u64> {
    m.ext::<Hook>().map(|h| h.resets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reset_is_minus_one_and_seeded() {
        assert_eq!(reset_values(0x1234_5670), ((-1.0f32).to_bits(), 0x1234_5671));
        assert_eq!(reset_values(1).1, 1, "the bit stays set, the rest kept");
    }
}
