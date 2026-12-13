//! Hit-test batching's GPU copies on the wgpu renderer: boxes copied into atlas tiles and read
//! back at once give the pixels a per-box read-back gives at the same point, the save slot
//! restores a box, and tiles past the atlas's first row land where they are read. Its own test
//! binary (a test machine's GPU stack loses the device after 27 device creations in one process).
//! Skipped under `RS3_SKIP_GPU_TESTS=1` or without a GPU adapter.

use d3d8::WgpuRenderer;
use d3d8::renderer::{Rect, Renderer};

fn renderer() -> Option<WgpuRenderer> {
    if std::env::var_os("RS3_SKIP_GPU_TESTS").is_some() {
        return None;
    }
    match WgpuRenderer::new_offscreen(128, 128) {
        Ok(r) => Some(r),
        Err(e) if e.contains("no GPU adapter") => {
            eprintln!("skipping: {e}");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

/// `w` x `h` X8R8G8B8 pixels of one colour.
fn block(w: u32, h: u32, argb: u32) -> Vec<u8> {
    (0..w * h).flat_map(|_| argb.to_le_bytes()).collect()
}

/// Tile `k` of `tiles` (8x8 RGBA8 blocks), the top-left `w` x `h` of it.
fn tile(tiles: &[u8], k: usize, w: u32, h: u32) -> Vec<u8> {
    let t = &tiles[k * 256..(k + 1) * 256];
    (0..h as usize).flat_map(|y| t[y * 32..y * 32 + 4 * w as usize].to_vec()).collect()
}

#[test]
fn tiles_read_back_at_once_match_per_box_read_backs() {
    let Some(mut r) = renderer() else { return };
    r.clear(1, 0xFF10_2030, 1.0, 0);
    let mut want = Vec::new();
    // 70 boxes: past the atlas's first row of 64 tiles.
    for k in 0..70u32 {
        let b = Rect { x: (k * 7) % 120, y: (k * 5) % 120, w: 5, h: 5 };
        r.hit_save(b);
        r.write_back_buffer(22, b, 20, &block(5, 5, 0x0000_FE0D));
        // A "draw" over part of the box: a colour unique to this box.
        let part = Rect { x: b.x + 1, y: b.y + 2, w: 2, h: 2 };
        r.write_back_buffer(22, part, 8, &block(2, 2, 0x0040_0000 | k << 8 | 0x7));
        want.push(r.read_back_rect(b).expect("read back rect").rgba);
        r.hit_tile(k, b);
        r.hit_restore(b);
        let back = r.read_back_rect(b).unwrap().rgba;
        assert!(back.chunks(4).all(|p| p[..3] == [0x10, 0x20, 0x30]), "box {k} restored to the clear colour");
    }
    let tiles = r.hit_tiles(70).expect("tiles");
    assert_eq!(tiles.len(), 70 * 256);
    for (k, w) in want.iter().enumerate() {
        assert_eq!(&tile(&tiles, k, 5, 5), w, "tile {k}");
    }
}

#[test]
fn a_nested_save_is_what_the_outer_restore_puts_back() {
    // D3DDrv keeps one saved block: the outer PopHit restores what the inner PushHit saved.
    let Some(mut r) = renderer() else { return };
    r.clear(1, 0xFF10_2030, 1.0, 0);
    let b = Rect { x: 40, y: 40, w: 5, h: 5 };
    r.hit_save(b);
    r.write_back_buffer(22, b, 20, &block(5, 5, 0x0000_FE0D));
    r.hit_save(b);
    r.write_back_buffer(22, b, 20, &block(5, 5, 0x00FF_0000));
    r.hit_restore(b);
    r.hit_restore(b);
    let px = r.read_back_rect(b).unwrap().rgba;
    assert!(px.chunks(4).all(|p| p[..3] == [0x00, 0xFE, 0x0D]), "the marker the inner save kept");
}
