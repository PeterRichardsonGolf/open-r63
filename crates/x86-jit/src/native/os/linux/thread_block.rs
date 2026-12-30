//! The guest's FS on Linux: one LDT entry per guest thread, whose base is the thread's TEB.

use super::fs_sels::FsSels;
use crate::native::stubs::Ctx;

/// FS selector per guest thread, keyed by its TEB address (`Cpu::fs_base`): one LDT entry each,
/// made the first time that thread runs.
#[derive(Debug)]
pub(crate) struct ThreadBlocks(FsSels);

impl ThreadBlocks {
    /// With the main guest thread's: LDT entry 0 for its TEB.
    pub(crate) fn new(main_teb: u32) -> Result<Self, crate::ExecError> {
        Ok(Self(FsSels::new((main_teb, ldt_set(0, main_teb)?))))
    }

    /// Puts the FS of the thread with this TEB where the entry stub loads it from. A guest thread
    /// running for the first time gets the next LDT entry.
    pub(crate) fn select(&mut self, teb: u32, ctx: &mut Ctx) -> Result<(), crate::ExecError> {
        ctx.fs_sel = u32::from(self.0.get_or_add(teb, |entry| ldt_set(entry, teb))?);
        Ok(())
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
}

/// An LDT entry for a 32-bit data segment at `base` (4 KiB, byte granular), as FS for a guest
/// thread's TEB. Returns its selector (`(entry << 3) | 7`: LDT, ring 3).
fn ldt_set(entry: u32, base: u32) -> Result<u16, crate::ExecError> {
    #[repr(C)]
    struct UserDesc {
        entry_number: u32,
        base_addr: u32,
        limit: u32,
        flags: u32,
    }
    // seg_32bit (bit 0) | useable (bit 6); contents 0 (data), writable, present, byte limit.
    let d = UserDesc {
        entry_number: entry,
        base_addr: base,
        limit: 0xFFF,
        flags: 1 | (1 << 6),
    };
    // SAFETY: modify_ldt(1, desc, sizeof desc) writes one LDT entry from our struct.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_modify_ldt,
            1,
            &raw const d,
            std::mem::size_of::<UserDesc>(),
        )
    };
    if rc == 0 {
        Ok(((entry << 3) | 7) as u16)
    } else {
        Err(crate::ExecError::Host(format!(
            "modify_ldt for a TEB at 0x{base:08x}: {}",
            std::io::Error::last_os_error()
        )))
    }
}
