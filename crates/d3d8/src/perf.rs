//! Process-wide GPU-side counters for hitch hunting: pipelines built, textures made and
//! uploaded, and the time each took. The renderer may run on its own thread, so these are
//! atomics; the host samples them once a frame and reports the difference.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

static PIPELINES: AtomicU64 = AtomicU64::new(0);
static PIPELINE_NS: AtomicU64 = AtomicU64::new(0);
static PIPELINE_MAX_NS: AtomicU64 = AtomicU64::new(0);
static PIPELINE_FRAME_MAX_NS: AtomicU64 = AtomicU64::new(0);
static PIPELINES_AHEAD: AtomicU64 = AtomicU64::new(0);
static PIPELINES_AHEAD_NS: AtomicU64 = AtomicU64::new(0);
static TEX_CREATES: AtomicU64 = AtomicU64::new(0);
static TEX_UPLOADS: AtomicU64 = AtomicU64::new(0);
static TEX_BYTES: AtomicU64 = AtomicU64::new(0);
static TEX_NS: AtomicU64 = AtomicU64::new(0);

/// A copy of the counters; subtract two with [`GpuCounters::since`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GpuCounters {
    pub pipelines: u64,
    pub pipeline_ns: u64,
    /// The slowest single pipeline build so far (not a total: `since` keeps the newer value).
    pub pipeline_max_ns: u64,
    /// The slowest single pipeline build since the last [`reset_frame_max`] (the host calls it
    /// at each frame's start; `since` keeps the newer value).
    pub pipeline_frame_max_ns: u64,
    pub tex_creates: u64,
    pub tex_uploads: u64,
    pub tex_bytes: u64,
    /// Time creating textures and uploading to them.
    pub tex_ns: u64,
}

impl GpuCounters {
    /// What happened between `earlier` and `self`.
    pub fn since(&self, earlier: &Self) -> Self {
        Self {
            pipelines: self.pipelines - earlier.pipelines,
            pipeline_ns: self.pipeline_ns - earlier.pipeline_ns,
            pipeline_max_ns: self.pipeline_max_ns,
            pipeline_frame_max_ns: self.pipeline_frame_max_ns,
            tex_creates: self.tex_creates - earlier.tex_creates,
            tex_uploads: self.tex_uploads - earlier.tex_uploads,
            tex_bytes: self.tex_bytes - earlier.tex_bytes,
            tex_ns: self.tex_ns - earlier.tex_ns,
        }
    }
}

/// The counters now.
pub fn snapshot() -> GpuCounters {
    GpuCounters {
        pipelines: PIPELINES.load(Relaxed),
        pipeline_ns: PIPELINE_NS.load(Relaxed),
        pipeline_max_ns: PIPELINE_MAX_NS.load(Relaxed),
        pipeline_frame_max_ns: PIPELINE_FRAME_MAX_NS.load(Relaxed),
        tex_creates: TEX_CREATES.load(Relaxed),
        tex_uploads: TEX_UPLOADS.load(Relaxed),
        tex_bytes: TEX_BYTES.load(Relaxed),
        tex_ns: TEX_NS.load(Relaxed),
    }
}

/// Starts a new window for [`GpuCounters::pipeline_frame_max_ns`].
pub fn reset_frame_max() {
    PIPELINE_FRAME_MAX_NS.store(0, Relaxed);
}

fn ns(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

pub(crate) fn pipeline_built(took: Duration) {
    PIPELINES.fetch_add(1, Relaxed);
    PIPELINE_NS.fetch_add(ns(took), Relaxed);
    PIPELINE_MAX_NS.fetch_max(ns(took), Relaxed);
    PIPELINE_FRAME_MAX_NS.fetch_max(ns(took), Relaxed);
}

/// Remembered pipelines were built before a draw needed them; not among [`GpuCounters::pipelines`],
/// which no draw waited for.
pub(crate) fn pipelines_built_ahead(n: u32, took: Duration) {
    PIPELINES_AHEAD.fetch_add(n.into(), Relaxed);
    PIPELINES_AHEAD_NS.fetch_add(ns(took), Relaxed);
}

/// Pipelines built ahead, and the time from the first frame until they were.
pub fn built_ahead() -> (u64, Duration) {
    (PIPELINES_AHEAD.load(Relaxed), Duration::from_nanos(PIPELINES_AHEAD_NS.load(Relaxed)))
}

pub(crate) fn texture_created(took: Duration) {
    TEX_CREATES.fetch_add(1, Relaxed);
    TEX_NS.fetch_add(ns(took), Relaxed);
}

pub(crate) fn texture_uploaded(bytes: usize, took: Duration) {
    TEX_UPLOADS.fetch_add(1, Relaxed);
    TEX_BYTES.fetch_add(bytes as u64, Relaxed);
    TEX_NS.fetch_add(ns(took), Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_add_up_and_since_subtracts() {
        let a = snapshot();
        pipeline_built(Duration::from_millis(3));
        pipeline_built(Duration::from_millis(5));
        texture_created(Duration::from_micros(10));
        texture_uploaded(4096, Duration::from_micros(20));
        let d = snapshot().since(&a);
        assert!(d.pipelines >= 2 && d.pipeline_ns >= 8_000_000);
        assert!(d.pipeline_max_ns >= 5_000_000);
        assert!(d.tex_creates >= 1 && d.tex_uploads >= 1 && d.tex_bytes >= 4096);
        assert!(d.tex_ns >= 30_000);
    }
}
