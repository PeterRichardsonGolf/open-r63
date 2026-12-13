//! The command wheel's art is imported into SmartTarget.u at build time (`#exec TEXTURE IMPORT` in
//! `SmartTargetWheelArt.uc`, images from `tools/gen-wheel-art.py`). Reads the compiled package named
//! by `RS3_SMARTTARGET_PKG` (built with `mods-src/smart-target/build.sh`); skipped without it.

use std::path::PathBuf;

use ue_package::Package;

const ART: &[&str] = &[
    "WheelSegUp", "WheelSegUpF", "WheelSegRight", "WheelSegRightF", "WheelSegDiag", "WheelSegDiagF",
    "WheelDartUp", "WheelDartRight", "WheelDartDiag", "WheelDisc", "WheelRing",
];

#[test]
fn the_wheel_textures_are_in_the_package_as_textures() {
    let Some(path) = std::env::var_os("RS3_SMARTTARGET_PKG").map(PathBuf::from) else { return };
    let pkg = Package::open(&path).expect("open the compiled SmartTarget.u");
    for name in ART {
        let idx = pkg.find_export(name).unwrap_or_else(|| panic!("no export {name} in SmartTarget.u"));
        let class = pkg.class_name(ue_package::ObjRef::Export(idx));
        assert!(class.eq_ignore_ascii_case("Texture"), "{name} is a {class}, not a Texture");
    }
}
