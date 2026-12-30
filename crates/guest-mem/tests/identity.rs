//! Identity-mapped guest memory (native execution): guest address == host address.
//!
//! One identity reservation can exist per process, so every test here holds `LOCK`.
#![cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]

use std::sync::Mutex;

use guest_mem::{GuestMemory, MemError, Prot};

static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[test]
fn identity_maps_at_real_addresses() {
    let _g = lock();
    let mut m = GuestMemory::new_identity().unwrap();
    assert!(m.is_identity());
    m.map(0x0040_0000, 0x1000, Prot::RW).unwrap();
    m.write_u32(0x0040_0010, 0xDEAD_BEEF).unwrap();
    // SAFETY: the page is committed read/write at its real address.
    let raw = unsafe { std::ptr::read_volatile(0x0040_0010 as *const u32) };
    assert_eq!(raw, 0xDEAD_BEEF);
}

/// The host base is null here, so no pointer may be made with `add`, which promises that it stays
/// inside one object. An optimised build with debug assertions sees that and ends the process.
#[test]
fn reads_into_new_vectors_work_at_real_addresses() {
    let _g = lock();
    let mut m = GuestMemory::new_identity().unwrap();
    m.map(0x0040_0000, 0x3000, Prot::RW).unwrap();
    let data: Vec<u8> = (0..0x2000u32).map(|i| (i * 13 + 5) as u8).collect();
    m.write_bytes(0x0040_0010, &data).unwrap();
    assert_eq!(m.read_vec(0x0040_0010, data.len()).unwrap(), data);
    let halves: Vec<u16> = data.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    assert_eq!(m.read_u16s(0x0040_0010, halves.len()).unwrap(), halves);
}

#[test]
fn second_identity_is_refused() {
    let _g = lock();
    let _first = GuestMemory::new_identity().unwrap();
    assert!(matches!(
        GuestMemory::new_identity(),
        Err(MemError::Reserved)
    ));
}

#[test]
fn identity_is_released_on_drop() {
    let _g = lock();
    drop(GuestMemory::new_identity().unwrap());
    assert!(GuestMemory::new_identity().is_ok());
}

#[test]
fn null_page_stays_unmapped() {
    let _g = lock();
    let mut m = GuestMemory::new_identity().unwrap();
    assert!(!m.is_mapped(0, 0x1000));
    assert!(m.map(0, 0x1000, Prot::RW).is_err());
}

#[test]
fn offset_memory_is_not_identity() {
    assert!(!GuestMemory::new().unwrap().is_identity());
}

/// Whether a raw write to the guest page at its real address faults.
#[cfg(target_os = "linux")]
fn raw_write_faults(at: u32) -> bool {
    // SAFETY: the child only writes there and then `_exit`s; the parent waits for it.
    let status = unsafe {
        let pid = libc::fork();
        assert!(pid >= 0);
        if pid == 0 {
            std::ptr::write_volatile(at as usize as *mut u32, 7);
            libc::_exit(0);
        }
        let mut status = 0;
        assert_eq!(libc::waitpid(pid, &mut status, 0), pid);
        status
    };
    let died = libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGSEGV;
    assert!(died || status == 0, "the child ended with {status:#x}");
    died
}

/// Whether a raw write to the guest page at its real address faults.
#[cfg(windows)]
fn raw_write_faults(at: u32) -> bool {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
    use windows_sys::Win32::Foundation::EXCEPTION_ACCESS_VIOLATION;
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH,
        EXCEPTION_POINTERS, RemoveVectoredExceptionHandler,
    };
    static AT: AtomicU32 = AtomicU32::new(0);
    static FAULTED: AtomicBool = AtomicBool::new(false);
    /// Steps over the two bytes of the write below, and of nothing else.
    unsafe extern "system" fn step_over(e: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: Windows hands over valid pointers.
        let (r, c) = unsafe { (&*(*e).ExceptionRecord, &mut *(*e).ContextRecord) };
        let ours = r.ExceptionCode == EXCEPTION_ACCESS_VIOLATION
            && r.ExceptionInformation[0] == 1
            && r.ExceptionInformation[1] == AT.load(SeqCst) as usize;
        if !ours {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        FAULTED.store(true, SeqCst);
        c.Rip += 2;
        EXCEPTION_CONTINUE_EXECUTION
    }
    AT.store(at, SeqCst);
    FAULTED.store(false, SeqCst);
    // SAFETY: the page is the guest memory's; the handler steps over a refused write, whose
    // encoding is fixed here (`mov [rcx], eax`).
    unsafe {
        let h = AddVectoredExceptionHandler(1, Some(step_over));
        std::arch::asm!(".byte 0x89, 0x01", in("rcx") at as usize, in("eax") 7);
        RemoveVectoredExceptionHandler(h);
    }
    FAULTED.load(SeqCst)
}

#[test]
fn identity_protect_is_real() {
    let _g = lock();
    let mut m = GuestMemory::new_identity().unwrap();
    m.map(0x0050_0000, 0x1000, Prot::R).unwrap();
    assert!(
        raw_write_faults(0x0050_0000),
        "a read-only guest page must refuse a raw write"
    );
    m.protect(0x0050_0000, 0x1000, Prot::RW).unwrap();
    assert!(
        !raw_write_faults(0x0050_0000),
        "after protect(RW) the raw write succeeds"
    );
}

#[test]
fn host_write_into_read_only_page_keeps_it_read_only() {
    let _g = lock();
    let mut m = GuestMemory::new_identity().unwrap();
    m.map(0x0060_0000, 0x2000, Prot::RX).unwrap();
    m.write_u32(0x0060_0FFE, 0x1122_3344).unwrap(); // straddles two pages
    assert_eq!(m.read_u32(0x0060_0FFE), Ok(0x1122_3344));
    assert!(
        raw_write_faults(0x0060_1000),
        "the host write must restore read-only"
    );
}

#[test]
fn protect_on_offset_memory_only_records() {
    let mut m = GuestMemory::new().unwrap();
    m.map(0x0070_0000, 0x1000, Prot::R).unwrap();
    m.protect(0x0070_0000, 0x1000, Prot::RW).unwrap();
    m.write_u32(0x0070_0000, 5).unwrap();
    assert_eq!(m.read_u32(0x0070_0000), Ok(5));
    assert!(
        m.protect(0x0071_0000, 0x1000, Prot::RW).is_err(),
        "unmapped range"
    );
}

#[test]
fn protect_keeps_the_contents() {
    let _g = lock();
    let mut m = GuestMemory::new_identity().unwrap();
    m.map(0x0080_0000, 0x3000, Prot::RW).unwrap();
    m.write_u32(0x0080_0FFE, 0x1122_3344).unwrap();
    for prot in [Prot::R, Prot::RX, Prot::RWX, Prot::RW] {
        m.protect(0x0080_0000, 0x3000, prot).unwrap();
        assert_eq!(m.read_u32(0x0080_0FFE), Ok(0x1122_3344), "{prot:?}");
    }
}

#[test]
fn unmapped_pages_come_back_zeroed() {
    let _g = lock();
    let mut m = GuestMemory::new_identity().unwrap();
    m.map(0x0090_0000, 0x3000, Prot::RW).unwrap();
    m.write_u32(0x0090_1000, 5).unwrap();
    m.unmap(0x0090_1000, 0x1000).unwrap();
    m.map(0x0090_1000, 0x1000, Prot::RW).unwrap();
    assert_eq!(m.read_u32(0x0090_1000), Ok(0));
}

#[cfg(windows)]
mod windows {
    use super::*;
    use guest_mem::{drop_held_identity, hold_identity, taken_ranges};

    /// The page Windows shares with every process.
    const SHARED_DATA: u32 = 0x7FFE_0000;

    #[test]
    fn ranges_windows_keeps_are_shown_as_taken() {
        let _g = lock();
        let mut m = GuestMemory::new_identity().unwrap();
        let taken = taken_ranges();
        println!("{taken:x?}");
        assert!(
            taken
                .iter()
                .any(|t| t.start <= SHARED_DATA && SHARED_DATA - t.start < t.len),
            "{taken:x?}"
        );
        assert!(m.is_taken(SHARED_DATA));
        assert!(m.find_free(0x1000, 0x1000, SHARED_DATA).unwrap() > SHARED_DATA);
        let over = m.map(SHARED_DATA - 0x1_0000, 0x2_0000, Prot::RW);
        assert!(matches!(over, Err(MemError::Overlap { .. })), "{over:?}");
        assert!(m.read_u32(SHARED_DATA).is_err(), "it is not the guest's");
    }

    #[test]
    fn a_held_reservation_is_handed_over() {
        let _g = lock();
        hold_identity().unwrap();
        hold_identity().unwrap();
        let mut m = GuestMemory::new_identity().unwrap();
        m.map(0x0040_0000, 0x1000, Prot::RW).unwrap();
        assert!(matches!(
            GuestMemory::new_identity(),
            Err(MemError::Reserved)
        ));
        assert_eq!(hold_identity(), Err(MemError::Reserved));
        drop_held_identity(); // in use: not given back
        m.write_u32(0x0040_0000, 1).unwrap();
        drop(m);
        assert!(taken_ranges().is_empty(), "given back");
        assert!(GuestMemory::new_identity().is_ok());
    }

    #[test]
    fn a_held_reservation_can_be_given_back() {
        let _g = lock();
        hold_identity().unwrap();
        assert!(!taken_ranges().is_empty());
        drop_held_identity();
        assert!(taken_ranges().is_empty());
        assert!(GuestMemory::new_identity().is_ok());
    }

    /// The usual addresses of the program and its DLLs.
    #[test]
    fn the_game_has_room() {
        let _g = lock();
        let mut m = GuestMemory::new_identity().unwrap();
        for at in [0x0040_0000, 0x1000_0000, 0x1100_0000, 0x3000_0000] {
            m.map(at, 0x10_0000, Prot::RWX).unwrap();
        }
    }
}
