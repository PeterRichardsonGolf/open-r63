//! Identity-mapped guest memory (native execution): guest address == host address.
//!
//! One identity reservation can exist per process, so every test here holds `LOCK`.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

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

/// Runs `f` in a forked child and returns its exit status as `waitpid` reports it.
fn in_child(f: impl FnOnce()) -> libc::c_int {
    // SAFETY: the child runs only `f` and then `_exit`s; the parent waits for it.
    unsafe {
        let pid = libc::fork();
        assert!(pid >= 0);
        if pid == 0 {
            f();
            libc::_exit(0);
        }
        let mut status = 0;
        assert_eq!(libc::waitpid(pid, &mut status, 0), pid);
        status
    }
}

fn died_of_segv(status: libc::c_int) -> bool {
    libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGSEGV
}

#[test]
fn identity_protect_is_real() {
    let _g = lock();
    let mut m = GuestMemory::new_identity().unwrap();
    m.map(0x0050_0000, 0x1000, Prot::R).unwrap();
    // SAFETY (both closures): a raw write to the guest page at its real address.
    let write = || unsafe { std::ptr::write_volatile(0x0050_0000 as *mut u32, 7) };
    assert!(
        died_of_segv(in_child(write)),
        "a read-only guest page must refuse a raw write"
    );
    m.protect(0x0050_0000, 0x1000, Prot::RW).unwrap();
    assert_eq!(
        in_child(write),
        0,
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
    // SAFETY: a raw write to the guest page at its real address, in the child.
    let write = || unsafe { std::ptr::write_volatile(0x0060_1000 as *mut u32, 7) };
    assert!(
        died_of_segv(in_child(write)),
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
