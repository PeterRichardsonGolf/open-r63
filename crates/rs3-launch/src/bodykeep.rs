//! A dead man's body stays when its physics fails.
//!
//! Build 412 Engine.dll looks at every step of the body physics for a speed or a force that is no
//! number (infinite, or NaN). It sets the speeds and forces of that group to zero, logs
//! `(Karma:) SimError!`, and destroys each actor whose `KarmaParams.bDestroyOnSimError` is set, which
//! is the class default and nowhere changed. For a crate that is a crate less. For the player's own
//! body it is the end of the round: `R6Pawn.Destroyed` empties the player's team, and
//! `R6GameInfo.ChangeTeams` does nothing for a player without a pawn, so no other man can be taken
//! over. See `docs/re/body-sim-error.md`.
//!
//! A mid detour at the test of that flag clears it for an actor that is a body (`PHYS_KarmaRagDoll`).
//! The game's own code then leaves him where he is, with his speed at zero. It runs only after such an
//! error. `RS3_BODY_KEEP=0` leaves the game's own way.

use iced_x86::{Code, Mnemonic, Register};
use x86_jit::{ExecError, HostRet, Machine};

use crate::hle::identity::{self, shape};

/// In the check of one physics step (RVA 0x5e800): the load of the flag's byte (ESI the actor's
/// `KarmaParams`, EDI the actor), its test, and the branch past the list of what is destroyed.
const SITE: u32 = 0x5_ea74;
const SPARED: u32 = 0x5_eaa8;
/// `UKarmaParams`' flags; `bDestroyOnSimError` is the eighth.
const FLAGS: u32 = 0x4c;
const DESTROY: u8 = 0x80;
const PHYSICS: u32 = 0x2c;
const KARMA_RAGDOLL: u8 = 14;

struct Hook {
    kept: u64,
}

fn site_is_412(m: &Machine, engine: u32) -> bool {
    if !identity::image_is_412(m, engine, "Engine.dll") {
        return false;
    }
    let Some(i) = identity::instructions(m, engine + SITE, 3) else { return false };
    i[0].code() == Code::Mov_r8_rm8
        && i[0].op0_register() == Register::AL
        && shape::mem(&i[0], Register::ESI, FLAGS as i32)
        && i[1].mnemonic() == Mnemonic::Test
        && i[1].op0_register() == Register::AL
        && i[1].op1_register() == Register::AL
        && shape::jcc(&i[2], Mnemonic::Jns, engine + SPARED)
}

/// Keeps bodies in Engine.dll at `engine`. False, with nothing changed, when it is not build 412's.
pub fn install(m: &mut Machine, engine: u32) -> Result<bool, ExecError> {
    if !site_is_412(m, engine) {
        return Ok(false);
    }
    crate::hle::detour::mid(m, engine + SITE, "BodyKeep", keep)?;
    m.set_ext(Hook { kept: 0 });
    Ok(true)
}

/// The mid detour: EDI the actor whose physics failed, ESI its `KarmaParams`.
fn keep(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (params, actor) = (m.cpu().gpr[6], m.cpu().gpr[7]);
    if m.mem().read_u8(actor + PHYSICS)? == KARMA_RAGDOLL {
        let flags = m.mem().read_u8(params + FLAGS)?;
        if flags & DESTROY != 0 {
            m.mem_mut().write_u8(params + FLAGS, flags & !DESTROY)?;
            // Once for a body: its other parts come here with the flag cleared.
            if let Some(h) = m.ext_mut::<Hook>() {
                h.kept += 1;
            }
        }
    }
    Ok(HostRet::Ret)
}

/// How many times a body was kept, if the hook is in (`live.json` `bodies_kept`).
pub fn kept(m: &Machine) -> Option<u64> {
    m.ext::<Hook>().map(|h| h.kept)
}
