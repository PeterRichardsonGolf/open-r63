//! `WgpuRenderer::read_back_rect` on the GPU. It lives in its own test binary: a test machine's
//! GPU stack loses the device after 27 device creations in one process, and `wgpu_render.rs`
//! already makes 27. Skipped under `RS3_SKIP_GPU_TESTS=1` or without a GPU adapter.

use d3d8::WgpuRenderer;
use d3d8::renderer::{Rect, Renderer};

/// Tests run in parallel: this lock keeps two devices from working at once, which some drivers do
/// not survive (they hang).
static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A back buffer lock reads a small rectangle back (planning-click hit tests read 5x5): it is
/// the same pixels as that part of the whole image, written back buffer pixels included.
#[test]
fn read_back_rect_matches_the_whole_image() {
    if std::env::var_os("RS3_SKIP_GPU_TESTS").is_some() {
        return;
    }
    let _lock = GPU_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut r = match WgpuRenderer::new_offscreen(64, 64) {
        Ok(r) => r,
        Err(e) if e.contains("no GPU adapter") => {
            eprintln!("skipping: {e}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    r.clear(1, 0xFF10_2030, 1.0, 0);
    // A 3x2 X8R8G8B8 block at (40, 7), as a hit test's marker would land.
    let px: Vec<u8> = (0..6u8).flat_map(|i| [i, 0xFE, 0x0D + i, 0]).collect();
    r.write_back_buffer(22, Rect { x: 40, y: 7, w: 3, h: 2 }, 12, &px);
    let rect = Rect { x: 38, y: 6, w: 5, h: 5 };
    let part = r.read_back_rect(rect).expect("read back rect");
    let whole = r.read_back().expect("read back");
    assert_eq!((part.w, part.h), (5, 5));
    assert_eq!(Some(part.clone()), d3d8::renderer::crop(&whole, rect));
    // (40, 7) holds the first written pixel: B 0, G 0xFE, R 0x0D. In the 5-wide part it is
    // row 1, column 2.
    let at = (5 + 2) * 4;
    assert_eq!(&part.rgba[at..at + 3], &[0x0D, 0xFE, 0x00]);
    assert_eq!(r.read_back_rect(Rect { x: 62, y: 0, w: 4, h: 1 }), None, "outside");
}

/// The image is the one drawn when it was asked for, whatever is drawn after, and it comes with a
/// later present, on the renderer's own thread too.
#[test]
fn read_back_later_comes_with_a_later_present() {
    let _lock = GPU_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    if std::env::var_os("RS3_SKIP_GPU_TESTS").is_some() || !d3d8::gpu_available() {
        eprintln!("skipping: no GPU");
        return;
    }
    // 65 wide: the rows in the GPU's copy are longer than the image's.
    let mut r = d3d8::ThreadedRenderer::new(WgpuRenderer::new_offscreen(65, 16).expect("GPU"));
    r.clear(1, 0xFF10_2030, 1.0, 0);
    let want = r.read_back().expect("read back");
    let (reply, image) = std::sync::mpsc::channel();
    r.read_back_later(reply);
    r.clear(1, 0xFFFF_FFFF, 1.0, 0);
    let mut got = None;
    for _ in 0..500 {
        r.present(true);
        got = image.try_recv().ok();
        if got.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(got.expect("a reply")(), Some(want));
    // One still on its way goes with the renderer, and nobody waits.
    let (reply, image) = std::sync::mpsc::channel();
    r.read_back_later(reply);
    drop(r);
    assert!(image.recv().is_err());
}
