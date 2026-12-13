//! Surfaces: back buffer, depth stencil, render targets, image surfaces, texture levels.

mod common;

use common::{DEV, TEX, call, device, env};
use win_api::testing::scratch;

const SURF: &str = "com:IDirect3DSurface8";

fn out(m: &mut x86_jit::Machine) -> u32 {
    scratch(m, &[0u8; 4])
}

fn desc(m: &mut x86_jit::Machine, surf: u32) -> (u32, u32, u32) {
    let d = scratch(m, &[0u8; 32]);
    assert_eq!(call(m, SURF, "GetDesc", &[surf, d]), 0);
    let r = |o| m.mem().read_u32(d + o).unwrap();
    (r(0), r(24), r(28)) // Format, Width, Height
}

#[test]
fn device_surfaces_describe_the_back_buffer() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let p = out(&mut e.m);
    assert_eq!(call(&mut e.m, DEV, "GetRenderTarget", &[dev, p]), 0);
    let rt = e.m.mem().read_u32(p).unwrap();
    assert_eq!(desc(&mut e.m, rt), (22, 640, 480));
    assert_eq!(call(&mut e.m, DEV, "GetBackBuffer", &[dev, 0, 0, p]), 0);
    let bb = e.m.mem().read_u32(p).unwrap();
    assert_eq!(desc(&mut e.m, bb), (22, 640, 480));
    assert_eq!(call(&mut e.m, DEV, "GetDepthStencilSurface", &[dev, p]), 0);
    let ds = e.m.mem().read_u32(p).unwrap();
    assert_eq!(desc(&mut e.m, ds), (75, 640, 480), "auto depth D24S8");
    assert_eq!(call(&mut e.m, SURF, "Release", &[rt]), 0);
}

#[test]
fn offscreen_targets_swallow_draws() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let p = out(&mut e.m);
    assert_eq!(
        call(
            &mut e.m,
            DEV,
            "CreateRenderTarget",
            &[dev, 256, 256, 22, 0, 0, p]
        ),
        0
    );
    let rt = e.m.mem().read_u32(p).unwrap();
    assert_eq!(desc(&mut e.m, rt), (22, 256, 256));
    call(&mut e.m, DEV, "GetRenderTarget", &[dev, p]);
    let back = e.m.mem().read_u32(p).unwrap();
    assert_eq!(call(&mut e.m, DEV, "SetRenderTarget", &[dev, rt, 0]), 0);
    // A 1-triangle XYZRHW draw while the offscreen target is bound.
    let tri = scratch(&mut e.m, &[0u8; 3 * 16]);
    call(&mut e.m, DEV, "SetVertexShader", &[dev, 0x004]);
    assert_eq!(
        call(&mut e.m, DEV, "DrawPrimitiveUP", &[dev, 4, 1, tri, 16]),
        0
    );
    assert_eq!(e.log.borrow().draws.len(), 0, "offscreen draw not rendered");
    assert_eq!(call(&mut e.m, DEV, "SetRenderTarget", &[dev, back, 0]), 0);
    call(&mut e.m, DEV, "DrawPrimitiveUP", &[dev, 4, 1, tri, 16]);
    assert_eq!(e.log.borrow().draws.len(), 1);
    assert_eq!(d3d8::counters(&e.m).1, 2, "both draws counted");
}

#[test]
fn texture_levels_and_image_surfaces_copy_into_textures() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let p = out(&mut e.m);
    // 4x4 A8R8G8B8 texture, 1 level, and a 4x4 image surface filled with 0x11.
    assert_eq!(
        call(&mut e.m, DEV, "CreateTexture", &[dev, 4, 4, 1, 0, 21, 1, p]),
        0
    );
    let tex = e.m.mem().read_u32(p).unwrap();
    assert_eq!(call(&mut e.m, TEX, "GetSurfaceLevel", &[tex, 0, p]), 0);
    let level = e.m.mem().read_u32(p).unwrap();
    assert_eq!(desc(&mut e.m, level), (21, 4, 4));
    assert_eq!(
        call(&mut e.m, DEV, "CreateImageSurface", &[dev, 4, 4, 21, p]),
        0
    );
    let img = e.m.mem().read_u32(p).unwrap();
    let lr = scratch(&mut e.m, &[0u8; 8]);
    assert_eq!(call(&mut e.m, SURF, "LockRect", &[img, lr, 0, 0]), 0);
    let (pitch, bits) = (
        e.m.mem().read_u32(lr).unwrap(),
        e.m.mem().read_u32(lr + 4).unwrap(),
    );
    assert_eq!(pitch, 16);
    e.m.mem_mut().write_bytes(bits, &[0x11; 64]).unwrap();
    assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[img]), 0);
    let before = e.log.borrow().uploads.len();
    assert_eq!(
        call(&mut e.m, DEV, "CopyRects", &[dev, img, 0, 0, level, 0]),
        0
    );
    let log = e.log.borrow();
    assert_eq!(
        log.uploads.len(),
        before + 1,
        "copy into a texture level uploads it"
    );
    let u = log.uploads.back().unwrap();
    assert_eq!((u.level, u.rect.w, u.rect.h), (0, 4, 4));
    assert!(u.bytes.iter().all(|&b| b == 0x11));
}

#[test]
fn draws_into_a_render_target_texture_reach_the_renderer_with_that_target() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let p = out(&mut e.m);
    // CreateTexture(512, 512, 1 level, D3DUSAGE_RENDERTARGET, A8R8G8B8, DEFAULT pool).
    assert_eq!(
        call(&mut e.m, DEV, "CreateTexture", &[dev, 512, 512, 1, 1, 21, 0, p]),
        0
    );
    let tex = e.m.mem().read_u32(p).unwrap();
    assert_eq!(call(&mut e.m, TEX, "GetSurfaceLevel", &[tex, 0, p]), 0);
    let level = e.m.mem().read_u32(p).unwrap();
    call(&mut e.m, DEV, "GetRenderTarget", &[dev, p]);
    let back = e.m.mem().read_u32(p).unwrap();
    assert_eq!(call(&mut e.m, DEV, "SetRenderTarget", &[dev, level, 0]), 0);
    assert_eq!(call(&mut e.m, DEV, "Clear", &[dev, 0, 0, 1, 0xFFFF_0000, 0, 0]), 0);
    let quad: Vec<u8> = (0..4)
        .flat_map(|i| {
            let (x, y) = ((i & 1) as f32 * 512.0, (i >> 1) as f32 * 512.0);
            [x, y, 0.5, 1.0]
                .iter()
                .flat_map(|f| f.to_le_bytes())
                .chain(0xFFFF_FFFFu32.to_le_bytes())
                .collect::<Vec<u8>>()
        })
        .collect();
    let q = scratch(&mut e.m, &quad);
    call(&mut e.m, DEV, "SetVertexShader", &[dev, 0x004 | 0x040]); // XYZRHW | DIFFUSE
    assert_eq!(call(&mut e.m, DEV, "DrawPrimitiveUP", &[dev, 5, 2, q, 20]), 0);
    assert_eq!(call(&mut e.m, DEV, "SetRenderTarget", &[dev, back, 0]), 0);
    let log = e.log.borrow();
    let tex_id = log.textures.last().unwrap().0;
    assert_eq!(
        log.targets,
        vec![Some((tex_id, 0)), None],
        "the texture became the target, then the back buffer"
    );
    assert_eq!(log.draws.len(), 1, "the offscreen draw was not dropped");
    assert_eq!(log.clears.len(), 1, "the clear went to the target");
}

#[test]
fn unlocking_the_back_buffer_writes_the_locked_rect_to_the_renderer() {
    // Bink video: the game locks the back buffer, copies a frame in and unlocks it.
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let p = out(&mut e.m);
    assert_eq!(call(&mut e.m, DEV, "GetBackBuffer", &[dev, 0, 0, p]), 0);
    let bb = e.m.mem().read_u32(p).unwrap();
    // Lock a 4x2 rectangle at (8, 4).
    let rect = scratch(&mut e.m, &[8, 0, 0, 0, 4, 0, 0, 0, 12, 0, 0, 0, 6, 0, 0, 0]);
    let lr = scratch(&mut e.m, &[0u8; 8]);
    assert_eq!(call(&mut e.m, SURF, "LockRect", &[bb, lr, rect, 0]), 0);
    let (pitch, bits) = (
        e.m.mem().read_u32(lr).unwrap(),
        e.m.mem().read_u32(lr + 4).unwrap(),
    );
    assert_eq!(pitch, 640 * 4);
    for row in 0..2 {
        e.m.mem_mut()
            .write_bytes(bits + row * pitch, &[0x22 + row as u8; 16])
            .unwrap();
    }
    assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
    let log = e.log.borrow();
    let w = log.back_writes.back().expect("a back buffer write on unlock");
    assert_eq!((w.rect.x, w.rect.y, w.rect.w, w.rect.h), (8, 4, 4, 2));
    assert_eq!(w.pitch, 16);
    assert_eq!(w.format, 22);
    assert_eq!(&w.bytes[..16], &[0x22; 16]);
    assert_eq!(&w.bytes[16..], &[0x23; 16]);
    drop(log);
    assert_eq!(d3d8::back_writes(&e.m), 1, "counted as a video frame");
}

fn back_buffer(e: &mut common::Env) -> u32 {
    let (_, dev) = device(&mut e.m);
    let p = out(&mut e.m);
    assert_eq!(call(&mut e.m, DEV, "GetBackBuffer", &[dev, 0, 0, p]), 0);
    e.m.mem().read_u32(p).unwrap()
}

/// Locks the whole surface (NULL rect) with `flags`: (pitch, bits).
fn lock_all(e: &mut common::Env, surf: u32, flags: u32) -> (u32, u32) {
    let lr = scratch(&mut e.m, &[0u8; 8]);
    assert_eq!(call(&mut e.m, SURF, "LockRect", &[surf, lr, 0, flags]), 0);
    (
        e.m.mem().read_u32(lr).unwrap(),
        e.m.mem().read_u32(lr + 4).unwrap(),
    )
}

#[test]
fn a_read_only_back_buffer_lock_writes_nothing() {
    // ReadPixels locks READONLY (0x10) with a NULL rect; the guest copy is stale, so painting
    // it back would wipe the frame.
    let mut e = env(None);
    let bb = back_buffer(&mut e);
    let (_, bits) = lock_all(&mut e, bb, 0x10);
    e.m.mem_mut().write_bytes(bits, &[0x55; 64]).unwrap();
    assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
    assert!(e.log.borrow().back_writes.is_empty());
}

#[test]
fn an_untouched_back_buffer_lock_writes_nothing() {
    let mut e = env(None);
    let bb = back_buffer(&mut e);
    lock_all(&mut e, bb, 0);
    assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
    assert!(e.log.borrow().back_writes.is_empty());
}

#[test]
fn a_whole_surface_lock_hands_over_only_the_rect_that_changed() {
    // DisplayVideo locks everything and Bink writes only the video's rectangle.
    let mut e = env(None);
    let bb = back_buffer(&mut e);
    let (pitch, bits) = lock_all(&mut e, bb, 0);
    // A 5x3 block at (100, 50).
    for row in 0..3 {
        e.m.mem_mut()
            .write_bytes(bits + (50 + row) * pitch + 100 * 4, &[0x7A; 20])
            .unwrap();
    }
    assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
    let log = e.log.borrow();
    assert_eq!(log.back_writes.len(), 1);
    let w = &log.back_writes[0];
    assert_eq!((w.rect.x, w.rect.y, w.rect.w, w.rect.h), (100, 50, 5, 3));
    assert_eq!(w.pitch, 20);
    assert_eq!(w.bytes, vec![0x7A; 60]);
}

#[test]
fn reset_to_a_larger_size_reallocates_the_back_surface() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let pp: Vec<u8> = [800u32, 600, 22, 1, 0, 1, 0, 1, 1, 75, 0, 0, 0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let pp = scratch(&mut e.m, &pp);
    assert_eq!(call(&mut e.m, DEV, "Reset", &[dev, pp]), 0);
    let p = out(&mut e.m);
    assert_eq!(call(&mut e.m, DEV, "GetBackBuffer", &[dev, 0, 0, p]), 0);
    let bb = e.m.mem().read_u32(p).unwrap();
    assert_eq!(desc(&mut e.m, bb), (22, 800, 600));
    let (pitch, bits) = lock_all(&mut e, bb, 0);
    assert_eq!(pitch, 800 * 4);
    // The last pixel is inside the allocation.
    e.m.mem_mut()
        .write_bytes(bits + 599 * pitch + 799 * 4, &[1, 2, 3, 4])
        .unwrap();
    assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
    let log = e.log.borrow();
    let w = log.back_writes.back().unwrap();
    assert_eq!((w.rect.x, w.rect.y, w.rect.w, w.rect.h), (799, 599, 1, 1));
}

/// Writes the 6x4 block at (100, 50) with `fill(row, col)` through a whole-surface lock.
fn write_video_block(e: &mut common::Env, bb: u32, fill: impl Fn(u32, u32) -> [u8; 4]) {
    let (pitch, bits) = lock_all(e, bb, 0);
    for row in 0..4 {
        for col in 0..6 {
            e.m.mem_mut()
                .write_bytes(bits + (50 + row) * pitch + (100 + col) * 4, &fill(row, col))
                .unwrap();
        }
    }
    assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
}

#[test]
fn an_unchanged_video_frame_is_rewritten_after_the_game_drew_over_it() {
    // The loading screen and menus draw between movie frames. The guest's copy of the back
    // buffer still holds the movie, so a frame whose pixels equal the last one looks "unchanged"
    // there, but the GPU copy was drawn over: the frame must still reach the renderer.
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let p = out(&mut e.m);
    assert_eq!(call(&mut e.m, DEV, "GetBackBuffer", &[dev, 0, 0, p]), 0);
    let bb = e.m.mem().read_u32(p).unwrap();
    let frame = |r: u32, c: u32| [0x10 + r as u8, 0x20 + c as u8, 0x30, 0xFF];
    write_video_block(&mut e, bb, frame);
    assert_eq!(e.log.borrow().back_writes.len(), 1);
    // The game clears the back buffer (a menu redraw), then Bink delivers the same frame.
    assert_eq!(call(&mut e.m, DEV, "Clear", &[dev, 0, 0, 1, 0, 0, 0]), 0);
    write_video_block(&mut e, bb, frame);
    let log = e.log.borrow();
    assert_eq!(log.back_writes.len(), 2, "the repeated frame was dropped");
    let w = &log.back_writes[1];
    assert_eq!((w.rect.x, w.rect.y, w.rect.w, w.rect.h), (100, 50, 6, 4));
    assert_eq!(&w.bytes[..4], &frame(0, 0));
}

#[test]
fn a_partly_changed_video_frame_is_rewritten_whole_after_the_game_drew_over_it() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let p = out(&mut e.m);
    assert_eq!(call(&mut e.m, DEV, "GetBackBuffer", &[dev, 0, 0, p]), 0);
    let bb = e.m.mem().read_u32(p).unwrap();
    write_video_block(&mut e, bb, |_, _| [9, 9, 9, 255]);
    assert_eq!(call(&mut e.m, DEV, "Clear", &[dev, 0, 0, 1, 0, 0, 0]), 0);
    // Only the last pixel differs, but the rest of the block was wiped on the GPU too.
    write_video_block(&mut e, bb, |r, c| if (r, c) == (3, 5) { [1, 2, 3, 255] } else { [9, 9, 9, 255] });
    let log = e.log.borrow();
    let w = log.back_writes.back().unwrap();
    assert_eq!((w.rect.x, w.rect.y, w.rect.w, w.rect.h), (100, 50, 6, 4));
}

#[test]
fn without_drawing_in_between_only_the_changed_pixels_are_written() {
    let mut e = env(None);
    let bb = back_buffer(&mut e);
    write_video_block(&mut e, bb, |_, _| [9, 9, 9, 255]);
    write_video_block(&mut e, bb, |r, c| if (r, c) == (3, 5) { [1, 2, 3, 255] } else { [9, 9, 9, 255] });
    let log = e.log.borrow();
    let w = log.back_writes.back().unwrap();
    assert_eq!((w.rect.x, w.rect.y, w.rect.w, w.rect.h), (105, 53, 1, 1));
}

/// The loading screen's emblem: a 6x4 movie at (100, 50) whose border never changes (the
/// wreath) and whose centre does (the turning globe). Frame `n`'s centre is `n`.
fn emblem(n: u8) -> impl Fn(u32, u32) -> [u8; 4] {
    move |r, c| {
        if (1..3).contains(&r) && (1..5).contains(&c) {
            [n, n, n, 255]
        } else {
            [200, 200, 200, 255]
        }
    }
}

#[test]
fn a_movie_frame_with_an_unchanged_border_is_rewritten_whole_after_the_game_drew_over_it() {
    // During a level load the game paints the loading screen (clear, background, movie frame)
    // only between loading steps, often a second or more apart. Each paint must still show the
    // whole movie frame, the parts that did not change since the last one included.
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let p = out(&mut e.m);
    assert_eq!(call(&mut e.m, DEV, "GetBackBuffer", &[dev, 0, 0, p]), 0);
    let bb = e.m.mem().read_u32(p).unwrap();
    write_video_block(&mut e, bb, emblem(1));
    assert_eq!(call(&mut e.m, DEV, "Clear", &[dev, 0, 0, 1, 0, 0, 0]), 0);
    write_video_block(&mut e, bb, emblem(2));
    let log = e.log.borrow();
    let w = log.back_writes.back().unwrap();
    assert_eq!(
        (w.rect.x, w.rect.y, w.rect.w, w.rect.h),
        (100, 50, 6, 4),
        "only the changed centre was rewritten: the emblem's border was lost"
    );
    assert_eq!(&w.bytes[..4], &[200, 200, 200, 255]);
}

#[test]
fn a_movie_frame_after_many_partial_frames_is_rewritten_whole_after_the_game_drew_over_it() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let p = out(&mut e.m);
    assert_eq!(call(&mut e.m, DEV, "GetBackBuffer", &[dev, 0, 0, p]), 0);
    let bb = e.m.mem().read_u32(p).unwrap();
    for n in 1..=12 {
        write_video_block(&mut e, bb, emblem(n));
    }
    assert_eq!(call(&mut e.m, DEV, "Clear", &[dev, 0, 0, 1, 0, 0, 0]), 0);
    write_video_block(&mut e, bb, emblem(13));
    let log = e.log.borrow();
    let w = log.back_writes.back().unwrap();
    assert_eq!((w.rect.x, w.rect.y, w.rect.w, w.rect.h), (100, 50, 6, 4));
}

#[test]
fn a_back_buffer_lock_keeps_the_pixels_the_game_did_not_write() {
    // The guest's copy keeps the last movie frame outside what a lock writes (a game
    // reading the buffer back sees what it wrote last).
    let mut e = env(None);
    let bb = back_buffer(&mut e);
    write_video_block(&mut e, bb, emblem(1));
    let (pitch, bits) = lock_all(&mut e, bb, 0);
    e.m.mem_mut().write_bytes(bits, &[1, 2, 3, 255]).unwrap();
    assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
    let px = |e: &common::Env, x: u32, y: u32| {
        let mut b = [0u8; 4];
        e.m.mem()
            .read_bytes(bits + y * pitch + x * 4, &mut b)
            .unwrap();
        b
    };
    assert_eq!(px(&e, 0, 0), [1, 2, 3, 255]);
    assert_eq!(px(&e, 100, 50), [200, 200, 200, 255]);
    assert_eq!(px(&e, 102, 51), [1, 1, 1, 255]);
    assert_eq!(px(&e, 300, 300), [0, 0, 0, 0]);
    let log = e.log.borrow();
    let w = log.back_writes.back().unwrap();
    assert_eq!((w.rect.x, w.rect.y, w.rect.w, w.rect.h), (0, 0, 1, 1));
}

#[test]
fn a_second_lock_of_a_locked_back_buffer_fails() {
    // As in D3D8. It would also take the first lock's marker pixels for the game's copy.
    let mut e = env(None);
    let bb = back_buffer(&mut e);
    lock_all(&mut e, bb, 0);
    let lr = scratch(&mut e.m, &[0u8; 8]);
    assert_eq!(
        call(&mut e.m, SURF, "LockRect", &[bb, lr, 0, 0]),
        0x8876_086C,
        "D3DERR_INVALIDCALL"
    );
    assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
    lock_all(&mut e, bb, 0);
    assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
}

#[test]
fn a_read_only_back_buffer_lock_shows_the_guest_pixels_unmarked() {
    let mut e = env(None);
    let bb = back_buffer(&mut e);
    write_video_block(&mut e, bb, emblem(1));
    let (pitch, bits) = lock_all(&mut e, bb, 0x10);
    let px = |e: &common::Env, x: u32, y: u32| {
        let mut b = [0u8; 4];
        e.m.mem()
            .read_bytes(bits + y * pitch + x * 4, &mut b)
            .unwrap();
        b
    };
    assert_eq!(px(&e, 100, 50), [200, 200, 200, 255]);
    assert_eq!(px(&e, 0, 0), [0, 0, 0, 0]);
    assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
}

#[test]
fn a_partial_back_buffer_lock_sends_exactly_what_was_written() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let p = out(&mut e.m);
    assert_eq!(call(&mut e.m, DEV, "GetBackBuffer", &[dev, 0, 0, p]), 0);
    let bb = e.m.mem().read_u32(p).unwrap();
    assert_eq!(call(&mut e.m, DEV, "Clear", &[dev, 0, 0, 1, 0, 0, 0]), 0);
    // Lock (8, 4)-(20, 10) and write a 3x2 block of zeros (the guest copy's own value) at
    // (10, 5): unchanged values, but written, so after the clear they must be sent.
    let rect = scratch(
        &mut e.m,
        &[8, 0, 0, 0, 4, 0, 0, 0, 20, 0, 0, 0, 10, 0, 0, 0],
    );
    let lr = scratch(&mut e.m, &[0u8; 8]);
    assert_eq!(call(&mut e.m, SURF, "LockRect", &[bb, lr, rect, 0]), 0);
    let (pitch, bits) = (
        e.m.mem().read_u32(lr).unwrap(),
        e.m.mem().read_u32(lr + 4).unwrap(),
    );
    for row in 1..3 {
        e.m.mem_mut()
            .write_bytes(bits + row * pitch + 2 * 4, &[0u8; 12])
            .unwrap();
    }
    assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
    let log = e.log.borrow();
    let w = log.back_writes.back().expect("the written block is sent");
    assert_eq!((w.rect.x, w.rect.y, w.rect.w, w.rect.h), (10, 5, 3, 2));
    assert_eq!(w.bytes, vec![0u8; 24]);
    drop(log);
    // The rest of the locked rect is back as it was (zero), not the marker.
    let mut b = [0u8; 4];
    e.m.mem().read_bytes(bits, &mut b).unwrap();
    assert_eq!(b, [0, 0, 0, 0]);
}

#[test]
fn a_16_bit_device_after_a_32_bit_one_leaves_no_marker_pixels() {
    // The marker row is kept between locks; a 16-bit back buffer must not be filled with the
    // 32-bit device's row (its second half-pixel would then read as written).
    let mut e = env(None);
    let bb = back_buffer(&mut e);
    lock_all(&mut e, bb, 0);
    assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
    // A second device with an R5G6B5 (23) back buffer.
    let d3d = call(&mut e.m, "d3d8.dll", "Direct3DCreate8", &[220]);
    let pp: Vec<u8> = [640u32, 480, 23, 1, 0, 1, 0, 1, 1, 75, 0, 0, 0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let pp = scratch(&mut e.m, &pp);
    let p = out(&mut e.m);
    assert_eq!(
        call(&mut e.m, common::D3D, "CreateDevice", &[d3d, 0, 1, 0, 0x40, pp, p]),
        0
    );
    let dev = e.m.mem().read_u32(p).unwrap();
    assert_eq!(call(&mut e.m, DEV, "GetBackBuffer", &[dev, 0, 0, p]), 0);
    let bb = e.m.mem().read_u32(p).unwrap();
    assert_eq!(desc(&mut e.m, bb).0, 23);
    assert_eq!(call(&mut e.m, DEV, "Clear", &[dev, 0, 0, 1, 0, 0, 0]), 0);
    let (pitch, bits) = lock_all(&mut e, bb, 0);
    assert_eq!(pitch, 640 * 2);
    // Three pixels of row 5 at x = 10.
    e.m.mem_mut()
        .write_bytes(bits + 5 * pitch + 10 * 2, &[0x11; 6])
        .unwrap();
    assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
    let mut all = vec![0u8; (pitch * 480) as usize];
    e.m.mem().read_bytes(bits, &mut all).unwrap();
    let marked = all
        .as_chunks::<2>()
        .0
        .iter()
        .filter(|p| **p == [0xC3, 0xA5] || **p == [0x3C, 0x5A])
        .count();
    assert_eq!(marked, 0, "marker pixels left in the guest's back buffer");
    let log = e.log.borrow();
    let w = log.back_writes.back().unwrap();
    assert_eq!((w.rect.x, w.rect.y, w.rect.w, w.rect.h), (10, 5, 3, 1));
    assert_eq!(w.bytes, vec![0x11; 6]);
}

#[test]
fn video_calls_count_each_full_back_buffer_video_lock() {
    // DisplayVideo locks the whole back buffer for writing, once per video frame. Read-only
    // whole locks (ReadPixels) and rectangle locks are not video.
    let mut e = env(None);
    let bb = back_buffer(&mut e);
    assert_eq!(d3d8::video_calls(&e.m), 0);
    for _ in 0..2 {
        lock_all(&mut e, bb, 0);
        assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
    }
    assert_eq!(d3d8::video_calls(&e.m), 2);
    lock_all(&mut e, bb, 0x10);
    assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
    let rect = scratch(&mut e.m, &[8, 0, 0, 0, 4, 0, 0, 0, 12, 0, 0, 0, 6, 0, 0, 0]);
    let lr = scratch(&mut e.m, &[0u8; 8]);
    assert_eq!(call(&mut e.m, SURF, "LockRect", &[bb, lr, rect, 0]), 0);
    assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
    assert_eq!(d3d8::video_calls(&e.m), 2, "read-only and rect locks are not counted");
}

#[test]
fn a_hinted_whole_back_buffer_lock_is_not_a_video_call() {
    // D3DDrv's hit testing locks the whole surface for writing around a tiny box; the host's
    // hint names that box. Only the unhinted whole lock is DisplayVideo's.
    let mut e = env(None);
    let bb = back_buffer(&mut e);
    d3d8::set_back_lock_hint(
        &mut e.m,
        Some(Box::new(|_| {
            Some(d3d8::renderer::Rect { x: 4, y: 4, w: 2, h: 2 })
        })),
    );
    lock_all(&mut e, bb, 0);
    assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
    assert_eq!(d3d8::video_calls(&e.m), 0, "a hinted lock is hit testing");
    d3d8::set_back_lock_hint(&mut e.m, None);
    lock_all(&mut e, bb, 0);
    assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
    assert_eq!(d3d8::video_calls(&e.m), 1);
}

/// Fix pass 4: the renderer's combined-material path (a projector clipped onto a static mesh, the door's hole decal)
/// asks for a 1x1 texture of D3DFMT_UNKNOWN (0); refusing it stopped the game. It is made A8R8G8B8.
#[test]
fn an_unknown_format_texture_is_made_a8r8g8b8() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let p = out(&mut e.m);
    assert_eq!(call(&mut e.m, DEV, "CreateTexture", &[dev, 1, 1, 1, 0, 0, 1, p]), 0);
    let tex = e.m.mem().read_u32(p).unwrap();
    assert_eq!(call(&mut e.m, TEX, "GetSurfaceLevel", &[tex, 0, p]), 0);
    let level = e.m.mem().read_u32(p).unwrap();
    assert_eq!(desc(&mut e.m, level), (21, 1, 1));
}
