//! Two ways for a native run to die on purpose, for tests: `RS3_TEST_NATIVE_DEATH=<how>@<frame>`.
//!
//! - `esp`: the guest's stack pointer points nowhere. On Windows the system cannot even report the
//!   next fault then, and the program ends without a word. This is what the marker is for
//!   ([`super::native_marker`]).
//! - `recursion`: a guest function that calls itself for ever. That must end in a crash bundle.

use x86_jit::{ExecError, Machine, native::ExecMode};

/// How to die.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Death {
    Esp,
    Recursion,
}

/// Reads `<how>@<frame>`.
pub fn parse(v: &str) -> Option<(Death, u64)> {
    let (how, frame) = v.split_once('@')?;
    let how = match how {
        "esp" => Death::Esp,
        "recursion" => Death::Recursion,
        _ => return None,
    };
    Some((how, frame.parse().ok()?))
}

/// Runs a few guest instructions that end the run. The translator has no such death: nothing happens
/// there.
pub fn die(m: &mut Machine, how: Death) -> Result<(), ExecError> {
    if m.exec_mode() != ExecMode::Native {
        eprintln!("[native] RS3_TEST_NATIVE_DEATH: this run is not native, it lives on");
        return Ok(());
    }
    let code: &[u8] = match how {
        // mov esp, 8; push eax
        Death::Esp => &[0xBC, 8, 0, 0, 0, 0x50],
        // here: call here
        Death::Recursion => &[0xE8, 0xFB, 0xFF, 0xFF, 0xFF],
    };
    // The first free page in a part of the address space that the game leaves empty.
    let page = (0..0x100)
        .map(|i| 0x6F00_0000 + i * 0x1_0000)
        .find(|&p| m.mem_mut().map(p, 0x1000, guest_mem::Prot::RX).is_ok())
        .ok_or_else(|| ExecError::Host("RS3_TEST_NATIVE_DEATH: no free page".into()))?;
    m.mem_mut().write_bytes(page, code)?;
    eprintln!("[native] RS3_TEST_NATIVE_DEATH: {how:?} at 0x{page:08x}");
    m.call(page, &[]).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_names_the_death_and_the_frame() {
        assert_eq!(parse("esp@800"), Some((Death::Esp, 800)));
        assert_eq!(parse("recursion@1"), Some((Death::Recursion, 1)));
        for bad in ["", "esp", "esp@", "esp@x", "other@5"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
