//! SMAA 1x on the finished back buffer (`smaa.wgsl`), run at Present like EnhancedRS3's: after
//! the HUD and menus, before the colour grade and the gamma ramp of the window copy.
//!
//! No copy of the frame is made: the last pass reads the back buffer and writes a spare texture
//! of the same kind, and the two then trade places, so the renderer's back buffer is the
//! antialiased frame (a read-back after Present sees it) and the old one is the next frame's
//! spare.
//!
//! `RS3_SMAA_TIMING=1` measures the passes on the GPU with timestamp queries (when the adapter
//! has them) into [`crate::tuning::smaa_gpu_ns`]; it is off by default, as reading the queries
//! back costs a little CPU each frame.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use wgpu::util::DeviceExt;

const SHADER: &str = include_str!("smaa.wgsl");
/// The area table, 160x560 RG8 (rows top to bottom).
const AREA: &[u8] = include_bytes!("smaa_area.bin");
/// The search table, 64x16 R8.
const SEARCH: &[u8] = include_bytes!("smaa_search.bin");

const EDGES: wgpu::TextureFormat = wgpu::TextureFormat::Rg8Unorm;
const WEIGHTS: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Whether `RS3_SMAA_TIMING=1` (read once).
pub(crate) fn timing_wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("RS3_SMAA_TIMING").as_deref() == Ok("1"))
}

/// The size-dependent textures and the bind groups that read them.
struct Targets {
    size: (u32, u32),
    edges: wgpu::TextureView,
    weights: wgpu::TextureView,
    spare: wgpu::Texture,
    spare_view: wgpu::TextureView,
    weights_bg: wgpu::BindGroup,
    /// The edge and blend passes' bind groups for each texture that has been the back buffer
    /// (two: the back buffer and the spare take turns).
    by_source: Vec<(wgpu::Texture, wgpu::BindGroup, wgpu::BindGroup)>,
}

/// Where the timestamp read-back stands. One measurement is in flight at a time: queries are
/// recorded only when none is, and the read buffer is mapped once per measurement (a second
/// `map_async` while one is pending is a wgpu validation error).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct ReadBack {
    /// Queries were resolved into the read buffer and not yet collected.
    pending: bool,
    /// `map_async` was issued for them and has not been collected.
    mapping: bool,
}

impl ReadBack {
    /// Whether this frame may write and resolve the queries.
    fn can_record(self) -> bool {
        !self.pending
    }

    fn recorded(&mut self) {
        self.pending = true;
    }

    /// Whether the read buffer should be mapped now (after the submit that resolved into it).
    fn should_map(self) -> bool {
        self.pending && !self.mapping
    }

    fn map_started(&mut self) {
        self.mapping = true;
    }

    /// Whether there is a map whose result to wait for.
    fn waiting(self) -> bool {
        self.mapping
    }

    /// The map finished (read and unmapped, or failed): the next frame may record again.
    fn collected(&mut self) {
        *self = Self::default();
    }
}

/// The map callback's result: not back yet, mapped, or failed.
const MAP_WAIT: u8 = 0;
const MAP_OK: u8 = 1;
const MAP_FAILED: u8 = 2;

/// Timestamp queries around the passes.
struct Timing {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
    state: ReadBack,
    /// Set by the map callback ([`MAP_WAIT`], [`MAP_OK`], [`MAP_FAILED`]).
    map_result: Arc<AtomicU8>,
    period_ns: f32,
}

/// What does not change with the frame size.
struct Passes {
    edges: wgpu::RenderPipeline,
    weights: wgpu::RenderPipeline,
    blend: wgpu::RenderPipeline,
    area: wgpu::TextureView,
    search: wgpu::TextureView,
    linear: wgpu::Sampler,
    point: wgpu::Sampler,
}

pub(crate) struct Smaa {
    passes: Passes,
    targets: Option<Targets>,
    timing: Option<Timing>,
}

fn table(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    (w, h): (u32, u32),
    format: wgpu::TextureFormat,
    data: &[u8],
) -> wgpu::TextureView {
    device
        .create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            data,
        )
        .create_view(&Default::default())
}

fn target(
    device: &wgpu::Device,
    label: &str,
    (w, h): (u32, u32),
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

fn pass<'e>(
    enc: &'e mut wgpu::CommandEncoder,
    label: &str,
    view: &wgpu::TextureView,
    timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
) -> wgpu::RenderPass<'e> {
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                // Every pass writes every pixel; clearing spares loading the old contents.
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: timestamps,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

impl Smaa {
    /// The pipelines and lookup tables. `color` is the back buffer's format.
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        color: wgpu::TextureFormat,
    ) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("smaa"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = |entry: &str, format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let sampler = |filter: wgpu::FilterMode| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("smaa"),
                mag_filter: filter,
                min_filter: filter,
                ..Default::default()
            })
        };
        let timing = (timing_wanted()
            && device.features().contains(wgpu::Features::TIMESTAMP_QUERY))
        .then(|| Timing {
            set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("smaa"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolve: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("smaa timestamps"),
                size: 16,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            read: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("smaa timestamps read"),
                size: 16,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            state: ReadBack::default(),
            map_result: Arc::new(AtomicU8::new(MAP_WAIT)),
            period_ns: queue.get_timestamp_period(),
        });
        if timing_wanted() && timing.is_none() {
            eprintln!("smaa: RS3_SMAA_TIMING=1 but the GPU has no timestamp queries");
        }
        Self {
            passes: Passes {
                edges: pipeline("fs_edges", EDGES),
                weights: pipeline("fs_weights", WEIGHTS),
                blend: pipeline("fs_blend", color),
                area: table(
                    device,
                    queue,
                    "smaa area",
                    (160, 560),
                    wgpu::TextureFormat::Rg8Unorm,
                    AREA,
                ),
                search: table(
                    device,
                    queue,
                    "smaa search",
                    (64, 16),
                    wgpu::TextureFormat::R8Unorm,
                    SEARCH,
                ),
                linear: sampler(wgpu::FilterMode::Linear),
                point: sampler(wgpu::FilterMode::Nearest),
            },
            targets: None,
            timing,
        }
    }
}

impl Passes {
    /// The size-dependent set for `color` (made or remade when the size changes), with the
    /// bind groups that read `color`.
    fn targets<'t>(
        &self,
        slot: &'t mut Option<Targets>,
        device: &wgpu::Device,
        color: &wgpu::Texture,
    ) -> &'t mut Targets {
        let size = (color.width(), color.height());
        if slot.as_ref().is_none_or(|t| t.size != size) {
            let rt = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let edges =
                target(device, "smaa edges", size, EDGES, rt).create_view(&Default::default());
            let weights =
                target(device, "smaa weights", size, WEIGHTS, rt).create_view(&Default::default());
            let spare = target(device, "back buffer", size, color.format(), color.usage());
            let spare_view = spare.create_view(&Default::default());
            let weights_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("smaa weights"),
                layout: &self.weights.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&edges),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&self.area),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&self.search),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::Sampler(&self.linear),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::Sampler(&self.point),
                    },
                ],
            });
            *slot = Some(Targets {
                size,
                edges,
                weights,
                spare,
                spare_view,
                weights_bg,
                by_source: Vec::with_capacity(2),
            });
        }
        let t = slot.as_mut().expect("just made");
        if !t.by_source.iter().any(|(tex, _, _)| tex == color) {
            // Only the back buffer and the spare ever come here; anything else is stale.
            t.by_source.retain(|(tex, _, _)| *tex == t.spare);
            let view = color.create_view(&Default::default());
            let edges_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("smaa edges"),
                layout: &self.edges.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::Sampler(&self.point),
                    },
                ],
            });
            let blend_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("smaa blend"),
                layout: &self.blend.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(&t.weights),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::Sampler(&self.linear),
                    },
                ],
            });
            t.by_source.push((color.clone(), edges_bg, blend_bg));
        }
        t
    }
}

impl Smaa {
    /// Records SMAA of `color` into `enc`; afterwards `color` and `view` are the antialiased
    /// frame (the old texture is kept as the next frame's spare).
    pub(crate) fn apply(
        &mut self,
        device: &wgpu::Device,
        enc: &mut wgpu::CommandEncoder,
        color: &mut wgpu::Texture,
        view: &mut wgpu::TextureView,
    ) {
        self.collect_timing(device);
        let timed = self.timing.as_ref().filter(|t| t.state.can_record()).map(|t| &t.set);
        let p = &self.passes;
        let (edges_p, weights_p, blend_p) = (&p.edges, &p.weights, &p.blend);
        let t = p.targets(&mut self.targets, device, color);
        let (_, edges_bg, blend_bg) = t
            .by_source
            .iter()
            .find(|(tex, _, _)| tex == color)
            .expect("made by targets");
        {
            let mut p = pass(
                enc,
                "smaa edges",
                &t.edges,
                timed.map(|set| wgpu::RenderPassTimestampWrites {
                    query_set: set,
                    beginning_of_pass_write_index: Some(0),
                    end_of_pass_write_index: None,
                }),
            );
            p.set_pipeline(edges_p);
            p.set_bind_group(0, edges_bg, &[]);
            p.draw(0..3, 0..1);
        }
        {
            let mut p = pass(enc, "smaa weights", &t.weights, None);
            p.set_pipeline(weights_p);
            p.set_bind_group(0, &t.weights_bg, &[]);
            p.draw(0..3, 0..1);
        }
        {
            let mut p = pass(
                enc,
                "smaa blend",
                &t.spare_view,
                timed.map(|set| wgpu::RenderPassTimestampWrites {
                    query_set: set,
                    beginning_of_pass_write_index: None,
                    end_of_pass_write_index: Some(1),
                }),
            );
            p.set_pipeline(blend_p);
            p.set_bind_group(0, blend_bg, &[]);
            p.draw(0..3, 0..1);
        }
        std::mem::swap(color, &mut t.spare);
        std::mem::swap(view, &mut t.spare_view);
        if let Some(tm) = self.timing.as_mut().filter(|t| t.state.can_record()) {
            enc.resolve_query_set(&tm.set, 0..2, &tm.resolve, 0);
            enc.copy_buffer_to_buffer(&tm.resolve, 0, &tm.read, 0, 16);
            tm.state.recorded();
        }
        crate::tuning::count_smaa_frame();
    }

    /// After the encoder from [`Self::apply`] is submitted: starts reading the timestamps back.
    pub(crate) fn submitted(&mut self) {
        if let Some(tm) = self.timing.as_mut().filter(|t| t.state.should_map()) {
            let result = tm.map_result.clone();
            result.store(MAP_WAIT, Ordering::Release);
            tm.read.map_async(wgpu::MapMode::Read, .., move |r| {
                result.store(if r.is_ok() { MAP_OK } else { MAP_FAILED }, Ordering::Release);
            });
            tm.state.map_started();
        }
    }

    /// Records a finished measurement, if one has come back.
    fn collect_timing(&mut self, device: &wgpu::Device) {
        let Some(tm) = self.timing.as_mut().filter(|t| t.state.waiting()) else {
            return;
        };
        device.poll(wgpu::PollType::Poll).ok();
        match tm.map_result.load(Ordering::Acquire) {
            MAP_WAIT => return,
            MAP_FAILED => {
                // Nothing is mapped: drop this measurement and take the next one.
                tm.state.collected();
                return;
            }
            _ => {}
        }
        if let Ok(data) = tm.read.get_mapped_range(..) {
            let t0 = u64::from_le_bytes(data[0..8].try_into().expect("8 bytes"));
            let t1 = u64::from_le_bytes(data[8..16].try_into().expect("8 bytes"));
            drop(data);
            if t1 > t0 {
                crate::tuning::record_smaa_gpu_ns(
                    ((t1 - t0) as f64 * f64::from(tm.period_ns)) as u64,
                );
            }
        }
        tm.read.unmap();
        tm.state.collected();
    }
}

#[cfg(test)]
mod tests {
    use super::ReadBack;

    #[test]
    fn the_read_buffer_is_mapped_once_per_measurement() {
        let mut s = ReadBack::default();
        assert!(s.can_record() && !s.should_map() && !s.waiting());
        s.recorded();
        assert!(s.should_map());
        s.map_started();
        // The GPU lags: frames go by before the map comes back. No new queries, and above all
        // no second map of the same buffer.
        for _ in 0..5 {
            assert!(!s.can_record(), "queries recorded over an unread result");
            assert!(!s.should_map(), "a second map_async while one is pending");
            assert!(s.waiting());
        }
        s.collected();
        assert_eq!(s, ReadBack::default());
        assert!(s.can_record());
    }
}
