//! `live.json`: the running game's state, rewritten about once a second.

use serde_json::{Value, json};

use super::frames::FrameStats;

fn ms(d: std::time::Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// The live telemetry document. `latency_frames` is the audio latency target at the mix rate.
pub fn snapshot(
    frame: u64,
    stats: &FrameStats,
    audio: &dsound::Stats,
    latency_frames: usize,
    threads: &[String],
    pad: &str,
    pad_input: Option<rs3_pad::telemetry::PadTelemetry>,
) -> Value {
    let p = &stats.mean;
    json!({
        "frame": frame,
        "fps": stats.fps,
        "frame_ms": { "p50": stats.p50_ms, "p95": stats.p95_ms, "max": stats.max_ms },
        "cpu_ms": { "p50": stats.cpu_p50_ms },
        "phases_ms": {
            "game": ms(p.game),
            "timers": ms(p.timers),
            "threads": ms(p.threads),
            "audio": ms(p.audio),
            "present": ms(p.present),
            "jit": ms(p.jit),
            "limit": ms(p.limit),
        },
        "audio": {
            "underruns": audio.underruns,
            "gaps": audio.dropouts,
            "latency_ms": latency_frames as f64 * 1000.0 / f64::from(dsound::mixer::RATE),
            "peak": audio.peak,
        },
        "threads": threads,
        "pad": pad,
        "pad_input": pad_input.map(|p| json!({
            "reports_hz": p.reports_hz,
            "max_gap_ms": p.max_gap_ms,
            "stick": p.stick,
            "look_counts_per_sec": p.look_per_sec,
            "gaps": p.gaps,
        })),
    })
}

/// `audio.waveout` in `live.json`: the winmm `waveOut*` side (the mods' hit cue, intel and
/// arcade sounds). `writes` and `bytes` rising on a hit means the cue reached the mixer;
/// `refused` counts opens that failed.
pub fn waveout(s: &win_api::WaveStats) -> Value {
    json!({
        "opens": s.opens,
        "refused": s.refused,
        "open_devices": s.open_devices,
        "writes": s.writes,
        "bytes": s.bytes,
        "done": s.done,
        "reset": s.reset,
        "underruns": s.underruns,
        "queued": s.queued,
        "last_format": s.last_format.map(|f| json!({
            "channels": f.channels, "bits": f.bits, "rate": f.rate,
        })),
    })
}
