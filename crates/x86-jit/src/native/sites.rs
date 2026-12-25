//! Finding instructions in a loaded module's code, for the ones native mode has to replace.

use iced_x86::{Decoder, DecoderOptions, Mnemonic};

use crate::{ExecError, Machine};

/// The instructions [`sites`] can look for, with their bytes (none of them takes operands).
fn bytes_of(want: Mnemonic) -> &'static [u8] {
    match want {
        Mnemonic::Cpuid => &[0x0F, 0xA2],
        Mnemonic::Rdtsc => &[0x0F, 0x31],
        Mnemonic::Rdtscp => &[0x0F, 0x01, 0xF9],
        other => unreachable!("no byte pattern for {other:?}"),
    }
}

/// Real `want` instructions in `code` (loaded at guest address `base`): each place with its bytes
/// that linear decoding reaches as an instruction start from 32, 48 and 64 bytes before it. The
/// same bytes inside another instruction (an immediate, a displacement) or in data between
/// functions are skipped.
pub(crate) fn sites(code: &[u8], base: u32, want: Mnemonic) -> Vec<u32> {
    let pattern = bytes_of(want);
    code.windows(pattern.len())
        .enumerate()
        .filter(|&(i, w)| {
            w == pattern
                && [32usize, 48, 64].iter().all(|&back| lands_on(code, base, i.saturating_sub(back), i, want))
        })
        .map(|(i, _)| base.wrapping_add(i as u32))
        .collect()
}

fn lands_on(code: &[u8], base: u32, start: usize, target: usize, want: Mnemonic) -> bool {
    let ip0 = u64::from(base) + start as u64;
    let at = u64::from(base) + target as u64;
    let mut d = Decoder::with_ip(32, &code[start..], ip0, DecoderOptions::NONE);
    while d.can_decode() {
        let ip = d.ip();
        let ins = d.decode();
        if ip == at {
            return ins.mnemonic() == want;
        }
        if ip > at {
            return false;
        }
    }
    false
}

/// The executable sections (address, length) of the module just loaded at `base`. `None` for a
/// SteamStub image (`.bind`): it decrypts its own code at run time, so it is never patched.
pub(crate) fn code_sections(m: &Machine, base: u32) -> Result<Option<Vec<(u32, u32)>>, ExecError> {
    const IMAGE_SCN_MEM_EXECUTE: u32 = 0x2000_0000;
    let mem = m.mem();
    let nt = base.wrapping_add(mem.read_u32(base + 0x3C)?);
    let sections = u32::from(mem.read_u16(nt + 6)?);
    let table = nt + 24 + u32::from(mem.read_u16(nt + 20)?);
    let mut ranges = Vec::new();
    for i in 0..sections {
        let s = table + 40 * i;
        let mut name = [0u8; 8];
        mem.read_bytes(s, &mut name)?;
        if name.starts_with(b".bind") {
            return Ok(None);
        }
        let (vsize, rva, flags) = (mem.read_u32(s + 8)?, mem.read_u32(s + 12)?, mem.read_u32(s + 36)?);
        if flags & IMAGE_SCN_MEM_EXECUTE != 0 && vsize != 0 {
            ranges.push((base + rva, vsize));
        }
    }
    Ok(Some(ranges))
}
