//! D3D8 render state to wgpu pipeline state, samplers, and the present blit.

use crate::state::StateKey;

use super::shader::fvf_layout;

/// Topology per `D3DPRIMITIVETYPE`; fans are drawn as indexed lists.
pub(crate) fn topology_code(prim: u32) -> u32 {
    match prim {
        1 => 1,
        2 => 2,
        3 => 3,
        5 => 5,
        _ => 4,
    }
}

fn topology(code: u32) -> wgpu::PrimitiveTopology {
    match code {
        1 => wgpu::PrimitiveTopology::PointList,
        2 => wgpu::PrimitiveTopology::LineList,
        3 => wgpu::PrimitiveTopology::LineStrip,
        5 => wgpu::PrimitiveTopology::TriangleStrip,
        _ => wgpu::PrimitiveTopology::TriangleList,
    }
}

fn rs(key: &StateKey, s: u32) -> u32 {
    key.render(s).unwrap_or(0)
}

/// `D3DRS_ZBIAS` (0..=16, larger pulls coplanar geometry toward the viewer) as a depth bias.
///
/// Same mapping as DXVK's d3d8 layer (`ZBIAS_SCALE = -1/65535`, written for a D16 buffer): the
/// bias is `-n / 65535` of the depth range. wgpu's constant bias counts the depth format's
/// smallest steps, 2^-24 for the 24-bit buffer, so one ZBIAS step is `-2^24 / 65535` (about
/// 256) steps. Negative moves toward the viewer. 0 is no bias; values above 16 are clamped.
pub(crate) fn depth_bias(zbias: u32) -> wgpu::DepthBiasState {
    let n = zbias.min(16) as i32;
    wgpu::DepthBiasState {
        constant: -(n * 256),
        slope_scale: 0.0,
        clamp: 0.0,
    }
}

/// [`depth_bias`] for a pipeline of topology code `topo` ([`topology_code`]): none for points
/// and lines (1 to 3), which wgpu rejects with any bias set.
pub(crate) fn depth_bias_for(zbias: u32, topo: u32) -> wgpu::DepthBiasState {
    if (1..=3).contains(&topo) {
        wgpu::DepthBiasState::default()
    } else {
        depth_bias(zbias)
    }
}

fn blend_factor(b: u32) -> wgpu::BlendFactor {
    use wgpu::BlendFactor as F;
    match b {
        1 => F::Zero,
        3 => F::Src,
        4 => F::OneMinusSrc,
        5 | 12 => F::SrcAlpha,
        6 | 13 => F::OneMinusSrcAlpha,
        7 => F::DstAlpha,
        8 => F::OneMinusDstAlpha,
        9 => F::Dst,
        10 => F::OneMinusDst,
        11 => F::SrcAlphaSaturated,
        _ => F::One,
    }
}

fn blend_op(o: u32) -> wgpu::BlendOperation {
    match o {
        2 => wgpu::BlendOperation::Subtract,
        3 => wgpu::BlendOperation::ReverseSubtract,
        4 => wgpu::BlendOperation::Min,
        5 => wgpu::BlendOperation::Max,
        _ => wgpu::BlendOperation::Add,
    }
}

pub(crate) fn compare(f: u32) -> wgpu::CompareFunction {
    use wgpu::CompareFunction as C;
    match f {
        1 => C::Never,
        2 => C::Less,
        3 => C::Equal,
        4 => C::LessEqual,
        5 => C::Greater,
        6 => C::NotEqual,
        7 => C::GreaterEqual,
        _ => C::Always,
    }
}

/// What a pipeline takes from the state beside the shader.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Shape {
    fvf: u32,
    /// The topology code ([`topology_code`]).
    topo: u32,
    blend: Option<wgpu::BlendState>,
    write_mask: wgpu::ColorWrites,
    cull_mode: Option<wgpu::Face>,
    depth_write: bool,
    depth_compare: wgpu::CompareFunction,
    bias: wgpu::DepthBiasState,
}

impl Shape {
    pub(crate) fn of(key: &StateKey, topo: u32) -> Self {
        let blend = (rs(key, 27) != 0).then(|| {
            let c = wgpu::BlendComponent {
                src_factor: blend_factor(rs(key, 19)),
                dst_factor: blend_factor(rs(key, 20)),
                operation: blend_op(rs(key, 171)),
            };
            wgpu::BlendState { color: c, alpha: c }
        });
        // The back buffer is X8R8G8B8: it stores no alpha, so alpha stays 1.0 (as DESTALPHA reads).
        let mask = rs(key, 168);
        let mut write_mask = wgpu::ColorWrites::empty();
        for (bit, w) in [
            (1, wgpu::ColorWrites::RED),
            (2, wgpu::ColorWrites::GREEN),
            (4, wgpu::ColorWrites::BLUE),
        ] {
            if mask & bit != 0 {
                write_mask |= w;
            }
        }
        let z = rs(key, 7) != 0;
        // D3D's front faces are clockwise on screen; wgpu also judges winding in framebuffer
        // (y-down) space. CULL_CW (2) culls the front faces, CULL_CCW (3) the back ones.
        let cull_mode = match rs(key, 22) {
            2 => Some(wgpu::Face::Front),
            3 => Some(wgpu::Face::Back),
            _ => None,
        };
        Self {
            fvf: key.fvf,
            topo,
            blend,
            write_mask,
            cull_mode,
            depth_write: z && rs(key, 14) != 0,
            depth_compare: if z { compare(rs(key, 23)) } else { wgpu::CompareFunction::Always },
            bias: depth_bias_for(rs(key, 47), topo),
        }
    }
}

pub(crate) fn build(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    shape: &Shape,
    color: wgpu::TextureFormat,
    depth: wgpu::TextureFormat,
    samples: u32,
) -> wgpu::RenderPipeline {
    let topo = shape.topo;
    let l = fvf_layout(shape.fvf);
    let mut attrs = vec![wgpu::VertexAttribute {
        format: if l.rhw {
            wgpu::VertexFormat::Float32x4
        } else {
            wgpu::VertexFormat::Float32x3
        },
        offset: 0,
        shader_location: 0,
    }];
    if let Some(o) = l.diffuse {
        attrs.push(wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Unorm8x4,
            offset: u64::from(o),
            shader_location: 1,
        });
    }
    if let Some(o) = l.specular {
        attrs.push(wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Unorm8x4,
            offset: u64::from(o),
            shader_location: 2,
        });
    }
    if let Some(o) = l.normal {
        attrs.push(wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: u64::from(o),
            shader_location: 11,
        });
    }
    for (i, &(o, n)) in l.tex.iter().enumerate() {
        let format = match n {
            1 => wgpu::VertexFormat::Float32,
            2 => wgpu::VertexFormat::Float32x2,
            3 => wgpu::VertexFormat::Float32x3,
            _ => wgpu::VertexFormat::Float32x4,
        };
        attrs.push(wgpu::VertexAttribute {
            format,
            offset: u64::from(o),
            shader_location: 3 + i as u32,
        });
    }
    let buffers = [Some(wgpu::VertexBufferLayout {
        array_stride: u64::from(l.stride),
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &attrs,
    })];
    let strip = topo == 3 || topo == 5;
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("fixed function"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &buffers,
        },
        primitive: wgpu::PrimitiveState {
            topology: topology(topo),
            strip_index_format: strip.then_some(wgpu::IndexFormat::Uint16),
            front_face: wgpu::FrontFace::Cw,
            cull_mode: shape.cull_mode,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: depth,
            depth_write_enabled: Some(shape.depth_write),
            depth_compare: Some(shape.depth_compare),
            stencil: Default::default(),
            bias: shape.bias,
        }),
        multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: color,
                blend: shape.blend,
                write_mask: shape.write_mask,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// A stage's sampler state, reduced to what the GPU sampler can tell apart: address U/V (as
/// 0 wrap, 1 mirror, 2 clamp), whether min, mag and mip filtering are linear, and the
/// anisotropy level. Every raw D3D value maps into this small set, so the sampler cache stays
/// bounded (at most 3 * 3 * 2 * 2 * 2 * 16 entries).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SamplerKey {
    u: u8,
    v: u8,
    mag_linear: bool,
    min_linear: bool,
    /// 0 no mip chain, 1 nearest mip, 2 linear mip.
    mip: u8,
    aniso: u8,
}

impl SamplerKey {
    /// Stage `s` of a draw. `forced` is the `anisotropy` client setting (0 or 1: not forced).
    pub(crate) fn from_stage(key: &StateKey, s: usize, forced: u32) -> Self {
        let g = |t| key.stage(s, t).unwrap_or(0);
        Self::from_raw([g(13), g(14), g(16), g(17), g(18)], g(21), forced)
    }

    /// From raw `D3DTSS` values `[ADDRESSU, ADDRESSV, MAGFILTER, MINFILTER, MIPFILTER]`, the
    /// stage's `MAXANISOTROPY` and the forced level.
    ///
    /// wgpu allows anisotropy only when min, mag and mip filters are all linear, so a stage
    /// with a point filter or no mip chain stays isotropic. A forced level of 2 or more
    /// replaces the game's own request; the game's request (`D3DTEXF_ANISOTROPIC` min or mag
    /// filter, at its `MAXANISOTROPY`) counts when nothing is forced.
    pub(crate) fn from_raw(raw: [u32; 5], max_aniso: u32, forced: u32) -> Self {
        let [u, v, mag, min, mip] = raw;
        let address = |a: u32| match a {
            2 | 5 => 1,
            3 | 4 => 2,
            _ => 0,
        };
        let (mag_linear, min_linear) = (mag >= 2, min >= 2);
        let mip = match mip {
            0 => 0,
            1 => 1,
            _ => 2,
        };
        let asked = if forced >= 2 {
            forced
        } else if mag == 3 || min == 3 {
            max_aniso
        } else {
            1
        };
        let aniso = if mag_linear && min_linear && mip == 2 {
            asked.clamp(1, 16) as u8
        } else {
            1
        };
        Self {
            u: address(u),
            v: address(v),
            mag_linear,
            min_linear,
            mip,
            aniso,
        }
    }

    /// The anisotropy level the sampler will use (1: off).
    pub(crate) fn anisotropy(self) -> u32 {
        u32::from(self.aniso)
    }

    pub(crate) fn create(self, device: &wgpu::Device) -> wgpu::Sampler {
        let address = |a: u8| match a {
            1 => wgpu::AddressMode::MirrorRepeat,
            2 => wgpu::AddressMode::ClampToEdge,
            _ => wgpu::AddressMode::Repeat,
        };
        let filter = |linear: bool| {
            if linear {
                wgpu::FilterMode::Linear
            } else {
                wgpu::FilterMode::Nearest
            }
        };
        device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("d3d sampler"),
            address_mode_u: address(self.u),
            address_mode_v: address(self.v),
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: filter(self.mag_linear),
            min_filter: filter(self.min_linear),
            mipmap_filter: if self.mip >= 2 {
                wgpu::MipmapFilterMode::Linear
            } else {
                wgpu::MipmapFilterMode::Nearest
            },
            lod_min_clamp: 0.0,
            lod_max_clamp: if self.mip == 0 { 0.0 } else { 32.0 },
            anisotropy_clamp: u16::from(self.aniso),
            ..Default::default()
        })
    }
}

const BLIT: &str = "
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var smp: sampler;
struct V { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> }
@vertex fn vs(@builtin(vertex_index) i: u32) -> V {
  let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
  return V(vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0), uv);
}
@fragment fn fs(v: V) -> @location(0) vec4<f32> {
  return vec4<f32>(textureSample(src, smp, v.uv).rgb, 1.0);
}
// The host overlay: the panel's own alpha (straight), blended over the window.
@fragment fn fs_over(v: V) -> @location(0) vec4<f32> {
  return textureSample(src, smp, v.uv);
}
// The window copy with the game's gamma ramp and the colour grade. g.p is (brightness,
// contrast, saturation, ramp on); `lut` holds the ramp as 256 texels (red, green, blue).
struct G { p: vec4<f32> }
@group(0) @binding(2) var<uniform> g: G;
@group(0) @binding(3) var lut: texture_2d<f32>;
@fragment fn fs_grade(v: V) -> @location(0) vec4<f32> {
  var c = textureSample(src, smp, v.uv).rgb;
  if (g.p.w > 0.5) {
    let i = vec3<i32>(clamp(round(c * 255.0), vec3<f32>(0.0), vec3<f32>(255.0)));
    c = vec3<f32>(
      textureLoad(lut, vec2<i32>(i.x, 0), 0).r,
      textureLoad(lut, vec2<i32>(i.y, 0), 0).g,
      textureLoad(lut, vec2<i32>(i.z, 0), 0).b);
  }
  // Brightness, then contrast, then saturation (the reference's order).
  c = c * g.p.x;
  c = (c - vec3<f32>(0.5)) * g.p.y + vec3<f32>(0.5);
  let luma = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
  c = mix(vec3<f32>(luma), c, g.p.z);
  return vec4<f32>(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}";

/// A full-screen copy of the back buffer to the window surface.
/// The window copy: a full-viewport triangle sampling one texture, opaque or alpha-blended
/// (the host overlay).
pub(crate) fn blit(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout) {
    blit_with(device, format, blend, false)
}

/// The window copy through the gamma ramp and colour grade: bindings 0 and 1 as [`blit`], 2 the
/// grade's uniform (16 bytes) and 3 the ramp table (256x1 RGBA8).
pub(crate) fn blit_graded(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout) {
    blit_with(device, format, None, true)
}

fn blit_with(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
    graded: bool,
) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout) {
    let mut entries = vec![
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
    ];
    if graded {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 2,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(16),
            },
            count: None,
        });
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 3,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        });
    }
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("blit"),
        entries: &entries,
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("blit"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("blit"),
        source: wgpu::ShaderSource::Wgsl(BLIT.into()),
    });
    let p = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("blit"),
        layout: Some(&layout),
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
            entry_point: Some(if graded {
                "fs_grade"
            } else if blend.is_some() {
                "fs_over"
            } else {
                "fs"
            }),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });
    (p, bgl)
}

#[cfg(test)]
mod sampler_tests {
    use super::SamplerKey;
    use std::collections::HashSet;

    // D3DTEXF_*: 1 point, 2 linear, 3 anisotropic. Address 1 wrap.
    const POINT: u32 = 1;
    const LINEAR: u32 = 2;
    const ANISO: u32 = 3;

    fn key(mag: u32, min: u32, mip: u32, max_aniso: u32, forced: u32) -> SamplerKey {
        SamplerKey::from_raw([1, 1, mag, min, mip], max_aniso, forced)
    }

    #[test]
    fn the_games_anisotropic_request_is_honoured() {
        assert_eq!(key(ANISO, ANISO, LINEAR, 8, 0).anisotropy(), 8);
        assert_eq!(key(LINEAR, ANISO, LINEAR, 4, 0).anisotropy(), 4);
        // Beyond the cap of 16.
        assert_eq!(key(ANISO, ANISO, LINEAR, 64, 0).anisotropy(), 16);
        // Plain linear filtering stays isotropic, whatever MAXANISOTROPY says.
        assert_eq!(key(LINEAR, LINEAR, LINEAR, 16, 0).anisotropy(), 1);
    }

    #[test]
    fn the_forced_level_overrides_where_filters_are_linear() {
        assert_eq!(key(LINEAR, LINEAR, LINEAR, 1, 16).anisotropy(), 16);
        assert_eq!(key(LINEAR, LINEAR, LINEAR, 1, 4).anisotropy(), 4);
        // It wins over the game's own request too.
        assert_eq!(key(ANISO, ANISO, LINEAR, 2, 16).anisotropy(), 16);
        // 0 and 1 are off: the game's request stands.
        assert_eq!(key(LINEAR, LINEAR, LINEAR, 1, 0).anisotropy(), 1);
        assert_eq!(key(LINEAR, LINEAR, LINEAR, 1, 1).anisotropy(), 1);
        assert_eq!(key(ANISO, ANISO, LINEAR, 8, 1).anisotropy(), 8);
    }

    #[test]
    fn anisotropy_needs_linear_min_mag_and_mip() {
        assert_eq!(key(POINT, LINEAR, LINEAR, 1, 16).anisotropy(), 1);
        assert_eq!(key(LINEAR, POINT, LINEAR, 1, 16).anisotropy(), 1);
        assert_eq!(key(LINEAR, LINEAR, POINT, 1, 16).anisotropy(), 1);
        // No mip chain (mip filter NONE): UI and sprites stay as they were.
        assert_eq!(key(LINEAR, LINEAR, 0, 1, 16).anisotropy(), 1);
    }

    #[test]
    fn the_sampler_cache_is_bounded() {
        // Every raw value the game could send maps into a small set of keys.
        let mut keys = HashSet::new();
        for u in [0u32, 1, 2, 3, 4, 5, 6, 200, 70_000, u32::MAX] {
            for f in [0u32, 1, 2, 3, 4, 255, 256, 257, 70_000, u32::MAX] {
                for a in [0u32, 1, 2, 8, 16, 17, 255, 256, u32::MAX] {
                    for forced in [0u32, 1, 2, 16, 4000] {
                        keys.insert(SamplerKey::from_raw([u, u, f, f, f], a, forced));
                        keys.insert(SamplerKey::from_raw([u, 1, f, 1, 2], a, forced));
                    }
                }
            }
        }
        // 3 address modes squared, 2 mag, 2 min, 2 mip and 16 levels, at most.
        assert!(keys.len() <= 3 * 3 * 2 * 2 * 2 * 16, "{} keys", keys.len());
    }
}

#[cfg(test)]
mod zbias_tests {
    use super::depth_bias;

    #[test]
    fn zero_is_no_bias() {
        let b = depth_bias(0);
        assert_eq!((b.constant, b.slope_scale, b.clamp), (0, 0.0, 0.0));
    }

    #[test]
    fn each_step_pulls_toward_the_viewer() {
        assert_eq!(depth_bias(1).constant, -256);
        assert_eq!(depth_bias(8).constant, -2048);
        assert_eq!(depth_bias(16).constant, -4096);
        assert!((1..16).all(|n| depth_bias(n + 1).constant < depth_bias(n).constant));
    }

    #[test]
    fn out_of_range_clamps_to_16() {
        assert_eq!(depth_bias(1000), depth_bias(16));
    }

    #[test]
    fn points_and_lines_get_no_depth_bias() {
        // wgpu rejects any depth bias on a point or line pipeline.
        for topo in [1, 2, 3] {
            assert_eq!(super::depth_bias_for(8, topo), wgpu::DepthBiasState::default(), "topology {topo}");
        }
        assert_eq!(super::depth_bias_for(8, 4).constant, -2048);
        assert_eq!(super::depth_bias_for(8, 5).constant, -2048);
    }
}
