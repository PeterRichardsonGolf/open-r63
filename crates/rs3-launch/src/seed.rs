//! The engine's random seed. `UEngine::Init` calls `appRandInit(rdtsc)`, and `appRandInit` is a
//! `jmp` to the CRT's `srand`, so the whole run's random numbers (terrorist spawns, AI choices)
//! follow from the cycle counter at that moment: no two runs, and no replay, have the same
//! ones. This puts a few guest instructions in front of that jump that note the first seed and,
//! for a replay, substitute the recorded one. Only Core.dll's `appRandInit` is touched, and only
//! when it is the 6-byte `jmp [import]` of build 412.

use x86_jit::{ExecError, Machine};

/// The seed slots of an installed hook.
#[derive(Debug, Clone, Copy)]
pub struct Hook {
    seen: u32,
    count: u32,
}

/// `jmp dword [abs32]`.
const JMP_IND: [u8; 2] = [0xFF, 0x25];

/// The hook's guest code and the offsets of its three data dwords, for the import slot `slot`
/// and the data starting at `data`: `seen` (the first seed in use), `count` (calls so far) and
/// `override` (the seed to use for the first call, 0: none).
fn stub(slot: u32, data: u32) -> Vec<u8> {
    let (seen, count, over) = (data, data + 4, data + 8);
    let mut c = vec![0x8B, 0x0D]; // mov ecx, [count]
    c.extend(count.to_le_bytes());
    c.extend([0x85, 0xC9]); // test ecx, ecx
    c.extend([0x75, 0x19]); // jnz skip: only the first call
    c.extend([0x8B, 0x44, 0x24, 0x04]); // mov eax, [esp+4] (the seed)
    c.extend([0x8B, 0x0D]); // mov ecx, [override]
    c.extend(over.to_le_bytes());
    c.extend([0x85, 0xC9]); // test ecx, ecx
    c.extend([0x74, 0x06]); // jz store
    c.extend([0x8B, 0xC1]); // mov eax, ecx
    c.extend([0x89, 0x4C, 0x24, 0x04]); // mov [esp+4], ecx
    c.push(0xA3); // store: mov [seen], eax (the seed in use)
    c.extend(seen.to_le_bytes());
    // skip:
    c.extend([0xFF, 0x05]); // inc dword [count]
    c.extend(count.to_le_bytes());
    c.extend(JMP_IND); // jmp [slot]: the original
    c.extend(slot.to_le_bytes());
    c
}

/// Installs the hook on Core.dll's `appRandInit`; `seed` is the seed the first call gets instead
/// of its own (`None`: its own, noted). `Ok(None)` when Core.dll is not 1.60 build 412's shape.
pub fn install(m: &mut Machine, seed: Option<u32>) -> Result<Option<Hook>, ExecError> {
    let Some(core) = m.module_handle(Some("core.dll")) else { return Ok(None) };
    let Some(entry) = m.get_proc_address(core, "?appRandInit@@YAXH@Z") else { return Ok(None) };
    let mut head = [0u8; 6];
    m.mem().read_bytes(entry, &mut head)?;
    if head[..2] != JMP_IND {
        return Ok(None);
    }
    let slot = u32::from_le_bytes([head[2], head[3], head[4], head[5]]);
    // The import slot must be inside Core.dll and hold a pointer into guest code.
    let target = m.mem().read_u32(slot)?;
    if m.module_handle(Some("msvcr71.dll")).is_none_or(|b| target < b) {
        return Ok(None);
    }
    let code = stub(slot, 0);
    let at = win_api::alloc_guest(m, &[code.as_slice(), &[0u8; 12]].concat())?;
    let data = at + code.len() as u32;
    let code = stub(slot, data);
    m.mem_mut().write_bytes(at, &code)?;
    m.mem_mut().write_u32(data + 8, seed.unwrap_or(0))?;
    let jmp = at.wrapping_sub(entry.wrapping_add(5)).to_le_bytes();
    m.mem_mut().write_bytes(entry, &[0xE9, jmp[0], jmp[1], jmp[2], jmp[3]])?;
    m.forget_translations();
    Ok(Some(Hook { seen: data, count: data + 4 }))
}

impl Hook {
    /// The seed `srand` first got (the replay's, if one was substituted), once it has been called.
    pub fn first_seed(&self, m: &Machine) -> Option<u32> {
        (m.mem().read_u32(self.count).ok()? > 0).then(|| m.mem().read_u32(self.seen).ok())?
    }
}
