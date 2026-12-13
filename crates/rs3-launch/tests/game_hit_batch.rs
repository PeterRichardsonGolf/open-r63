//! Hit-test batching in the game: the same three planning clicks with batching on and off
//! (`RS3_HIT_BATCH=0`) give each click's hit-test pass the same hit data, and the batched passes
//! read back once instead of once per proxy. Each click's pass time and read-backs are printed
//! for both, in the same run. The vanilla game's Banking House mission (Embassy, where the
//! baseline was measured, is a Community Edition map). Game- and GPU-gated.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rs3_launch::hitbatch::Pass;
use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, mapstart, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn skip() -> bool {
    std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1")
        || std::env::var_os("RS3_SKIP_GPU_TESTS").is_some()
        || !d3d8::gpu_available()
}

/// Banking House on its planning screen, no Go.
const SCRIPT: &str = "\
10 map Bank stay plan Banking House/Mission/BNK_MISSION.pln
2390 quit
";

/// Viewport pixels of the three clicks (640x480).
const CLICKS: [(f32, f32); 3] = [(320.0, 240.0), (200.0, 300.0), (450.0, 170.0)];

/// The clicks' passes, with batching on or off.
fn run(batch: bool) -> Vec<Pass> {
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let overlay = root().join(format!(".run/tests/hit-batch-{batch}"));
    let _ = std::fs::remove_dir_all(&overlay);
    let script = Script::parse(SCRIPT).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    if !batch {
        unsafe { std::env::set_var("RS3_HIT_BATCH", "0") };
    }
    let out_passes = Arc::new(Mutex::new(Vec::new()));
    let (o, mut up_at, mut clicked) = (out_passes.clone(), None::<u64>, 0usize);
    cfg.frame_probe = Some(FrameProbe::new(move |f, m| {
        if f % 10 != 0 || clicked == CLICKS.len() {
            return;
        }
        if up_at.is_none() && mapstart::planning_is_up(m) {
            up_at = Some(f);
        }
        let Some(at) = up_at else { return };
        if f == at + 30 {
            let r = mapstart::show_planning_map(m);
            eprintln!("[test] batch {batch} planning map page: {r:?}");
            assert!(r.is_ok(), "{r:?}");
        }
        if f >= at + 90 + 30 * clicked as u64 {
            let (x, y) = CLICKS[clicked];
            let before = rs3_launch::hitbatch::passes(m).map_or(0, |p| p.len());
            let t = std::time::Instant::now();
            let r = mapstart::planning_click(m, x, y);
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            let passes = rs3_launch::hitbatch::passes(m).unwrap_or_default();
            eprintln!("[test] batch {batch} click {clicked} at ({x}, {y}): {r:?}, {ms:.2} ms in LMouseDown");
            assert!(r.is_ok(), "{r:?}");
            assert_eq!(passes.len(), before + 1, "one hit-test pass per click");
            o.lock().unwrap().push(passes.last().unwrap().clone());
            clicked += 1;
        }
    }));
    let out = play(cfg);
    unsafe { std::env::remove_var("RS3_HIT_BATCH") };
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let p = out_passes.lock().unwrap().clone();
    assert_eq!(p.len(), CLICKS.len(), "every click ran (planning screen reached)");
    p
}

#[test]
fn planning_clicks_hit_the_same_with_and_without_batching() {
    if skip() {
        return;
    }
    let stock = run(false);
    let batched = run(true);
    let mean = |p: &[Pass]| p.iter().map(|p| p.ms).sum::<f64>() / p.len() as f64;
    for (i, (s, b)) in stock.iter().zip(&batched).enumerate() {
        eprintln!(
            "[test] click {i}: stock {:.2} ms, {} read-backs, {} PopHits, HitCount {} | batched {:.2} ms, {} read-backs, {} PopHits, HitCount {}",
            s.ms, s.read_backs, s.pops, s.hit_count, b.ms, b.read_backs, b.pops, b.hit_count
        );
    }
    eprintln!("[test] mean per click: stock {:.2} ms, batched {:.2} ms", mean(&stock), mean(&batched));
    assert!(stock.iter().all(|p| !p.batched) && batched.iter().all(|p| p.batched));
    assert!(stock.iter().any(|p| p.hit_count > 0), "some click hit something (else this test proves nothing)");
    for (i, (s, b)) in stock.iter().zip(&batched).enumerate() {
        assert_eq!(s.pops, b.pops, "click {i}: the same proxies");
        assert_eq!((s.hit_count, &s.hit_data), (b.hit_count, &b.hit_data), "click {i}: the same hit data");
        assert_eq!(b.read_backs, 1, "click {i}: one read-back batched");
        assert!(s.read_backs > 1, "click {i}: stock reads back per proxy");
    }
}
