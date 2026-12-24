//! The guest space at its real addresses on Windows.
//!
//! Windows keeps a few pages below 4 GiB for itself in every process (the shared user data at
//! `0x7FFE0000` for one), so the space cannot be one reservation as on Linux: every free piece is
//! reserved, and what is left is named, page by page and by its holder ([`taken_ranges`]). There
//! is one such reservation in a process. A program that will want it takes it first thing
//! ([`hold_identity`]), before drivers and libraries settle there.

use std::ops::Range;
use std::sync::{Mutex, MutexGuard};

use windows_sys::Win32::System::Memory::{
    MEM_FREE, MEM_IMAGE, MEM_MAPPED, MEM_RELEASE, MEM_RESERVE, MEMORY_BASIC_INFORMATION,
    PAGE_NOACCESS, VirtualAlloc, VirtualFree, VirtualQuery,
};
use windows_sys::Win32::System::ProcessStatus::K32GetMappedFileNameW;
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use crate::vm::Identity;
use crate::{GUEST_PAGE, MemError, RESERVATION};

/// A reservation starts on a multiple of this. The first 64 KiB are never reserved.
const GRANULARITY: usize = 0x1_0000;
const LOW: usize = GRANULARITY;
const TOP: usize = 1 << 32;

/// A part of the guest space this process could not get.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakenRange {
    pub start: u32,
    pub len: u32,
    /// The file name of a mapped file or library; `private memory` for everything else, the
    /// scraps beside it that no reservation can start in included.
    pub holder: String,
}

struct Low {
    /// Each one reservation, in order of address, no two of them touching.
    pieces: Vec<Range<usize>>,
    taken: Vec<TakenRange>,
    /// Handed to a [`crate::GuestMemory`]; before that it is only held.
    in_use: bool,
}

static LOW_MEMORY: Mutex<Option<Low>> = Mutex::new(None);

fn state() -> MutexGuard<'static, Option<Low>> {
    LOW_MEMORY.lock().unwrap_or_else(|e| e.into_inner())
}

/// Reserves the guest space now; the next [`crate::GuestMemory::new_identity`] takes it over.
/// Holding what is already held is fine; [`MemError::Reserved`] once it is in use.
pub fn hold_identity() -> Result<(), MemError> {
    let mut low = state();
    match &*low {
        Some(l) if l.in_use => Err(MemError::Reserved),
        Some(_) => Ok(()),
        None => {
            *low = Some(Low::reserve()?);
            Ok(())
        }
    }
}

/// Gives back what [`hold_identity`] reserved, unless a guest memory took it over.
pub fn drop_held_identity() {
    let mut low = state();
    if low.as_ref().is_some_and(|l| !l.in_use) {
        *low = None;
    }
}

/// What this process could not get of the reservation that is held or in use, by address. Empty
/// without one.
pub fn taken_ranges() -> Vec<TakenRange> {
    state()
        .as_ref()
        .map(|l| l.taken.clone())
        .unwrap_or_default()
}

pub(crate) fn reserve_identity() -> Result<Identity, MemError> {
    // One lock for both steps: nobody gives the memory back between them.
    let mut low = state();
    let l = match &mut *low {
        Some(l) if l.in_use => return Err(MemError::Reserved),
        Some(l) => l,
        none => none.insert(Low::reserve()?),
    };
    l.in_use = true;
    let page = |at: u32| at / GUEST_PAGE;
    Ok(Identity {
        base: std::ptr::null_mut(),
        low: LOW,
        taken: l
            .taken
            .iter()
            .map(|t| page(t.start)..page(t.start) + page(t.len))
            .collect(),
    })
}

/// Gives back what [`reserve_identity`] handed out.
pub(crate) fn release_identity() {
    *state() = None;
}

impl Drop for Low {
    fn drop(&mut self) {
        for p in &self.pieces {
            // SAFETY: our own reservation; its user is gone (`release_identity`'s contract).
            unsafe { VirtualFree(p.start as *mut _, 0, MEM_RELEASE) };
        }
    }
}

impl Low {
    fn reserve() -> Result<Self, MemError> {
        let mut pieces: Vec<Range<usize>> = Vec::new();
        let (mut at, mut tries) = (LOW, 0);
        while at < RESERVATION {
            let Some(r) = region(at) else { break };
            let end = r.end.min(RESERVATION);
            let mut start = at.next_multiple_of(GRANULARITY);
            // Something went away beside the last piece: one page range must not lie in two
            // reservations, so keep a gap.
            if pieces.last().is_some_and(|p| p.end == start) {
                start += GRANULARITY;
            }
            if r.free && start < end {
                // SAFETY: reserves free address space or fails.
                let p = unsafe {
                    VirtualAlloc(start as *const _, end - start, MEM_RESERVE, PAGE_NOACCESS)
                };
                if p.is_null() {
                    // Another thread was faster: look again, but not for ever.
                    tries += 1;
                    if tries < 16 {
                        continue;
                    }
                } else {
                    pieces.push(start..end);
                }
            }
            (at, tries) = (end, 0);
        }
        if pieces.is_empty() {
            return Err(MemError::Reserved);
        }
        let mut low = Self {
            pieces,
            taken: Vec::new(),
            in_use: false,
        };
        low.taken = low.gaps();
        Ok(low)
    }

    /// Everything below 4 GiB between the pieces.
    fn gaps(&self) -> Vec<TakenRange> {
        let mut taken: Vec<TakenRange> = Vec::new();
        let mut at = LOW;
        for piece in self.pieces.iter().cloned().chain(std::iter::once(TOP..TOP)) {
            let stop = piece.start.min(TOP);
            while at < stop {
                let (end, holder) = match region(at) {
                    Some(r) => (r.end.min(stop), r.holder(at)),
                    None => (stop, PRIVATE.to_string()),
                };
                match taken.last_mut() {
                    Some(t) if t.start as usize + t.len as usize == at && t.holder == holder => {
                        t.len += (end - at) as u32;
                    }
                    _ => taken.push(TakenRange {
                        start: at as u32,
                        len: (end - at) as u32,
                        holder,
                    }),
                }
                at = end;
            }
            at = at.max(piece.end);
        }
        taken
    }
}

const PRIVATE: &str = "private memory";

/// Pages of one kind from an address up.
struct Region {
    end: usize,
    free: bool,
    is_file: bool,
}

fn region(at: usize) -> Option<Region> {
    let mut i = MEMORY_BASIC_INFORMATION::default();
    let size = std::mem::size_of_val(&i);
    // SAFETY: only fills `i`.
    if unsafe { VirtualQuery(at as *const _, &mut i, size) } == 0 {
        return None;
    }
    Some(Region {
        end: i.BaseAddress as usize + i.RegionSize,
        free: i.State == MEM_FREE,
        is_file: i.Type == MEM_IMAGE || i.Type == MEM_MAPPED,
    })
}

impl Region {
    /// The name of the file mapped at `at`, without its folder.
    fn holder(&self, at: usize) -> String {
        let mut path = [0u16; 1024];
        let n = if self.is_file {
            // SAFETY: writes at most the buffer's length.
            unsafe {
                K32GetMappedFileNameW(
                    GetCurrentProcess(),
                    at as *const _,
                    path.as_mut_ptr(),
                    path.len() as u32,
                )
            }
        } else {
            0
        };
        let path = String::from_utf16_lossy(&path[..(n as usize).min(path.len())]);
        match path.rsplit('\\').next() {
            Some(name) if !name.is_empty() => name.to_string(),
            _ => PRIVATE.to_string(),
        }
    }
}
