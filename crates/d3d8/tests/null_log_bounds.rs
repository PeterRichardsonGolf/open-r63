//! The null renderer's logs are bounded queues; evicting the oldest entry must be O(1)
//! (a `VecDeque`, not `Vec::remove(0)`), keeping the newest entries in order.

use d3d8::{NullRenderer, Rect, Renderer};

fn rect() -> Rect {
    Rect { x: 0, y: 0, w: 1, h: 1 }
}

#[test]
fn uploads_keep_the_newest_1024_in_order() {
    let (mut r, log) = NullRenderer::new();
    for id in 0..3000u32 {
        r.upload(id, 0, rect(), 4, &[0; 4]);
    }
    let log = log.borrow();
    assert_eq!(log.uploads.len(), 1024);
    assert_eq!(log.uploads.front().unwrap().id, 3000 - 1024);
    assert_eq!(log.uploads.back().unwrap().id, 2999);
}

#[test]
fn back_writes_keep_the_newest_64_in_order() {
    let (mut r, log) = NullRenderer::new();
    for f in 0..200u32 {
        r.write_back_buffer(f, rect(), 4, &[0; 4]);
    }
    let log = log.borrow();
    assert_eq!(log.back_writes.len(), 64);
    assert_eq!(log.back_writes.front().unwrap().format, 200 - 64);
    assert_eq!(log.back_writes.back().unwrap().format, 199);
}
