//! What one frame spent its time on besides running the game's code: translating new guest
//! blocks, building render pipelines, making and uploading textures, reading files. Sampled
//! at the start of every frame; for a `slow_frame` event the difference says which cause a
//! hitch had.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// The cumulative counters at one moment.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Counters {
    pub blocks: usize,
    pub translate: Duration,
    pub gpu: d3d8::perf::GpuCounters,
    pub io: win_api::io_stats::IoStats,
    /// Lines the game has written to its log.
    pub log_lines: u64,
    /// The game thread's faults and context switches, and the system's stall totals.
    pub host: super::hostmem::FrameSample,
}

impl Counters {
    /// The counters at a frame's start: also starts the frame's window for the slowest
    /// pipeline build.
    pub fn frame_start(m: &x86_jit::Machine) -> Self {
        d3d8::perf::reset_frame_max();
        Self::now(m)
    }

    pub fn now(m: &x86_jit::Machine) -> Self {
        Self {
            blocks: m.blocks_translated(),
            translate: m.translate_time(),
            gpu: d3d8::perf::snapshot(),
            io: win_api::io_stats::snapshot(),
            log_lines: super::logtap::total_lines(),
            host: super::hostmem::FrameSample::now(),
        }
    }

    /// The `slow_frame` fields for what happened between `earlier` and `self`.
    pub fn since_json(&self, earlier: &Self) -> serde_json::Value {
        let ms = |ns: u64| (ns as f64 / 1e4).round() / 100.0;
        let g = self.gpu.since(&earlier.gpu);
        let io = self.io.since(&earlier.io);
        let mut v = serde_json::json!({
            "blocks": self.blocks.saturating_sub(earlier.blocks),
            "translate_ms": (self.translate.saturating_sub(earlier.translate).as_secs_f64() * 100_000.0).round() / 100.0,
            "pipelines": g.pipelines,
            "pipeline_ms": ms(g.pipeline_ns),
            "pipeline_max_ms": ms(g.pipeline_frame_max_ns),
            "tex_creates": g.tex_creates,
            "tex_uploads": g.tex_uploads,
            "tex_bytes": g.tex_bytes,
            "tex_ms": ms(g.tex_ns),
            "file_reads": io.reads,
            "file_bytes": io.read_bytes,
            "file_read_ms": ms(io.read_ns),
            "file_opens": io.opens,
            "file_open_ms": ms(io.open_ns),
            "log_lines": self.log_lines.saturating_sub(earlier.log_lines),
        });
        if let (Some(v), Some(h)) = (v.as_object_mut(), self.host.since(&earlier.host).to_json().as_object()) {
            v.extend(h.iter().map(|(k, x)| (k.clone(), x.clone())));
        }
        v
    }
}

/// A frame longer than this is logged as `slow_frame` (at most once a second): 50 ms catches the
/// 40-63 ms fight frames as well as the hitches.
pub const SLOW_FRAME: Duration = Duration::from_millis(50);

pub fn is_slow(frame: Duration) -> bool {
    frame > SLOW_FRAME
}

/// Slow frames over the last second. The `slow_frame` event is capped at one a second, so this
/// is where the rest are counted.
#[derive(Debug, Default)]
pub struct SlowFrames {
    times: VecDeque<Instant>,
    last_event: Option<Instant>,
}

impl SlowFrames {
    /// One frame ended at `at` and took `frame`. Returns the slow frames of the last second
    /// (this one included) when a `slow_frame` event is due, else None.
    pub fn note(&mut self, at: Instant, frame: Duration) -> Option<u32> {
        let second = Duration::from_secs(1);
        while self.times.front().is_some_and(|&t| at.saturating_duration_since(t) >= second) {
            self.times.pop_front();
        }
        if !is_slow(frame) {
            return None;
        }
        self.times.push_back(at);
        if self.last_event.is_none_or(|t| at.saturating_duration_since(t) >= second) {
            self.last_event = Some(at);
            return Some(u32::try_from(self.times.len()).unwrap_or(u32::MAX));
        }
        None
    }

    /// Slow frames in the second before `at`.
    pub fn in_last_second(&self, at: Instant) -> u32 {
        let n = self.times.iter().filter(|&&t| at.saturating_duration_since(t) < Duration::from_secs(1)).count();
        u32::try_from(n).unwrap_or(u32::MAX)
    }
}

/// The `slow_frame` event: the hitch counters between `start` and `now`, the frame's wall time
/// (`total`, without the limiter's wait), each phase and the game thread's CPU time, in ms,
/// and `slow_frames_1s`, the slow frames over the last second (events are capped, this is not).
pub fn slow_frame_event(
    now: &Counters,
    start: &Counters,
    frame: u64,
    total: Duration,
    p: &super::frames::Phases,
    slow_frames_1s: u32,
) -> serde_json::Value {
    let ms = |d: Duration| (d.as_secs_f64() * 100_000.0).round() / 100.0;
    let mut ev = now.since_json(start);
    ev["frame"] = frame.into();
    ev["ms"] = ms(total).into();
    ev["game_ms"] = ms(p.game).into();
    ev["timers_ms"] = ms(p.timers).into();
    ev["threads_ms"] = ms(p.threads).into();
    ev["audio_ms"] = ms(p.audio).into();
    ev["present_ms"] = ms(p.present).into();
    ev["cpu_ms"] = ms(p.cpu).into();
    ev["slow_frames_1s"] = slow_frames_1s.into();
    // Why: ran (`cpu`) or waited, and on what (`fault`, `io`, `blocked`).
    let io = now.io.since(&start.io);
    let files = Duration::from_nanos(io.read_ns.saturating_add(io.open_ns));
    let d = now.host.since(&start.host);
    ev["class"] = super::hostmem::classify(total, p.cpu, files, &d).into();
    ev["class_line"] = super::hostmem::class_line(total, p.cpu, files, &d).into();
    ev
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_difference_of_two_samples_is_reported() {
        let a = Counters::default();
        let mut b = a;
        b.blocks = 40;
        b.translate = Duration::from_micros(12_500);
        b.gpu.pipelines = 3;
        b.gpu.pipeline_ns = 30_000_000;
        b.gpu.tex_uploads = 7;
        b.gpu.tex_bytes = 1 << 20;
        b.io.reads = 5;
        b.io.read_ns = 2_000_000;
        let v = b.since_json(&a);
        assert_eq!(v["blocks"], 40);
        assert_eq!(v["translate_ms"], 12.5);
        assert_eq!(v["pipelines"], 3);
        assert_eq!(v["pipeline_ms"], 30.0);
        assert_eq!(v["tex_uploads"], 7);
        assert_eq!(v["tex_bytes"], 1 << 20);
        assert_eq!(v["file_reads"], 5);
        assert_eq!(v["file_read_ms"], 2.0);
    }

    #[test]
    fn the_pipeline_max_is_the_frames_own_not_the_sessions() {
        let a = Counters::default();
        let mut b = a;
        b.gpu.pipelines = 1;
        b.gpu.pipeline_max_ns = 60_000_000; // the session's slowest build, frames ago
        b.gpu.pipeline_frame_max_ns = 4_000_000; // the slowest since this frame began
        assert_eq!(b.since_json(&a)["pipeline_max_ms"], 4.0);
    }

    #[test]
    fn a_slow_frame_triggers_at_50_ms() {
        assert!(!is_slow(Duration::from_millis(50)));
        assert!(is_slow(Duration::from_micros(50_001)));
        assert!(is_slow(Duration::from_millis(63)), "a 63 ms fight frame is a slow frame");
    }

    #[test]
    fn a_slow_frame_event_says_where_the_frame_went() {
        let p = crate::devenv::frames::Phases {
            game: Duration::from_millis(40),
            timers: Duration::from_micros(3_500),
            threads: Duration::from_micros(1_250),
            audio: Duration::from_micros(750),
            present: Duration::from_millis(2),
            cpu: Duration::from_millis(41),
            ..Default::default()
        };
        let mut b = Counters::default();
        b.gpu.pipeline_ns = 1_500_000;
        b.log_lines = 17;
        let v = slow_frame_event(&b, &Counters::default(), 1234, Duration::from_millis(46), &p, 3);
        assert_eq!(v["frame"], 1234);
        assert_eq!(v["ms"], 46.0);
        assert_eq!(v["game_ms"], 40.0);
        assert_eq!(v["timers_ms"], 3.5);
        assert_eq!(v["threads_ms"], 1.25);
        assert_eq!(v["audio_ms"], 0.75);
        assert_eq!(v["present_ms"], 2.0);
        assert_eq!(v["cpu_ms"], 41.0);
        assert_eq!(v["pipeline_ms"], 1.5);
        assert_eq!(v["log_lines"], 17);
        assert_eq!(v["slow_frames_1s"], 3);
        assert_eq!(v["class"], "cpu", "41 ms of CPU in a 46 ms frame ran");
    }

    #[test]
    fn a_blocked_slow_frame_says_fault_with_the_counts() {
        let p = crate::devenv::frames::Phases {
            game: Duration::from_millis(1680),
            cpu: Duration::from_millis(222),
            ..Default::default()
        };
        let mut b = Counters::default();
        b.host.usage.majflt = 40;
        b.host.usage.nivcsw = 2;
        b.host.psi.mem_us = 1_100_000;
        let v = slow_frame_event(&b, &Counters::default(), 7, Duration::from_millis(1690), &p, 1);
        assert_eq!(v["class"], "fault");
        assert_eq!(v["major_faults"], 40);
        assert_eq!(v["invol_switches"], 2);
        assert_eq!(v["psi_mem_ms"], 1100.0);
        assert!(v["class_line"].as_str().unwrap().starts_with("fault: 1690 ms wall, 222 cpu"), "{}", v["class_line"]);
    }

    #[test]
    fn slow_frames_counted_beyond_the_event_cap() {
        let mut s = SlowFrames::default();
        let t0 = Instant::now();
        let slow = Duration::from_millis(60);
        let ms = Duration::from_millis;
        assert_eq!(s.note(t0, slow), Some(1), "the first slow frame has an event");
        for i in 1..5 {
            assert_eq!(s.note(t0 + ms(100 * i), slow), None, "capped to one event a second");
        }
        assert_eq!(s.note(t0 + ms(450), ms(16)), None, "a fast frame is not counted");
        assert_eq!(s.in_last_second(t0 + ms(500)), 5);
        // A second after the last event: the next one reports the frames still inside the second.
        assert_eq!(s.note(t0 + ms(1_050), slow), Some(5), "frames at 100..400 and 1050 (t0 aged out)");
        assert_eq!(s.in_last_second(t0 + ms(3_000)), 0);
    }
}
