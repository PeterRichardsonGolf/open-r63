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

use guest_mem::MemError;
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

/// Writes `limit` with `write` at each of `places`. When one fails, [`STOCK`] goes back there too, as
/// a write can fail after its copy (the page's protection is given back last), and in all places before
/// it. The error names those that do not read [`STOCK`] then, and those that do but whose write failed.
fn write_all(
    m: &mut Machine,
    places: &[u32],
    limit: u32,
    write: impl Fn(&mut Machine, u32, u32) -> Result<(), MemError>,
) -> Result<(), ExecError> {
    for (k, &at) in places.iter().enumerate() {
        let Err(e) = write(m, at, limit) else {
            continue;
        };
        let (mut left, mut open) = (String::new(), String::new());
        for &at in &places[..=k] {
            let back = write(m, at, STOCK);
            if m.mem().read_u32(at) != Ok(STOCK) {
                left.push_str(&format!(" {at:#x}"));
            } else if let Err(e) = back {
                open.push_str(&format!(" {at:#x} ({e})"));
            }
        }
        if left.is_empty() && open.is_empty() {
            return Err(e.into());
        }
        let mut why = e.to_string();
        if !left.is_empty() {
            why.push_str(&format!("; 1.60's limit could not be put back at{left}"));
        }
        if !open.is_empty() {
            why.push_str(&format!(
                "; 1.60's limit is back, but the page may have kept another protection at{open}"
            ));
        }
        return Err(ExecError::Host(why));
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
    let written = write_all(m, places.as_flattened(), limit, |m, at, v| {
        m.mem_mut().write_u32(at, v)
    });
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

    const AT: u32 = 0x1_0000;
    const PLACES: [u32; 3] = [AT, AT + 4, AT + 8];

    fn machine() -> Machine {
        let mut mem = GuestMemory::new().unwrap();
        mem.map(AT, 0x1000, Prot::RW).unwrap();
        let mut m = Machine::new(mem).unwrap();
        for at in PLACES {
            m.mem_mut().write_u32(at, STOCK).unwrap();
        }
        m
    }

    fn numbers(m: &Machine) -> [u32; 3] {
        PLACES.map(|at| m.mem().read_u32(at).unwrap())
    }

    /// Writes, and then fails for `limit` at the second place, as a write whose page does not get its
    /// protection back.
    fn fails_after_the_copy(m: &mut Machine, at: u32, v: u32) -> Result<(), MemError> {
        m.mem_mut().write_u32(at, v)?;
        match (at, v) {
            (0x1_0004, LIMIT) => Err(MemError::Os("protection".into())),
            _ => Ok(()),
        }
    }

    #[test]
    fn a_write_that_fails_puts_the_stock_limit_back() {
        let mut m = machine();
        let e = write_all(&mut m, &PLACES, LIMIT, fails_after_the_copy).unwrap_err();
        assert_eq!(numbers(&m), [STOCK; 3], "all places or none");
        assert!(!e.to_string().contains("put back"), "{e}");
        write_all(&mut m, &PLACES, LIMIT, |m, at, v| {
            m.mem_mut().write_u32(at, v)
        })
        .unwrap();
        assert_eq!(numbers(&m), [LIMIT; 3]);
    }

    /// The first place keeps our limit: the others go back all the same, and the error says which did not.
    #[test]
    fn a_limit_that_cannot_be_put_back_is_named() {
        let mut m = machine();
        let e = write_all(&mut m, &PLACES, LIMIT, |m, at, v| match (at, v) {
            (AT, STOCK) => Err(MemError::Os("protection".into())),
            _ => fails_after_the_copy(m, at, v),
        })
        .unwrap_err()
        .to_string();
        assert_eq!(numbers(&m), [LIMIT, STOCK, STOCK]);
        assert!(e.ends_with("could not be put back at 0x10000"), "{e}");
    }

    /// The number is back everywhere, but the second page's protection is not: the error says where.
    #[test]
    fn a_page_that_keeps_another_protection_is_named() {
        let mut m = machine();
        let e = write_all(&mut m, &PLACES, LIMIT, |m, at, v| {
            m.mem_mut().write_u32(at, v)?;
            match at {
                0x1_0004 => Err(MemError::Os("protection".into())),
                _ => Ok(()),
            }
        })
        .unwrap_err()
        .to_string();
        assert_eq!(numbers(&m), [STOCK; 3]);
        assert!(!e.contains("could not be put back"), "{e}");
        assert!(e.contains("another protection at 0x10004 ("), "{e}");
        assert!(!e.contains("0x10000"), "{e}");
    }
}
