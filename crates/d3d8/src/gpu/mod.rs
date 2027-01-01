//! The wgpu renderer. Every frame renders into an offscreen RGBA8 colour target and a depth
//! buffer at the back-buffer size; `present` copies it to the window surface (when there is
//! one) and `read_back` reads it. Draws and clears are recorded and flushed in one command
//! encoder at `present`, `read_back` and before texture writes, so GPU order matches D3D order.

#[cfg(test)]
mod counter_cost;
mod pipeline;
mod pipelines;
mod shader;
mod smaa;
mod start;
pub(crate) mod texture;
mod uniforms;

use crate::geocache::FxMap as HashMap;

use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use wgpu::util::DeviceExt;

pub use shader::generate_wgsl;
pub use start::{GpuInUse, GpuTrouble, gpu_in_use, software_notice, take_gpu_trouble};

use crate::renderer::{DrawCall, Image, LateImage, Rect, Renderer, TexDesc};
use crate::state::StateKey;

const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;
/// Per-draw uniform block (dynamic offsets are 256-byte aligned): WVP, viewport, depth range,
/// TFACTOR, alpha reference (128 bytes), WORLD*VIEW (64), the 8 texture matrices (512), then
/// the lighting block: ambient, material (5 vec4) and 8 lights of 7 vec4 (see `generate_wgsl`).
const UNIFORM_STRIDE: u64 = 2048;

struct Tex {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    format: u32,
    /// Size of each level (of each face, for a cube).
    levels: Vec<(u32, u32)>,
    /// 1, or a cube texture's 6.
    faces: u32,
}

impl Tex {
    /// Splits a level number into (face, level) and the level's size (see
    /// [`crate::renderer::face_level`]); None when the texture has no such level.
    fn level(&self, level: u32) -> Option<(u32, u32, (u32, u32))> {
        let (face, level) = (level >> 16, level & 0xFFFF);
        let size = *self.levels.get(level as usize)?;
        (face < self.faces).then_some((face, level, size))
    }
}

/// What a texture bind group is made of: cube stages, textures, samplers.
type BindKey = (u8, [Option<u32>; 8], [pipeline::SamplerKey; 8]);

/// The bind group layout of the 8 texture stages with cube textures on `cube`'s stages, and the
/// pipeline layout using it.
type StageLayout = (wgpu::BindGroupLayout, wgpu::PipelineLayout);

/// The pipeline of the shadow blur, its bind group layout and its sampler.
type Blur = (wgpu::RenderPipeline, wgpu::BindGroupLayout, wgpu::Sampler);

fn make_blur(device: &wgpu::Device) -> Blur {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("shadow blur"),
        source: wgpu::ShaderSource::Wgsl(BLUR_WGSL.into()),
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("shadow blur"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("shadow blur"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("shadow blur"),
        layout: Some(&pl),
        vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(COLOR.into())],
        }),
        multiview_mask: None,
        cache: None,
    });
    let smp = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("shadow blur"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    (pipe, layout, smp)
}

fn stage_layout(device: &wgpu::Device, uniform: &wgpu::BindGroupLayout, cube: u8) -> StageLayout {
    let mut entries = Vec::new();
    for s in 0..8 {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: s,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: if cube & (1 << s) != 0 {
                    wgpu::TextureViewDimension::Cube
                } else {
                    wgpu::TextureViewDimension::D2
                },
                multisampled: false,
            },
            count: None,
        });
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 8 + s,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        });
    }
    let textures = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("textures"),
        entries: &entries,
    });
    let pipeline = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("d3d8"),
        bind_group_layouts: &[Some(uniform), Some(&textures)],
        immediate_size: 0,
    });
    (textures, pipeline)
}

/// A recorded draw, referring to ranges of the frame's vertex/index/uniform data.
struct Draw {
    pipeline: usize,
    bind_group: wgpu::BindGroup,
    uniform: u32,
    vertices: std::ops::Range<u64>,
    indices: Option<(std::ops::Range<u64>, u32)>,
    count: u32,
    viewport: crate::renderer::Viewport,
    /// GPU-resident geometry instead of `vertices`/`indices`.
    cached: Option<CachedDraw>,
}

struct CachedDraw {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    range: std::ops::Range<u32>,
    base_vertex: i32,
    format: wgpu::IndexFormat,
}

enum Op {
    Clear {
        flags: u32,
        color: u32,
        z: f32,
        stencil: u32,
    },
    Draw(Draw),
    /// Draws and clears from here on go to this texture level (`None`: the back buffer).
    Target(Option<(u32, u32)>),
    /// [`Renderer::blur_target`].
    Blur { dst: (u32, u32), tmp: u32, pairs: u32, falloff: f32 },
    /// A hit-test copy ([`Renderer::hit_save`], `hit_restore`, `hit_tile`).
    Hit(HitCopy),
}

/// A hit-test copy between the back buffer and the hit textures (rect already inside both).
#[derive(Clone, Copy)]
enum HitCopy {
    Save(Rect),
    Restore(Rect),
    Tile(u32, Rect),
}

/// The shadow blur: one axis of a Gaussian, bilinear texel pairs, and on the vertical pass the
/// border texels white.
const BLUR_WGSL: &str = r#"
struct P { axis: vec2<f32>, texel: vec2<f32>, falloff: f32, pairs: u32, border: u32, size: u32 };
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var smp: sampler;
@group(0) @binding(2) var<uniform> p: P;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let q = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(q * 2.0 - 1.0, 0.0, 1.0);
}
fn w(d: f32) -> f32 { return exp2(p.falloff * d * d); }
@fragment fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let xy = vec2<u32>(pos.xy);
    if (p.border != 0u && (xy.x == 0u || xy.y == 0u || xy.x + 1u == p.size || xy.y + 1u == p.size)) {
        return vec4<f32>(1.0);
    }
    let uv = pos.xy * p.texel;
    var sum = textureSampleLevel(src, smp, uv, 0.0) * w(0.0);
    var total = w(0.0);
    for (var k = 1u; k <= p.pairs; k = k + 1u) {
        let a = f32(2u * k - 1u);
        let b = f32(2u * k);
        let wk = w(a) + w(b);
        let off = (a * w(a) + b * w(b)) / wk;
        let d = p.axis * p.texel * off;
        sum = sum + (textureSampleLevel(src, smp, uv + d, 0.0) + textureSampleLevel(src, smp, uv - d, 0.0)) * wk;
        total = total + 2.0 * wk;
    }
    return sum / total;
}
"#;

struct Window {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    blit: wgpu::RenderPipeline,
    blit_layout: wgpu::BindGroupLayout,
    /// The same copy through the gamma ramp and colour grade (used when either is in force).
    graded: wgpu::RenderPipeline,
    graded_layout: wgpu::BindGroupLayout,
    /// The same copy, alpha-blended: the host's panels.
    panels: PanelBlit,
    sampler: wgpu::Sampler,
}

/// A copy of the back buffer on its way to the CPU.
struct Late {
    copy: Copied,
    reply: std::sync::mpsc::Sender<LateImage>,
    /// Whether the buffer could be mapped, once it is.
    mapped: std::sync::mpsc::Receiver<bool>,
    asked: std::time::Instant,
}

/// After this long a read-back is given up.
const LATE_LIMIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Pixels copied into a buffer the CPU can map.
struct Copied {
    buf: wgpu::Buffer,
    /// Bytes per row in the buffer.
    row: u32,
    w: u32,
    h: u32,
}

impl Copied {
    /// The image, once the buffer is mapped.
    fn image(self) -> Option<Image> {
        let Copied { buf, row, w, h } = self;
        let data = buf.get_mapped_range(..).ok()?;
        let mut rgba = Vec::with_capacity((4 * w * h) as usize);
        for y in 0..h {
            let start = (y * row) as usize;
            rgba.extend_from_slice(&data[start..start + (4 * w) as usize]);
        }
        drop(data);
        buf.unmap();
        Some(Image { w, h, rgba })
    }
}

/// What draws the host's panels into one kind of target.
struct PanelBlit {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}

impl PanelBlit {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat, sampler: &wgpu::Sampler) -> Self {
        let (pipeline, layout) =
            pipeline::blit(device, format, Some(wgpu::BlendState::ALPHA_BLENDING));
        Self {
            pipeline,
            layout,
            sampler: sampler.clone(),
        }
    }
}

/// A host panel: its texture and size, and its top-left corner in the window.
struct Panel {
    tex: wgpu::Texture,
    w: u32,
    h: u32,
    at: (u32, u32),
    /// Made when the panel is first drawn and kept with the texture.
    bind: Option<wgpu::BindGroup>,
}

impl Panel {
    fn binding(&mut self, device: &wgpu::Device, blit: &PanelBlit) -> &wgpu::BindGroup {
        self.bind.get_or_insert_with(|| {
            let view = self.tex.create_view(&Default::default());
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("overlay"),
                layout: &blit.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&blit.sampler) },
                ],
            })
        })
    }
}

/// The host's panels, in the order they are drawn.
#[derive(Default)]
struct Panels {
    /// The F10 dev panel ([`Renderer::set_overlay`]), always centred at the top.
    overlay: Option<Panel>,
    counter: Option<Panel>,
    wheel: Option<Panel>,
    card: Option<Panel>,
}

impl Panels {
    fn each(&mut self) -> impl Iterator<Item = &mut Panel> {
        [
            &mut self.overlay,
            &mut self.counter,
            &mut self.wheel,
            &mut self.card,
        ]
        .into_iter()
        .flatten()
    }

    /// The panels are to be drawn by another [`PanelBlit`] from now on.
    fn unbind(&mut self) {
        self.each().for_each(|p| p.bind = None);
    }

    /// Draws them over a window of `w` x `h` pixels.
    fn draw(
        &mut self,
        device: &wgpu::Device,
        blit: &PanelBlit,
        pass: &mut wgpu::RenderPass<'_>,
        (w, h): (u32, u32),
    ) {
        // The dev panel sits centred at the top, clear of the game's top-left and top-right HUD.
        if let Some(p) = &mut self.overlay {
            p.at = (overlay_x(w, p.w), 0);
        }
        for p in self.each().filter(|p| p.at.0 < w && p.at.1 < h) {
            // One window pixel per panel pixel: the viewport keeps the panel's size past the
            // window's edge, and the target cuts it there.
            let [x, y, pw, ph] = [p.at.0, p.at.1, p.w, p.h].map(|v| v as f32);
            pass.set_pipeline(&blit.pipeline);
            pass.set_viewport(x, y, pw, ph, 0.0, 1.0);
            pass.set_bind_group(0, p.binding(device, blit), &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

pub struct WgpuRenderer {
    /// Read-backs whose copy the GPU has not reported done ([`Renderer::read_back_later`]).
    late: Vec<Late>,
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// Whether `device` is gone; checked at each present.
    lost: start::Lost,
    size: (u32, u32),
    /// The host window's size when it differs from the back buffer ([`Renderer::set_output_size`]).
    output: Option<(u32, u32)>,
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    /// The depth target has never been written: its first pass clears it to 1.0 (far).
    depth_fresh: bool,
    uniform_layout: wgpu::BindGroupLayout,
    /// By which stages hold cube textures ([`crate::state::StateKey::cube`]).
    stage_layouts: HashMap<u8, StageLayout>,
    pipelines: pipelines::Pipelines,
    samplers: HashMap<pipeline::SamplerKey, wgpu::Sampler>,
    /// Texture bind groups by (cube stages, textures, samplers); dropped with their textures.
    bind_groups: HashMap<BindKey, wgpu::BindGroup>,
    white: wgpu::TextureView,
    white_cube: wgpu::TextureView,
    textures: HashMap<u32, Tex>,
    ops: Vec<Op>,
    vertex_data: Vec<u8>,
    index_data: Vec<u8>,
    uniforms: uniforms::UniformPool,
    /// One draw's uniforms as floats, reused so a draw allocates nothing.
    uniform_scratch: Vec<f32>,
    /// GPU buffers the flushes reuse (vertices, indices, uniforms), grown as needed: a fresh
    /// buffer per flush cost a quarter of the frame in allocation and copies.
    gpu_vertices: Option<wgpu::Buffer>,
    gpu_indices: Option<wgpu::Buffer>,
    gpu_uniforms: Option<(wgpu::Buffer, wgpu::BindGroup)>,
    /// GPU-resident guest geometry by key ([`Renderer::cache_buffer`]).
    geometry: HashMap<u64, wgpu::Buffer>,
    /// Bytes of each geometry buffer that recorded, not yet submitted draws read.
    geometry_in_use: HashMap<u64, Vec<std::ops::Range<u64>>>,
    window: Option<Window>,
    /// The game's gamma ramp (`None`: straight), the table texture and the grade's uniform the
    /// present pass reads; `grade_dirty` when the ramp changed since the table was written.
    gamma: Option<Box<[u16; 768]>>,
    grade_dirty: bool,
    grade_lut: wgpu::Texture,
    grade_params: wgpu::Buffer,
    /// Depth buffers for render-target textures, by size (D3D gives each its own; one per
    /// size is enough, as each pass clears what it needs).
    target_depth: HashMap<(u32, u32), wgpu::TextureView>,
    /// The target the last flush ended on (the next frame's ops continue there).
    flushed_target: Option<(u32, u32)>,
    /// What the host draws over the image in the window.
    panels: Panels,
    /// SMAA's passes and textures, made the first time it runs.
    smaa: Option<smaa::Smaa>,
    /// The target draws are being recorded into (`None`: the back buffer).
    recording_target: Option<(u32, u32)>,
    /// Something was drawn into the back buffer since the last Present (SMAA runs only then:
    /// a frame presented again unchanged, or a movie frame, is left alone).
    back_drawn: bool,
    /// MSAA (`msaa`): the sample count back-buffer passes draw at (1: off), and their
    /// multisampled colour and depth targets. Every back-buffer pass resolves into `color`.
    samples: u32,
    ms_targets: Option<(wgpu::TextureView, wgpu::TextureView)>,
    /// `color` was written by the CPU since the last pass: the next pass that loads the
    /// multisampled target first copies `color` into it.
    ms_stale: bool,
    /// The last video frame that was drawn at another size, and what draws it.
    video: Option<Panel>,
    video_blit: Option<PanelBlit>,
    /// The copy of `color` into the multisampled target (made on first use).
    ms_copy: Option<(wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    /// The shadow blur's pipeline, layout and sampler (made on first use).
    blur: std::sync::Arc<std::sync::OnceLock<Blur>>,
    /// Hit-test batching's save slot (8x8) and tile atlas, made on first use.
    hit: Option<(wgpu::Texture, wgpu::Texture)>,
}

/// The most samples of 8, 4, 2 not above `asked` that `adapter` has for both target formats; 1
/// when none (or `asked` is 0 or 1).
fn sample_count(adapter: &wgpu::Adapter, asked: u32) -> u32 {
    // Without the adapter-specific feature the device only takes WebGPU's guaranteed 1 and 4.
    let specific = adapter.features().contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES);
    let ok = |f: wgpu::TextureFormat, n: u32| {
        (specific || n == 4) && adapter.get_texture_format_features(f).flags.sample_count_supported(n)
    };
    [8, 4, 2].into_iter().find(|&n| n <= asked && ok(COLOR, n) && ok(DEPTH, n)).unwrap_or(1)
}

/// The multisampled colour and depth targets for a `w` x `h` back buffer.
fn ms_targets(device: &wgpu::Device, w: u32, h: u32, samples: u32) -> (wgpu::TextureView, wgpu::TextureView) {
    let make = |label, format| {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default())
    };
    (make("back buffer (MSAA)", COLOR), make("depth (MSAA)", DEPTH))
}

/// A full-screen copy of a single-sample texture into a target of `samples` samples.
const MS_COPY_WGSL: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(src, vec2<i32>(pos.xy), 0);
}
"#;

fn color_of(argb: u32) -> [f32; 4] {
    let c = |s: u32| ((argb >> s) & 0xFF) as f32 / 255.0;
    [c(16), c(8), c(0), c(24)]
}

/// The lighting block of the uniforms; lights go to camera space (D3D's `v * VIEW`).
fn push_lighting(u: &mut Vec<f32>, l: &crate::renderer::Lighting, view: &[f32; 16]) {
    let m = &l.material;
    u.extend(l.ambient);
    u.extend(m.diffuse);
    u.extend(m.ambient);
    u.extend([m.specular[0], m.specular[1], m.specular[2], m.power]);
    u.extend(m.emissive);
    let point = |p: [f32; 3]| -> [f32; 3] {
        std::array::from_fn(|j| {
            p[0] * view[j] + p[1] * view[4 + j] + p[2] * view[8 + j] + view[12 + j]
        })
    };
    let dir = |p: [f32; 3]| -> [f32; 3] {
        std::array::from_fn(|j| p[0] * view[j] + p[1] * view[4 + j] + p[2] * view[8 + j])
    };
    for i in 0..8 {
        let Some(g) = l.lights.get(i) else {
            u.extend([0.0; 28]);
            continue;
        };
        let (pos, d) = (point(g.position), dir(g.direction));
        let pos = if g.kind == 3 { d } else { pos };
        let dlen = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-6);
        u.extend([pos[0], pos[1], pos[2], g.kind as f32]);
        u.extend(g.diffuse);
        u.extend(g.ambient);
        u.extend(g.specular);
        u.extend([
            g.attenuation[0],
            g.attenuation[1],
            g.attenuation[2],
            g.range,
        ]);
        u.extend([d[0] / dlen, d[1] / dlen, d[2] / dlen, g.falloff]);
        u.extend([(g.theta * 0.5).cos(), (g.phi * 0.5).cos(), 0.0, 0.0]);
    }
}

/// `a * b` for D3D row-major matrices.
fn mul(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut r = [0f32; 16];
    for i in 0..4 {
        for j in 0..4 {
            r[i * 4 + j] = (0..4).map(|k| a[i * 4 + k] * b[k * 4 + j]).sum();
        }
    }
    r
}

/// Indices for a primitive as a list (fans become lists); `None` keeps the draw unindexed.
fn list_indices(prim: u32, n: u32, indices: Option<&[u16]>) -> Option<Vec<u16>> {
    let idx = |i: u32| indices.map_or(i as u16, |v| v.get(i as usize).copied().unwrap_or(0));
    match prim {
        6 => Some(
            (1..n.saturating_sub(1))
                .flat_map(|i| [idx(0), idx(i), idx(i + 1)])
                .collect(),
        ),
        _ => indices.map(|v| v[..(n as usize).min(v.len())].to_vec()),
    }
}

/// The device the renderer asks for: the defaults, plus timestamp queries when SMAA timing is
/// wanted (`RS3_SMAA_TIMING=1`) and the adapter has them.
fn device_descriptor(adapter: &wgpu::Adapter) -> wgpu::DeviceDescriptor<'static> {
    // MSAA counts other than 4 need the adapter's own format features (WebGPU guarantees 1 and 4).
    let mut features = adapter.features() & wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
    if smaa::timing_wanted() {
        features |= adapter.features() & wgpu::Features::TIMESTAMP_QUERY;
    }
    wgpu::DeviceDescriptor {
        label: Some("rs3 d3d8"),
        required_features: features,
        ..Default::default()
    }
}

/// wgpu's default reaction to a validation error is a panic; a bad D3D state must cost one
/// draw, not the game. Errors are logged instead (once per distinct message).
fn log_gpu_errors(device: &wgpu::Device) {
    let seen = std::sync::Mutex::new(std::collections::HashSet::new());
    device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
        let msg = e.to_string();
        if seen
            .lock()
            .map(|mut s| s.insert(msg.clone()))
            .unwrap_or(false)
        {
            eprintln!("[d3d8] GPU error: {msg}");
        }
    }));
}

/// How frames get to the screen: with VSync each one waits its turn (Fifo, which every system
/// has). Not wgpu's own choice for that, which prefers a kind that tears when a frame is late.
/// Without it, the first of those that wait least; where there is none, it waits all the same.
fn present_mode(vsync: bool, offered: &[wgpu::PresentMode]) -> wgpu::PresentMode {
    use wgpu::PresentMode::{Fifo, Immediate, Mailbox};
    let mut free = [Immediate, Mailbox].into_iter().filter(|m| !vsync && offered.contains(m));
    free.next().unwrap_or(Fifo)
}

#[cfg(test)]
mod present_tests {
    use super::present_mode;
    use wgpu::PresentMode::{Fifo, FifoRelaxed, Immediate, Mailbox};

    #[test]
    fn vsync_never_tears_and_off_takes_what_there_is() {
        let all = [Mailbox, Fifo, FifoRelaxed, Immediate];
        assert_eq!(present_mode(true, &all), Fifo);
        assert_eq!(present_mode(false, &all), Immediate);
        assert_eq!(present_mode(false, &[Fifo, Mailbox]), Mailbox);
        assert_eq!(present_mode(false, &[Fifo, FifoRelaxed]), Fifo);
        assert_eq!(present_mode(true, &[]), Fifo);
    }
}

/// A surface for the game's window. On macOS this must run on the main thread (the window's
/// view is main-thread only); elsewhere on any thread.
pub fn make_surface(
    instance: &wgpu::Instance,
    window: RawWindowHandle,
    display: Option<RawDisplayHandle>,
) -> Result<wgpu::Surface<'static>, String> {
    // SAFETY: the window backend keeps the window alive for the renderer's lifetime.
    unsafe {
        instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: display,
            raw_window_handle: window,
        })
    }
    .map_err(|e| start::no_surface(&e))
}

impl WgpuRenderer {
    /// An offscreen renderer (tests, headless runs); a window can be attached later.
    pub fn new_offscreen(w: u32, h: u32) -> Result<Self, String> {
        Self::new_offscreen_on(w, h, "")
    }

    /// As [`Self::new_offscreen`] on the named backends (`"none"` forces failure; empty: ours,
    /// or `WGPU_BACKEND`). The error is the player's text, then the reason in brackets.
    pub fn new_offscreen_on(w: u32, h: u32, backends: &str) -> Result<Self, String> {
        let instance = start::instance(backends);
        let opened = start::open(&instance, None).map_err(|t| t.to_string())?;
        Ok(Self::with_device(instance, opened, w.max(1), h.max(1)))
    }

    fn with_device(
        instance: wgpu::Instance,
        start::Opened { adapter, device, queue, lost, software }: start::Opened,
        w: u32,
        h: u32,
    ) -> Self {
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("uniforms"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(UNIFORM_STRIDE),
                },
                count: None,
            }],
        });
        // One white texel (or six, one a face): what a stage whose texture is gone samples.
        let white_view = |faces: u32, view: wgpu::TextureViewDimension| {
            device
                .create_texture_with_data(
                    &queue,
                    &wgpu::TextureDescriptor {
                        label: Some("white"),
                        size: wgpu::Extent3d {
                            width: 1,
                            height: 1,
                            depth_or_array_layers: faces,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: COLOR,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    },
                    wgpu::util::TextureDataOrder::LayerMajor,
                    &[255; 24][..4 * faces as usize],
                )
                .create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(view),
                    ..Default::default()
                })
        };
        let white = white_view(1, wgpu::TextureViewDimension::D2);
        let white_cube = white_view(6, wgpu::TextureViewDimension::Cube);
        let (color, color_view, depth_view) = Self::targets(&device, w, h);
        let samples = sample_count(&adapter, crate::tuning::msaa());
        let ms = (samples > 1).then(|| ms_targets(&device, w, h, samples));
        crate::tuning::set_msaa_taken(samples);
        let pipelines = pipelines::Pipelines::new(&device, &uniform_layout, samples, software);
        if crate::tuning::msaa() > 1 {
            eprintln!("[d3d8] MSAA: {} asked, {samples}x taken", crate::tuning::msaa());
        }
        let grade_lut = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gamma ramp"),
            size: wgpu::Extent3d {
                width: 256,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: COLOR,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let grade_params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("grade"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            late: Vec::new(),
            instance,
            adapter,
            device,
            queue,
            lost,
            size: (w, h),
            output: None,
            color,
            color_view,
            depth_view,
            depth_fresh: true,
            uniform_layout,
            stage_layouts: HashMap::default(),
            pipelines,
            samplers: HashMap::default(),
            bind_groups: HashMap::default(),
            white,
            white_cube,
            textures: HashMap::default(),
            ops: Vec::new(),
            vertex_data: Vec::new(),
            index_data: Vec::new(),
            uniforms: Default::default(),
            uniform_scratch: Vec::with_capacity(UNIFORM_STRIDE as usize / 4),
            gpu_vertices: None,
            gpu_indices: None,
            gpu_uniforms: None,
            geometry: HashMap::default(),
            geometry_in_use: HashMap::default(),
            window: None,
            gamma: None,
            grade_dirty: false,
            grade_lut,
            grade_params,
            target_depth: HashMap::default(),
            flushed_target: None,
            panels: Panels::default(),
            smaa: None,
            samples,
            ms_targets: ms,
            ms_stale: false,
            video: None,
            video_blit: None,
            ms_copy: None,
            blur: Default::default(),
            hit: None,
            recording_target: None,
            back_drawn: false,
        }
    }

    fn targets(
        device: &wgpu::Device,
        w: u32,
        h: u32,
    ) -> (wgpu::Texture, wgpu::TextureView, wgpu::TextureView) {
        let size = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        let color = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("back buffer"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: COLOR,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("depth"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let cv = color.create_view(&Default::default());
        let dv = depth.create_view(&Default::default());
        (color, cv, dv)
    }

    /// Creates texture `id` with `faces` (1, or a cube's 6) images of `desc`.
    fn make_texture(&mut self, id: u32, desc: TexDesc, faces: u32) {
        self.flush();
        let started = std::time::Instant::now();
        let (w, h) = (desc.width.max(1), desc.height.max(1));
        let levels: Vec<(u32, u32)> = (0..desc.levels.max(1))
            .map(|l| ((w >> l).max(1), (h >> l).max(1)))
            .collect();
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("d3d texture"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: faces,
            },
            mip_level_count: levels.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: COLOR,
            // Any texture may be a render target (D3DUSAGE_RENDERTARGET): night vision and
            // scopes render the scene into one and draw it back. COPY_SRC: tests read targets.
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(if faces == 6 {
                wgpu::TextureViewDimension::Cube
            } else {
                wgpu::TextureViewDimension::D2
            }),
            ..Default::default()
        });
        self.drop_bind_groups_of(id);
        self.textures.insert(
            id,
            Tex {
                texture,
                view,
                format: desc.format,
                levels,
                faces,
            },
        );
        crate::perf::texture_created(started.elapsed());
    }

    /// Level 0 of texture `id`, after the recorded work (tests).
    pub fn texture_image(&mut self, id: u32) -> Option<Image> {
        self.flush();
        let t = self.textures.get(&id)?;
        let (w, h) = *t.levels.first()?;
        self.read_texture(&t.texture, w, h)
    }

    /// Records the two passes of [`Renderer::blur_target`] (nothing when a texture is gone or the
    /// two differ in size).
    fn encode_blur(&mut self, enc: &mut wgpu::CommandEncoder, dst: (u32, u32), tmp: u32, pairs: u32, falloff: f32) {
        let (Some(d), Some(t)) = (self.textures.get(&dst.0), self.textures.get(&tmp)) else { return };
        let (Some(&size), Some(&tsize)) = (d.levels.get(dst.1 as usize), t.levels.first()) else { return };
        if size != tsize || size.0 != size.1 {
            return;
        }
        let level = |tex: &wgpu::Texture, l: u32| {
            tex.create_view(&wgpu::TextureViewDescriptor { base_mip_level: l, mip_level_count: Some(1), ..Default::default() })
        };
        let (dv, tv) = (level(&d.texture, dst.1), level(&t.texture, 0));
        let (pipe, layout, smp) = self.blur.get_or_init(|| make_blur(&self.device));
        let texel = 1.0 / size.0 as f32;
        for (src, out, axis, border) in [(&dv, &tv, [1.0f32, 0.0], 0u32), (&tv, &dv, [0.0, 1.0], 1)] {
            let mut u = Vec::with_capacity(32);
            for f in [axis[0], axis[1], texel, texel, falloff] {
                u.extend(f.to_le_bytes());
            }
            for n in [pairs, border, size.0] {
                u.extend(n.to_le_bytes());
            }
            let buf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("shadow blur"),
                contents: &u,
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("shadow blur"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(smp) },
                    wgpu::BindGroupEntry { binding: 2, resource: buf.as_entire_binding() },
                ],
            });
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow blur"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: out,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
        }
    }

    /// The sample count back-buffer passes draw at (1: no MSAA).
    pub fn msaa_samples(&self) -> u32 {
        self.samples
    }

    /// GPU memory the driver backend has allocated for this device (None if the backend does
    /// not report it). Telemetry and leak tests.
    pub fn allocated_bytes(&self) -> Option<u64> {
        self.device
            .generate_allocator_report()
            .map(|r| r.total_allocated_bytes)
    }

    /// Different pipelines that draws have used so far.
    pub fn pipeline_count(&self) -> usize {
        self.pipelines.len()
    }

    /// For tests: pipelines are built ahead even where a software driver draws.
    #[doc(hidden)]
    pub fn build_ahead_on_any_driver(&mut self) {
        self.pipelines.build_on_any_driver();
    }

    /// Remembers in `file` the pipelines that draws use, and builds the ones it holds ahead, on a
    /// thread, from the first `present` on (see [`pipelines`]).
    pub fn remember_pipelines(&mut self, file: std::path::PathBuf) {
        self.pipelines.remember(file);
    }

    fn pipeline(&mut self, key: &StateKey, prim: u32) -> usize {
        // Back-buffer draws are drawn at the MSAA count, render-target textures at 1.
        self.pipelines.find(key, prim, self.recording_target.is_some())
    }

    fn bind_group(&mut self, call: &DrawCall) -> wgpu::BindGroup {
        let forced = crate::tuning::anisotropy();
        let samplers: [pipeline::SamplerKey; 8] =
            std::array::from_fn(|s| pipeline::SamplerKey::from_stage(&call.state, s, forced));
        let mut textures = call.textures;
        for (s, t) in textures.iter_mut().enumerate() {
            if call.state.bound & (1 << s) == 0
                || !t.is_some_and(|id| {
                    let cube = call.state.cube & (1 << s) != 0;
                    self.textures.get(&id).is_some_and(|t| (t.faces == 6) == cube)
                })
            {
                *t = None;
            }
        }
        if let Some(bg) = self.bind_groups.get(&(call.state.cube, textures, samplers)) {
            return bg.clone();
        }
        for k in samplers {
            self.samplers.entry(k).or_insert_with(|| {
                crate::tuning::count_sampler(k.anisotropy() > 1);
                k.create(&self.device)
            });
        }
        let mut entries = Vec::new();
        for s in 0..8 {
            let view = textures[s]
                .and_then(|id| self.textures.get(&id))
                .map_or(if call.state.cube & (1 << s) != 0 { &self.white_cube } else { &self.white }, |t| &t.view);
            entries.push(wgpu::BindGroupEntry {
                binding: s as u32,
                resource: wgpu::BindingResource::TextureView(view),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: 8 + s as u32,
                resource: wgpu::BindingResource::Sampler(&self.samplers[&samplers[s]]),
            });
        }
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("textures"),
            layout: &self.stage_layouts.entry(call.state.cube).or_insert_with(|| self.pipelines.layout(call.state.cube)).0,
            entries: &entries,
        });
        self.bind_groups.insert((call.state.cube, textures, samplers), bg.clone());
        bg
    }

    /// Forgets bind groups that refer to texture `id` (destroyed or recreated).
    fn drop_bind_groups_of(&mut self, id: u32) {
        self.bind_groups.retain(|(_, t, _), _| !t.contains(&Some(id)));
    }

    /// The buffer in `slot`, replaced by a larger one (next power of two, at least 1 MiB)
    /// when it holds fewer than `need` bytes.
    fn reuse(
        device: &wgpu::Device,
        slot: &mut Option<wgpu::Buffer>,
        need: u64,
        usage: wgpu::BufferUsages,
        label: &str,
    ) -> wgpu::Buffer {
        if slot.as_ref().is_none_or(|b| b.size() < need) {
            *slot = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: need.next_power_of_two().max(1 << 20),
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        slot.clone().expect("set above")
    }

    fn push_aligned(buf: &mut Vec<u8>, bytes: &[u8]) -> std::ops::Range<u64> {
        while !buf.len().is_multiple_of(4) {
            buf.push(0);
        }
        let start = buf.len() as u64;
        buf.extend_from_slice(bytes);
        start..buf.len() as u64
    }

    /// Submits the recorded clears and draws.
    fn flush(&mut self) {
        if self.ops.is_empty() {
            return;
        }
        for data in [&mut self.vertex_data, &mut self.index_data] {
            while !data.len().is_multiple_of(4) {
                data.push(0);
            }
        }
        let vb = (!self.vertex_data.is_empty()).then(|| {
            let b = Self::reuse(
                &self.device,
                &mut self.gpu_vertices,
                self.vertex_data.len() as u64,
                wgpu::BufferUsages::VERTEX,
                "vertices",
            );
            self.queue.write_buffer(&b, 0, &self.vertex_data);
            b
        });
        let ib = (!self.index_data.is_empty()).then(|| {
            let b = Self::reuse(
                &self.device,
                &mut self.gpu_indices,
                self.index_data.len() as u64,
                wgpu::BufferUsages::INDEX,
                "indices",
            );
            self.queue.write_buffer(&b, 0, &self.index_data);
            b
        });
        let ubg = (!self.uniforms.is_empty()).then(|| {
            let need = self.uniforms.bytes().len() as u64;
            if self
                .gpu_uniforms
                .as_ref()
                .is_none_or(|(b, _)| b.size() < need)
            {
                let mut slot = None;
                let b = Self::reuse(
                    &self.device,
                    &mut slot,
                    need,
                    wgpu::BufferUsages::UNIFORM,
                    "uniforms",
                );
                let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("uniforms"),
                    layout: &self.uniform_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &b,
                            offset: 0,
                            size: wgpu::BufferSize::new(UNIFORM_STRIDE),
                        }),
                    }],
                });
                self.gpu_uniforms = Some((b, bg));
            }
            let (b, bg) = self.gpu_uniforms.as_ref().expect("just made");
            self.queue.write_buffer(b, 0, self.uniforms.bytes());
            bg.clone()
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        let ops = std::mem::take(&mut self.ops);
        // Views and sizes of the render-target texture levels used this frame.
        let mut target_views: HashMap<(u32, u32), (wgpu::TextureView, (u32, u32))> = HashMap::default();
        // The target the previous flush ended on continues into these ops without a `Target`.
        let carried = self.flushed_target.map(|t| Op::Target(Some(t)));
        for op in carried.iter().chain(&ops) {
            if let Op::Target(Some((id, level))) = op
                && let Some(t) = self.textures.get(id)
                && let Some((face, mip, size)) = t.level(*level)
            {
                let view = t.texture.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_mip_level: mip,
                    mip_level_count: Some(1),
                    base_array_layer: face,
                    array_layer_count: Some(1),
                    ..Default::default()
                });
                target_views.insert((*id, *level), (view, size));
                if !self.target_depth.contains_key(&size) {
                    let (_, _, dv) = Self::targets(&self.device, size.0, size.1);
                    self.target_depth.insert(size, dv);
                }
            }
        }
        let mut target = self.flushed_target;
        let mut i = 0;
        while i < ops.len() {
            if let Op::Target(t) = &ops[i] {
                target = *t;
                i += 1;
                continue;
            }
            if let Op::Blur { dst, tmp, pairs, falloff } = ops[i] {
                self.encode_blur(&mut enc, dst, tmp, pairs, falloff);
                i += 1;
                continue;
            }
            if let Op::Hit(c) = ops[i] {
                self.encode_hit_copy(&mut enc, c);
                i += 1;
                continue;
            }
            // A target whose texture is gone: skip its ops.
            let tv = target.and_then(|k| target_views.get(&k));
            if target.is_some() && tv.is_none() {
                i += 1;
                while let Some(Op::Draw(_)) = ops.get(i) {
                    i += 1;
                }
                continue;
            }
            let ms = if target.is_none() { self.ms_targets.as_ref() } else { None };
            let (color_view, depth_view, (w, h)) = match (tv, ms) {
                (Some((v, size)), _) => (v, &self.target_depth[size], *size),
                (None, Some((mc, md))) => (mc, md, self.size),
                (None, None) => (&self.color_view, &self.depth_view, self.size),
            };
            let resolve_target = ms.map(|_| &self.color_view);
            // One render pass per run of draws, opened by a clear when there is one.
            let (color_load, depth_load, stencil_load) = match &ops[i] {
                Op::Clear {
                    flags,
                    color,
                    z,
                    stencil,
                } => {
                    let c = color_of(*color);
                    i += 1;
                    (
                        if flags & 1 != 0 {
                            wgpu::LoadOp::Clear(wgpu::Color {
                                r: f64::from(c[0]),
                                g: f64::from(c[1]),
                                b: f64::from(c[2]),
                                // The X8R8G8B8 back buffer has no alpha; a render-target texture
                                // (A8R8G8B8) keeps the clear colour's.
                                a: if target.is_some() {
                                    f64::from(c[3])
                                } else {
                                    1.0
                                },
                            })
                        } else {
                            wgpu::LoadOp::Load
                        },
                        if flags & 2 != 0 {
                            wgpu::LoadOp::Clear(z.clamp(0.0, 1.0))
                        } else {
                            wgpu::LoadOp::Load
                        },
                        if flags & 4 != 0 {
                            wgpu::LoadOp::Clear(*stencil & 0xFF)
                        } else {
                            wgpu::LoadOp::Load
                        },
                    )
                }
                Op::Draw(_) | Op::Target(_) | Op::Blur { .. } | Op::Hit(_) => {
                    (wgpu::LoadOp::Load, wgpu::LoadOp::Load, wgpu::LoadOp::Load)
                }
            };
            let (depth_load, stencil_load) =
                if target.is_none() && std::mem::take(&mut self.depth_fresh) {
                    (
                        match depth_load {
                            wgpu::LoadOp::Load => wgpu::LoadOp::Clear(1.0),
                            l => l,
                        },
                        match stencil_load {
                            wgpu::LoadOp::Load => wgpu::LoadOp::Clear(0),
                            l => l,
                        },
                    )
                } else {
                    (depth_load, stencil_load)
                };
            // A CPU write to `color` (a movie frame) goes under what this pass draws.
            if let Some((mc, _)) = ms
                && std::mem::take(&mut self.ms_stale)
                && matches!(color_load, wgpu::LoadOp::Load)
            {
                let (pipe, layout) = self.ms_copy.get_or_insert_with(|| {
                    let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some("msaa copy"),
                        source: wgpu::ShaderSource::Wgsl(MS_COPY_WGSL.into()),
                    });
                    let layout = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                        label: Some("msaa copy"),
                        entries: &[wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                            count: None,
                        }],
                    });
                    let pl = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some("msaa copy"),
                        bind_group_layouts: &[Some(&layout)],
                        immediate_size: 0,
                    });
                    let pipe = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some("msaa copy"),
                        layout: Some(&pl),
                        vertex: wgpu::VertexState {
                            module: &module,
                            entry_point: Some("vs"),
                            compilation_options: Default::default(),
                            buffers: &[],
                        },
                        primitive: Default::default(),
                        depth_stencil: None,
                        multisample: wgpu::MultisampleState { count: self.samples, ..Default::default() },
                        fragment: Some(wgpu::FragmentState {
                            module: &module,
                            entry_point: Some("fs"),
                            compilation_options: Default::default(),
                            targets: &[Some(COLOR.into())],
                        }),
                        multiview_mask: None,
                        cache: None,
                    });
                    (pipe, layout)
                });
                let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("msaa copy"),
                    layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&self.color_view),
                    }],
                });
                let mut copy = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("msaa copy"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: mc,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                copy.set_pipeline(pipe);
                copy.set_bind_group(0, &bg, &[]);
                copy.draw(0..3, 0..1);
            } else if ms.is_some() && !matches!(color_load, wgpu::LoadOp::Load) {
                self.ms_stale = false;
            }
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: color_view,
                    depth_slice: None,
                    resolve_target,
                    ops: wgpu::Operations {
                        load: color_load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: depth_load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: Some(wgpu::Operations {
                        load: stencil_load,
                        store: wgpu::StoreOp::Store,
                    }),
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            while let Some(Op::Draw(d)) = ops.get(i) {
                i += 1;
                let Some(ubg) = &ubg else {
                    continue;
                };
                if d.cached.is_none() && vb.is_none() {
                    continue;
                }
                let vp = d.viewport;
                let x = vp.x.min(w - 1);
                let y = vp.y.min(h - 1);
                let vw = vp.w.min(w - x).max(1);
                let vh = vp.h.min(h - y).max(1);
                pass.set_viewport(
                    x as f32,
                    y as f32,
                    vw as f32,
                    vh as f32,
                    vp.min_z.clamp(0.0, 1.0),
                    vp.max_z.clamp(0.0, 1.0),
                );
                pass.set_pipeline(self.pipelines.at(d.pipeline));
                pass.set_bind_group(0, ubg, &[d.uniform]);
                pass.set_bind_group(1, &d.bind_group, &[]);
                if let Some(c) = &d.cached {
                    pass.set_vertex_buffer(0, c.vertices.slice(..));
                    pass.set_index_buffer(c.indices.slice(..), c.format);
                    pass.draw_indexed(c.range.clone(), c.base_vertex, 0..1);
                    continue;
                }
                let Some(vb) = &vb else { continue };
                pass.set_vertex_buffer(0, vb.slice(d.vertices.clone()));
                match (&d.indices, &ib) {
                    (Some((range, n)), Some(ib)) => {
                        pass.set_index_buffer(ib.slice(range.clone()), wgpu::IndexFormat::Uint16);
                        pass.draw_indexed(0..*n, 0, 0..1);
                    }
                    _ => pass.draw(0..d.count, 0..1),
                }
            }
        }
        self.flushed_target = target;
        self.queue.submit([enc.finish()]);
        // Keep the op list's and the in-use lists' capacity: they fill the same way every frame.
        let mut ops = ops;
        ops.clear();
        if self.ops.is_empty() {
            self.ops = ops;
        }
        self.geometry_in_use.values_mut().for_each(Vec::clear);
        self.vertex_data.clear();
        self.index_data.clear();
        self.uniforms.clear();
    }

    /// Attaches a window surface: frames are shown there from the next `present` on.
    pub fn attach(
        &mut self,
        window: RawWindowHandle,
        display: Option<RawDisplayHandle>,
    ) -> Result<(), String> {
        if self.window.is_some() {
            return Ok(()); // a re-created device keeps the window's surface
        }
        let surface = make_surface(&self.instance, window, display)?;
        self.attach_made_surface(surface)
    }

    /// Begins anew on another device. A ramp the game set before its window existed stays, and
    /// so does the file for the pipelines.
    fn start_over(&mut self, opened: start::Opened) {
        let (w, h) = self.size;
        let gamma = self.gamma.take();
        let file = self.pipelines.forget_file();
        *self = Self::with_device(self.instance.clone(), opened, w, h);
        self.grade_dirty = gamma.is_some();
        self.gamma = gamma;
        if let Some(f) = file {
            self.pipelines.remember(f);
        }
    }

    /// [`Self::attach`] with the surface already made (on the window's thread).
    fn attach_made_surface(&mut self, surface: wgpu::Surface<'static>) -> Result<(), String> {
        if self.window.is_some() {
            return Ok(());
        }
        // The device must come from an adapter that can present to this surface, so the
        // renderer starts over on that adapter. This happens at `CreateDevice`; resources of an
        // earlier device (the game re-creates its device once its window exists) go with it.
        let opened = start::open(&self.instance, Some(&surface)).map_err(|t| t.to_string())?;
        let (w, h) = self.size;
        self.start_over(opened);
        let mut config = surface
            .get_default_config(&self.adapter, w, h)
            .ok_or_else(|| start::no_way_to_present(&self.adapter))?;
        let caps = surface.get_capabilities(&self.adapter);
        if let Some(f) = caps.formats.iter().find(|f| !f.is_srgb()) {
            config.format = *f;
        }
        config.present_mode = present_mode(crate::tuning::vsync(), &caps.present_modes);
        crate::tuning::set_present_mode(config.present_mode);
        eprintln!(
            "[d3d8] VSync {}: {:?} (this screen offers {:?})",
            if crate::tuning::vsync() { "on" } else { "off" },
            config.present_mode,
            caps.present_modes
        );
        surface.configure(&self.device, &config);
        let (blit, blit_layout) = pipeline::blit(&self.device, config.format, None);
        let (graded, graded_layout) = pipeline::blit_graded(&self.device, config.format);
        // Linear: the back buffer is scaled up into the host window.
        let sampler = self.device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let format = config.format;
        self.panels.unbind();
        self.window = Some(Window {
            surface,
            config,
            blit,
            blit_layout,
            graded,
            graded_layout,
            panels: PanelBlit::new(&self.device, format, &sampler),
            sampler,
        });
        Ok(())
    }

    /// Whether the present pass has anything to do beyond the plain copy.
    fn graded(&self) -> bool {
        self.gamma.is_some() || crate::tuning::grade() != crate::tuning::Grade::default()
    }

    /// Writes the grade's uniform and, when the ramp changed, the ramp table.
    fn update_grade(&mut self) {
        let g = crate::tuning::grade();
        let p = [
            g.brightness as f32 / 100.0,
            g.contrast as f32 / 100.0,
            g.saturation as f32 / 100.0,
            if self.gamma.is_some() { 1.0 } else { 0.0 },
        ];
        self.queue
            .write_buffer(&self.grade_params, 0, &p.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>());
        if let Some(ramp) = self.gamma.as_ref().filter(|_| self.grade_dirty) {
            let to8 = |v: u16| ((u32::from(v) + 128) / 257) as u8;
            let texels: Vec<u8> = (0..256)
                .flat_map(|i| [to8(ramp[i]), to8(ramp[256 + i]), to8(ramp[512 + i]), 255])
                .collect();
            self.queue.write_texture(
                self.grade_lut.as_image_copy(),
                &texels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(1024),
                    rows_per_image: Some(1),
                },
                wgpu::Extent3d {
                    width: 256,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
        }
        self.grade_dirty = false;
    }

    /// The bind group for a graded copy of `src`.
    fn graded_bind_group(
        device: &wgpu::Device,
        grade: (&wgpu::Texture, &wgpu::Buffer),
        layout: &wgpu::BindGroupLayout,
        src: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        let lut = grade.0.create_view(&Default::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("blit graded"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(src),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: grade.1.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&lut),
                },
            ],
        })
    }

    /// The image a window of the back buffer's size shows: the back buffer through the gamma ramp
    /// and colour grade, and the host's panels (what [`Renderer::read_back`] leaves out). For tests.
    pub fn shown_image(&mut self) -> Option<Image> {
        self.flush();
        let (w, h) = self.size;
        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shown"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: COLOR,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let (graded, layout) = pipeline::blit_graded(&self.device, COLOR);
        self.update_grade();
        let sampler = self.device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let src = self.color.create_view(&Default::default());
        let bg = Self::graded_bind_group(
            &self.device,
            (&self.grade_lut, &self.grade_params),
            &layout,
            &src,
            &sampler,
        );
        let panel_blit = PanelBlit::new(&self.device, COLOR, &sampler);
        self.panels.unbind();
        let view = target.create_view(&Default::default());
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shown"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&graded);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
            self.panels
                .draw(&self.device, &panel_blit, &mut pass, (w, h));
        }
        self.panels.unbind();
        self.queue.submit([enc.finish()]);
        self.read_texture(&target, w, h)
    }

    fn show(&mut self) {
        let (w, h) = self.output.unwrap_or(self.size);
        let (vx, vy, vw, vh) = win_api::window::fit_rect(self.size, (w, h));
        let graded = self.graded();
        if graded {
            self.update_grade();
        }
        let Some(win) = &mut self.window else { return };
        if win.config.width != w || win.config.height != h {
            win.config.width = w;
            win.config.height = h;
            win.surface.configure(&self.device, &win.config);
        }
        let frame = match win.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            _ => {
                win.surface.configure(&self.device, &win.config);
                return;
            }
        };
        let view = frame.texture.create_view(&Default::default());
        let src = self.color.create_view(&Default::default());
        let bg = if graded {
            Self::graded_bind_group(
                &self.device,
                (&self.grade_lut, &self.grade_params),
                &win.graded_layout,
                &src,
                &win.sampler,
            )
        } else {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("blit"),
                layout: &win.blit_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&src),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&win.sampler),
                    },
                ],
            })
        };
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("present"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(if graded { &win.graded } else { &win.blit });
            pass.set_viewport(vx as f32, vy as f32, vw as f32, vh as f32, 0.0, 1.0);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
            self.panels
                .draw(&self.device, &win.panels, &mut pass, (w, h));
        }
        self.queue.submit([enc.finish()]);
        self.queue.present(frame);
    }
}

impl WgpuRenderer {
    /// Puts `img` into a host panel at window pixel `at` (a texture of its size, made when the
    /// size changes); `None` clears the panel.
    fn put_panel(&self, slot: &mut Option<Panel>, img: Option<&Image>, at: (u32, u32)) {
        let Some(img) = img.filter(|i| i.w > 0 && i.h > 0) else {
            *slot = None;
            return;
        };
        let size = wgpu::Extent3d {
            width: img.w,
            height: img.h,
            depth_or_array_layers: 1,
        };
        if slot.as_ref().is_none_or(|p| (p.w, p.h) != (img.w, img.h)) {
            let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("overlay"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            *slot = Some(Panel {
                tex,
                w: img.w,
                h: img.h,
                at,
                bind: None,
            });
        }
        if let Some(p) = slot {
            p.at = at;
            self.queue.write_texture(
                p.tex.as_image_copy(),
                &img.rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * img.w),
                    rows_per_image: Some(img.h),
                },
                size,
            );
        }
    }
}

impl Renderer for WgpuRenderer {
    fn set_overlay(&mut self, img: Option<&Image>) {
        let mut slot = self.panels.overlay.take();
        self.put_panel(&mut slot, img, (0, 0));
        self.panels.overlay = slot;
    }

    fn set_counter(&mut self, img: Option<&Image>, x: u32, y: u32) {
        let mut slot = self.panels.counter.take();
        self.put_panel(&mut slot, img, (x, y));
        self.panels.counter = slot;
    }

    fn set_wheel(&mut self, img: Option<&Image>, x: u32, y: u32) {
        let mut slot = self.panels.wheel.take();
        self.put_panel(&mut slot, img, (x, y));
        self.panels.wheel = slot;
    }

    fn set_card(&mut self, img: Option<&Image>, x: u32, y: u32) {
        let mut slot = self.panels.card.take();
        self.put_panel(&mut slot, img, (x, y));
        self.panels.card = slot;
    }

    fn set_output_size(&mut self, w: u32, h: u32) {
        self.output = Some((w.max(1), h.max(1)));
    }

    fn resize(&mut self, w: u32, h: u32) {
        let (w, h) = (w.max(1), h.max(1));
        if (w, h) == self.size {
            return;
        }
        self.flush();
        let (c, cv, dv) = Self::targets(&self.device, w, h);
        (self.color, self.color_view, self.depth_view) = (c, cv, dv);
        if self.samples > 1 {
            self.ms_targets = Some(ms_targets(&self.device, w, h, self.samples));
        }
        self.depth_fresh = true;
        self.size = (w, h);
    }

    fn attach_window(
        &mut self,
        window: RawWindowHandle,
        display: Option<RawDisplayHandle>,
    ) -> Result<(), String> {
        self.attach(window, display)
    }

    fn surface_instance(&self) -> Option<wgpu::Instance> {
        Some(self.instance.clone())
    }

    fn attach_surface(&mut self, surface: wgpu::Surface<'static>) -> Result<(), String> {
        self.attach_made_surface(surface)
    }

    fn create_texture(&mut self, id: u32, desc: TexDesc) {
        self.make_texture(id, desc, 1);
    }

    fn create_cube_texture(&mut self, id: u32, desc: TexDesc) {
        self.make_texture(id, desc, 6);
    }

    fn upload(&mut self, id: u32, level: u32, rect: Rect, pitch: u32, bytes: &[u8]) {
        let Some(t) = self.textures.get(&id) else {
            return;
        };
        let Some((face, level, (lw, lh))) = t.level(level) else {
            return;
        };
        let (x, y) = (rect.x.min(lw), rect.y.min(lh));
        let (w, h) = (rect.w.min(lw - x), rect.h.min(lh - y));
        if w == 0 || h == 0 {
            return;
        }
        let started = std::time::Instant::now();
        let rgba = texture::to_rgba(t.format, w, h, pitch, bytes);
        // Earlier draws must sample the old contents.
        self.flush();
        let t = &self.textures[&id];
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &t.texture,
                mip_level: level,
                origin: wgpu::Origin3d { x, y, z: face },
                aspect: wgpu::TextureAspect::All,
            },
            &rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * w),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        crate::perf::texture_uploaded(rgba.len(), started.elapsed());
    }

    fn write_back_buffer(&mut self, format: u32, rect: Rect, pitch: u32, bytes: &[u8]) {
        let (bw, bh) = self.size;
        let (x, y) = (rect.x.min(bw), rect.y.min(bh));
        let (w, h) = (rect.w.min(bw - x), rect.h.min(bh - y));
        if w == 0 || h == 0 {
            return;
        }
        let rgba = texture::to_rgba(format, rect.w, rect.h, pitch, bytes);
        // Earlier draws land first, as on the real back buffer.
        self.flush();
        self.ms_stale = self.samples > 1;
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.color,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            &rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * rect.w),
                rows_per_image: Some(rect.h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        // A movie writes a frame per Present with no draws, so nothing else submits: without
        // this the queued staging copies pile up (about 90 MB/s at 640x480).
        self.queue.submit([]);
        self.device.poll(wgpu::PollType::Poll).ok();
    }

    fn video_frame(&mut self, format: u32, (w, h): (u32, u32), bytes: &[u8], to: Rect, alone: bool) {
        let pitch = bytes.len() as u32 / h.max(1);
        let rgba = texture::to_rgba(format, w, h, pitch, bytes);
        self.flush();
        self.ms_stale = self.samples > 1;
        let mut frame = self.video.take();
        self.put_panel(&mut frame, Some(&Image { w, h, rgba }), (to.x, to.y));
        let blit = self.video_blit.get_or_insert_with(|| {
            let sampler = self.device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            });
            let (pipeline, layout) = pipeline::blit(&self.device, COLOR, None);
            PanelBlit { pipeline, layout, sampler }
        });
        if let Some(p) = &mut frame {
            let bind = p.binding(&self.device, blit);
            let mut enc = self.device.create_command_encoder(&Default::default());
            {
                let load = if alone { wgpu::LoadOp::Clear(wgpu::Color::BLACK) } else { wgpu::LoadOp::Load };
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("video"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.color_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&blit.pipeline);
                pass.set_viewport(to.x as f32, to.y as f32, to.w as f32, to.h as f32, 0.0, 1.0);
                pass.set_bind_group(0, bind, &[]);
                pass.draw(0..3, 0..1);
            }
            self.queue.submit([enc.finish()]);
            self.device.poll(wgpu::PollType::Poll).ok();
        }
        self.video = frame;
    }

    fn destroy(&mut self, id: u32) {
        self.flush();
        self.textures.remove(&id);
        self.drop_bind_groups_of(id);
    }

    fn set_target(&mut self, target: Option<(u32, u32)>) {
        self.recording_target = target;
        self.ops.push(Op::Target(target));
    }

    fn blur_target(&mut self, dst: (u32, u32), tmp: u32, pairs: u32, falloff: f32) {
        self.ops.push(Op::Blur { dst, tmp, pairs, falloff });
    }

    fn clear(&mut self, flags: u32, color: u32, z: f32, stencil: u32) {
        self.ops.push(Op::Clear {
            flags,
            color,
            z,
            stencil,
        });
    }

    fn draw(&mut self, call: DrawCall) {
        let call = &call;
        if call.stride == 0 || (call.vertices.is_empty() && call.cached.is_none()) {
            return;
        }
        self.back_drawn |= self.recording_target.is_none();
        let pipeline = self.pipeline(&call.state, call.prim);
        let bind_group = self.bind_group(call);
        // Uniforms: WVP (shader-side column-major = D3D row-major transposed), viewport,
        // depth range, TFACTOR, alpha reference.
        let t = &call.transforms;
        let wvp = mul(&mul(&t.world, &t.view), &t.projection);
        let vp = call.viewport;
        let mut u = std::mem::take(&mut self.uniform_scratch);
        u.clear();
        u.extend(wvp);
        u.extend([
            vp.x as f32,
            vp.y as f32,
            vp.w.max(1) as f32,
            vp.h.max(1) as f32,
        ]);
        u.extend([vp.min_z, vp.max_z, 0.0, 0.0]);
        u.extend(color_of(call.tfactor));
        u.extend([(call.alpha_ref & 0xFF) as f32, 0.0, 0.0, 0.0]);
        // Camera space (texture coordinate generation) and the texture matrices, as D3D
        // row-major: WGSL reads them transposed, so `m * v` is D3D's `v * M`.
        u.extend(mul(&t.world, &t.view));
        for tm in &t.texture {
            u.extend(tm);
        }
        push_lighting(&mut u, &call.lighting, &t.view);
        let uniform = self.uniforms.push(&u, UNIFORM_STRIDE as usize);
        self.uniform_scratch = u;

        if let Some(c) = &call.cached {
            let (Some(vb), Some(ib)) = (
                self.geometry.get(&c.vertices),
                self.geometry.get(&c.indices),
            ) else {
                return;
            };
            let cached = CachedDraw {
                vertices: vb.clone(),
                indices: ib.clone(),
                range: c.first_index..c.first_index + c.index_count,
                base_vertex: c.base_vertex,
                format: if c.index32 {
                    wgpu::IndexFormat::Uint32
                } else {
                    wgpu::IndexFormat::Uint16
                },
            };
            for (k, r) in [(c.vertices, &c.vertex_bytes), (c.indices, &c.index_bytes)] {
                self.geometry_in_use.entry(k).or_default().push(r.clone());
            }
            self.ops.push(Op::Draw(Draw {
                pipeline,
                bind_group,
                uniform,
                vertices: 0..0,
                indices: None,
                count: 0,
                viewport: call.viewport,
                cached: Some(cached),
            }));
            return;
        }
        let n_vertices = call.vertices.len() as u32 / call.stride;
        let n = match &call.indices {
            Some(ix) => ix.len() as u32,
            None => n_vertices,
        };
        let vertices = Self::push_aligned(&mut self.vertex_data, &call.vertices);
        let list = list_indices(call.prim, n, call.indices.as_deref());
        let indices = list.map(|ix| {
            let bytes: Vec<u8> = ix.iter().flat_map(|i| i.to_le_bytes()).collect();
            let r = Self::push_aligned(&mut self.index_data, &bytes);
            (r, ix.len() as u32)
        });
        let count = if call.prim == 6 { 0 } else { n };
        self.ops.push(Op::Draw(Draw {
            pipeline,
            bind_group,
            uniform,
            vertices,
            indices,
            count,
            viewport: call.viewport,
            cached: None,
        }));
    }

    fn caches_geometry(&self) -> bool {
        // RS3_GEOCACHE=0: copy every draw's geometry as before (for comparisons).
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var("RS3_GEOCACHE").as_deref() != Ok("0"))
    }

    fn cache_buffer(&mut self, key: u64, size: u64, index: bool) {
        let usage = if index {
            wgpu::BufferUsages::INDEX
        } else {
            wgpu::BufferUsages::VERTEX
        };
        let b = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(if index {
                "guest indices"
            } else {
                "guest vertices"
            }),
            size: size.next_multiple_of(4).max(4),
            // COPY_SRC: `cache_read` (RS3_GEOCHECK) copies it out.
            usage: usage | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        self.geometry.insert(key, b);
    }

    fn cache_write(&mut self, key: u64, offset: u64, bytes: &[u8]) {
        let Some(b) = self.geometry.get(&key) else {
            return;
        };
        let end = offset + bytes.len() as u64;
        if bytes.is_empty() || end > b.size() {
            return;
        }
        // Writes take effect at the next submit, before its draws: if a draw recorded since
        // the last submit reads these bytes, submit it first so it keeps the old ones.
        let overlaps = self
            .geometry_in_use
            .get(&key)
            .is_some_and(|rs| rs.iter().any(|r| r.start < end && offset < r.end));
        if overlaps {
            self.flush();
        }
        let b = self.geometry.get(&key).expect("checked above");
        self.queue.write_buffer(b, offset, bytes);
    }

    fn cache_drop(&mut self, key: u64) {
        self.geometry.remove(&key);
        self.geometry_in_use.remove(&key);
    }

    fn cache_read(&mut self, key: u64) -> Option<Vec<u8>> {
        self.flush();
        let src = self.geometry.get(&key)?.clone();
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("geometry read back"),
            size: src.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(&src, 0, &buf, 0, src.size());
        self.queue.submit([enc.finish()]);
        buf.map_async(wgpu::MapMode::Read, .., |_| {});
        self.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let data = buf.get_mapped_range(..).ok()?.to_vec();
        buf.unmap();
        Some(data)
    }

    fn present(&mut self, visible: bool) {
        self.pipelines.start(&self.blur);
        self.flush();
        if std::mem::take(&mut self.back_drawn) && crate::tuning::smaa() {
            self.run_smaa();
        }
        if visible {
            self.show();
        }
        if !self.late.is_empty() {
            self.collect_late();
        }
        self.lost.check(&self.device);
    }

    fn read_back(&mut self) -> Option<Image> {
        self.flush();
        let (w, h) = self.size;
        self.read_texture(&self.color, w, h)
    }

    fn reads_back_later(&self) -> bool {
        true
    }

    fn read_back_later(&mut self, reply: std::sync::mpsc::Sender<LateImage>) {
        self.flush();
        let (w, h) = self.size;
        let copy = self.copy_out(&self.color, Rect { x: 0, y: 0, w, h });
        let (tell, mapped) = std::sync::mpsc::channel();
        copy.buf.map_async(wgpu::MapMode::Read, .., move |r| {
            tell.send(r.is_ok()).ok();
        });
        let asked = std::time::Instant::now();
        self.late.push(Late { copy, reply, mapped, asked });
    }

    fn read_back_rect(&mut self, rect: Rect) -> Option<Image> {
        let (w, h) = self.size;
        if rect.w == 0 || rect.h == 0 || rect.x + rect.w > w || rect.y + rect.h > h {
            return None;
        }
        self.flush();
        self.read_texture_rect(&self.color, rect)
    }

    fn set_gamma_ramp(&mut self, ramp: Option<Box<[u16; 768]>>) {
        self.gamma = ramp;
        self.grade_dirty = true;
    }

    fn hit_batching(&self) -> bool {
        true
    }

    fn hit_save(&mut self, rect: Rect) {
        self.push_hit_copy(rect, HitCopy::Save);
    }

    fn hit_restore(&mut self, rect: Rect) {
        self.push_hit_copy(rect, HitCopy::Restore);
    }

    fn hit_tile(&mut self, tile: u32, rect: Rect) {
        if tile < crate::renderer::HIT_TILES {
            self.push_hit_copy(rect, |r| HitCopy::Tile(tile, r));
        }
    }

    fn hit_tiles(&mut self, n: u32) -> Option<Vec<u8>> {
        let n = n.min(crate::renderer::HIT_TILES);
        if n == 0 {
            return Some(Vec::new());
        }
        self.flush();
        let per_row = crate::renderer::HIT_ATLAS_SIDE / 8;
        let rect = Rect { x: 0, y: 0, w: n.min(per_row) * 8, h: n.div_ceil(per_row) * 8 };
        let (_, atlas) = self.hit.as_ref()?;
        let img = self.read_texture_rect(atlas, rect)?;
        let mut out = Vec::with_capacity(n as usize * 256);
        for k in 0..n {
            let (x0, y0) = crate::renderer::hit_tile_origin(k);
            for y in y0..y0 + 8 {
                let at = ((y * img.w + x0) * 4) as usize;
                out.extend_from_slice(&img.rgba[at..at + 32]);
            }
        }
        Some(out)
    }
}

impl WgpuRenderer {
    /// Records a hit-test copy of `rect` (cut to the back buffer and to 8x8), making the hit
    /// textures on first use.
    fn push_hit_copy(&mut self, rect: Rect, op: impl FnOnce(Rect) -> HitCopy) {
        let (bw, bh) = self.size;
        if rect.x >= bw || rect.y >= bh {
            return;
        }
        let r = Rect { x: rect.x, y: rect.y, w: rect.w.min(bw - rect.x).min(8), h: rect.h.min(bh - rect.y).min(8) };
        if r.w == 0 || r.h == 0 {
            return;
        }
        if self.hit.is_none() {
            let make = |label, side| {
                self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: COLOR,
                    usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                })
            };
            self.hit = Some((make("hit save slot", 8), make("hit atlas", crate::renderer::HIT_ATLAS_SIDE)));
        }
        self.ops.push(Op::Hit(op(r)));
    }

    /// Encodes a hit-test copy in draw order. A copy into the back buffer (a restore) marks the
    /// multisampled target stale, as a CPU write does.
    fn encode_hit_copy(&mut self, enc: &mut wgpu::CommandEncoder, c: HitCopy) {
        let Some((slot, atlas)) = &self.hit else { return };
        let at = |texture, x, y| wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x, y, z: 0 },
            aspect: wgpu::TextureAspect::All,
        };
        let size = |r: Rect| wgpu::Extent3d { width: r.w, height: r.h, depth_or_array_layers: 1 };
        match c {
            HitCopy::Save(r) => enc.copy_texture_to_texture(at(&self.color, r.x, r.y), at(slot, 0, 0), size(r)),
            HitCopy::Restore(r) => enc.copy_texture_to_texture(at(slot, 0, 0), at(&self.color, r.x, r.y), size(r)),
            HitCopy::Tile(k, r) => {
                let (x, y) = crate::renderer::hit_tile_origin(k);
                enc.copy_texture_to_texture(at(&self.color, r.x, r.y), at(atlas, x, y), size(r));
            }
        }
        if matches!(c, HitCopy::Restore(_)) {
            self.ms_stale = self.samples > 1;
        }
    }

    /// SMAA on the finished back buffer, in place (see [`smaa`]).
    fn run_smaa(&mut self) {
        let smaa = self
            .smaa
            .get_or_insert_with(|| smaa::Smaa::new(&self.device, &self.queue, COLOR));
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("smaa"),
        });
        smaa.apply(&self.device, &mut enc, &mut self.color, &mut self.color_view);
        self.queue.submit([enc.finish()]);
        smaa.submitted();
    }

    /// An RGBA8 texture's pixels (it needs `COPY_SRC`).
    fn read_texture(&self, tex: &wgpu::Texture, w: u32, h: u32) -> Option<Image> {
        self.read_texture_rect(tex, Rect { x: 0, y: 0, w, h })
    }

    /// `rect` of an RGBA8 texture (it needs `COPY_SRC`).
    fn read_texture_rect(&self, tex: &wgpu::Texture, rect: Rect) -> Option<Image> {
        let copy = self.copy_out(tex, rect);
        copy.buf.map_async(wgpu::MapMode::Read, .., |_| {});
        self.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        copy.image()
    }

    /// Hands over the read-backs the GPU is done with; never waits for it.
    fn collect_late(&mut self) {
        self.device.poll(wgpu::PollType::Poll).ok();
        for late in std::mem::take(&mut self.late) {
            match late.mapped.try_recv() {
                Ok(true) => {
                    let copy = late.copy;
                    late.reply.send(Box::new(move || copy.image())).ok();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) if late.asked.elapsed() < LATE_LIMIT => {
                    self.late.push(late);
                }
                _ => {}
            }
        }
    }

    /// Submits a copy of `rect` of an RGBA8 texture into a buffer to map.
    fn copy_out(&self, tex: &wgpu::Texture, rect: Rect) -> Copied {
        let Rect { x, y, w, h } = rect;
        let row = (4 * w).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("read back"),
            size: u64::from(row * h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([enc.finish()]);
        Copied { buf, row, w, h }
    }
}

/// The x of the F10 dev panel: centred in a window `win_w` wide (left edge when it is wider).
fn overlay_x(win_w: u32, panel_w: u32) -> u32 {
    win_w.saturating_sub(panel_w) / 2
}

#[cfg(test)]
mod overlay_place_tests {
    use super::overlay_x;

    #[test]
    fn the_dev_panel_is_centred_and_never_off_the_left_edge() {
        assert_eq!(overlay_x(1920, 1224), 348);
        assert_eq!(overlay_x(1280, 1280), 0);
        assert_eq!(overlay_x(800, 1224), 0, "a panel wider than the window starts at the left edge");
    }
}
