//! Pad input telemetry: how steadily the pad's reports arrive, so a pad that stalls can be told
//! apart from a game that hitches. Pure arithmetic over event times (the reader's clock, seconds).
//!
//! A *report* is one SDL gamepad event (an axis, button, touchpad or sensor update). SDL sends
//! axis events only when a value changes, so a resting pad is quiet; the gyro's sensor updates
//! come with every report and are a heartbeat. Once one has been seen, every silence longer than
//! [`GAP_SECS`] is a gap. Without a gyro, only silences while the player was using the pad (a
//! stick pushed, a finger down) count.

use std::collections::VecDeque;

/// A silence longer than this, while the pad is connected, is a gap.
pub const GAP_SECS: f64 = 0.050;
/// The span the rate and the largest gap are reported over.
pub const WINDOW_SECS: f64 = 3.0;

/// What the telemetry shows now.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PadTelemetry {
    /// Reports per second over the window (heartbeat reports when there is a heartbeat).
    pub reports_hz: f32,
    /// The longest silence between two reports in the window, in ms (an open one included).
    pub max_gap_ms: f32,
    /// The right stick's deflection now, 0..=1.
    pub stick: f32,
    /// Mouse counts sent per second over the window (look, and the rose's pointer).
    pub look_per_sec: f32,
    /// Gaps seen since the pad connected.
    pub gaps: u64,
}

impl PadTelemetry {
    /// The F10 overlay's text.
    pub fn line(&self) -> String {
        format!(
            "{:.0} Hz, gap max {:.0} ms ({} gaps), stick {:.2}, look {:.0}/s",
            self.reports_hz, self.max_gap_ms, self.gaps, self.stick, self.look_per_sec
        )
    }
}

#[derive(Debug, Default)]
pub struct ReportMeter {
    /// Report times in the window, oldest first; `heart` marks the heartbeat ones.
    reports: VecDeque<(f64, bool)>,
    /// Mouse counts sent per frame: (time, counts).
    look: VecDeque<(f64, u32)>,
    have_heartbeat: bool,
    /// The last report that counts for gaps (a heartbeat once there is one).
    last: Option<f64>,
    /// The pad was idle (nothing pushed) at some frame since `last`.
    idle_since_last: bool,
    stick: f32,
    now: f64,
    gaps: u64,
    /// Finished gaps (ms) waiting to be taken.
    pending: Vec<f64>,
}

impl ReportMeter {
    /// One report at `t`; `heartbeat` for a sensor update. Call in time order, before the
    /// frame's [`ReportMeter::frame`].
    pub fn report(&mut self, t: f64, heartbeat: bool) {
        if heartbeat {
            self.have_heartbeat = true;
        }
        self.reports.push_back((t, heartbeat));
        // Gaps are measured on the heartbeat, or on any report without one.
        let counts = heartbeat || !self.have_heartbeat;
        if !counts {
            return;
        }
        if let Some(last) = self.last
            && t - last > GAP_SECS
            && (self.have_heartbeat || !self.idle_since_last)
        {
            self.gaps += 1;
            self.pending.push((t - last) * 1000.0);
        }
        self.last = Some(t);
        self.idle_since_last = false;
    }

    /// One frame at `now`: whether the pad is being used, the right stick's deflection and the
    /// mouse counts this frame sent.
    pub fn frame(&mut self, now: f64, active: bool, stick: f32, look_counts: u32) {
        self.now = now;
        self.stick = stick;
        if !active {
            self.idle_since_last = true;
        }
        if look_counts > 0 {
            self.look.push_back((now, look_counts));
        }
        let from = now - WINDOW_SECS;
        while self.reports.front().is_some_and(|r| r.0 < from) {
            self.reports.pop_front();
        }
        while self.look.front().is_some_and(|l| l.0 < from) {
            self.look.pop_front();
        }
    }

    /// The gaps that ended since the last call, in ms.
    pub fn take_gaps(&mut self) -> Vec<f64> {
        std::mem::take(&mut self.pending)
    }

    pub fn stats(&self) -> PadTelemetry {
        let used: Vec<f64> = self
            .reports
            .iter()
            .filter(|r| r.1 || !self.have_heartbeat)
            .map(|r| r.0)
            .collect();
        let span = WINDOW_SECS.min(
            used.first()
                .map_or(0.0, |f| (self.now - f).max(0.0))
                .max(0.001),
        );
        let reports_hz = if used.len() > 1 { used.len() as f64 / span } else { 0.0 };
        let mut max_gap = used.windows(2).map(|w| w[1] - w[0]).fold(0.0, f64::max);
        // A silence still going on counts once it is long enough to be a gap.
        if let Some(last) = self.last
            && self.now - last > GAP_SECS
            && (self.have_heartbeat || !self.idle_since_last)
        {
            max_gap = max_gap.max(self.now - last);
        }
        let counts: u32 = self.look.iter().map(|l| l.1).sum();
        PadTelemetry {
            reports_hz: reports_hz as f32,
            max_gap_ms: (max_gap * 1000.0) as f32,
            stick: self.stick,
            look_per_sec: (f64::from(counts) / WINDOW_SECS) as f32,
            gaps: self.gaps,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Heartbeats every `step` seconds over `from..to`, frames every 1/60 s.
    fn run(m: &mut ReportMeter, from: f64, to: f64, step: f64, skip: &dyn Fn(f64) -> bool) {
        let mut t = from;
        let mut next_frame = from;
        while t < to {
            if !skip(t) {
                m.report(t, true);
            }
            while next_frame <= t {
                m.frame(next_frame, true, 0.0, 0);
                next_frame += 1.0 / 60.0;
            }
            t += step;
        }
    }

    #[test]
    fn a_steady_pad_reports_its_rate_and_no_gaps() {
        let mut m = ReportMeter::default();
        run(&mut m, 0.0, 2.0, 0.004, &|_| false);
        let s = m.stats();
        assert!((240.0..=260.0).contains(&s.reports_hz), "{}", s.reports_hz);
        assert!(s.max_gap_ms < 5.0, "{}", s.max_gap_ms);
        assert_eq!(s.gaps, 0);
        assert!(m.take_gaps().is_empty());
    }

    #[test]
    fn a_silence_over_50_ms_is_one_gap_with_its_length() {
        let mut m = ReportMeter::default();
        // 120 ms of nothing, from 1.0 s.
        run(&mut m, 0.0, 2.0, 0.004, &|t| (1.0..1.12).contains(&t));
        let g = m.take_gaps();
        assert_eq!(g.len(), 1, "{g:?}");
        assert!((115.0..=130.0).contains(&g[0]), "{g:?}");
        let s = m.stats();
        assert_eq!(s.gaps, 1);
        assert!((115.0..=130.0).contains(&s.max_gap_ms), "{}", s.max_gap_ms);
        assert!(m.take_gaps().is_empty(), "taken once");
    }

    #[test]
    fn a_pause_of_40_ms_is_not_a_gap() {
        let mut m = ReportMeter::default();
        run(&mut m, 0.0, 2.0, 0.004, &|t| (1.0..1.040).contains(&t));
        assert_eq!(m.stats().gaps, 0);
    }

    #[test]
    fn a_gap_still_open_shows_in_the_largest_gap_before_a_report_ends_it() {
        let mut m = ReportMeter::default();
        run(&mut m, 0.0, 1.0, 0.004, &|_| false);
        m.frame(1.2, true, 0.0, 0);
        assert!(m.stats().max_gap_ms > 190.0, "{}", m.stats().max_gap_ms);
        assert!(m.take_gaps().is_empty(), "not counted until a report ends it");
    }

    #[test]
    fn without_a_heartbeat_only_silences_during_use_are_gaps() {
        let mut m = ReportMeter::default();
        // A resting pad: one button event, then quiet for a second with the pad idle.
        m.report(0.0, false);
        for k in 1..60 {
            m.frame(f64::from(k) / 60.0, false, 0.0, 0);
        }
        m.report(1.0, false);
        assert_eq!(m.stats().gaps, 0, "a pad at rest is quiet, not stalled");
        // The stick pushed the whole time and no event for 200 ms: a gap.
        for k in 61..73 {
            m.frame(f64::from(k) / 60.0, true, 0.8, 0);
        }
        m.report(1.0 + 0.2, false);
        assert_eq!(m.take_gaps().len(), 1);
    }

    #[test]
    fn old_reports_leave_the_window_and_look_counts_become_a_rate() {
        let mut m = ReportMeter::default();
        run(&mut m, 0.0, 1.0, 0.004, &|_| false);
        // Three seconds of look: 600 counts a second.
        let mut t = 1.0;
        while t < 5.0 {
            m.report(t, true);
            m.frame(t, true, 0.5, 10);
            t += 1.0 / 60.0;
        }
        let s = m.stats();
        assert!((550.0..=650.0).contains(&s.look_per_sec), "{}", s.look_per_sec);
        assert!(s.reports_hz < 100.0, "the old 250 Hz burst left the window: {}", s.reports_hz);
        assert!((s.stick - 0.5).abs() < 1e-6);
    }

    #[test]
    fn the_overlay_line_reads_in_one_glance() {
        let t = PadTelemetry {
            reports_hz: 249.6,
            max_gap_ms: 12.0,
            stick: 0.31,
            look_per_sec: 410.0,
            gaps: 2,
        };
        assert_eq!(t.line(), "250 Hz, gap max 12 ms (2 gaps), stick 0.31, look 410/s");
    }
}
