//! Texture locking: pitch, sub-rectangles, and uploads on unlock.

mod common;

use common::{DEV, TEX, call, device, env};
use win_api::testing::scratch;

#[test]
fn lock_rect_subrect_pitch_and_upload() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let out = scratch(&mut e.m, &[0u8; 4]);
    // 64x64 A8R8G8B8, 1 level, managed pool.
    assert_eq!(
        call(
            &mut e.m,
            DEV,
            "CreateTexture",
            &[dev, 64, 64, 1, 0, 21, 1, out]
        ),
        0
    );
    let tex = e.m.mem().read_u32(out).unwrap();
    let locked = scratch(&mut e.m, &[0u8; 8]);
    let rect = scratch(
        &mut e.m,
        &[8, 0, 0, 0, 8, 0, 0, 0, 24, 0, 0, 0, 24, 0, 0, 0],
    );
    assert_eq!(
        call(&mut e.m, TEX, "LockRect", &[tex, 0, locked, rect, 0]),
        0
    );
    let pitch = e.m.mem().read_u32(locked).unwrap();
    let bits = e.m.mem().read_u32(locked + 4).unwrap();
    assert_eq!(pitch, 256);
    // Texel (11, 10): 3 right and 2 down from the locked origin (8, 8).
    e.m.mem_mut()
        .write_u32(bits + 4 * 3 + 256 * 2, 0xFF00_FF00)
        .unwrap();
    assert_eq!(call(&mut e.m, TEX, "UnlockRect", &[tex, 0]), 0);
    let log = e.log.borrow();
    let up = log.uploads.back().expect("an upload on unlock");
    assert_eq!(
        (up.level, up.rect),
        (
            0,
            d3d8::Rect {
                x: 8,
                y: 8,
                w: 16,
                h: 16
            }
        )
    );
    let at = (2 * up.pitch + 4 * 3) as usize;
    assert_eq!(&up.bytes[at..at + 4], &0xFF00_FF00u32.to_le_bytes());
}

#[test]
fn whole_texture_lock_uploads_everything() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let out = scratch(&mut e.m, &[0u8; 4]);
    call(
        &mut e.m,
        DEV,
        "CreateTexture",
        &[dev, 8, 4, 1, 0, 21, 1, out],
    );
    let tex = e.m.mem().read_u32(out).unwrap();
    let locked = scratch(&mut e.m, &[0u8; 8]);
    call(&mut e.m, TEX, "LockRect", &[tex, 0, locked, 0, 0]);
    call(&mut e.m, TEX, "UnlockRect", &[tex, 0]);
    let log = e.log.borrow();
    let up = log.uploads.back().unwrap();
    assert_eq!(
        up.rect,
        d3d8::Rect {
            x: 0,
            y: 0,
            w: 8,
            h: 4
        }
    );
    assert_eq!(up.bytes.len(), 8 * 4 * 4);
}
