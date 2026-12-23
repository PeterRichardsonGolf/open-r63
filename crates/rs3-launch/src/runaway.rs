//! The script machine's loop limit: 10,000,000 jumps in a tick instead of 1.60's 1,000,000.
//!
//! Core.dll counts every `Jump` and `JumpIfNot` a script makes since the start of the level's tick
//! (or of the map load). Over 1,000,000 it takes the script for an endless loop and ends the game:
//! "Runaway loop detected (over 1000000 iterations)". A squad start is no endless loop, but it makes
//! and destroys a man again until he fits somewhere, and the scripts walk every actor of the level
//! for each of those tries. 12 men at one point of a map with 7,400 live actors passed the limit
//! (`docs/re/runaway-limit.md`).
//!
//! The limit is a number in four places: in the test of each of the two instructions, and in the
//! message each of them logs. All four are changed in memory at start, or none. The original's
//! `-norunaway` switch still works: over the limit it starts the count again, without a message.
//! `RS3_RUNAWAY_LIMIT=<jumps>` sets another limit (up to 2147483646); 0 keeps 1.60's.

use iced_x86::{Code, Mnemonic, Register};
use x86_jit::{ExecError, Machine};

use crate::hle::identity::{self, Span, shape};

/// 1.60's limit and ours.
pub const STOCK: u32 = 1_000_000;
pub const LIMIT: u32 = 10_000_000;

/// Core.dll build 412: the count of jumps, and the function that logs the message.
const COUNTER: u32 = 0xc_ea78;
const LOGF: u32 = 0x2_ef70;

/// One of the two jump instructions, as RVAs: its entry, the `cmp` with the limit, the branch past
/// the message and where that goes, the `push` of the limit for the message, and the `call` that
/// logs it.
struct Site {
    entry: u32,
    test: u32,
    branch: u32,
    on: u32,
    message: u32,
    log: u32,
}

/// `Jump` and `JumpIfNot`.
const SITES: [Site; 2] = [
    Site {
        entry: 0x1_c410,
        test: 0x1_c416,
        branch: 0x1_c425,
        on: 0x1_c460,
        message: 0x1_c43e,
        log: 0x1_c44e,
    },
    Site {
        entry: 0x1_c480,
        test: 0x1_c486,
        branch: 0x1_c496,
        on: 0x1_c4d1,
        message: 0x1_c4af,
        log: 0x1_c4bf,
    },
];

struct Installed {
    limit: u32,
}

/// Whether the code of `s` in Core.dll at `core` is build 412's, with 1.60's limit in both places.
fn site_is_412(m: &Machine, core: u32, s: &Site) -> bool {
    let counter = (core + COUNTER) as i32;
    let Some(span) = Span::decode(m, core + s.entry, core + s.on) else {
        return false;
    };
    let one = |at: u32| span.at(core + at, 1).map(|i| i[0]);
    let (Some(start), Some(branch), Some(store), Some(message), Some(log)) = (
        span.at(core + s.entry, 3),
        one(s.branch),
        span.before(core + s.branch, 1),
        one(s.message),
        one(s.log),
    ) else {
        return false;
    };
    start[0].mnemonic() == Mnemonic::Mov
        && start[0].op0_register() == Register::EAX
        && shape::mem(&start[0], Register::None, counter)
        && start[1].mnemonic() == Mnemonic::Inc
        && start[1].op0_register() == Register::EAX
        && start[2].ip32() == core + s.test
        && start[2].code() == Code::Cmp_EAX_imm32
        && start[2].immediate32() == STOCK
        && store[0].mnemonic() == Mnemonic::Mov
        && store[0].op1_register() == Register::EAX
        && shape::mem(&store[0], Register::None, counter)
        && shape::jcc(&branch, Mnemonic::Jle, core + s.on)
        && message.code() == Code::Pushd_imm32
        && message.immediate32() == STOCK
        && shape::call(&log, core + LOGF)
}

/// The limit `RS3_RUNAWAY_LIMIT`'s value asks for: [`LIMIT`] when unset, `Ok(None)` (keep 1.60's)
/// for 0. `Err` for what is no usable limit: the engine compares signed, so with `i32::MAX` no count
/// would ever be over it.
pub fn asked(value: Option<&str>) -> Result<Option<u32>, String> {
    let Some(value) = value else {
        return Ok(Some(LIMIT));
    };
    match value.trim().parse::<i32>() {
        Ok(0) => Ok(None),
        Ok(n) if n > 0 && n < i32::MAX => Ok(Some(n as u32)),
        _ => Err(format!(
            "RS3_RUNAWAY_LIMIT={value} is ignored: not a number from 0 to {}",
            i32::MAX - 1
        )),
    }
}

/// Writes `limit` at each of `places`, or puts [`STOCK`] back where it was written already.
fn write_all(m: &mut Machine, places: &[u32], limit: u32) -> Result<(), ExecError> {
    for (done, &at) in places.iter().enumerate() {
        if let Err(e) = m.mem_mut().write_u32(at, limit) {
            for &at in &places[..done] {
                m.mem_mut().write_u32(at, STOCK)?;
            }
            return Err(e.into());
        }
    }
    Ok(())
}

/// Writes `limit` in the four places. `Ok(false)`, with nothing changed, unless Core.dll at `core`
/// is build 412's with both instructions as described.
pub fn install(m: &mut Machine, core: u32, limit: u32) -> Result<bool, ExecError> {
    if !identity::image_is_412(m, core, "Core.dll")
        || !SITES.iter().all(|s| site_is_412(m, core, s))
    {
        return Ok(false);
    }
    // `cmp eax, imm32` and `push imm32`: one opcode byte, then the number.
    let places = SITES.map(|s| [core + s.test + 1, core + s.message + 1]);
    let written = write_all(m, places.as_flattened(), limit);
    m.forget_translations();
    written?;
    m.set_ext(Installed { limit });
    Ok(true)
}

/// Sets the limit `value` (of `RS3_RUNAWAY_LIMIT`) asks for and returns the lines for the log.
pub fn apply(m: &mut Machine, core: u32, value: Option<&str>) -> String {
    let (asked, ignored) = match asked(value) {
        Ok(asked) => (asked, String::new()),
        Err(why) => (Some(LIMIT), format!("[runaway] {why}\n")),
    };
    let Some(limit) = asked else {
        return format!("[runaway] off: a script loop stops after 1.60's {STOCK} jumps");
    };
    let line = match install(m, core, limit) {
        Ok(true) => {
            format!("[runaway] a script loop stops after {limit} jumps in a tick (1.60: {STOCK})")
        }
        Ok(false) => "[runaway] Core.dll is not 1.60 build 412: its script loop limit stays".into(),
        Err(e) => format!("[runaway] the script loop limit failed: {e}"),
    };
    ignored + &line
}

/// The limit set, if it was (`live.json` `runaway_limit`).
pub fn limit(m: &Machine) -> Option<u32> {
    m.ext::<Installed>().map(|i| i.limit)
}

#[cfg(test)]
mod tests {
    use guest_mem::{GuestMemory, Prot};

    use super::*;

    #[test]
    fn a_write_that_fails_puts_the_stock_limit_back() {
        const AT: u32 = 0x1_0000;
        let mut mem = GuestMemory::new().unwrap();
        mem.map(AT, 0x1000, Prot::RW).unwrap();
        let mut m = Machine::new(mem).unwrap();
        m.mem_mut().write_u32(AT, STOCK).unwrap();
        m.mem_mut().write_u32(AT + 4, STOCK).unwrap();
        assert!(write_all(&mut m, &[AT, AT + 4, 0x7000_0000], LIMIT).is_err());
        let now = [AT, AT + 4].map(|at| m.mem().read_u32(at).unwrap());
        assert_eq!(now, [STOCK; 2], "all places or none");
        write_all(&mut m, &[AT, AT + 4], LIMIT).unwrap();
        assert_eq!(m.mem().read_u32(AT + 4).unwrap(), LIMIT);
    }
}
