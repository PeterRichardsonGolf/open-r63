//! An actor that only grazes a pawn's path no longer trips 1.60's `PickActorAdjust` asserts.
//!
//! `AR6Pawn::PickActorAdjust` (R6Engine.dll, called from `R6AIController.NotifyBump` when a
//! walking AI pawn bumps an actor) measures the bumped actor's offset across the pawn's
//! heading. When the offset's size is above the two collision radii summed, the actor is not
//! in the way and the function returns 1. Otherwise it works out the room on each side
//! (radii minus offset, radii plus offset) and asserts both are positive
//! (`fAdjustDistLeft>0.f`, line 979; `fAdjustDistRight>0.f`, line 980). On an exact touch,
//! where the offset is exactly the radii, one side's room is 0 and the game dies on the
//! assert. An observer run hit line 980 (ECT squad, Embassy).
//!
//! The fix makes the outer test "at or above the radii": the mask the code applies to the
//! comparison's FPU flags goes from "below or equal" to "below", one byte. A grazing actor
//! then counts as not in the way, as any actor a hair further out does, and both rooms are
//! positive whenever the function goes on. `RS3_PICK_ADJUST_FIX=0` keeps 1.60's code.

use iced_x86::{Mnemonic, Register};
use x86_jit::{ExecError, Machine};

use crate::hle::identity::{self, Span, shape};

/// R6Engine.dll build 412: `AR6Pawn::PickActorAdjust`; in it the offset-against-radii test
/// (an x87 compare with a local, the FPU flags tested against a mask, and a branch to `OUTSIDE`)
/// at `TEST_AT`, and the RVA of the mask byte.
const PICK_ACTOR_ADJUST: u32 = 0x2_6140;
const TEST_AT: u32 = 0x2_62af;
const OUTSIDE: u32 = 0x2_6531;
const MASK_AT: u32 = 0x2_62b6;
/// The FPU flag mask the original tests (C3 | C0: below or equal) and the fix's (C0: below).
const BELOW_OR_EQUAL: u64 = 0x41;
const BELOW: u8 = 0x01;

/// Whether R6Engine.dll at `base` is build 412's (its header) with the test as above.
fn is_412(m: &Machine, base: u32) -> bool {
    if !identity::image_is_412(m, base, "R6Engine.dll") {
        return false;
    }
    let Some(span) = Span::decode(m, base + PICK_ACTOR_ADJUST, base + OUTSIDE) else {
        return false;
    };
    span.at(base + TEST_AT, 4).is_some_and(|i| {
        i[0].mnemonic() == Mnemonic::Fcomp
            && i[0].memory_size() == iced_x86::MemorySize::Float32
            && shape::mem(&i[0], Register::EBP, -0x30)
            && i[1].mnemonic() == Mnemonic::Fnstsw
            && i[1].op0_register() == Register::AX
            && i[2].mnemonic() == Mnemonic::Test
            && i[2].op0_register() == Register::AH
            && i[2].immediate(1) == BELOW_OR_EQUAL
            && i[2].next_ip32() - 1 == base + MASK_AT
            && shape::jcc(&i[3], Mnemonic::Je, base + OUTSIDE)
    })
}

/// Patches the test. Returns whether R6Engine.dll is build 412's (`Ok(false)`: unchanged).
pub fn install(m: &mut Machine, r6engine: u32) -> Result<bool, ExecError> {
    if !is_412(m, r6engine) {
        return Ok(false);
    }
    m.mem_mut().write_bytes(r6engine + MASK_AT, &[BELOW])?;
    m.forget_translations();
    Ok(true)
}
