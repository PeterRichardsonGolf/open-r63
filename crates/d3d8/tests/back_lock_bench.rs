//! Cost of one whole-buffer back buffer lock and unlock at 1920x1080 X8R8G8B8, the cycle
//! `DisplayVideo` runs on every paint while a movie plays (a 100x100 frame written in between).
//! Indicative only (perf claims come from a slower machine):
//!
//!     cargo test --release -p d3d8 --test back_lock_bench -- --ignored --nocapture

mod common;

use common::{DEV, call, device, env};
use std::time::{Duration, Instant};
use win_api::testing::scratch;

const SURF: &str = "com:IDirect3DSurface8";

fn cycle_ns(redraw: bool) -> (u128, u128) {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let pp: Vec<u8> = [1920u32, 1080, 22, 1, 0, 1, 0, 1, 1, 75, 0, 0, 0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let pp = scratch(&mut e.m, &pp);
    assert_eq!(call(&mut e.m, DEV, "Reset", &[dev, pp]), 0);
    let p = scratch(&mut e.m, &[0u8; 4]);
    assert_eq!(call(&mut e.m, DEV, "GetBackBuffer", &[dev, 0, 0, p]), 0);
    let bb = e.m.mem().read_u32(p).unwrap();
    let lr = scratch(&mut e.m, &[0u8; 8]);
    let mut times = Vec::new();
    for i in 0..60u32 {
        if redraw {
            call(&mut e.m, DEV, "Clear", &[dev, 0, 0, 1, 0, 0, 0]);
        }
        let t = Instant::now();
        assert_eq!(call(&mut e.m, SURF, "LockRect", &[bb, lr, 0, 0]), 0);
        let mut spent = t.elapsed();
        let (pitch, bits) = (
            e.m.mem().read_u32(lr).unwrap(),
            e.m.mem().read_u32(lr + 4).unwrap(),
        );
        let px = [i as u8, 0x40, 0x80, 0];
        let row: Vec<u8> = px.iter().copied().cycle().take(400).collect();
        for r in 0..100 {
            e.m.mem_mut()
                .write_bytes(bits + (44 + r) * pitch + 270 * 4, &row)
                .unwrap();
        }
        let t = Instant::now();
        assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
        spent += t.elapsed();
        if i >= 10 {
            times.push(spent);
        }
    }
    times.sort();
    let mean = times.iter().sum::<Duration>() / times.len() as u32;
    (times[times.len() / 2].as_nanos(), mean.as_nanos())
}

#[test]
#[ignore = "microbench: run with --release --ignored --nocapture"]
fn back_buffer_lock_unlock_1080p() {
    for redraw in [true, false] {
        let (median, mean) = cycle_ns(redraw);
        println!(
            "back lock+unlock 1920x1080 X8R8G8B8 redraw={redraw}: median {median} ns, mean {mean} ns"
        );
    }
}
