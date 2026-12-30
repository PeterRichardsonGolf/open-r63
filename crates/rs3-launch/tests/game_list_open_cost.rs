//! What the command list costs in the frame it opens in: it is drawn at once, without a self-test of every label it could
//! ever show, and the frames after it measure nothing again. Real time, so the bar is far above what the drawing takes. Game- and GPU-gated; with the pack where
//! `RS3_OVERHAUL_DATA` has it.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Instant;

use rs3_launch::FrameProbe;

// F6 and F7 are the pack's own (its recoil panel).
const BINDS: &[(&str, &str)] =
    &[("NumPad1", "CmdZoneSafe_EX"), ("NumPad2", "CmdTestNoTerro_EX"), ("NumPad5", "SmartTeamRose"), ("NumPad4", "CmdFaceDoor_EX")];
/// The frames the list is opened in: at nothing in particular, at a door, and there once more.
const OPENS: [u64; 3] = [1700, 1800, 1900];

#[test]
fn the_list_opens_without_a_freeze() {
    if let Some(why) = common::skip_reason(true) {
        return common::skipped("game_list_open_cost", &why);
    }
    let pack = common::overhaul_layers();
    let later = if pack.is_some() { 1500 } else { 0 };
    let mut script = String::from("10 map Bank plan Banking House/Mission/BNK_MISSION.pln\n1490 key 0x61 down\n1493 key 0x61 up\n1496 key 0x62 down\n1499 key 0x62 up\n1760 key 0x64 down\n1763 key 0x64 up\n");
    for f in OPENS {
        script += &format!("{f} key 0x65 down\n{} key 0x65 up\n{} key 0x1b down\n{} key 0x1b up\n", f + 3, f + 30, f + 33);
    }
    script += "1825 shot open\n1960 quit\n";
    let times = Arc::new(Mutex::new(Vec::<(u64, Instant)>::new()));
    let probe = {
        let times = times.clone();
        FrameProbe::new(move |frame, _| {
            if frame >= 1600 + later {
                times.lock().unwrap().push((frame - later, Instant::now()));
            }
        })
    };
    let script = common::shifted(&script, later as u32);
    let size = (1920, 1080);
    let r = match pack {
        Some((layers, start_mod)) => common::run_mod_probe_at("list-open-cost", &script, true, size, BINDS, layers, &start_mod, probe),
        None => common::run_probe("list-open-cost", &script, true, size, BINDS, Some(size), probe),
    };
    let times = times.lock().unwrap();
    let ms: Vec<(u64, f64)> = times.windows(2).map(|w| (w[1].0, (w[1].1 - w[0].1).as_secs_f64() * 1e3)).collect();
    let of = |a: u64, b: u64| ms.iter().filter(|t| (a..b).contains(&t.0)).map(|t| t.1).collect::<Vec<_>>();
    let mid = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let (mut worst, mut each) = (0.0f64, 0.0f64);
    for f in OPENS {
        let (before, first, open) = (mid(of(f - 25, f)), of(f, f + 6), mid(of(f + 8, f + 24)));
        eprintln!("[list-open-cost] {f}: frame {before:.1} ms before, the first frames {first:.1?}, {open:.1} ms while it is open");
        each = each.max(open - before);
        worst = worst.max(first.into_iter().fold(0.0, f64::max) - open.max(before));
    }
    for l in r.lines("[Cmd] cascade drawn ") {
        eprintln!("[list-open-cost] {l}");
    }
    assert_eq!(r.lines("[Cmd] list open ").len(), OPENS.len(), "{}", r.lines("[Cmd]").join("\n"));
    assert_eq!(r.lines("[Cmd] cascade drawn ").len(), OPENS.len());
    for l in ["[Cmd] cascade fit ", "[Cmd] caption fit ", "[Cmd] text fit "] {
        assert!(r.lines(l).is_empty(), "the self-test runs while he plays: {}", r.lines(l)[0]);
    }
    assert!(worst < 25.0, "an open took {worst:.1} ms more than the frames around it");
    assert!(each < 10.0, "each frame takes {each:.1} ms more while the list is up");
}
