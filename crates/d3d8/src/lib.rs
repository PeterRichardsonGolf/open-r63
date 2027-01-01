//! Direct3D 8 for translated guest code. `Direct3DCreate8` hands the game host COM objects
//! (`IDirect3D8`, `IDirect3DDevice8`, textures, vertex and index buffers) that track D3D state
//! and pass draws, uploads, clears and presents to a pluggable [`Renderer`]: a recording
//! [`NullRenderer`] for tests and headless runs, or the wgpu renderer.

mod caps;
mod decl;
mod geocache;
mod gpu;
mod hitbatch;
mod objects;
pub mod perf;
pub mod renderer;
pub mod state;
mod threaded;
mod trace;
mod drawlog;
pub mod drawhash;
pub mod tuning;

use std::path::PathBuf;

use win_api::com;
use x86_jit::{ExecError, HostRet, Machine};

pub use gpu::{
    GpuInUse, GpuTrouble, WgpuRenderer, generate_wgsl, gpu_in_use, software_notice, take_gpu_trouble,
};
pub use hitbatch::{HitBox, HitLock, back_read_backs, hit_batch_finish, hit_batch_next, hit_batch_ready};
pub use objects::{index_range_fixes, stride_of};
pub use renderer::{
    BackWrite, DrawCall, Image, LateImage, Light, Lighting, Material, NullLog, NullRenderer, Rect, Renderer,
    TexDesc, Transforms, Viewport,
};
pub use state::StateKey;
pub use threaded::ThreadedRenderer;

/// Device state and resources (stored in the machine's `ext` slot).
pub struct D3dState {
    pub(crate) renderer: Box<dyn Renderer>,
    pub(crate) trace: Option<trace::Trace>,
    pub(crate) rs: [u32; 256],
    pub(crate) tss: [[u32; 32]; 8],
    pub(crate) textures: [Option<u32>; 8],
    pub(crate) transforms: Transforms,
    pub(crate) material: Material,
    /// `SetLight` lights by index, and the indices `LightEnable` has switched on.
    pub(crate) lights: std::collections::BTreeMap<u32, Light>,
    pub(crate) lights_on: std::collections::BTreeSet<u32>,
    pub(crate) viewport: Viewport,
    pub(crate) fvf: u32,
    /// Vertex buffer resource and stride per stream.
    pub(crate) streams: [(Option<u32>, u32); 16],
    /// Vertex shaders by handle, and the bound one (None: an FVF is bound).
    pub(crate) shaders: std::collections::HashMap<u32, decl::Decl>,
    pub(crate) next_shader: u32,
    /// Pixel shaders by handle (token streams, kept until they are translated), the bound one,
    /// and the constants c0..c7.
    pub(crate) pixel_shaders: std::collections::HashMap<u32, std::sync::Arc<[u32]>>,
    pub(crate) pixel_shader: u32,
    pub(crate) ps_consts: [[f32; 4]; 8],
    pub(crate) shader: Option<u32>,
    pub(crate) indices: (Option<u32>, u32),
    /// The guest objects bound as streams and indices (`GetStreamSource`/`GetIndices`).
    pub(crate) stream_objs: [u32; 16],
    pub(crate) index_obj: u32,
    pub(crate) resources: objects::Resources,
    /// GPU copies of guest vertex and index buffers (renderers that cache geometry).
    pub(crate) geometry: geocache::GeoCache,
    /// `RS3_GEOCHECK=1`: what was uploaded to each GPU copy, to compare with guest memory on
    /// every cached draw (a development check: mismatches are logged).
    pub(crate) geo_shadow: Option<std::collections::HashMap<u64, Vec<u8>>>,
    pub(crate) geo_mismatches: u64,
    /// Surface resources viewing texture levels, by (texture, level).
    pub(crate) level_surfaces: std::collections::HashMap<(u32, u32), u32>,
    /// Resources released by the game while still bound (the device holds a reference, as in
    /// D3D): freed once unbound.
    pub(crate) orphans: std::collections::HashSet<u32>,
    pub(crate) next_id: u32,
    pub(crate) backbuffer: (u32, u32),
    /// Surface resources of the swap chain's back buffer and auto depth buffer, and the bound
    /// render target (draws to any other target are counted but not rendered).
    pub(crate) back_surface: u32,
    pub(crate) depth_surface: u32,
    /// The back buffer's current lock: its flags and the locked rectangle's bytes at lock time
    /// (the locked memory holds the unwritten-pixel marker until unlock), so unlock can tell
    /// what the game wrote and what it changed.
    pub(crate) back_lock: Option<(u32, Vec<u8>)>,
    /// The game drew or cleared the back buffer since the last video write, so the GPU copy no
    /// longer matches the guest's (which only holds what the game itself wrote).
    pub(crate) back_drawn: bool,
    /// The unwritten-pixel marker and a row of it, kept between locks (keyed by the marker, so
    /// a back buffer of another pixel size gets its own row).
    pub(crate) back_mark_row: (Vec<u8>, Vec<u8>),
    /// The lock-time and unlock-time copies' buffers, kept between locks.
    pub(crate) back_spare: [Vec<u8>; 2],
    /// The game drew or cleared the back buffer since its last lock.
    pub(crate) back_stale: bool,
    /// What the game wrote into the back buffer since the last `Present` (the smallest rectangle
    /// covering it): the pixels a lock reads back once draws went over them.
    pub(crate) back_written: Option<crate::Rect>,
    /// See [`set_back_lock_hint`].
    pub(crate) back_lock_hint: Option<BackLockHint>,
    /// See [`set_video_place`].
    pub(crate) video_place: Option<VideoPlace>,
    /// The test card last set: x, y, width, height ([`card_state`]).
    pub(crate) card: Option<(u32, u32, u32, u32)>,
    /// Hit-test batching (see [`hit_batch_next`]).
    pub(crate) hit: hitbatch::HitBatch,
    /// Telemetry: GPU read-backs for back buffer locks and hit-test passes.
    pub(crate) back_read_backs: u64,
    pub(crate) target: u32,
    /// The renderer's current target (`None`: the back buffer), as last told.
    pub(crate) bound_target: Option<(u32, u32)>,
    /// Telemetry.
    pub frames: u64,
    /// Telemetry: time spent in `Present`.
    pub(crate) present_time: std::time::Duration,
    pub draws: u64,
    /// Draws to a render target the renderer does not draw to (they are counted, not rendered).
    pub offscreen_draws: u64,
    /// The last finished frame's draw list (F12 marks).
    pub(crate) drawlog: drawlog::DrawLog,
    /// `RS3_DRAW_HASH`: the per-frame hash of the draw commands.
    pub(crate) drawhash: drawhash::DrawHasher,
    /// Telemetry: back buffer rectangles the game wrote (one per Bink video frame).
    pub(crate) back_writes: u64,
    /// Telemetry: writable whole-surface back buffer locks with no hinted rectangle, which is
    /// how `DisplayVideo` locks it for each Bink video frame.
    pub(crate) video_calls: u64,
}

/// Vertex shader handles start above every FVF code (as in Wine), so `SetVertexShader` can
/// tell them apart.
pub(crate) const SHADER_BASE: u32 = 0xF000_0000;

pub(crate) fn st(m: &mut Machine) -> &mut D3dState {
    m.ext_mut::<D3dState>().expect("d3d8 installed")
}

/// `RS3_GEOCHECK`: reads every GPU copy back and compares it with what was sent.
pub(crate) fn geocheck_gpu(d: &mut D3dState) {
    if let Some(sh) = d.geo_shadow.take() {
        let (mut ok, mut bad) = (0, 0);
        for (k, v) in &sh {
            match d.renderer.cache_read(*k) {
                Some(g) => {
                    // Compare only where the shadow was written (nonzero ranges are what we sent).
                    let diff = v.iter().zip(&g).position(|(a, b)| a != b);
                    if let Some(at) = diff {
                        bad += 1;
                        if bad <= 6 {
                            let nd = v.iter().zip(&g).filter(|(a, b)| a != b).count();
                            let zeros = g.iter().all(|&b| b == 0);
                            eprintln!(
                                "[geocheck] GPU copy {k} differs at byte {at}: {nd} of {} bytes, GPU all zero {zeros}; sent {:02x?} GPU {:02x?}",
                                v.len(),
                                &v[at..(at + 16).min(v.len())],
                                &g[at..(at + 16).min(g.len())]
                            );
                        }
                    } else {
                        ok += 1;
                    }
                }
                None => eprintln!("[geocheck] GPU copy {k} missing"),
            }
        }
        eprintln!("[geocheck] GPU copies matching what was sent: {ok}, differing: {bad}");
        d.geo_shadow = Some(sh);
    }
}

/// Installs `d3d8.dll!Direct3DCreate8` and `ddraw.dll!DirectDrawCreateEx` (which the game only
/// uses to ask for the video memory). With `trace`, every call is logged to that file.
pub fn install(m: &mut Machine, renderer: Box<dyn Renderer>, trace: Option<PathBuf>) {
    let trace = trace.and_then(|p| match trace::Trace::create(&p) {
        Ok(t) => Some(t),
        Err(e) => {
            eprintln!("[d3d8] cannot write trace {}: {e}", p.display());
            None
        }
    });
    m.set_ext(D3dState {
        renderer,
        trace,
        rs: state::default_render_states(),
        tss: state::default_stage_states(),
        textures: [None; 8],
        transforms: Transforms::default(),
        material: Material {
            diffuse: [1.0; 4],
            ..Material::default()
        },
        lights: std::collections::BTreeMap::new(),
        lights_on: std::collections::BTreeSet::new(),
        viewport: Viewport::default(),
        fvf: 0,
        streams: [(None, 0); 16],
        shaders: std::collections::HashMap::new(),
        next_shader: SHADER_BASE + 1,
        pixel_shaders: std::collections::HashMap::new(),
        pixel_shader: 0,
        ps_consts: [[0.0; 4]; 8],
        shader: None,
        indices: (None, 0),
        stream_objs: [0; 16],
        index_obj: 0,
        resources: objects::Resources::default(),
        geometry: geocache::GeoCache::default(),
        geo_shadow: (std::env::var("RS3_GEOCHECK").as_deref() == Ok("1"))
            .then(std::collections::HashMap::new),
        geo_mismatches: 0,
        level_surfaces: std::collections::HashMap::new(),
        orphans: std::collections::HashSet::new(),
        next_id: 1,
        backbuffer: (640, 480),
        back_surface: 0,
        back_lock: None,
        back_drawn: false,
        back_mark_row: (Vec::new(), Vec::new()),
        back_spare: [Vec::new(), Vec::new()],
        back_stale: false,
        back_written: None,
        back_lock_hint: None,
        video_place: None,
        card: None,
        hit: hitbatch::HitBatch::default(),
        back_read_backs: 0,
        depth_surface: 0,
        target: 0,
        bound_target: None,
        frames: 0,
        present_time: std::time::Duration::ZERO,
        back_writes: 0,
        video_calls: 0,
        draws: 0,
        offscreen_draws: 0,
        drawlog: drawlog::DrawLog::new(),
        drawhash: drawhash::DrawHasher::from_env(),
    });
    m.register_host("d3d8.dll", "Direct3DCreate8", direct3d_create8);
    m.register_host("ddraw.dll", "DirectDrawCreateEx", direct_draw_create_ex);
}

/// Drops the renderer (and any window surface it holds). Call before the window goes away:
/// machine extensions drop in no particular order, and a surface must not outlive its window.
pub fn shutdown(m: &mut Machine) {
    if let Some(s) = m.ext_mut::<D3dState>()
        && s.geo_shadow.is_some()
    {
        eprintln!(
            "[geocheck] {} cached draws differed from guest memory",
            s.geo_mismatches
        );
    }
    if let Some(s) = m.ext_mut::<D3dState>() {
        s.renderer = Box::new(NullRenderer::new().0);
    }
}

/// The last finished frame's draw list as JSON lines (a header, then every draw, clear and
/// viewport change in call order, with the render and texture-stage state of each draw). Empty
/// when the d3d8 layer is not installed.
pub fn draw_list_jsonl(m: &mut Machine) -> String {
    m.ext_mut::<D3dState>().map(|s| s.drawlog.to_jsonl()).unwrap_or_default()
}

/// Draws the game made to render targets the renderer does not draw to (see
/// [`D3dState::offscreen_draws`]).
pub fn offscreen_draws(m: &Machine) -> u64 {
    m.ext::<D3dState>().map_or(0, |s| s.offscreen_draws)
}

/// Flushes the trace file.
pub fn flush_trace(m: &mut Machine) {
    if let Some(t) = m.ext_mut::<D3dState>().and_then(|s| s.trace.as_mut()) {
        t.flush();
    }
}

/// Live D3D resources (textures, buffers, surfaces): telemetry.
pub fn resource_count(m: &Machine) -> usize {
    m.ext::<D3dState>().map_or(0, |s| s.resources.len())
}

/// Frames presented and draws submitted so far.
/// Time spent in `Present` so far (zero before d3d8 is installed).
pub fn present_time(m: &Machine) -> std::time::Duration {
    m.ext::<D3dState>()
        .map_or(std::time::Duration::ZERO, |s| s.present_time)
}

/// Rectangles the game has written into the back buffer so far: one per Bink video frame.
pub fn back_writes(m: &Machine) -> u64 {
    m.ext::<D3dState>().map_or(0, |s| s.back_writes)
}

/// Full back buffer video locks so far (`DisplayVideo`'s path): a bench round that sees this
/// rise inside its window had a video on screen.
pub fn video_calls(m: &Machine) -> u64 {
    m.ext::<D3dState>().map_or(0, |s| s.video_calls)
}

/// Index scans the cached `DrawIndexedPrimitive` path has made: a draw reads its indices from
/// guest memory to find the vertex range they reach (see `cover_indices` in `objects.rs`).
pub fn index_span_scans(m: &Machine) -> u64 {
    m.ext::<D3dState>().map_or(0, |s| s.geometry.span_scans)
}

pub fn counters(m: &Machine) -> (u64, u64) {
    m.ext::<D3dState>().map_or((0, 0), |s| (s.frames, s.draws))
}

/// The renderer's latest frame, if it can read one back.
/// Where a video frame goes that the game copies into the locked back buffer, as left, top, width and height.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoPlace {
    /// Where the game writes it.
    pub from: [i32; 4],
    /// Where it is drawn.
    pub to: [i32; 4],
    /// Nothing else is in the picture: the rest is black.
    pub alone: bool,
}

/// While set, what the game writes into the locked back buffer is a video frame that is drawn at another
/// place and size ([`Renderer::video_frame`]).
pub fn set_video_place(m: &mut Machine, place: Option<VideoPlace>) {
    if let Some(s) = m.ext_mut::<D3dState>() {
        s.video_place = place;
    }
}

/// Asked at a writable whole-surface lock of the back buffer (a NULL rect): the rectangle the
/// locking code will touch, if the host knows it from the caller. See [`set_back_lock_hint`].
pub type BackLockHint = Box<dyn Fn(&Machine) -> Option<Rect>>;

/// Sets or clears the back buffer lock hint. A lock the hint names a rectangle for still hands
/// out the whole surface, but only that rectangle is copied, marked and compared: the caller
/// promises to read and write nothing else (D3DDrv's hit testing locks the whole surface
/// around a box of at most 8x8 pixels, hundreds of times per planning click).
pub fn set_back_lock_hint(m: &mut Machine, hint: Option<BackLockHint>) {
    if let Some(s) = m.ext_mut::<D3dState>() {
        s.back_lock_hint = hint;
    }
}

/// The pawn shadow's extra blur (`shadow_resolution`): a separable Gaussian on the bound
/// render-target texture through the texture on stage 0 ([`Renderer::blur_target`]), as the
/// engine leaves them after its own blur. False, with nothing recorded, unless both are textures
/// and differ.
pub fn blur_bound_target(m: &mut Machine, pairs: u32, falloff: f32) -> bool {
    let Some(s) = m.ext_mut::<D3dState>() else { return false };
    let (Some(dst), Some(tmp)) = (s.bound_target, s.textures[0]) else { return false };
    if tmp == dst.0 {
        return false;
    }
    s.renderer.blur_target(dst, tmp, pairs, falloff);
    true
}

/// Sets or clears the host's overlay panel ([`Renderer::set_overlay`]).
pub fn set_overlay(m: &mut Machine, img: Option<&Image>) {
    if let Some(s) = m.ext_mut::<D3dState>() {
        s.renderer.set_overlay(img);
    }
}

/// Sets or clears the pad's command wheel panel at window pixel (`x`, `y`)
/// ([`Renderer::set_wheel`]).
pub fn set_wheel(m: &mut Machine, img: Option<&Image>, x: u32, y: u32) {
    if let Some(s) = m.ext_mut::<D3dState>() {
        s.renderer.set_wheel(img, x, y);
    }
}

/// Sets or clears the test card panel at window pixel (`x`, `y`) ([`Renderer::set_card`]).
pub fn set_card(m: &mut Machine, img: Option<&Image>, x: u32, y: u32) {
    if let Some(s) = m.ext_mut::<D3dState>() {
        s.card = img.map(|i| (x, y, i.w, i.h));
        s.renderer.set_card(img, x, y);
    }
}

/// Sets or clears the FPS counter at window pixel (`x`, `y`) ([`Renderer::set_counter`]).
pub fn set_counter(m: &mut Machine, img: Option<&Image>, x: u32, y: u32) {
    if let Some(s) = m.ext_mut::<D3dState>() {
        s.renderer.set_counter(img, x, y);
    }
}

/// The back buffer's size; `None` before the game has made its device.
pub fn back_buffer_size(m: &Machine) -> Option<(u32, u32)> {
    m.ext::<D3dState>()
        .map(|s| s.backbuffer)
        .filter(|&(w, h)| w > 0 && h > 0)
}

/// The test card on screen: x, y, width, height; `None` when there is none. Kept here, so it holds
/// for every renderer.
pub fn card_state(m: &Machine) -> Option<(u32, u32, u32, u32)> {
    m.ext::<D3dState>().and_then(|s| s.card)
}

/// `RS3_PRESENT_SHOTS=<dir>@<n>,<n>,...` as (dir, sorted present counts), or None if malformed.
pub fn parse_present_shots(spec: &str) -> Option<(PathBuf, Vec<u64>)> {
    let (dir, list) = spec.rsplit_once('@')?;
    let mut at = list
        .split(',')
        .map(|n| n.trim().parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    at.sort_unstable();
    Some((PathBuf::from(dir), at))
}

/// Saves the back buffer as `<dir>/present-<n>.png` (diagnosis; errors are logged).
fn save_present_shot(m: &mut Machine, dir: &std::path::Path, n: u64) {
    let Some(img) = read_back(m) else { return };
    let path = dir.join(format!("present-{n}.png"));
    let r = std::fs::create_dir_all(dir)
        .map_err(|e| e.to_string())
        .and_then(|()| std::fs::File::create(&path).map_err(|e| e.to_string()))
        .and_then(|f| {
            let mut enc = png::Encoder::new(std::io::BufWriter::new(f), img.w, img.h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().map_err(|e| e.to_string())?;
            w.write_image_data(&img.rgba).map_err(|e| e.to_string())
        });
    match r {
        Ok(()) => eprintln!("[d3d8] present shot: {}", path.display()),
        Err(e) => eprintln!("[d3d8] present shot failed: {e}"),
    }
}

pub fn read_back(m: &mut Machine) -> Option<Image> {
    m.ext_mut::<D3dState>()?.renderer.read_back()
}

/// [`read_back`] without a wait: the image comes at one of the next presents, and a failure drops
/// the channel. None with a renderer that cannot do it.
pub fn read_back_later(m: &mut Machine) -> Option<std::sync::mpsc::Receiver<LateImage>> {
    let r = &mut m.ext_mut::<D3dState>()?.renderer;
    r.reads_back_later().then(|| {
        let (reply, image) = std::sync::mpsc::channel();
        r.read_back_later(reply);
        image
    })
}

/// `IDirect3D8* Direct3DCreate8(UINT SDKVersion)`
fn direct3d_create8(m: &mut Machine) -> Result<HostRet, ExecError> {
    let obj = com::new_object(m, "IDirect3D8", objects::D3D8, 0)?;
    if let Some(t) = &mut st(m).trace {
        t.line("Direct3DCreate8()");
    }
    m.set_eax(obj);
    Ok(HostRet::RetN(4))
}

/// `IDirectDraw7`, only as far as D3DDrv uses it: to ask for the amount of video memory.
const DIRECTDRAW7: &[(&str, Option<x86_jit::HostFn>)] = &[
    ("QueryInterface", Some(com::no_interface)),
    ("AddRef", Some(com::add_ref)),
    ("Release", Some(com::release)),
    ("Compact", None),
    ("CreateClipper", None),
    ("CreatePalette", None),
    ("CreateSurface", None),
    ("DuplicateSurface", None),
    ("EnumDisplayModes", None),
    ("EnumSurfaces", None),
    ("FlipToGDISurface", None),
    ("GetCaps", None),
    ("GetDisplayMode", None),
    ("GetFourCCCodes", None),
    ("GetGDISurface", None),
    ("GetMonitorFrequency", None),
    ("GetScanLine", None),
    ("GetVerticalBlankStatus", None),
    ("Initialize", None),
    ("RestoreDisplayMode", None),
    ("SetCooperativeLevel", None),
    ("SetDisplayMode", None),
    ("WaitForVerticalBlank", None),
    ("GetAvailableVidMem", Some(get_available_vid_mem)),
    ("GetSurfaceFromDC", None),
    ("RestoreAllSurfaces", None),
    ("TestCooperativeLevel", None),
    ("GetDeviceIdentifier", None),
    ("StartModeTest", None),
    ("EvaluateMode", None),
];

/// `HRESULT DirectDrawCreateEx(GUID*, LPVOID*, REFIID, IUnknown*)`: an `IDirectDraw7`.
fn direct_draw_create_ex(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(1)?;
    let dd = com::new_object(m, "IDirectDraw7", DIRECTDRAW7, 0)?;
    m.mem_mut().write_u32(out, dd)?;
    m.set_eax(0);
    Ok(HostRet::RetN(16))
}

/// `HRESULT GetAvailableVidMem(this, LPDDSCAPS2, LPDWORD total, LPDWORD free)`: the 32-bit
/// maximum, as the game saw under the oracle ("4096M of video memory"). Memory decides the
/// detail levels the game picks on first run.
fn get_available_vid_mem(m: &mut Machine) -> Result<HostRet, ExecError> {
    for p in [m.arg(2)?, m.arg(3)?] {
        if p != 0 {
            m.mem_mut().write_u32(p, u32::MAX)?;
        }
    }
    m.set_eax(0);
    Ok(HostRet::RetN(16))
}

/// Whether a GPU adapter can be opened here (probed once per process, so parallel tests do not
/// race to create devices).
pub fn gpu_available() -> bool {
    static PROBE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PROBE.get_or_init(|| WgpuRenderer::new_offscreen(8, 8).is_ok())
}

/// Tests: allocations made by the current thread (the lib's unit tests count them to show a
/// per-draw path allocates nothing).
#[cfg(test)]
pub(crate) mod alloc_count {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    thread_local! {
        static COUNT: Cell<u64> = const { Cell::new(0) };
        static ZEROED: Cell<u64> = const { Cell::new(0) };
    }

    struct Counting;

    // SAFETY: forwards to the system allocator; the counter is a const thread-local Cell,
    // which never allocates.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let _ = COUNT.try_with(|c| c.set(c.get() + 1));
            // SAFETY: as the caller's contract.
            unsafe { System.alloc(layout) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            // SAFETY: as the caller's contract.
            unsafe { System.dealloc(ptr, layout) }
        }
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let _ = COUNT.try_with(|c| c.set(c.get() + 1));
            let _ = ZEROED.try_with(|c| c.set(c.get() + 1));
            // SAFETY: as the caller's contract.
            unsafe { System.alloc_zeroed(layout) }
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            let _ = COUNT.try_with(|c| c.set(c.get() + 1));
            // SAFETY: as the caller's contract.
            unsafe { System.realloc(ptr, layout, new_size) }
        }
    }

    #[global_allocator]
    static A: Counting = Counting;

    /// Allocations (and reallocations) this thread has made so far.
    pub(crate) fn allocations() -> u64 {
        COUNT.with(Cell::get)
    }

    /// Of those, the zero-filled ones (`alloc_zeroed`).
    pub(crate) fn zeroed_allocations() -> u64 {
        ZEROED.with(Cell::get)
    }
}
