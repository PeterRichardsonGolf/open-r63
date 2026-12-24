//! The guest's FS on Windows: the entry stub makes the address of the guest thread's TEB the FS
//! base. There is no segment selector to load, so `Ctx::fs_sel` stays 0.

use crate::native::stubs::Ctx;

/// The TEB addresses of the guest threads that have run.
#[derive(Debug)]
pub(crate) struct ThreadBlocks {
    seen: Vec<u32>,
    /// The thread of the last crossing: one thread resumes thousands of times in a row.
    last: u32,
}

impl ThreadBlocks {
    /// With the main guest thread's.
    pub(crate) fn new(main_teb: u32) -> Result<Self, crate::ExecError> {
        Ok(Self {
            seen: vec![main_teb],
            last: main_teb,
        })
    }

    /// Puts the FS base of the thread with this TEB where the entry stub takes it from.
    pub(crate) fn select(&mut self, teb: u32, ctx: &mut Ctx) -> Result<(), crate::ExecError> {
        if teb != self.last {
            if !self.seen.contains(&teb) {
                self.seen.push(teb);
            }
            self.last = teb;
        }
        ctx.guest_fsbase = u64::from(teb);
        Ok(())
    }

    pub(crate) fn len(&self) -> usize {
        self.seen.len()
    }
}
