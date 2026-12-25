//! Per-frame timing: how long each phase of the host's frame took, kept for a window of time.

use std::collections::VecDeque;
use std::time::Duration;

/// Time spent in each part of one frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Phases {
    /// The engine's tick (`UGameEngine::Tick`, presents included).
    pub game: Duration,
    /// Guest timers (`SetTimer` callbacks).
    pub timers: Duration,
    /// The game's worker threads (stream reader, mixer).
    pub threads: Duration,
    /// Mixing audio for the frame.
    pub audio: Duration,
    /// Inside `Present` (part of `game`).
    pub present: Duration,
    /// Translating new guest code (part of the others).
    pub jit: Duration,
    /// Waiting in the frame-rate limiter (`fps_limit`), after the game's own work. Counted in
    /// the frame's total, not in `cpu` or the phases above.
    pub limit: Duration,
    /// The game thread's CPU time for the whole frame: unlike wall time, it barely moves when
    /// other work loads the machine.
    pub cpu: Duration,
}

impl Phases {
    fn ms(&self) -> [f64; 7] {
        [
            self.game,
            self.timers,
            self.threads,
            self.audio,
            self.present,
            self.jit,
            self.limit,
        ]
        .map(|d| d.as_secs_f64() * 1000.0)
    }
}

/// Summary over a span of frames.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FrameStats {
    pub frames: usize,
    pub fps: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
    /// Median game-thread CPU time per frame.
    pub cpu_p50_ms: f64,
    /// Mean time per phase.
    pub mean: Phases,
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    /// When the frame ended, since the run started.
    at: Duration,
    total: Duration,
    p: Phases,
}

/// The frames of the last `window` (by end time).
#[derive(Debug, Clone)]
pub struct FrameLog {
    window: Duration,
    frames: VecDeque<Entry>,
}

impl FrameLog {
    pub fn new(window: Duration) -> Self {
        Self {
            window,
            frames: VecDeque::new(),
        }
    }

    /// A frame that ended at `at` and took `total`.
    pub fn push(&mut self, at: Duration, total: Duration, p: Phases) {
        self.frames.push_back(Entry { at, total, p });
        while self
            .frames
            .front()
            .is_some_and(|f| at.saturating_sub(f.at) > self.window)
        {
            self.frames.pop_front();
        }
    }

    /// Stats over the frames that ended in the last `over`.
    pub fn stats(&self, over: Duration) -> FrameStats {
        let Some(last) = self.frames.back() else {
            return FrameStats::default();
        };
        let recent: Vec<&Entry> = self
            .frames
            .iter()
            .filter(|f| last.at.saturating_sub(f.at) < over)
            .collect();
        let n = recent.len();
        let mut ms: Vec<f64> = recent
            .iter()
            .map(|f| f.total.as_secs_f64() * 1000.0)
            .collect();
        ms.sort_by(f64::total_cmp);
        let pct = |p: f64| ms[((n as f64 * p).ceil() as usize).clamp(1, n) - 1];
        let mut cpu: Vec<f64> = recent.iter().map(|f| f.p.cpu.as_secs_f64() * 1000.0).collect();
        cpu.sort_by(f64::total_cmp);
        let span = last.at.saturating_sub(recent[0].at) + recent[0].total;
        let sum = |f: fn(&Phases) -> Duration| {
            recent.iter().map(|e| f(&e.p)).sum::<Duration>() / n as u32
        };
        FrameStats {
            frames: n,
            fps: n as f64 / span.as_secs_f64().max(1e-9),
            p50_ms: pct(0.50),
            p95_ms: pct(0.95),
            max_ms: ms[n - 1],
            cpu_p50_ms: cpu[((n as f64 * 0.5).ceil() as usize).clamp(1, n) - 1],
            mean: Phases {
                game: sum(|p| p.game),
                timers: sum(|p| p.timers),
                threads: sum(|p| p.threads),
                audio: sum(|p| p.audio),
                present: sum(|p| p.present),
                jit: sum(|p| p.jit),
                limit: sum(|p| p.limit),
                cpu: sum(|p| p.cpu),
            },
        }
    }

    /// The mean time from frame to frame over the newest frames that together took at least
    /// `over`. `None` while there are not enough of them, or when one of them took longer than
    /// `stall`: a load or a stop, not a frame rate.
    pub fn mean_over(&self, over: Duration, stall: Duration) -> Option<Duration> {
        let last = self.frames.back()?.at;
        let mut end = last;
        for (n, f) in self.frames.iter().rev().enumerate().skip(1) {
            if end.saturating_sub(f.at) > stall {
                return None;
            }
            end = f.at;
            let span = last.saturating_sub(f.at);
            if span >= over {
                return Some(span / n as u32);
            }
        }
        None
    }

    /// Every kept frame as CSV (times in ms, `t_s` the end time in seconds).
    pub fn to_csv(&self) -> String {
        let mut out =
            String::from("t_s,total_ms,game_ms,timers_ms,threads_ms,audio_ms,present_ms,jit_ms,limit_ms\n");
        for f in &self.frames {
            let p = f.p.ms();
            out.push_str(&format!(
                "{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3}\n",
                f.at.as_secs_f64(),
                f.total.as_secs_f64() * 1000.0,
                p[0],
                p[1],
                p[2],
                p[3],
                p[4],
                p[5],
                p[6]
            ));
        }
        out
    }
}

/// The calling thread's CPU time so far.
pub fn thread_cpu() -> Duration {
    #[cfg(unix)]
    {
        let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: a valid out-pointer for the calling thread's clock.
        if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) } == 0 {
            return Duration::new(t.tv_sec as u64, t.tv_nsec as u32);
        }
    }
    Duration::ZERO
}

#[cfg(test)]
mod tests {
    use super::*;

    const HALF: Duration = Duration::from_millis(500);
    const STALL: Duration = Duration::from_secs(1);

    /// A log of frames that end `gaps` (microseconds) after one another.
    fn log(gaps: impl IntoIterator<Item = u64>) -> FrameLog {
        let mut l = FrameLog::new(Duration::from_secs(10));
        let mut at = Duration::ZERO;
        for g in gaps {
            at += Duration::from_micros(g);
            // What the frame itself took is less than the time to the next one.
            l.push(at, Duration::from_micros(g / 2), Phases::default());
        }
        l
    }

    #[test]
    fn the_mean_is_over_the_newest_frames_only() {
        // Slow frames, then exactly half a second at 125 a second.
        let l = log(std::iter::repeat_n(50_000, 20).chain(std::iter::repeat_n(8_000, 63)));
        assert_eq!(l.mean_over(HALF, STALL), Some(Duration::from_millis(8)));
        // Uneven frames: 30 x 10 ms and 10 x 20 ms are 40 frames in 500 ms.
        let l = log(std::iter::once(1)
            .chain(std::iter::repeat_n(10_000, 30))
            .chain(std::iter::repeat_n(20_000, 10)));
        assert_eq!(
            l.mean_over(HALF, STALL),
            Some(Duration::from_micros(12_500))
        );
        // Above 1000 frames a second.
        assert_eq!(
            log(std::iter::repeat_n(400, 3000)).mean_over(HALF, STALL),
            Some(Duration::from_micros(400))
        );
    }

    #[test]
    fn there_is_no_mean_before_half_a_second_has_passed() {
        assert_eq!(log([]).mean_over(HALF, STALL), None);
        assert_eq!(log([8_000]).mean_over(HALF, STALL), None);
        assert_eq!(
            log(std::iter::repeat_n(8_000, 63)).mean_over(HALF, STALL),
            None,
            "62 steps are 496 ms"
        );
        assert!(
            log(std::iter::repeat_n(8_000, 64))
                .mean_over(HALF, STALL)
                .is_some()
        );
    }

    #[test]
    fn a_loading_screen_is_not_a_frame_rate() {
        let play = || std::iter::repeat_n(8_000, 100);
        let stalled = |after: usize| {
            log(play()
                .chain([5_000_000])
                .chain(std::iter::repeat_n(10_000, after)))
        };
        assert_eq!(stalled(0).mean_over(HALF, STALL), None);
        assert_eq!(
            stalled(49).mean_over(HALF, STALL),
            None,
            "the 5 s would be in it"
        );
        assert_eq!(
            stalled(50).mean_over(HALF, STALL),
            Some(Duration::from_millis(10)),
            "only frames after it"
        );
        // Slow, but still frames.
        assert_eq!(
            log([700_000; 4]).mean_over(HALF, STALL),
            Some(Duration::from_millis(700))
        );
    }
}
