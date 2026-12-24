//! Host virtual memory: reserve a range, commit and release pages inside it. Unix uses
//! `mmap`/`mprotect`/`madvise`; Windows uses `VirtualAlloc`/`VirtualFree`.

use std::io;

/// Host page size.
pub fn page_size() -> usize {
    imp::page_size()
}

/// Reserves `len` bytes of inaccessible address space.
pub fn reserve(len: usize) -> io::Result<*mut u8> {
    imp::reserve(len)
}

/// Makes `[p, p + n)` (inside a reservation, page aligned) readable and writable, zeroed if
/// it wasn't committed before.
///
/// # Safety
/// The range lies inside a reservation from [`reserve`].
pub unsafe fn commit(p: *mut u8, n: usize) -> io::Result<()> {
    // SAFETY: caller contract.
    unsafe { imp::commit(p, n) }
}

/// Returns `[p, p + n)` to the reserved, inaccessible state; its contents are lost.
///
/// # Safety
/// The range lies inside a reservation from [`reserve`] and nothing uses it any more.
pub unsafe fn decommit(p: *mut u8, n: usize) {
    // SAFETY: caller contract.
    unsafe { imp::decommit(p, n) }
}

/// The guest space reserved at its real addresses.
pub struct Identity {
    /// Guest address 0. Nothing below `low` is ours.
    pub base: *mut u8,
    /// The first reserved address.
    pub low: usize,
    /// The 4 KiB pages (by number) that something else holds; empty on Linux, which gets all or
    /// nothing.
    pub taken: Vec<std::ops::Range<u32>>,
}

/// Reserves the guest space at its real addresses, inaccessible: from `vm.mmap_min_addr` (rounded
/// up to 64 KiB) to [`crate::RESERVATION`]. [`crate::MemError::Reserved`] if anything lives there.
#[cfg(target_os = "linux")]
pub fn reserve_identity() -> Result<Identity, crate::MemError> {
    use crate::MemError;
    let min = std::fs::read_to_string("/proc/sys/vm/mmap_min_addr")
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(0x1_0000);
    let low = min.max(0x1_0000).div_ceil(0x1_0000) * 0x1_0000;
    let p = imp::reserve_at(low, crate::RESERVATION - low).map_err(|e| {
        if e.raw_os_error() == Some(libc::EEXIST) {
            MemError::Reserved
        } else {
            MemError::Os(e.to_string())
        }
    })?;
    Ok(Identity {
        base: p.wrapping_sub(low),
        low,
        taken: Vec::new(),
    })
}

/// Reserves every free piece of the guest space at its real addresses, from 64 KiB up.
/// [`crate::MemError::Reserved`] if a guest memory of this process has it already.
#[cfg(windows)]
pub fn reserve_identity() -> Result<Identity, crate::MemError> {
    crate::low::reserve_identity()
}

/// Only Linux and Windows can do this.
#[cfg(not(any(target_os = "linux", windows)))]
pub fn reserve_identity() -> Result<Identity, crate::MemError> {
    Err(crate::MemError::Os(
        "identity guest memory needs Linux or Windows".into(),
    ))
}

/// Releases what [`reserve_identity`] reserved.
///
/// # Safety
/// `base` and `low` are those of an [`Identity`] from [`reserve_identity`] that was not released
/// yet, and nothing uses its memory any more.
pub unsafe fn release_identity(base: *mut u8, low: usize) {
    #[cfg(windows)]
    {
        let _ = (base, low); // several reservations, noted when they were made
        crate::low::release_identity();
    }
    #[cfg(target_os = "linux")]
    // SAFETY: caller contract; this is exactly the reservation.
    unsafe {
        imp::release(base.wrapping_add(low), crate::RESERVATION - low)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    let _ = (base, low); // never reserved
}

/// Makes fresh pages of identity memory usable, zeroed, with the guest's protection as
/// [`protect`] reads it.
///
/// # Safety
/// The range lies inside one reservation, and nothing is committed there.
pub unsafe fn commit_identity(p: *mut u8, n: usize, prot: crate::Prot) -> io::Result<()> {
    #[cfg(windows)]
    // SAFETY: caller contract.
    return unsafe { imp::commit_identity(p, n, prot) };
    // `mmap`ped memory needs no committing.
    #[cfg(not(windows))]
    // SAFETY: caller contract.
    return unsafe { protect(p, n, prot) };
}

/// Gives committed identity memory the guest's protection (native guest code is held to it),
/// except that every readable page is also executable: the game's exe is not marked
/// NX-compatible, and Windows (DEP opt-in by default) runs code from any readable page, heap
/// and read/write `VirtualAlloc` memory included.
///
/// # Safety
/// The range lies inside a reservation, and on Windows it is committed.
pub unsafe fn protect(p: *mut u8, n: usize, prot: crate::Prot) -> io::Result<()> {
    // SAFETY: caller contract.
    unsafe { imp::protect(p, n, prot) }
}

/// Releases a whole reservation.
///
/// # Safety
/// `p`/`len` are exactly a reservation from [`reserve`] or [`reserve_exec`].
pub unsafe fn release(p: *mut u8, len: usize) {
    // SAFETY: caller contract.
    unsafe { imp::release(p, len) }
}

/// Reserves `len` bytes for generated code; [`commit_exec`] makes parts of it usable.
pub fn reserve_exec(len: usize) -> io::Result<*mut u8> {
    imp::reserve_exec(len)
}

/// Makes `[p, p + n)` of an executable reservation readable, writable and executable.
///
/// # Safety
/// The range lies inside a reservation from [`reserve_exec`].
pub unsafe fn commit_exec(p: *mut u8, n: usize) -> io::Result<()> {
    // SAFETY: caller contract.
    unsafe { imp::commit_exec(p, n) }
}

#[cfg(unix)]
mod imp {
    use std::io;

    pub fn page_size() -> usize {
        // SAFETY: sysconf has no preconditions.
        let v = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if v > 0 { v as usize } else { 4096 }
    }

    fn map(len: usize, prot: libc::c_int) -> io::Result<*mut u8> {
        // SAFETY: anonymous private reservation; checked for MAP_FAILED below.
        let base = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                prot,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
                -1,
                0,
            )
        };
        if base == libc::MAP_FAILED {
            Err(io::Error::last_os_error())
        } else {
            Ok(base.cast())
        }
    }

    pub fn reserve(len: usize) -> io::Result<*mut u8> {
        map(len, libc::PROT_NONE)
    }

    /// Reserves `len` inaccessible bytes at exactly `addr`, never replacing a mapping: an
    /// overlap fails with `EEXIST`.
    #[cfg(target_os = "linux")]
    pub fn reserve_at(addr: usize, len: usize) -> io::Result<*mut u8> {
        // SAFETY: MAP_FIXED_NOREPLACE never clobbers an existing mapping; result checked.
        let p = unsafe {
            libc::mmap(
                addr as *mut libc::c_void,
                len,
                libc::PROT_NONE,
                libc::MAP_PRIVATE
                    | libc::MAP_ANONYMOUS
                    | libc::MAP_NORESERVE
                    | libc::MAP_FIXED_NOREPLACE,
                -1,
                0,
            )
        };
        if p == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        if p as usize != addr {
            // Kernels before 4.17 treat the flag as a hint.
            unsafe { libc::munmap(p, len) };
            return Err(io::Error::other(format!(
                "reserve_at: got {p:p}, wanted {addr:#x}"
            )));
        }
        Ok(p.cast())
    }

    pub unsafe fn commit(p: *mut u8, n: usize) -> io::Result<()> {
        // SAFETY: caller contract.
        let rc = unsafe { libc::mprotect(p.cast(), n, libc::PROT_READ | libc::PROT_WRITE) };
        if rc == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub unsafe fn protect(p: *mut u8, n: usize, prot: crate::Prot) -> io::Result<()> {
        use crate::Prot;
        let flags = match prot {
            Prot::R | Prot::RX => libc::PROT_READ | libc::PROT_EXEC,
            Prot::RW | Prot::RWX => libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
        };
        // SAFETY: caller contract.
        let rc = unsafe { libc::mprotect(p.cast(), n, flags) };
        if rc == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub unsafe fn decommit(p: *mut u8, n: usize) {
        // SAFETY: caller contract.
        unsafe {
            libc::madvise(p.cast(), n, libc::MADV_DONTNEED);
            libc::mprotect(p.cast(), n, libc::PROT_NONE);
        }
    }

    pub unsafe fn release(p: *mut u8, len: usize) {
        // SAFETY: caller contract.
        unsafe { libc::munmap(p.cast(), len) };
    }

    /// The kernel commits lazily, so the whole range is mapped executable up front.
    pub fn reserve_exec(len: usize) -> io::Result<*mut u8> {
        map(len, libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC)
    }

    pub unsafe fn commit_exec(_p: *mut u8, _n: usize) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(windows)]
mod imp {
    use std::io;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_DECOMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READ,
        PAGE_EXECUTE_READWRITE, PAGE_NOACCESS, PAGE_READWRITE, VirtualAlloc, VirtualFree,
        VirtualProtect,
    };

    pub fn page_size() -> usize {
        4096
    }

    fn alloc(p: *mut u8, len: usize, kind: u32, prot: u32) -> io::Result<*mut u8> {
        // SAFETY: VirtualAlloc validates its arguments; a null result is checked.
        let r = unsafe { VirtualAlloc(p.cast(), len, kind, prot) };
        if r.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(r.cast())
        }
    }

    pub fn reserve(len: usize) -> io::Result<*mut u8> {
        alloc(std::ptr::null_mut(), len, MEM_RESERVE, PAGE_NOACCESS)
    }

    pub unsafe fn commit(p: *mut u8, n: usize) -> io::Result<()> {
        alloc(p, n, MEM_COMMIT, PAGE_READWRITE).map(|_| ())
    }

    /// Every readable page is executable, as on Linux.
    fn flags(prot: crate::Prot) -> u32 {
        use crate::Prot;
        match prot {
            Prot::R | Prot::RX => PAGE_EXECUTE_READ,
            Prot::RW | Prot::RWX => PAGE_EXECUTE_READWRITE,
        }
    }

    pub unsafe fn commit_identity(p: *mut u8, n: usize, prot: crate::Prot) -> io::Result<()> {
        alloc(p, n, MEM_COMMIT, flags(prot)).map(|_| ())
    }

    pub unsafe fn protect(p: *mut u8, n: usize, prot: crate::Prot) -> io::Result<()> {
        let mut old = 0;
        // SAFETY: caller contract.
        if unsafe { VirtualProtect(p.cast(), n, flags(prot), &mut old) } != 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub unsafe fn decommit(p: *mut u8, n: usize) {
        // SAFETY: caller contract.
        unsafe { VirtualFree(p.cast(), n, MEM_DECOMMIT) };
    }

    pub unsafe fn release(p: *mut u8, _len: usize) {
        // SAFETY: caller contract (MEM_RELEASE frees the whole reservation; size must be 0).
        unsafe { VirtualFree(p.cast(), 0, MEM_RELEASE) };
    }

    pub fn reserve_exec(len: usize) -> io::Result<*mut u8> {
        alloc(
            std::ptr::null_mut(),
            len,
            MEM_RESERVE,
            PAGE_EXECUTE_READWRITE,
        )
    }

    pub unsafe fn commit_exec(p: *mut u8, n: usize) -> io::Result<()> {
        alloc(p, n, MEM_COMMIT, PAGE_EXECUTE_READWRITE).map(|_| ())
    }
}
