//! Tests against your local game install (`RS3_GAME_DIR`, see CONTRIBUTING.md).

use std::path::PathBuf;

use guest_mem::{GuestMemory, Prot};
use pe_loader::{ImportSymbol, load_image};

const CORE_BASE: u32 = 0x1010_0000;
const GCRC: u32 = 0x101C_F0F0;

fn core_bytes() -> Option<Vec<u8>> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let dir = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../game"));
    assert!(
        dir.is_dir(),
        "game files not found: set RS3_GAME_DIR or RS3_SKIP_GAME_TESTS=1"
    );
    Some(std::fs::read(dir.join("system/Core.dll")).unwrap())
}

#[test]
fn game_core_loads_at_preferred_base() {
    let Some(bytes) = core_bytes() else { return };
    let mut mem = GuestMemory::new().unwrap();
    let img = load_image(&mut mem, "Core.dll", &bytes).unwrap();
    assert_eq!((img.base, img.preferred_base), (CORE_BASE, CORE_BASE));
    assert_eq!(img.entry, Some(0x1014_E6F4));
    assert_eq!(img.exports["?GCRCTable@@3PAKA"], GCRC);
    assert!(img.exports.contains_key("?appMemCrc@@YAKPBXHK@Z"));
}

#[test]
fn game_core_imports_include_msvcr71_floor() {
    let Some(bytes) = core_bytes() else { return };
    let mut mem = GuestMemory::new().unwrap();
    let img = load_image(&mut mem, "Core.dll", &bytes).unwrap();
    let floor = img
        .imports
        .iter()
        .find(|i| i.dll == "msvcr71.dll" && i.symbol == ImportSymbol::Name("floor".into()))
        .expect("floor import");
    assert_eq!(floor.iat, 0x1015_A13C);
}

#[test]
fn game_core_relocates_when_base_taken() {
    let Some(bytes) = core_bytes() else { return };
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CORE_BASE, 0x1000, Prot::RW).unwrap();
    let img = load_image(&mut mem, "Core.dll", &bytes).unwrap();
    assert_ne!(img.base, img.preferred_base);
    // An indexed load from GCRCTable inside appMemCrc: disp32 sits 3 bytes into the instruction.
    let disp_at = img.base + (0x1012_DD72 + 3 - CORE_BASE);
    assert_eq!(mem.read_u32(disp_at).unwrap(), GCRC - CORE_BASE + img.base);
    assert_eq!(
        img.exports["?GCRCTable@@3PAKA"],
        GCRC - CORE_BASE + img.base
    );
}

#[test]
fn game_core_bss_is_zero() {
    let Some(bytes) = core_bytes() else { return };
    let mut mem = GuestMemory::new().unwrap();
    load_image(&mut mem, "Core.dll", &bytes).unwrap();
    assert_eq!(mem.read_u32(GCRC).unwrap(), 0);
    // .data raw size is 0x3000 but its virtual size is 0xDC000: the tail is zero-filled.
    assert_eq!(mem.read_u32(0x1019_2000 + 0x3000 + 0x100).unwrap(), 0);
    assert_eq!(mem.read_u32(0x1019_2000 + 0xDC000 - 4).unwrap(), 0);
}

#[test]
fn bind_imports_writes_iat() {
    let Some(bytes) = core_bytes() else { return };
    let mut mem = GuestMemory::new().unwrap();
    let img = load_image(&mut mem, "Core.dll", &bytes).unwrap();
    let mut n = 0u32;
    pe_loader::bind_imports(&mut mem, &img, &mut |_| {
        n += 1;
        0xFFFF_0000 + n * 16
    })
    .unwrap();
    assert_eq!(mem.read_u32(img.imports[0].iat).unwrap(), 0xFFFF_0010);
    assert_eq!(n as usize, img.imports.len());
}
