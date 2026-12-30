//! Memory: heaps, virtual memory, `Global*`, pointer probes.

use guest_mem::Prot;
use x86_jit::{ExecError, HostRet, Machine};

use crate::{Win32Error, WinState, heap, set_last_error};

const HEAP_ZERO_MEMORY: u32 = 0x8;
const HEAP_REALLOC_IN_PLACE_ONLY: u32 = 0x10;
const MEM_COMMIT: u32 = 0x1000;
const MEM_RESERVE: u32 = 0x2000;
const MEM_DECOMMIT: u32 = 0x4000;
const MEM_RELEASE: u32 = 0x8000;
const MEM_FREE: u32 = 0x1_0000;
const MEM_PRIVATE: u32 = 0x2_0000;
const MEM_IMAGE: u32 = 0x100_0000;
const PAGE_READWRITE: u32 = 0x04;
const PAGE_EXECUTE_READWRITE: u32 = 0x40;
const GMEM_ZEROINIT: u32 = 0x40;
const GRANULARITY: u32 = 0x1_0000;
const PAGE: u32 = 0x1000;
/// Above the heaps' floor and below the game DLLs.
const VIRTUAL_FLOOR: u32 = 0x0400_0000;

/// Returns `v`, or 0 with the last error set.
fn ok_or_zero(m: &mut Machine, r: Result<u32, Win32Error>) -> Result<(), ExecError> {
    match r {
        Ok(v) => m.set_eax(v),
        Err(e) => {
            set_last_error(m, e.0)?;
            m.set_eax(0);
        }
    }
    Ok(())
}

fn bool_result(m: &mut Machine, r: Result<(), Win32Error>) -> Result<(), ExecError> {
    ok_or_zero(m, r.map(|()| 1))
}

/// `HANDLE HeapCreate(DWORD options, SIZE_T initial, SIZE_T max)`
pub(crate) fn heap_create(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (initial, max) = (m.arg(1)?, m.arg(2)?);
    let r = heap::create(m, initial, max);
    ok_or_zero(m, r)?;
    Ok(HostRet::RetN(12))
}

/// `BOOL HeapDestroy(HANDLE)`
pub(crate) fn heap_destroy(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(0)?;
    let r = heap::destroy(m, h);
    bool_result(m, r)?;
    Ok(HostRet::RetN(4))
}

/// `LPVOID HeapAlloc(HANDLE, DWORD flags, SIZE_T)`
pub(crate) fn heap_alloc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, flags, size) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let r = heap::alloc(m, h, size, flags & HEAP_ZERO_MEMORY != 0);
    ok_or_zero(m, r)?;
    Ok(HostRet::RetN(12))
}

/// `BOOL HeapFree(HANDLE, DWORD flags, LPVOID)`; freeing NULL succeeds.
pub(crate) fn heap_free(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, p) = (m.arg(0)?, m.arg(2)?);
    let r = if p == 0 { Ok(()) } else { heap::free(m, h, p) };
    bool_result(m, r)?;
    Ok(HostRet::RetN(12))
}

/// `LPVOID HeapReAlloc(HANDLE, DWORD flags, LPVOID, SIZE_T)`
pub(crate) fn heap_realloc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, flags, p, size) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let r = heap::realloc_ex(
        m,
        h,
        p,
        size,
        flags & HEAP_ZERO_MEMORY != 0,
        flags & HEAP_REALLOC_IN_PLACE_ONLY != 0,
    );
    ok_or_zero(m, r)?;
    Ok(HostRet::RetN(16))
}

/// `SIZE_T HeapSize(HANDLE, DWORD flags, LPCVOID)`; `(SIZE_T)-1` on failure.
pub(crate) fn heap_size(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, p) = (m.arg(0)?, m.arg(2)?);
    match heap::size(m, h, p) {
        Ok(n) => m.set_eax(n),
        Err(e) => {
            set_last_error(m, e.0)?;
            m.set_eax(u32::MAX);
        }
    }
    Ok(HostRet::RetN(12))
}

/// `BOOL HeapValidate(HANDLE, DWORD, LPCVOID)`: the host-side heap is always consistent.
pub(crate) fn heap_validate(m: &mut Machine) -> Result<HostRet, ExecError> {
    m.set_eax(1);
    Ok(HostRet::RetN(12))
}

/// `SIZE_T HeapCompact(HANDLE, DWORD)`
pub(crate) fn heap_compact(m: &mut Machine) -> Result<HostRet, ExecError> {
    m.set_eax(0);
    Ok(HostRet::RetN(8))
}

/// `BOOL HeapWalk(HANDLE, LPPROCESS_HEAP_ENTRY)`: walking is not supported; reports the end.
pub(crate) fn heap_walk(m: &mut Machine) -> Result<HostRet, ExecError> {
    set_last_error(m, Win32Error::NO_MORE_ITEMS.0)?;
    m.set_eax(0);
    Ok(HostRet::RetN(8))
}

/// `HANDLE GetProcessHeap(void)`
pub(crate) fn get_process_heap(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m
        .ext::<WinState>()
        .expect("win-api installed")
        .heaps
        .process;
    m.set_eax(h);
    Ok(HostRet::RetN(0))
}

/// The reservation containing `addr`, as `(base, len)`.
fn reservation(m: &Machine, addr: u32) -> Option<(u32, u32)> {
    let st = m.ext::<WinState>().expect("win-api installed");
    st.virt
        .range(..=addr)
        .next_back()
        .filter(|&(&b, &l)| u64::from(addr) < u64::from(b) + u64::from(l))
        .map(|(&b, &l)| (b, l))
}

fn virtual_alloc_impl(m: &mut Machine, addr: u32, size: u32, kind: u32) -> Result<u32, Win32Error> {
    if size == 0 || kind & (MEM_COMMIT | MEM_RESERVE) == 0 {
        return Err(Win32Error::INVALID_PARAMETER);
    }
    // MEM_COMMIT with a NULL address reserves and commits (FMallocWindows does this).
    if kind & MEM_RESERVE == 0 && addr != 0 {
        // Commit inside an existing reservation: reserved memory is already backed.
        let page = addr & !(PAGE - 1);
        return match reservation(m, page) {
            Some((b, l)) if u64::from(addr) + u64::from(size) <= u64::from(b) + u64::from(l) => {
                Ok(page)
            }
            _ => Err(Win32Error::INVALID_ADDRESS),
        };
    }
    // The region runs from the granularity-aligned base to the end of the requested range.
    let base = addr & !(GRANULARITY - 1);
    let end = u64::from(addr) + u64::from(size);
    let len = u32::try_from(end.next_multiple_of(u64::from(PAGE)) - u64::from(base))
        .map_err(|_| Win32Error::NOT_ENOUGH_MEMORY)?;
    let base = if addr == 0 {
        m.mem()
            .find_free(len, GRANULARITY, VIRTUAL_FLOOR)
            .ok_or(Win32Error::NOT_ENOUGH_MEMORY)?
    } else {
        if m.mem().find_free(len, GRANULARITY, base) != Some(base) {
            return Err(Win32Error::INVALID_ADDRESS);
        }
        base
    };
    m.mem_mut()
        .map(base, len, Prot::RWX)
        .map_err(|_| Win32Error::NOT_ENOUGH_MEMORY)?;
    m.ext_mut::<WinState>()
        .expect("win-api installed")
        .virt
        .insert(base, len);
    Ok(base)
}

/// `LPVOID VirtualAlloc(LPVOID, SIZE_T, DWORD type, DWORD protect)`
pub(crate) fn virtual_alloc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (addr, size, kind) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let r = virtual_alloc_impl(m, addr, size, kind);
    ok_or_zero(m, r)?;
    Ok(HostRet::RetN(16))
}

/// `BOOL VirtualFree(LPVOID, SIZE_T, DWORD type)`
pub(crate) fn virtual_free(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (addr, size, kind) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let r = match kind {
        MEM_RELEASE if size == 0 => {
            let len = m
                .ext_mut::<WinState>()
                .expect("win-api installed")
                .virt
                .remove(&addr);
            match len {
                Some(len) => m
                    .mem_mut()
                    .unmap(addr, len)
                    .map_err(|_| Win32Error::INVALID_ADDRESS),
                None => Err(Win32Error::INVALID_ADDRESS),
            }
        }
        MEM_DECOMMIT => match reservation(m, addr) {
            // Decommitted pages read as zero when committed again.
            Some(_) => {
                let page = addr & !(PAGE - 1);
                let len = (addr + size).next_multiple_of(PAGE) - page;
                m.mem_mut()
                    .write_bytes(page, &vec![0u8; len as usize])
                    .map_err(|_| Win32Error::INVALID_ADDRESS)
            }
            None => Err(Win32Error::INVALID_ADDRESS),
        },
        _ => Err(Win32Error::INVALID_PARAMETER),
    };
    bool_result(m, r)?;
    Ok(HostRet::RetN(12))
}

/// `BOOL VirtualProtect(LPVOID, SIZE_T, DWORD new, PDWORD old)`: protections are recorded by
/// nobody yet; reports the old protection as read/write.
pub(crate) fn virtual_protect(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (addr, size, old) = (m.arg(0)?, m.arg(1)?, m.arg(3)?);
    let r = if !m.mem().is_mapped(addr, size.max(1)) {
        Err(Win32Error::INVALID_ADDRESS)
    } else if old == 0 || m.mem_mut().write_u32(old, PAGE_READWRITE).is_err() {
        Err(Win32Error::INVALID_PARAMETER)
    } else {
        Ok(())
    };
    // Code a mod patches (unprotect, write, restore) must not keep running as translated before
    // the patch: any protection change to an executable one drops the translations of the range.
    const EXEC: u32 = 0x10 | 0x20 | 0x40 | 0x80;
    if r.is_ok() && m.arg(2)? & EXEC != 0 {
        m.forget_translations_in(addr, size);
    }
    bool_result(m, r)?;
    Ok(HostRet::RetN(16))
}

/// `SIZE_T VirtualQuery(LPCVOID, PMEMORY_BASIC_INFORMATION, SIZE_T)`
pub(crate) fn virtual_query(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (addr, out, len) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    if len < 28 {
        set_last_error(m, Win32Error::BAD_LENGTH.0)?;
        m.set_eax(0);
        return Ok(HostRet::RetN(12));
    }
    let page = addr & !(PAGE - 1);
    // Mapped, or held by something else in the process: the guest can neither use nor get it.
    let state = |at: u32| (m.mem().is_mapped(at, 1), m.mem().is_taken(at));
    let (mapped, taken) = state(page);
    // The run of pages with the same state, from `page` up.
    let mut end = u64::from(page) + u64::from(PAGE);
    while end < 1 << 32 && state(end as u32) == (mapped, taken) {
        end += u64::from(PAGE);
    }
    let image = m
        .modules()
        .iter()
        .find(|i| page >= i.base && page - i.base < i.size)
        .map(|i| i.base);
    let (alloc_base, kind) = match (image, reservation(m, page)) {
        (Some(b), _) => (b, MEM_IMAGE),
        (None, Some((b, _))) => (b, MEM_PRIVATE),
        (None, None) => (page, MEM_PRIVATE),
    };
    let fields = if mapped {
        [
            page,
            alloc_base,
            PAGE_EXECUTE_READWRITE,
            (end - u64::from(page)) as u32,
            MEM_COMMIT,
            PAGE_READWRITE,
            kind,
        ]
    } else if taken {
        [
            page,
            page,
            0x01,
            (end - u64::from(page)) as u32,
            MEM_RESERVE,
            0,
            MEM_PRIVATE,
        ]
    } else {
        [
            page,
            0,
            0,
            (end - u64::from(page)) as u32,
            MEM_FREE,
            0x01,
            0,
        ]
    };
    for (i, v) in fields.into_iter().enumerate() {
        m.mem_mut().write_u32(out + 4 * i as u32, v)?;
    }
    m.set_eax(28);
    Ok(HostRet::RetN(12))
}

/// `HGLOBAL GlobalAlloc(UINT flags, SIZE_T)`: fixed memory from the process heap (moveable
/// memory is handed out fixed too; `GlobalLock` returns the same pointer).
pub(crate) fn global_alloc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (flags, size) = (m.arg(0)?, m.arg(1)?);
    let h = m
        .ext::<WinState>()
        .expect("win-api installed")
        .heaps
        .process;
    let r = heap::alloc(m, h, size, flags & GMEM_ZEROINIT != 0);
    ok_or_zero(m, r)?;
    Ok(HostRet::RetN(8))
}

/// `HGLOBAL GlobalFree(HGLOBAL)`: NULL on success, the handle on failure.
pub(crate) fn global_free(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    let h = m
        .ext::<WinState>()
        .expect("win-api installed")
        .heaps
        .process;
    match if p == 0 { Ok(()) } else { heap::free(m, h, p) } {
        Ok(()) => m.set_eax(0),
        Err(e) => {
            set_last_error(m, e.0)?;
            m.set_eax(p);
        }
    }
    Ok(HostRet::RetN(4))
}

/// `HLOCAL LocalFree(HLOCAL)`: local and global memory are the same heap.
pub(crate) fn local_free(m: &mut Machine) -> Result<HostRet, ExecError> {
    global_free(m)
}

/// Whether `h` is memory from [`global_alloc`]; sets the last error if not.
fn known_global(m: &mut Machine, h: u32) -> Result<bool, ExecError> {
    let heap = m
        .ext::<WinState>()
        .expect("win-api installed")
        .heaps
        .process;
    let known = heap::size(m, heap, h).is_ok();
    if !known {
        set_last_error(m, Win32Error::INVALID_HANDLE.0)?;
    }
    Ok(known)
}

/// `LPVOID GlobalLock(HGLOBAL)`: the memory is fixed, so its handle is its address.
pub(crate) fn global_lock(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(0)?;
    let known = known_global(m, h)?;
    m.set_eax(if known { h } else { 0 });
    Ok(HostRet::RetN(4))
}

/// `BOOL GlobalUnlock(HGLOBAL)`: TRUE, as documented for fixed memory.
pub(crate) fn global_unlock(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(0)?;
    let known = known_global(m, h)?;
    m.set_eax(u32::from(known));
    Ok(HostRet::RetN(4))
}

/// `void GlobalMemoryStatus(LPMEMORYSTATUS)`: a 512 MiB machine with a 2 GiB user space.
pub(crate) fn global_memory_status(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(0)?;
    let fields: [u32; 8] = [
        32,
        25,
        512 << 20,
        384 << 20,
        1024 << 20,
        896 << 20,
        0x7FFE_0000,
        0x7000_0000,
    ];
    for (i, v) in fields.into_iter().enumerate() {
        m.mem_mut().write_u32(out + 4 * i as u32, v)?;
    }
    Ok(HostRet::RetN(4))
}

fn bad_ptr(m: &Machine, p: u32, len: u32) -> u32 {
    u32::from(len != 0 && !m.mem().is_mapped(p, len))
}

/// `BOOL IsBadReadPtr(const void*, UINT_PTR)`
pub(crate) fn is_bad_read_ptr(m: &mut Machine) -> Result<HostRet, ExecError> {
    let r = bad_ptr(m, m.arg(0)?, m.arg(1)?);
    m.set_eax(r);
    Ok(HostRet::RetN(8))
}

/// `BOOL IsBadWritePtr(void*, UINT_PTR)`
pub(crate) fn is_bad_write_ptr(m: &mut Machine) -> Result<HostRet, ExecError> {
    is_bad_read_ptr(m)
}

/// `BOOL IsBadCodePtr(FARPROC)`
pub(crate) fn is_bad_code_ptr(m: &mut Machine) -> Result<HostRet, ExecError> {
    let r = bad_ptr(m, m.arg(0)?, 1);
    m.set_eax(r);
    Ok(HostRet::RetN(4))
}
