//! A request for no memory (`Malloc(0)`) gives a small block, as in the original game, and no longer ends the game.
//!
//! `RavenShield.exe` cannot be started here, so the engine gets its allocator from `UCC.exe` (see `winmain`). That one
//! is `FMallocAnsi`, whose `Malloc` checks `Size>0` and stops the game when it does not hold. The allocator of
//! `RavenShield.exe` is `FMallocWindows`, which has no such check: a request for 0 bytes gets a block of its smallest
//! size. The sound system makes such a request for a sound bank that lists an empty block of data, which stopped some
//! maps while they loaded (`docs/re/malloc-zero.md`).
//!
//! The check is one conditional jump: past the message when the size is above 0. It is made unconditional in memory at
//! start, which is one byte. The C library then gets the request, and its `malloc(0)` returns a block that can be
//! freed. Every other size took the jump before and takes it now. `Realloc` has no such check in either program: with a
//! size of 0 both free the block and return null.

use iced_x86::{Code, Mnemonic, Register};
use x86_jit::{ExecError, Machine};

use crate::hle::identity::{Span, shape};

/// `UCC.exe` (1.60, always at its preferred base): `FMallocAnsi::Malloc` from where it reads the size to its call of the
/// C library's `malloc`, the jump past the message, and where that goes.
const FROM: u32 = 0x0040_19ed;
const JUMP: u32 = 0x0040_19fd;
const ON: u32 = 0x0040_1a14;
const END: u32 = 0x0040_1a1b;
/// The text of the check, and its line in the file it is in.
const TEXT: (u32, &[u8]) = (0x0040_a754, b"Size>0\0");
const LINE: u32 = 21;
/// A short jump, always taken. The byte after it is the distance, which stays.
const JMP_SHORT: u8 = 0xeb;

/// Whether the code is the check described above.
fn is_the_check(m: &Machine) -> bool {
    let Some(span) = Span::decode(m, FROM, END) else {
        return false;
    };
    let mut text = [0u8; 7];
    let (Some(size), Some(check), Some(on)) = (span.at(FROM, 2), span.at(JUMP, 6), span.at(ON, 2)) else {
        return false;
    };
    m.mem().read_bytes(TEXT.0, &mut text).is_ok()
        && text == TEXT.1
        && shape::load(&size[0], Register::ESI, Register::EBP, 8)
        && size[1].mnemonic() == Mnemonic::Test
        && size[1].op0_register() == Register::ESI
        && size[1].op1_register() == Register::ESI
        && check[0].code() == Code::Ja_rel8_32
        && shape::jcc(&check[0], Mnemonic::Ja, ON)
        && shape::push_imm(&check[1], LINE)
        && shape::push_imm(&check[3], TEXT.0)
        && shape::call_import(&check[4])
        && check[5].mnemonic() == Mnemonic::Add
        && check[5].next_ip32() == ON
        && shape::push_reg(&on[0], Register::ESI)
        && shape::call_import(&on[1])
}

/// Takes the check out. `Ok(false)`, with nothing changed, unless the code is as described.
pub fn install(m: &mut Machine) -> Result<bool, ExecError> {
    if !is_the_check(m) {
        return Ok(false);
    }
    let written = m.mem_mut().write_bytes(JUMP, &[JMP_SHORT]);
    m.forget_translations_in(JUMP, 1);
    written?;
    Ok(true)
}

/// Takes the check out and returns the line for the log. For `UCC.exe` just loaded, before any of its code runs.
pub fn apply(m: &mut Machine) -> String {
    match install(m) {
        Ok(true) => "[malloc-zero] a request for 0 bytes gets a small block, as in the original".into(),
        Ok(false) => "[malloc-zero] UCC.exe is not the 1.60 one: a request for 0 bytes still ends the game".into(),
        Err(e) => format!("[malloc-zero] failed: {e}"),
    }
}
