//! A 4 GiB guest address space for translated 32-bit x86 code.
//!
//! The whole 32-bit range is reserved up front (`PROT_NONE`), so any guest address maps to
//! `base + addr` without bounds checks. A bitmap with one bit per 4 KiB guest page records what
//! the guest may touch; translated code tests it before every access.

use thiserror::Error;

#[cfg(windows)]
mod low;
pub mod vm;
#[cfg(windows)]
pub use low::{TakenRange, drop_held_identity, hold_identity, taken_ranges};

/// Guest page size: the granularity of the page map (x86 pages).
pub const GUEST_PAGE: u32 = 0x1000;
const PAGES: usize = 1 << 20;
/// Slack past 4 GiB so an 8- or 16-byte access at the top of the space stays inside the mapping.
const SLACK: usize = 0x1_0000;
/// Bytes reserved for the guest space from [`GuestMemory::base`]: 4 GiB plus the slack.
pub const RESERVATION: usize = (1 << 32) + SLACK;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prot {
    R,
    RW,
    RX,
    RWX,
}

impl Prot {
    fn from_u8(v: u8) -> Prot {
        match v {
            1 => Prot::RW,
            2 => Prot::RX,
            3 => Prot::RWX,
            _ => Prot::R,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MemError {
    #[error("guest address 0x{addr:08x} is not mapped")]
    Unmapped { addr: u32 },
    #[error("guest range at 0x{addr:08x} is already mapped")]
    Overlap { addr: u32 },
    #[error("host OS error: {0}")]
    Os(String),
    /// The low 4 GiB (or part of it) is already taken, by another identity reservation or by
    /// any other mapping, so guest memory cannot sit at its real addresses.
    #[error("the guest address range is already in use")]
    Reserved,
}

/// Host virtual-memory page size (4 KiB on x86-64 Linux, 16 KiB on Apple silicon).
pub fn host_page_size() -> usize {
    vm::page_size()
}

pub struct GuestMemory {
    base: *mut u8,
    page_map: Box<[u8]>,
    prot: Box<[u8]>,
    /// Native execution: the reservation sits at the guest's own addresses (host address ==
    /// guest address) from this low bound up.
    identity_low: Option<usize>,
    /// Pages (by number) that something else in the process holds: neither usable nor free.
    taken: Vec<std::ops::Range<u32>>,
}

// SAFETY: GuestMemory owns its mapping; access is through &self/&mut self.
unsafe impl Send for GuestMemory {}

impl GuestMemory {
    /// Reserves the whole 32-bit guest space (plus slack) as inaccessible host memory.
    pub fn new() -> Result<Self, MemError> {
        let len = (1usize << 32) + SLACK;
        let base = vm::reserve(len).map_err(|e| MemError::Os(e.to_string()))?;
        Ok(Self {
            base,
            page_map: vec![0u8; PAGES / 8].into_boxed_slice(),
            prot: vec![0u8; PAGES].into_boxed_slice(),
            identity_low: None,
            taken: Vec::new(),
        })
    }

    /// Reserves the guest space at its real addresses, so a guest pointer is the host pointer
    /// (`base()` is address 0), for native execution. The first 64 KiB (on Linux the range below
    /// `vm.mmap_min_addr`, if that is more) stay unmappable. Returns [`MemError::Reserved`] if
    /// another identity reservation is in use. On Linux that also happens if anything else
    /// already lives in the range; on Windows such pages are left out ([`Self::is_taken`]).
    /// Other systems return [`MemError::Os`].
    pub fn new_identity() -> Result<Self, MemError> {
        let vm::Identity { base, low, taken } = vm::reserve_identity()?;
        Ok(Self {
            base,
            page_map: vec![0u8; PAGES / 8].into_boxed_slice(),
            prot: vec![0u8; PAGES].into_boxed_slice(),
            identity_low: Some(low),
            taken,
        })
    }

    /// Whether something else in the process holds the page of `addr`. Such a page reads as
    /// unmapped, but nothing can be mapped there and [`Self::find_free`] passes over it.
    pub fn is_taken(&self, addr: u32) -> bool {
        self.taken.iter().any(|t| t.contains(&(addr / GUEST_PAGE)))
    }

    /// Marks pages (by number) as held by something else.
    #[doc(hidden)] // public for other crates' tests: Linux never has such a page
    pub fn mark_taken(&mut self, pages: std::ops::Range<u32>) {
        if !pages.is_empty() {
            self.taken.push(pages);
        }
    }

    /// Whether this memory sits at the guest's real addresses ([`GuestMemory::new_identity`]).
    pub fn is_identity(&self) -> bool {
        self.identity_low.is_some()
    }

    pub fn base(&self) -> *mut u8 {
        self.base
    }

    /// One bit per 4 KiB guest page, `1 << 20` bits, LSB-first within each byte.
    pub fn page_map_ptr(&self) -> *const u8 {
        self.page_map.as_ptr()
    }

    #[inline]
    fn page_bit(&self, page: usize) -> bool {
        self.page_map[page / 8] & (1 << (page % 8)) != 0
    }

    #[inline]
    fn pages(addr: u32, len: u32) -> std::ops::Range<usize> {
        let start = (addr / GUEST_PAGE) as usize;
        let end = ((u64::from(addr) + u64::from(len)).div_ceil(u64::from(GUEST_PAGE))) as usize;
        start..end.min(PAGES)
    }

    pub fn is_mapped(&self, addr: u32, len: u32) -> bool {
        u64::from(addr) + u64::from(len) <= 1 << 32
            && Self::pages(addr, len).all(|p| self.page_bit(p))
    }

    /// The first page of the range that is not free: mapped, or held by something else.
    fn any_in_use(&self, addr: u32, len: u32) -> Option<u32> {
        let pages = Self::pages(addr, len);
        if pages.is_empty() {
            return None;
        }
        let (start, end) = (pages.start as u32, pages.end as u32);
        let taken = self.taken.iter().filter(|t| t.start < end && start < t.end);
        let taken = taken.map(|t| t.start.max(start)).min();
        let mapped = pages.clone().find(|&p| self.page_bit(p)).map(|p| p as u32);
        [taken, mapped]
            .into_iter()
            .flatten()
            .min()
            .map(|p| p * GUEST_PAGE)
    }

    /// Maps `[addr, addr+len)` (rounded out to guest pages) read/write on the host and marks it
    /// in the page map. Guest protections are recorded for later enforcement, not enforced yet.
    pub fn map(&mut self, addr: u32, len: u32, prot: Prot) -> Result<(), MemError> {
        if len == 0 {
            return Ok(());
        }
        if u64::from(addr) + u64::from(len) > 1 << 32 {
            return Err(MemError::Unmapped { addr });
        }
        if let Some(at) = self.any_in_use(addr, len) {
            return Err(MemError::Overlap { addr: at.max(addr) });
        }
        let hp = host_page_size() as u64;
        let start = u64::from(addr) / hp * hp;
        let end = (u64::from(addr) + u64::from(len)).div_ceil(hp) * hp;
        if self.identity_low.is_some_and(|low| (start as usize) < low) {
            return Err(MemError::Unmapped { addr });
        }
        let p = self.base.wrapping_add(start as usize);
        let n = (end - start) as usize;
        // SAFETY: the range lies inside our reservation.
        if self.identity_low.is_some() {
            unsafe { vm::commit_identity(p, n, prot) }
        } else {
            unsafe { vm::commit(p, n) }
        }
        .map_err(|e| MemError::Os(e.to_string()))?;
        for p in Self::pages(addr, len) {
            self.page_map[p / 8] |= 1 << (p % 8);
            self.prot[p] = prot as u8;
        }
        Ok(())
    }

    /// Unmaps `[addr, addr+len)` (rounded out to guest pages): the pages read as unmapped and,
    /// when mapped again, read as zero. Every page in the range must be mapped.
    pub fn unmap(&mut self, addr: u32, len: u32) -> Result<(), MemError> {
        if len == 0 {
            return Ok(());
        }
        self.check(addr, len as usize)?;
        let pages = Self::pages(addr, len);
        let (start, end) = (
            pages.start as u64 * u64::from(GUEST_PAGE),
            pages.end as u64 * u64::from(GUEST_PAGE),
        );
        let hp = host_page_size() as u64;
        // Whole host pages go back to the OS; partial ones (hosts with pages above 4 KiB) are
        // zeroed so a later map reads zero.
        let inner_start = start.div_ceil(hp) * hp;
        let inner_end = (end / hp * hp).max(inner_start);
        // SAFETY: the ranges lie inside our reservation and are currently mapped read/write.
        unsafe {
            std::ptr::write_bytes(
                self.base.wrapping_add(start as usize),
                0,
                (inner_start.min(end) - start) as usize,
            );
            if inner_end < end {
                std::ptr::write_bytes(
                    self.base.wrapping_add(inner_end as usize),
                    0,
                    (end - inner_end) as usize,
                );
            }
            if inner_end > inner_start {
                let p = self.base.wrapping_add(inner_start as usize);
                let n = (inner_end - inner_start) as usize;
                vm::decommit(p, n);
            }
        }
        for p in pages {
            self.page_map[p / 8] &= !(1 << (p % 8));
            self.prot[p] = 0;
        }
        Ok(())
    }

    /// Lowest address `>= above`, aligned to `align`, where `len` bytes are entirely free.
    pub fn find_free(&self, len: u32, align: u32, above: u32) -> Option<u32> {
        let align = u64::from(align.max(GUEST_PAGE));
        let mut a = u64::from(above).div_ceil(align) * align;
        while a + u64::from(len) <= 1 << 32 {
            match self.any_in_use(a as u32, len) {
                None => return Some(a as u32),
                Some(hit) => a = (u64::from(hit) + 1).div_ceil(align) * align,
            }
        }
        None
    }

    /// Whether `[addr, addr+len)` can be read and written, as the error an access would give: for a
    /// caller that makes a host buffer of a length the guest chose.
    #[inline]
    pub fn check(&self, addr: u32, len: usize) -> Result<(), MemError> {
        // The common case: a small access inside one page (one bit to test).
        let page = (addr / GUEST_PAGE) as usize;
        if len != 0
            && len <= GUEST_PAGE as usize
            && (addr % GUEST_PAGE) as usize + len <= GUEST_PAGE as usize
        {
            return if self.page_bit(page) {
                Ok(())
            } else {
                Err(MemError::Unmapped { addr })
            };
        }
        if len == 0 {
            return Ok(());
        }
        if u64::from(addr) + len as u64 > 1 << 32 {
            return Err(MemError::Unmapped { addr });
        }
        for p in Self::pages(addr, len as u32) {
            if !self.page_bit(p) {
                return Err(MemError::Unmapped {
                    addr: (p as u32 * GUEST_PAGE).max(addr),
                });
            }
        }
        Ok(())
    }

    /// Changes the protection of `[addr, addr+len)` (rounded out to guest pages). Every page must
    /// be mapped. On identity memory the host pages really change (`mprotect`), so guest code
    /// running natively is held to it; otherwise only the recorded protection changes.
    pub fn protect(&mut self, addr: u32, len: u32, prot: Prot) -> Result<(), MemError> {
        if len == 0 {
            return Ok(());
        }
        self.check(addr, len as usize)?;
        if self.identity_low.is_some() {
            let hp = host_page_size() as u64;
            let start = u64::from(addr) / hp * hp;
            let end = (u64::from(addr) + u64::from(len)).div_ceil(hp) * hp;
            // SAFETY: the range is mapped, so it lies inside our reservation.
            unsafe {
                vm::protect(
                    self.base.wrapping_add(start as usize),
                    (end - start) as usize,
                    prot,
                )
            }
            .map_err(|e| MemError::Os(e.to_string()))?;
        }
        for p in Self::pages(addr, len) {
            self.prot[p] = prot as u8;
        }
        Ok(())
    }

    /// Whether every page of `[addr, addr+len)` is recorded writable.
    fn writable(&self, addr: u32, len: usize) -> bool {
        len == 0
            || Self::pages(addr, len as u32)
                .all(|p| self.prot[p] == Prot::RW as u8 || self.prot[p] == Prot::RWX as u8)
    }

    /// A host write into identity memory: a page the guest may not write (read-only or code,
    /// such as a hook patch) is opened for the copy and given its protection back.
    #[cold]
    fn write_identity(&mut self, addr: u32, data: &[u8]) -> Result<(), MemError> {
        let closed: Vec<usize> = if data.is_empty() {
            Vec::new()
        } else {
            Self::pages(addr, data.len() as u32)
                .filter(|&p| self.prot[p] != Prot::RW as u8 && self.prot[p] != Prot::RWX as u8)
                .collect()
        };
        let page = |p: usize| self.base.wrapping_add(p * GUEST_PAGE as usize);
        for &p in &closed {
            // SAFETY: a mapped guest page inside our reservation.
            unsafe { vm::protect(page(p), GUEST_PAGE as usize, Prot::RWX) }
                .map_err(|e| MemError::Os(e.to_string()))?;
        }
        // SAFETY: checked mapped by the caller, and writable now.
        unsafe {
            std::ptr::copy_nonoverlapping(
                data.as_ptr(),
                self.base.wrapping_add(addr as usize),
                data.len(),
            )
        };
        for &p in &closed {
            let prot = Prot::from_u8(self.prot[p]);
            // SAFETY: as above.
            unsafe { vm::protect(page(p), GUEST_PAGE as usize, prot) }
                .map_err(|e| MemError::Os(e.to_string()))?;
        }
        Ok(())
    }

    #[inline]
    pub fn read_bytes(&self, addr: u32, out: &mut [u8]) -> Result<(), MemError> {
        self.check(addr, out.len())?;
        // SAFETY: checked mapped; the reservation covers addr + len.
        unsafe {
            std::ptr::copy_nonoverlapping(
                self.base.wrapping_add(addr as usize),
                out.as_mut_ptr(),
                out.len(),
            )
        };
        Ok(())
    }

    /// `len` bytes at `addr` in a new vector: [`read_bytes`](Self::read_bytes) without
    /// zero-filling a buffer first, since the copy overwrites all of it.
    pub fn read_vec(&self, addr: u32, len: usize) -> Result<Vec<u8>, MemError> {
        self.check(addr, len)?;
        let mut v = Vec::with_capacity(len);
        // SAFETY: checked mapped; the reservation covers addr + len, and the vector has room
        // for len bytes, all of which the copy initialises before set_len.
        unsafe {
            std::ptr::copy_nonoverlapping(self.base.wrapping_add(addr as usize), v.as_mut_ptr(), len);
            v.set_len(len);
        }
        Ok(v)
    }

    /// `n` little-endian 16-bit values at `addr` (2 * `n` bytes), read in one copy.
    pub fn read_u16s(&self, addr: u32, n: usize) -> Result<Vec<u16>, MemError> {
        let len = n.checked_mul(2).ok_or(MemError::Unmapped { addr })?;
        self.check(addr, len)?;
        let mut v: Vec<u16> = Vec::with_capacity(n);
        // SAFETY: as read_vec; the copy fills all 2n bytes of the vector's first n elements.
        unsafe {
            std::ptr::copy_nonoverlapping(self.base.wrapping_add(addr as usize), v.as_mut_ptr().cast::<u8>(), len);
            v.set_len(n);
        }
        if cfg!(target_endian = "big") {
            for x in &mut v {
                *x = u16::from_le(*x);
            }
        }
        Ok(v)
    }

    #[inline]
    pub fn write_bytes(&mut self, addr: u32, data: &[u8]) -> Result<(), MemError> {
        self.check(addr, data.len())?;
        if self.identity_low.is_some() {
            return self.write_identity(addr, data);
        }
        // SAFETY: as above.
        unsafe {
            std::ptr::copy_nonoverlapping(
                data.as_ptr(),
                self.base.wrapping_add(addr as usize),
                data.len(),
            )
        };
        Ok(())
    }

    /// Copies `len` bytes from guest `src` to guest `dst` (a memmove: overlap is fine). Both
    /// ranges are checked first, so a failed copy writes nothing.
    pub fn copy_within(&mut self, src: u32, dst: u32, len: usize) -> Result<(), MemError> {
        self.check(src, len)?;
        self.check(dst, len)?;
        if self.identity_low.is_some() && !self.writable(dst, len) {
            let mut tmp = vec![0u8; len];
            self.read_bytes(src, &mut tmp)?;
            return self.write_identity(dst, &tmp);
        }
        // SAFETY: both ranges checked mapped; the reservation covers them.
        unsafe {
            std::ptr::copy(
                self.base.wrapping_add(src as usize),
                self.base.wrapping_add(dst as usize),
                len,
            )
        };
        Ok(())
    }

    #[inline]
    fn read_array<const N: usize>(&self, addr: u32) -> Result<[u8; N], MemError> {
        let mut b = [0u8; N];
        self.read_bytes(addr, &mut b)?;
        Ok(b)
    }

    #[inline]
    pub fn read_u8(&self, addr: u32) -> Result<u8, MemError> {
        Ok(self.read_array::<1>(addr)?[0])
    }
    #[inline]
    pub fn read_u16(&self, addr: u32) -> Result<u16, MemError> {
        Ok(u16::from_le_bytes(self.read_array(addr)?))
    }
    #[inline]
    pub fn read_u32(&self, addr: u32) -> Result<u32, MemError> {
        Ok(u32::from_le_bytes(self.read_array(addr)?))
    }
    #[inline]
    pub fn read_u64(&self, addr: u32) -> Result<u64, MemError> {
        Ok(u64::from_le_bytes(self.read_array(addr)?))
    }
    #[inline]
    pub fn read_f32(&self, addr: u32) -> Result<f32, MemError> {
        Ok(f32::from_le_bytes(self.read_array(addr)?))
    }
    #[inline]
    pub fn read_f64(&self, addr: u32) -> Result<f64, MemError> {
        Ok(f64::from_le_bytes(self.read_array(addr)?))
    }
    #[inline]
    pub fn write_u8(&mut self, addr: u32, v: u8) -> Result<(), MemError> {
        self.write_bytes(addr, &[v])
    }
    #[inline]
    pub fn write_u16(&mut self, addr: u32, v: u16) -> Result<(), MemError> {
        self.write_bytes(addr, &v.to_le_bytes())
    }
    #[inline]
    pub fn write_u32(&mut self, addr: u32, v: u32) -> Result<(), MemError> {
        self.write_bytes(addr, &v.to_le_bytes())
    }
    #[inline]
    pub fn write_u64(&mut self, addr: u32, v: u64) -> Result<(), MemError> {
        self.write_bytes(addr, &v.to_le_bytes())
    }
    #[inline]
    pub fn write_f64(&mut self, addr: u32, v: f64) -> Result<(), MemError> {
        self.write_bytes(addr, &v.to_le_bytes())
    }
}

impl Drop for GuestMemory {
    fn drop(&mut self) {
        // SAFETY: unmapping exactly the reservation made in `new` or `new_identity`.
        match self.identity_low {
            Some(low) => unsafe { vm::release_identity(self.base, low) },
            None => unsafe { vm::release(self.base, (1usize << 32) + SLACK) },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_and_round_trip() {
        let mut m = GuestMemory::new().unwrap();
        m.map(0x1000_0000, 0x3000, Prot::RW).unwrap();
        m.write_u32(0x1000_2FFC, 0xDEAD_BEEF).unwrap();
        assert_eq!(m.read_u32(0x1000_2FFC).unwrap(), 0xDEAD_BEEF);
    }

    #[test]
    fn pages_that_something_else_holds_are_never_given_out() {
        let mut m = GuestMemory::new().unwrap();
        m.mark_taken(0x1_0001..0x1_0003);
        m.mark_taken(0x1_0007..0x1_0008);
        assert_eq!(
            m.map(0x1000_0000, 0x2000, Prot::RW),
            Err(MemError::Overlap { addr: 0x1000_1000 })
        );
        assert_eq!(m.find_free(0x1000, 0x1000, 0x1000_1000), Some(0x1000_3000));
        assert_eq!(m.find_free(0x5000, 0x1000, 0x1000_0000), Some(0x1000_8000));
        m.map(0x1000_0000, 0x1000, Prot::RW).unwrap();
        m.map(0x1000_3000, 0x4000, Prot::RW).unwrap();
    }

    /// Memory in which something else holds the page at [`HELD`] and keeps `0x55` in it.
    fn with_a_page_held_by_something_else() -> GuestMemory {
        let mut m = GuestMemory::new().unwrap();
        m.mark_taken(HELD / GUEST_PAGE..HELD / GUEST_PAGE + 1);
        let page = m.base().wrapping_add(HELD as usize);
        // SAFETY: a page of this memory's own reservation, which nothing is mapped at.
        unsafe {
            vm::commit(page, GUEST_PAGE as usize).unwrap();
            page.write_bytes(0x55, GUEST_PAGE as usize);
        }
        m
    }
    const HELD: u32 = 0x1000_1000;
    const REFUSED: MemError = MemError::Unmapped { addr: HELD };

    fn held_byte(m: &GuestMemory) -> u8 {
        // SAFETY: committed by `with_a_page_held_by_something_else`.
        unsafe { m.base().wrapping_add(HELD as usize).read_volatile() }
    }

    #[test]
    fn a_held_page_is_not_read() {
        let m = with_a_page_held_by_something_else();
        assert_eq!(m.read_u32(HELD), Err(REFUSED));
        assert_eq!(m.read_vec(HELD, 0x1000), Err(REFUSED));
        assert_eq!(m.read_u16s(HELD, 4), Err(REFUSED));
    }

    #[test]
    fn a_held_page_is_not_written() {
        let mut m = with_a_page_held_by_something_else();
        m.map(0x1000_0000, 0x1000, Prot::RW).unwrap();
        assert_eq!(m.write_u32(HELD, 7), Err(REFUSED));
        assert_eq!(m.copy_within(0x1000_0000, HELD, 16), Err(REFUSED));
        assert_eq!(held_byte(&m), 0x55);
    }

    #[test]
    fn a_held_page_does_not_pass_the_check() {
        let mut m = with_a_page_held_by_something_else();
        m.map(0x1000_0000, 0x1000, Prot::RW).unwrap();
        m.map(0x1000_2000, 0x1000, Prot::RW).unwrap();
        assert_eq!(m.check(HELD, 4), Err(REFUSED));
        assert_eq!(m.check(0x1000_0000, 0x3000), Err(REFUSED));
        assert!(!m.is_mapped(HELD, 4));
    }

    #[test]
    fn a_held_page_is_not_unmapped() {
        let mut m = with_a_page_held_by_something_else();
        assert_eq!(m.unmap(HELD, 0x1000), Err(REFUSED));
        assert_eq!(held_byte(&m), 0x55);
        let over = m.map(HELD, 0x1000, Prot::RW);
        assert_eq!(over, Err(MemError::Overlap { addr: HELD }));
    }

    #[test]
    fn a_held_page_keeps_its_protection() {
        let mut m = with_a_page_held_by_something_else();
        assert_eq!(m.protect(HELD, 0x1000, Prot::R), Err(REFUSED));
    }

    /// The reservation ends 64 KiB above the last guest page, so a held range may lie there.
    #[test]
    fn held_pages_above_the_guest_space_change_nothing() {
        let mut m = GuestMemory::new().unwrap();
        m.mark_taken(0xF_FFFF..0x10_0010);
        assert_eq!(m.find_free(0x1000, 0x1000, 0xFFFF_E000), Some(0xFFFF_E000));
        assert_eq!(m.find_free(0x1000, 0x1000, 0xFFFF_F000), None);
        m.map(0xFFFF_E000, 0x1000, Prot::RW).unwrap();
    }

    #[test]
    fn an_empty_range_is_in_nobodys_way() {
        let mut m = GuestMemory::new().unwrap();
        m.mark_taken(0x1_0005..0x1_0005);
        m.map(0x1000_0000, 0x1_0000, Prot::RW).unwrap();
        m.mark_taken(0x2_0001..0x2_0004);
        assert_eq!(m.find_free(0, 0x1000, 0x2000_2000), Some(0x2000_2000));
    }

    #[test]
    fn a_held_page_is_neither_usable_nor_free() {
        let m = with_a_page_held_by_something_else();
        // SAFETY: the page map has a bit for every guest page.
        let byte = unsafe { *m.page_map_ptr().add((HELD / GUEST_PAGE / 8) as usize) };
        assert_eq!(byte, 0, "translated code must not touch it");
        assert!(m.is_taken(HELD + 0xFFF));
        assert!(!m.is_taken(HELD + 0x1000));
        assert_eq!(m.find_free(0x1000, 0x1000, HELD), Some(HELD + 0x1000));
    }

    #[test]
    fn a_read_into_an_unmapped_page_names_that_page() {
        let mut m = GuestMemory::new().unwrap();
        m.map(0x1000_0000, 0x1000, Prot::RW).unwrap();
        assert_eq!(m.read_u32(0x1000_0FFC), Ok(0));
        assert_eq!(
            m.read_u32(0x1000_0FFE),
            Err(MemError::Unmapped { addr: 0x1000_1000 })
        );
        assert_eq!(
            m.read_u8(0x1000_1000),
            Err(MemError::Unmapped { addr: 0x1000_1000 })
        );
        assert_eq!(
            m.read_u32(0xFFFF_FFFE),
            Err(MemError::Unmapped { addr: 0xFFFF_FFFE })
        );
    }

    #[test]
    fn unmapped_read_is_error() {
        let m = GuestMemory::new().unwrap();
        assert_eq!(
            m.read_u32(0x2000_0000),
            Err(MemError::Unmapped { addr: 0x2000_0000 })
        );
    }

    #[test]
    fn straddling_write_into_unmapped_is_error() {
        let mut m = GuestMemory::new().unwrap();
        m.map(0x1000_0000, 0x1000, Prot::RW).unwrap();
        assert_eq!(
            m.write_bytes(0x1000_0FFC, &[0; 8]),
            Err(MemError::Unmapped { addr: 0x1000_1000 })
        );
    }

    #[test]
    fn page_bitmap_matches_map() {
        let mut m = GuestMemory::new().unwrap();
        m.map(0x1234_5000, 0x2000, Prot::R).unwrap();
        assert!(m.is_mapped(0x1234_5000, 0x2000));
        assert!(!m.is_mapped(0x1234_4000, 0x1001));
        let bit = 0x1234_5000u32 >> 12;
        let byte = unsafe { *m.page_map_ptr().add((bit / 8) as usize) };
        assert_ne!(byte & (1 << (bit % 8)), 0);
    }

    #[test]
    fn overlap_is_error() {
        let mut m = GuestMemory::new().unwrap();
        m.map(0x1000_0000, 0x2000, Prot::RW).unwrap();
        assert_eq!(
            m.map(0x1000_1000, 0x1000, Prot::RW),
            Err(MemError::Overlap { addr: 0x1000_1000 })
        );
    }

    #[test]
    fn find_free_respects_alignment() {
        let mut m = GuestMemory::new().unwrap();
        m.map(0x1000_0000, 0x10_0000, Prot::RW).unwrap();
        let a = m.find_free(0x3_0000, 0x1_0000, 0x1000_0000).unwrap();
        assert_eq!(a % 0x1_0000, 0);
        assert!(a >= 0x1000_0000);
        assert!(!m.is_mapped(a, 0x3_0000));
        assert!(a >= 0x1010_0000);
    }

    #[test]
    fn floats_round_trip() {
        let mut m = GuestMemory::new().unwrap();
        m.map(0x40_0000, 0x1000, Prot::RW).unwrap();
        m.write_f64(0x40_0008, -2.5).unwrap();
        assert_eq!(m.read_f64(0x40_0008).unwrap(), -2.5);
        m.write_u32(0x40_0010, 1.5f32.to_bits()).unwrap();
        assert_eq!(m.read_f32(0x40_0010).unwrap(), 1.5);
    }

    #[test]
    fn host_page_size_is_power_of_two() {
        assert!(host_page_size().is_power_of_two());
    }
}
