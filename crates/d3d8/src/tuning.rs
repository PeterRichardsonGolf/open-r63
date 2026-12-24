//! Client picture settings the host sets before the game starts (`settings.toml`): forced
//! anisotropic filtering, SMAA and the colour grade of the present pass. Process-wide, read by the
//! renderer as it draws; the defaults leave the picture as the game made it.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

static ANISOTROPY: AtomicU32 = AtomicU32::new(0);
static BRIGHTNESS: AtomicU32 = AtomicU32::new(100);
static CONTRAST: AtomicU32 = AtomicU32::new(100);
static SATURATION: AtomicU32 = AtomicU32::new(100);
static MSAA: AtomicU32 = AtomicU32::new(0);

/// Sets the multisample count asked for (`msaa`: 0 or 1 off, 2, 4 or 8). A renderer reads it
/// when it is made; it takes the most its adapter has up to this.
pub fn set_msaa(samples: u32) {
    MSAA.store(samples, Ordering::Relaxed);
}

/// The multisample count asked for.
pub fn msaa() -> u32 {
    MSAA.load(Ordering::Relaxed)
}

static MSAA_TAKEN: AtomicU32 = AtomicU32::new(1);

/// The count the last renderer made took (1: none).
pub(crate) fn set_msaa_taken(samples: u32) {
    MSAA_TAKEN.store(samples, Ordering::Relaxed);
}

/// The multisample count back-buffer passes draw at (telemetry; 1 is off).
pub fn msaa_taken() -> u32 {
    MSAA_TAKEN.load(Ordering::Relaxed)
}

static VSYNC: AtomicBool = AtomicBool::new(true);
static PRESENT_MODE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Whether frames wait for the screen's refresh. Read when the window's surface is made.
pub fn set_vsync(on: bool) {
    VSYNC.store(on, Ordering::Relaxed);
}

/// What [`set_vsync`] asked for.
pub fn vsync() -> bool {
    VSYNC.load(Ordering::Relaxed)
}

/// The renderer shows its frames this way.
pub(crate) fn set_present_mode(mode: wgpu::PresentMode) {
    let _ = PRESENT_MODE.set(format!("{mode:?}").to_lowercase());
}

/// How frames get to the screen (`fifo`, `mailbox`, `immediate`); none without a window.
pub fn present_mode() -> Option<&'static str> {
    PRESENT_MODE.get().map(String::as_str)
}

/// Forces anisotropic filtering at this level (0 or 1: not forced; the game's own request
/// still counts).
pub fn set_anisotropy(level: u32) {
    ANISOTROPY.store(level, Ordering::Relaxed);
}

/// The forced anisotropy level (0 or 1: none).
pub fn anisotropy() -> u32 {
    ANISOTROPY.load(Ordering::Relaxed)
}

/// The colour grade applied when the back buffer is shown, as percentages (100 is neutral).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grade {
    pub brightness: u32,
    pub contrast: u32,
    pub saturation: u32,
}

impl Default for Grade {
    fn default() -> Self {
        Self {
            brightness: 100,
            contrast: 100,
            saturation: 100,
        }
    }
}

impl Grade {
    /// The grade on one colour (channels 0 to 1) in the order the reference applies it:
    /// brightness (scale), then contrast (around mid grey), then saturation (towards the luma
    /// grey), clamped at the end. The present shader does the same.
    pub fn apply(self, rgb: [f32; 3]) -> [f32; 3] {
        let (b, c, s) = (
            self.brightness as f32 / 100.0,
            self.contrast as f32 / 100.0,
            self.saturation as f32 / 100.0,
        );
        let v = rgb.map(|x| (x * b - 0.5) * c + 0.5);
        let luma = 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2];
        v.map(|x| (luma + (x - luma) * s).clamp(0.0, 1.0))
    }
}

/// Sets the colour grade.
pub fn set_grade(g: Grade) {
    BRIGHTNESS.store(g.brightness, Ordering::Relaxed);
    CONTRAST.store(g.contrast, Ordering::Relaxed);
    SATURATION.store(g.saturation, Ordering::Relaxed);
}

/// The colour grade now in force.
pub fn grade() -> Grade {
    Grade {
        brightness: BRIGHTNESS.load(Ordering::Relaxed),
        contrast: CONTRAST.load(Ordering::Relaxed),
        saturation: SATURATION.load(Ordering::Relaxed),
    }
}

static SMAA: AtomicBool = AtomicBool::new(false);
static SMAA_FRAMES: AtomicU64 = AtomicU64::new(0);

/// Turns SMAA on or off: the finished back buffer is antialiased at each Present that follows
/// new drawing.
pub fn set_smaa(on: bool) {
    SMAA.store(on, Ordering::Relaxed);
}

/// Whether SMAA is on.
pub fn smaa() -> bool {
    SMAA.load(Ordering::Relaxed)
}

/// The renderer ran SMAA on one frame.
pub(crate) fn count_smaa_frame() {
    SMAA_FRAMES.fetch_add(1, Ordering::Relaxed);
}

/// Frames SMAA has run on since the process started (telemetry: shows the setting reached the
/// GPU, and that frames presented without new drawing are skipped).
pub fn smaa_frames() -> u64 {
    SMAA_FRAMES.load(Ordering::Relaxed)
}

static SMAA_GPU_COUNT: AtomicU64 = AtomicU64::new(0);
static SMAA_GPU_SUM: AtomicU64 = AtomicU64::new(0);
static SMAA_GPU_MAX: AtomicU64 = AtomicU64::new(0);

/// One frame's SMAA passes took `ns` on the GPU (`RS3_SMAA_TIMING=1`).
pub(crate) fn record_smaa_gpu_ns(ns: u64) {
    SMAA_GPU_COUNT.fetch_add(1, Ordering::Relaxed);
    SMAA_GPU_SUM.fetch_add(ns, Ordering::Relaxed);
    SMAA_GPU_MAX.fetch_max(ns, Ordering::Relaxed);
}

/// The SMAA passes' GPU time as `(frames measured, total ns, largest ns)`; all 0 unless
/// `RS3_SMAA_TIMING=1` and the GPU has timestamp queries.
pub fn smaa_gpu_ns() -> (u64, u64, u64) {
    (
        SMAA_GPU_COUNT.load(Ordering::Relaxed),
        SMAA_GPU_SUM.load(Ordering::Relaxed),
        SMAA_GPU_MAX.load(Ordering::Relaxed),
    )
}

static SAMPLERS: AtomicU32 = AtomicU32::new(0);
static ANISO_SAMPLERS: AtomicU32 = AtomicU32::new(0);

/// The renderer made a texture sampler; `anisotropic` when it filters anisotropically.
pub(crate) fn count_sampler(anisotropic: bool) {
    SAMPLERS.fetch_add(1, Ordering::Relaxed);
    if anisotropic {
        ANISO_SAMPLERS.fetch_add(1, Ordering::Relaxed);
    }
}

/// How many distinct texture samplers the renderer has made, and how many of them filter
/// anisotropically (telemetry: shows that the setting reached the GPU).
pub fn sampler_counts() -> (u32, u32) {
    (
        SAMPLERS.load(Ordering::Relaxed),
        ANISO_SAMPLERS.load(Ordering::Relaxed),
    )
}
