//! Bink video runs the game's own `binkw32.dll` translated: nothing hides or hosts it.

use guest_mem::GuestMemory;
use win_api::testing::{scratch, stdcall};
use x86_jit::{Machine, ModuleSource};

#[test]
fn binkw32_is_not_hidden_from_the_game() {
    assert!(
        !rs3_launch::HIDDEN
            .iter()
            .any(|h| h.eq_ignore_ascii_case("binkw32.dll")),
        "binkw32.dll must load from the game"
    );
}

#[test]
fn no_hosted_bink_stub_is_registered() {
    let mut m = Machine::new(GuestMemory::new().unwrap()).unwrap();
    rs3_launch::install_media_stubs(&mut m);
    let name = scratch(&mut m, b"..\\Videos\\intro.bik\0");
    // With no module source and no host function, the call cannot resolve.
    assert!(stdcall(&mut m, "binkw32.dll", "_BinkOpen@8", &[name, 0]).is_err());
}

#[test]
fn hidden_modules_are_not_loaded_from_the_game() {
    struct Two;
    impl ModuleSource for Two {
        fn bytes(&self, name: &str) -> Option<Vec<u8>> {
            Some(name.as_bytes().to_vec())
        }
    }
    let s = rs3_launch::HidingSource::new(Box::new(Two), &["eax.dll"]);
    assert!(s.bytes("EAX.DLL").is_none());
    assert_eq!(s.bytes("core.dll").as_deref(), Some(&b"core.dll"[..]));
}
