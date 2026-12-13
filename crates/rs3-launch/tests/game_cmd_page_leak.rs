//! The command list must not pile up objects while it is used. `SmartTargetCmdPage` objects were made
//! on every draw of the open list (the layout measure) and on every open, and nothing frees an object
//! made with `new(None)` until the next level change (the engine collects garbage only then), so a
//! mission with the list used or left open grew by tens of thousands of objects.
//!
//! Banking House at 1920x1080 on the GPU (the layout is measured at draw): 12 open/close cycles, then
//! the list held open for 900 frames. The frame probe counts live `SmartTargetCmdPage` objects before,
//! after the cycles and after the hold. Game- and GPU-gated.

mod common;

use std::sync::{Arc, Mutex};

use rs3_launch::FrameProbe;
use rs3_launch::devenv::guest_reflect::Reflect;

const BINDS: &[(&str, &str)] = &[("F7", "SmartTeamRose")];

#[test]
fn the_command_list_does_not_pile_up_page_objects() {
    if let Some(why) = common::skip_reason(true) {
        common::skipped("game_cmd_page_leak", &why);
        return;
    }
    common::fixed_fps(30);
    let script = include_str!("scripts/cmd_page_leak.txt");
    let counts: Arc<Mutex<Vec<(u64, usize)>>> = Arc::new(Mutex::new(Vec::new()));
    let seen = counts.clone();
    // 1650: before any open; 2670: after the 12 cycles; 3590: after the hold (the list closes at 3600).
    let probe = FrameProbe::new(move |frame, m| {
        if [1650, 2670, 3590].contains(&frame)
            && let Ok(r) = Reflect::probe(m)
        {
            seen.lock().unwrap().push((frame, r.objects_of_class(m, "SmartTargetCmdPage").len()));
        }
    });
    let _ = common::run_probe("cmd-page-leak", script, true, (640, 480), BINDS, Some((1920, 1080)), probe);
    let c = counts.lock().unwrap().clone();
    eprintln!("SmartTargetCmdPage census: {c:?}");
    assert_eq!(c.len(), 3, "the probe did not read all three frames: {c:?}");
    let (before, cycles, held) = (c[0].1, c[1].1, c[2].1);
    assert!(cycles - before.min(cycles) <= 12, "12 opens made {} pages: {c:?}", cycles.saturating_sub(before));
    assert!(held - cycles.min(held) <= 12, "900 frames of an open list made {} pages: {c:?}", held.saturating_sub(cycles));
}
