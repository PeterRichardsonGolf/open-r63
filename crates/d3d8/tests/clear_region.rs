//! A colour `Clear` inside a sub-viewport, through the whole stack on the GPU: only that
//! viewport changes. Its own test binary: a test machine's GPU stack loses the device after 27
//! device creations in one process (see `gpu_read_back.rs`). Skipped under `RS3_SKIP_GPU_TESTS=1`
//! or without a GPU adapter.

mod common;

use common::{DEV, call, device};
use d3d8::WgpuRenderer;
use guest_mem::GuestMemory;
use win_api::testing::scratch;
use win_api::window::HeadlessBackend;
use x86_jit::Machine;

#[test]
fn a_clear_of_the_preview_viewport_keeps_the_rest_of_the_frame() {
    if std::env::var_os("RS3_SKIP_GPU_TESTS").is_some() {
        return;
    }
    let renderer = match WgpuRenderer::new_offscreen(640, 480) {
        Ok(r) => r,
        Err(e) if e.contains("no GPU adapter") => {
            eprintln!("skipping: {e}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let root = std::env::temp_dir().join(format!("rs3-d3d8-clear-{}", std::process::id()));
    std::fs::create_dir_all(root.join("game/System")).unwrap();
    std::fs::create_dir_all(root.join("overlay")).unwrap();
    let mut m = Machine::new(GuestMemory::new().unwrap()).unwrap();
    win_api::install(
        &mut m,
        win_api::ProcessConfig::new(root.join("game"), root.join("overlay")),
    );
    win_api::install_window(&mut m, Box::new(HeadlessBackend::new(640, 480)));
    d3d8::install(&mut m, Box::new(renderer), None);
    let (_, dev) = device(&mut m);

    // The frame so far (the menu and the planning map): the whole target is black. Then the
    // preview's viewport is cleared to the zone's background colour.
    call(
        &mut m,
        DEV,
        "Clear",
        &[dev, 0, 0, 3, 0xFF00_0000, 0x3F80_0000, 0],
    );
    let vp: Vec<u8> = [100u32, 50, 200, 150, 0, 0x3F80_0000]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let vp = scratch(&mut m, &vp);
    call(&mut m, DEV, "SetViewport", &[dev, vp]);
    call(&mut m, DEV, "Clear", &[dev, 0, 0, 1, 0xFF37_3940, 0, 0]);

    let img = d3d8::read_back(&mut m).expect("read back");
    let at = |x: u32, y: u32| {
        let i = ((y * img.w + x) * 4) as usize;
        [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2]]
    };
    assert_eq!(at(150, 100), [0x37, 0x39, 0x40], "inside the viewport");
    assert_eq!(at(100, 50), [0x37, 0x39, 0x40], "its first pixel");
    assert_eq!(at(299, 199), [0x37, 0x39, 0x40], "its last pixel");
    for (x, y) in [
        (10, 10),
        (99, 100),
        (300, 100),
        (150, 49),
        (150, 200),
        (600, 450),
    ] {
        assert_eq!(at(x, y), [0, 0, 0], "outside the viewport at ({x}, {y})");
    }
    drop(m);
    let _ = std::fs::remove_dir_all(&root);
}
