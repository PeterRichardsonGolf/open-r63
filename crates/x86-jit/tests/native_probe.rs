//! The native-execution probe: can this machine run 32-bit guest code in compatibility mode?
#![cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]

use std::sync::Mutex;

use x86_jit::native::{self, NativeUnavailable};

/// The probe reserves the low 4 GiB for a moment, so the tests here take turns.
static LOCK: Mutex<()> = Mutex::new(());

#[test]
fn probe_ok_on_this_machine() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(native::probe(), Ok(()));
}

/// On Windows the probe does not look at the low 4 GiB: the reservation itself does.
#[cfg(target_os = "linux")]
#[test]
fn probe_refuses_when_low_memory_is_taken() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: a fresh anonymous page at a fixed low address that nothing else uses.
    let p = unsafe {
        libc::mmap(
            0x2000_0000 as *mut libc::c_void,
            0x1000,
            libc::PROT_READ,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED_NOREPLACE,
            -1,
            0,
        )
    };
    assert_eq!(p as usize, 0x2000_0000);
    let r = native::probe();
    // SAFETY: the page mapped above.
    unsafe { libc::munmap(p, 0x1000) };
    assert_eq!(r, Err(NativeUnavailable::LowMemoryTaken));
}

#[test]
fn reasons_read_as_sentences() {
    assert!(NativeUnavailable::NoCompat32.to_string().contains("32-bit"));
    assert!(
        NativeUnavailable::LowMemoryTaken
            .to_string()
            .contains("4 GiB")
    );
}
