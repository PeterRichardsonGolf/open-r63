//! `IDirect3D8`, `IDirect3DDevice8` and resources as host COM objects (vtables in D3D8 order;
//! unimplemented methods are named traps `com:<iface>!<method>`).


use win_api::com::{self, add_ref, no_interface, release};
use x86_jit::{ExecError, HostFn, HostRet, Machine};

use crate::caps;
use crate::renderer::{DrawCall, Light, Lighting, Material, Rect, TexDesc, face_level};
use crate::state::{StateKey, fvf_stride, vertex_count};
use crate::{D3dState, st};

type Method = (&'static str, Option<HostFn>);

const D3D_OK: u32 = 0;
const D3DERR_INVALIDCALL: u32 = 0x8876_086C;
const D3DERR_NOTAVAILABLE: u32 = 0x8876_086A;
const D3DFMT_P8: u32 = 41;

/// Formats the device accepts (`D3DFORMAT`).
pub(crate) const FORMATS: &[u32] = &[
    21,
    22,
    23,
    24,
    25,
    26,
    28,
    41,
    50,
    51,
    71,
    75,
    77,
    80,
    0x3154_5844,
    0x3254_5844,
    0x3354_5844,
    0x3454_5844,
    0x3554_5844,
];

/// Bytes per texel, or `(block bytes, 4x4 blocks)` for DXT.
pub(crate) fn layout(format: u32) -> (u32, bool) {
    match format {
        0x3154_5844 => (8, true),
        0x3254_5844..=0x3554_5844 => (16, true),
        21 | 22 => (4, false),
        23..=26 | 51 => (2, false),
        _ => (1, false),
    }
}

/// `(pitch, rows)` of one level.
fn level_shape(format: u32, w: u32, h: u32) -> (u32, u32) {
    match layout(format) {
        (b, true) => (w.div_ceil(4) * b, h.div_ceil(4)),
        (b, false) => (w * b, h),
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Level {
    pub ptr: u32,
    pub pitch: u32,
    pub w: u32,
    pub h: u32,
    pub lock: Option<Rect>,
}

#[derive(Debug, Clone)]
pub(crate) enum Resource {
    Texture {
        desc: TexDesc,
        levels: Vec<Level>,
    },
    Buffer {
        ptr: u32,
        len: u32,
        fvf_or_format: u32,
    },
    /// A cube texture: six faces (D3DCUBEMAP_FACES order) of levels.
    Cube {
        desc: TexDesc,
        faces: Vec<Vec<Level>>,
    },
    /// A surface: its pixels (`ptr` 0 when not lockable), and the texture level it is.
    Surface {
        format: u32,
        w: u32,
        h: u32,
        ptr: u32,
        pitch: u32,
        tex: Option<(u32, u32)>,
        lock: Option<Rect>,
    },
}

pub(crate) type Resources = crate::geocache::FxMap<u32, Resource>;

fn ret(m: &mut Machine, v: u32, args: u32) -> Result<HostRet, ExecError> {
    m.set_eax(v);
    Ok(HostRet::RetN(4 * args))
}

fn res_id(m: &Machine, obj: u32) -> Result<u32, ExecError> {
    Ok(m.mem().read_u32(com::object_data(obj))?)
}

macro_rules! ok_n {
    ($($name:ident = $n:expr;)*) => {$(
        fn $name(m: &mut Machine) -> Result<HostRet, ExecError> {
            ret(m, D3D_OK, $n)
        }
    )*};
}
ok_n! {
    ok1 = 1; ok2 = 2; ok3 = 3; ok4 = 4;
}

// ---------------------------------------------------------------- IDirect3D8

pub(crate) const D3D8: &[Method] = &[
    ("QueryInterface", Some(no_interface)),
    ("AddRef", Some(add_ref)),
    ("Release", Some(release)),
    ("RegisterSoftwareDevice", None),
    ("GetAdapterCount", Some(get_adapter_count)),
    ("GetAdapterIdentifier", Some(get_adapter_identifier)),
    ("GetAdapterModeCount", Some(get_adapter_mode_count)),
    ("EnumAdapterModes", Some(enum_adapter_modes)),
    ("GetAdapterDisplayMode", Some(get_adapter_display_mode)),
    ("CheckDeviceType", Some(ok6)),
    ("CheckDeviceFormat", Some(check_device_format)),
    ("CheckDeviceMultiSampleType", Some(check_multisample)),
    ("CheckDepthStencilMatch", Some(ok6)),
    ("GetDeviceCaps", Some(d3d_get_device_caps)),
    ("GetAdapterMonitor", Some(get_adapter_monitor)),
    ("CreateDevice", Some(create_device)),
];

fn ok6(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, D3D_OK, 6)
}

fn get_adapter_count(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 1, 1)
}

/// `GetAdapterIdentifier(this, Adapter, Flags, D3DADAPTER_IDENTIFIER8*)`: the identity the
/// game saw under the Proton oracle (DXVK).
fn get_adapter_identifier(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(3)?;
    m.mem_mut().write_bytes(out, &caps::adapter_identifier())?;
    ret(m, D3D_OK, 4)
}

fn get_adapter_mode_count(m: &mut Machine) -> Result<HostRet, ExecError> {
    // The modes of the desktop the guest sees (`win_api::display_modes`): the same list
    // `EnumDisplaySettings` gives. A screen the start read missed is looked for now.
    win_api::window::refresh_display(m);
    let n = win_api::window::display_modes(m).len() as u32;
    ret(m, n, 2)
}

fn write_mode(m: &mut Machine, p: u32, (w, h): (u32, u32)) -> Result<(), ExecError> {
    for (i, v) in [w, h, 60, 22].into_iter().enumerate() {
        m.mem_mut().write_u32(p + 4 * i as u32, v)?;
    }
    Ok(())
}

/// `EnumAdapterModes(this, Adapter, Mode, D3DDISPLAYMODE*)`
fn enum_adapter_modes(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (i, out) = (m.arg(2)?, m.arg(3)?);
    win_api::window::refresh_display(m);
    let Some(&mode) = win_api::window::display_modes(m).get(i as usize) else {
        return ret(m, D3DERR_INVALIDCALL, 4);
    };
    write_mode(m, out, mode)?;
    ret(m, D3D_OK, 4)
}

fn get_adapter_display_mode(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(2)?;
    win_api::window::refresh_display(m);
    let desktop = win_api::window::desktop(m);
    write_mode(m, out, desktop)?;
    ret(m, D3D_OK, 3)
}

/// `CheckDeviceFormat(this, Adapter, DeviceType, AdapterFormat, Usage, RType, CheckFormat)`
fn check_device_format(m: &mut Machine) -> Result<HostRet, ExecError> {
    let f = m.arg(6)?;
    // P8 (41) is accepted by CreateTexture but not offered: its palette is never applied
    // (SetPaletteEntries is a no-op), so D3DDrv must convert palettized textures itself.
    let r = if FORMATS.contains(&f) && f != D3DFMT_P8 {
        D3D_OK
    } else {
        D3DERR_NOTAVAILABLE
    };
    ret(m, r, 7)
}

/// `CheckDeviceMultiSampleType(this, Adapter, DeviceType, Format, Windowed, Type)`
fn check_multisample(m: &mut Machine) -> Result<HostRet, ExecError> {
    let t = m.arg(5)?;
    ret(m, if t == 0 { D3D_OK } else { D3DERR_NOTAVAILABLE }, 6)
}

fn d3d_get_device_caps(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(3)?;
    m.mem_mut().write_bytes(out, &caps::device_caps())?;
    ret(m, D3D_OK, 4)
}

fn get_adapter_monitor(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0x0003_0001, 2)
}

/// `CreateDevice(this, Adapter, DeviceType, hFocusWindow, BehaviorFlags,
/// D3DPRESENT_PARAMETERS*, IDirect3DDevice8**)`
fn create_device(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (pp, out) = (m.arg(5)?, m.arg(6)?);
    let (mut w, mut h) = (m.mem().read_u32(pp)?, m.mem().read_u32(pp + 4)?);
    if w == 0 || h == 0 {
        let size = win_api::window::client_size(m);
        (w, h) = size;
        m.mem_mut().write_u32(pp, w)?;
        m.mem_mut().write_u32(pp + 4, h)?;
    }
    let fmt = m.mem().read_u32(pp + 8)?;
    let depth_fmt = m.mem().read_u32(pp + 36)?;
    let dev = com::new_object(m, "IDirect3DDevice8", DEVICE, 4)?;
    let d3d = m.arg(0)?;
    m.mem_mut().write_u32(com::object_data(dev), d3d)?;
    let back = new_surface(m, if fmt == 0 { 22 } else { fmt }, w, h, true, None)?;
    let depth = new_surface(
        m,
        if depth_fmt == 0 { 75 } else { depth_fmt },
        w,
        h,
        false,
        None,
    )?;
    m.with_ext::<D3dState, _>(|_, s| {
        s.back_surface = back;
        s.back_mark_row = Default::default();
        s.depth_surface = depth;
        s.target = back;
        s.backbuffer = (w, h);
        s.viewport = crate::renderer::Viewport {
            x: 0,
            y: 0,
            w,
            h,
            min_z: 0.0,
            max_z: 1.0,
        };
        s.renderer.resize(w, h);
        if let Some(t) = &mut s.trace {
            t.line(&format!("CreateDevice({w}x{h})"));
        }
    });
    // The game has made its window by now: frames go to it from here on.
    if let Some((window, display)) = win_api::window::raw_handles(m)
        && let Err(e) = st(m).renderer.attach_window(window, display)
    {
        return Err(ExecError::Host(format!("CreateDevice: {e}")));
    }
    m.mem_mut().write_u32(out, dev)?;
    ret(m, D3D_OK, 7)
}

// ---------------------------------------------------------------- IDirect3DDevice8

pub(crate) const DEVICE: &[Method] = &[
    ("QueryInterface", Some(no_interface)),
    ("AddRef", Some(add_ref)),
    ("Release", Some(release)),
    ("TestCooperativeLevel", Some(ok1)),
    ("GetAvailableTextureMem", Some(get_available_texture_mem)),
    ("ResourceManagerDiscardBytes", Some(ok2)),
    ("GetDirect3D", Some(get_direct3d)),
    ("GetDeviceCaps", Some(dev_get_device_caps)),
    ("GetDisplayMode", Some(dev_get_display_mode)),
    ("GetCreationParameters", None),
    ("SetCursorProperties", Some(ok4)),
    ("SetCursorPosition", Some(dev_void4)),
    ("ShowCursor", Some(show_cursor)),
    ("CreateAdditionalSwapChain", None),
    ("Reset", Some(reset)),
    ("Present", Some(present)),
    ("GetBackBuffer", Some(get_back_buffer)),
    ("GetRasterStatus", None),
    ("SetGammaRamp", Some(set_gamma_ramp)),
    ("GetGammaRamp", None),
    ("CreateTexture", Some(create_texture)),
    ("CreateVolumeTexture", None),
    ("CreateCubeTexture", Some(create_cube_texture)),
    ("CreateVertexBuffer", Some(create_vertex_buffer)),
    ("CreateIndexBuffer", Some(create_index_buffer)),
    ("CreateRenderTarget", Some(create_render_target)),
    (
        "CreateDepthStencilSurface",
        Some(create_depth_stencil_surface),
    ),
    ("CreateImageSurface", Some(create_image_surface)),
    ("CopyRects", Some(copy_rects)),
    ("UpdateTexture", None),
    ("GetFrontBuffer", None),
    ("SetRenderTarget", Some(set_render_target)),
    ("GetRenderTarget", Some(get_render_target)),
    ("GetDepthStencilSurface", Some(get_depth_stencil_surface)),
    ("BeginScene", Some(ok1)),
    ("EndScene", Some(ok1)),
    ("Clear", Some(clear)),
    ("SetTransform", Some(set_transform)),
    ("GetTransform", Some(get_transform)),
    ("MultiplyTransform", None),
    ("SetViewport", Some(set_viewport)),
    ("GetViewport", Some(get_viewport)),
    ("SetMaterial", Some(set_material)),
    ("GetMaterial", None),
    ("SetLight", Some(set_light)),
    ("GetLight", None),
    ("LightEnable", Some(light_enable)),
    ("GetLightEnable", None),
    ("SetClipPlane", Some(ok3)),
    ("GetClipPlane", None),
    ("SetRenderState", Some(set_render_state)),
    ("GetRenderState", Some(get_render_state)),
    ("BeginStateBlock", None),
    ("EndStateBlock", None),
    ("ApplyStateBlock", None),
    ("CaptureStateBlock", None),
    ("DeleteStateBlock", None),
    ("CreateStateBlock", None),
    ("SetClipStatus", Some(ok2)),
    ("GetClipStatus", None),
    ("GetTexture", None),
    ("SetTexture", Some(set_texture)),
    ("GetTextureStageState", Some(get_texture_stage_state)),
    ("SetTextureStageState", Some(set_texture_stage_state)),
    ("ValidateDevice", Some(validate_device)),
    ("GetInfo", None),
    ("SetPaletteEntries", Some(ok3)),
    ("GetPaletteEntries", None),
    ("SetCurrentTexturePalette", Some(ok2)),
    ("GetCurrentTexturePalette", None),
    ("DrawPrimitive", Some(draw_primitive)),
    ("DrawIndexedPrimitive", Some(draw_indexed_primitive)),
    ("DrawPrimitiveUP", Some(draw_primitive_up)),
    ("DrawIndexedPrimitiveUP", Some(draw_indexed_primitive_up)),
    ("ProcessVertices", None),
    ("CreateVertexShader", Some(create_vertex_shader)),
    ("SetVertexShader", Some(set_vertex_shader)),
    ("GetVertexShader", Some(get_vertex_shader)),
    ("DeleteVertexShader", Some(delete_vertex_shader)),
    ("SetVertexShaderConstant", Some(ok4)),
    ("GetVertexShaderConstant", None),
    ("GetVertexShaderDeclaration", None),
    ("GetVertexShaderFunction", None),
    ("SetStreamSource", Some(set_stream_source)),
    ("GetStreamSource", Some(get_stream_source)),
    ("SetIndices", Some(set_indices)),
    ("GetIndices", Some(get_indices)),
    ("CreatePixelShader", Some(create_pixel_shader)),
    ("SetPixelShader", Some(set_pixel_shader)),
    ("GetPixelShader", Some(get_pixel_shader)),
    ("DeletePixelShader", Some(delete_pixel_shader)),
    ("SetPixelShaderConstant", Some(set_pixel_shader_constant)),
    ("GetPixelShaderConstant", None),
    ("GetPixelShaderFunction", None),
    ("DrawRectPatch", None),
    ("DrawTriPatch", None),
    ("DeletePatch", None),
];

/// `void SetGammaRamp(DWORD Flags, const D3DGAMMARAMP* ramp)`: three tables of 256 WORDs. The
/// straight ramp (either `i * 257` or `i << 8` per entry) counts as no ramp.
fn set_gamma_ramp(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(2)?;
    let mut ramp = Box::new([0u16; 768]);
    if p != 0 {
        let mut bytes = [0u8; 1536];
        m.mem().read_bytes(p, &mut bytes)?;
        for (v, b) in ramp.iter_mut().zip(bytes.as_chunks::<2>().0) {
            *v = u16::from_le_bytes(*b);
        }
    }
    let straight = p == 0
        || ramp
            .iter()
            .enumerate()
            .all(|(i, &v)| u32::from(v).abs_diff((i as u32 % 256) * 257) <= 256);
    let ramp = (!straight).then_some(ramp);
    static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if ramp.is_some() && !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        eprintln!("[d3d8] the game sets a gamma ramp (its brightness option): applied when shown");
    }
    let s = st(m);
    if let Some(t) = &mut s.trace {
        t.line(&format!(
            "SetGammaRamp({})",
            if ramp.is_some() { "ramp" } else { "straight" }
        ));
    }
    s.renderer.set_gamma_ramp(ramp);
    Ok(HostRet::RetN(12))
}

/// `void` methods (no result) with `n` arguments including `this`.
fn dev_void4(_m: &mut Machine) -> Result<HostRet, ExecError> {
    Ok(HostRet::RetN(16))
}

fn get_available_texture_mem(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0xFFF0_0000, 1)
}

fn dev_get_device_caps(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(1)?;
    m.mem_mut().write_bytes(out, &caps::device_caps())?;
    ret(m, D3D_OK, 2)
}

fn dev_get_display_mode(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(1)?;
    win_api::window::refresh_display(m);
    let desktop = win_api::window::desktop(m);
    write_mode(m, out, desktop)?;
    ret(m, D3D_OK, 2)
}

/// `BOOL ShowCursor(this, BOOL)`: the previous state.
fn show_cursor(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0, 2)
}

/// `Reset(this, D3DPRESENT_PARAMETERS*)`: a new back-buffer size.
fn reset(m: &mut Machine) -> Result<HostRet, ExecError> {
    let pp = m.arg(1)?;
    let (mut w, mut h) = (m.mem().read_u32(pp)?, m.mem().read_u32(pp + 4)?);
    if w == 0 || h == 0 {
        (w, h) = win_api::window::client_size(m);
    }
    st(m).backbuffer = (w, h);
    st(m).renderer.resize(w, h);
    // The guest's back surface follows: a game that writes into it (Bink) must not run past
    // the old allocation.
    let (back, depth) = (st(m).back_surface, st(m).depth_surface);
    if let Some(&Resource::Surface { format, ptr, .. }) = st(m).resources.get(&back) {
        let (pitch, rows) = level_shape(format, w, h);
        let new_ptr = win_api::alloc_guest(m, &vec![0u8; (pitch * rows).max(4) as usize])?;
        if ptr != 0 {
            win_api::free_guest(m, ptr)?;
        }
        if let Some(Resource::Surface {
            w: sw,
            h: sh,
            ptr,
            pitch: sp,
            lock,
            ..
        }) = st(m).resources.get_mut(&back)
        {
            (*sw, *sh, *ptr, *sp, *lock) = (w, h, new_ptr, pitch, None);
        }
    }
    if let Some(Resource::Surface { w: sw, h: sh, .. }) = st(m).resources.get_mut(&depth) {
        (*sw, *sh) = (w, h);
    }
    st(m).back_lock = None;
    st(m).back_written = None;
    ret(m, D3D_OK, 2)
}

/// `Present(this, src, dst, hwnd, dirty)`
fn present(m: &mut Machine) -> Result<HostRet, ExecError> {
    // RS3_GEOCHECK_FRAME=<n> (with RS3_GEOCHECK=1): read every GPU copy back at that frame.
    static GEOCHECK_FRAME: std::sync::LazyLock<Option<u64>> =
        std::sync::LazyLock::new(|| std::env::var("RS3_GEOCHECK_FRAME").ok()?.parse().ok());
    if GEOCHECK_FRAME.is_some_and(|f| f == st(m).frames) {
        crate::geocheck_gpu(st(m));
    }
    let visible = !win_api::window::is_minimized(m);
    let (hw, hh) = win_api::window::host_size(m);
    let s = st(m);
    s.back_written = None;
    let t = std::time::Instant::now();
    s.renderer.set_output_size(hw, hh);
    s.renderer.present(visible);
    s.present_time += t.elapsed();
    s.frames += 1;
    s.drawlog.present(s.frames);
    s.drawhash.frame_end(s.frames);
    if let Some(t) = &mut s.trace {
        t.line("Present()");
    }
    // RS3_PRESENT_SHOTS=<dir>@<n>,...: a screenshot after the n-th Present (diagnosis).
    let n = st(m).frames;
    static SHOTS: std::sync::OnceLock<Option<(std::path::PathBuf, Vec<u64>)>> =
        std::sync::OnceLock::new();
    let shots = SHOTS.get_or_init(|| {
        std::env::var("RS3_PRESENT_SHOTS")
            .ok()
            .and_then(|s| crate::parse_present_shots(&s))
    });
    if let Some((dir, at)) = shots
        && at.contains(&n)
    {
        crate::save_present_shot(m, dir, n);
    }
    ret(m, D3D_OK, 5)
}

/// The size of the render target draws and clears go to now.
fn target_size(d: &crate::D3dState) -> (u32, u32) {
    if d.target == d.back_surface {
        return d.backbuffer;
    }
    match d.resources.get(&d.target) {
        Some(Resource::Surface { w, h, .. }) => (*w, *h),
        _ => d.backbuffer,
    }
}

/// What a `Clear` covers: the whole viewport, or each listed rectangle inside it (D3D8 clips
/// the rectangles to the viewport), in target pixels. Empty areas are dropped.
fn clear_regions(
    m: &Machine,
    count: u32,
    rects: u32,
    vp: crate::renderer::Viewport,
    (tw, th): (u32, u32),
) -> Result<Vec<Rect>, ExecError> {
    // A viewport that does not fit the target is one left over from another target (D3D8 would
    // have reset it when the target changed): it clears the whole target, as every clear did
    // before viewports were honoured.
    let fits =
        vp.w > 0 && vp.h > 0 && vp.x.saturating_add(vp.w) <= tw && vp.y.saturating_add(vp.h) <= th;
    let (x0, y0, x1, y1) = if fits {
        (vp.x, vp.y, vp.x + vp.w, vp.y + vp.h)
    } else {
        (0, 0, tw, th)
    };
    let mut out = Vec::new();
    if count == 0 || rects == 0 {
        out.push((x0, y0, x1, y1));
    } else {
        for i in 0..count.min(256) {
            let at = rects + 16 * i;
            let r = |o| Ok::<i64, ExecError>(i64::from(m.mem().read_u32(at + o)? as i32));
            let (l, t, rr, b) = (r(0)?, r(4)?, r(8)?, r(12)?);
            let clip = |v: i64, lo: u32, hi: u32| v.clamp(i64::from(lo), i64::from(hi)) as u32;
            out.push((
                clip(l, x0, x1),
                clip(t, y0, y1),
                clip(rr, x0, x1),
                clip(b, y0, y1),
            ));
        }
    }
    Ok(out
        .into_iter()
        .filter(|&(l, t, r, b)| r > l && b > t)
        .map(|(l, t, r, b)| Rect {
            x: l,
            y: t,
            w: r - l,
            h: b - t,
        })
        .collect())
}

/// Fills `rect` of the current target with `color` (a colour `Clear` of part of the target): a
/// pre-transformed rectangle with every other state off, drawn through a viewport that is
/// exactly `rect`, so it replaces the pixels (alpha included) like a clear does.
fn fill_rect(d: &mut crate::D3dState, rect: Rect, color: u32) {
    let mut rs = d.rs;
    for (state, v) in [
        (7, 0),     // ZENABLE
        (8, 3),     // FILLMODE = SOLID
        (9, 2),     // SHADEMODE = GOURAUD
        (14, 0),    // ZWRITEENABLE
        (15, 0),    // ALPHATESTENABLE
        (19, 2),    // SRCBLEND = ONE
        (20, 1),    // DESTBLEND = ZERO
        (22, 1),    // CULLMODE = NONE
        (23, 8),    // ZFUNC = ALWAYS
        (27, 0),    // ALPHABLENDENABLE
        (28, 0),    // FOGENABLE
        (29, 0),    // SPECULARENABLE
        (47, 0),    // ZBIAS
        (137, 0),   // LIGHTING
        (168, 0xF), // COLORWRITEENABLE
        (171, 1),   // BLENDOP = ADD
    ] {
        rs[state] = v;
    }
    let mut tss = d.tss;
    for (i, stage) in tss.iter_mut().enumerate() {
        // Stage 0 selects the vertex colour; the rest are off.
        let op = if i == 0 { 2 } else { 1 };
        stage[1] = op; // COLOROP
        stage[2] = 0; // COLORARG1 = DIFFUSE
        stage[4] = op; // ALPHAOP
        stage[5] = 0; // ALPHAARG1 = DIFFUSE
    }
    let (x0, y0) = (rect.x as f32 - 0.5, rect.y as f32 - 0.5);
    let (x1, y1) = (
        (rect.x + rect.w) as f32 - 0.5,
        (rect.y + rect.h) as f32 - 0.5,
    );
    let mut vertices = Vec::with_capacity(80);
    for (x, y) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
        for f in [x, y, 0.0, 1.0] {
            vertices.extend_from_slice(&f.to_le_bytes());
        }
        vertices.extend_from_slice(&color.to_le_bytes());
    }
    let fvf = 0x44; // XYZRHW | DIFFUSE
    let call = DrawCall {
        state: StateKey::from_state(&rs, &tss, fvf, 0),
        prim: 5, // TRIANGLESTRIP
        fvf,
        stride: 20,
        vertices,
        indices: None,
        cached: None,
        textures: [None; 8],
        transforms: Default::default(),
        lighting: Default::default(),
        viewport: crate::renderer::Viewport {
            x: rect.x,
            y: rect.y,
            w: rect.w,
            h: rect.h,
            min_z: 0.0,
            max_z: 1.0,
        },
        tfactor: 0,
        alpha_ref: 0,
    };
    d.back_drawn |= d.target == d.back_surface;
    d.back_stale |= d.target == d.back_surface;
    d.drawlog.draw("FillRect", false, 2, &call);
    d.drawhash.draw(&call);
    d.renderer.draw(call);
    d.draws += 1;
    if let Some(t) = &mut d.trace {
        t.line(&format!(
            "FillRect({}, {}, {}x{}, color={color:#010x})",
            rect.x, rect.y, rect.w, rect.h
        ));
    }
}

/// `Clear(this, Count, pRects, Flags, Color, Z, Stencil)`: clears the viewport, or the listed
/// rectangles inside it, not the whole target. A colour clear of part of the target is a filled
/// rectangle; a depth or stencil clear of part of it still clears the whole buffer (the
/// renderer cannot clear a region of the depth buffer, and the game's own partial clears of it
/// have not mattered).
fn clear(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (count, rects) = (m.arg(1)?, m.arg(2)?);
    let (flags, color, z, stencil) = (m.arg(3)?, m.arg(4)?, f32::from_bits(m.arg(5)?), m.arg(6)?);
    let (vp, size) = {
        let d = st(m);
        (d.viewport, target_size(d))
    };
    let regions = clear_regions(m, count, rects, vp, size)?;
    let s = st(m);
    s.drawlog.clear(flags, color, z, stencil, regions.iter().map(|r| [r.x, r.y, r.w, r.h]), vp);
    if s.drawhash.enabled() {
        s.drawhash.clear(flags, color, z, stencil, &regions.iter().map(|r| [r.x, r.y, r.w, r.h]).collect::<Vec<_>>(), &vp);
    }
    if drawable_target(s).is_some() {
        let whole = regions.len() == 1
            && regions[0]
                == Rect {
                    x: 0,
                    y: 0,
                    w: size.0,
                    h: size.1,
                };
        let renderer_flags = if whole { flags } else { flags & !1 };
        if !whole && flags & 1 != 0 {
            for r in regions {
                fill_rect(s, r, color);
            }
        }
        if renderer_flags & 7 != 0 {
            s.back_drawn |= s.target == s.back_surface;
            s.back_stale |= s.target == s.back_surface;
            s.renderer.clear(renderer_flags, color, z, stencil);
        }
    }
    if let Some(t) = &mut s.trace {
        t.line(&format!(
            "Clear(flags={flags:#x}, color={color:#010x}, z={z})"
        ));
    }
    ret(m, D3D_OK, 7)
}

fn read_matrix(m: &Machine, p: u32) -> Result<[f32; 16], ExecError> {
    let mut out = [0f32; 16];
    for (i, v) in out.iter_mut().enumerate() {
        *v = m.mem().read_f32(p + 4 * i as u32)?;
    }
    Ok(out)
}

/// `SetTransform(this, D3DTRANSFORMSTATETYPE, const D3DMATRIX*)`
fn set_transform(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (kind, p) = (m.arg(1)?, m.arg(2)?);
    let mat = read_matrix(m, p)?;
    let t = &mut st(m).transforms;
    match kind {
        2 => t.view = mat,
        3 => t.projection = mat,
        256 => t.world = mat,
        16..=23 => t.texture[(kind - 16) as usize] = mat,
        _ => {}
    }
    ret(m, D3D_OK, 3)
}

fn get_transform(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (kind, p) = (m.arg(1)?, m.arg(2)?);
    let t = st(m).transforms;
    let mat = match kind {
        2 => t.view,
        3 => t.projection,
        256 => t.world,
        16..=23 => t.texture[(kind - 16) as usize],
        _ => crate::renderer::IDENTITY,
    };
    let bytes: Vec<u8> = mat.iter().flat_map(|f| f.to_le_bytes()).collect();
    m.mem_mut().write_bytes(p, &bytes)?;
    ret(m, D3D_OK, 3)
}

fn read_floats<const N: usize>(m: &Machine, p: u32) -> Result<[f32; N], ExecError> {
    let mut out = [0f32; N];
    for (i, v) in out.iter_mut().enumerate() {
        *v = m.mem().read_f32(p + 4 * i as u32)?;
    }
    Ok(out)
}

/// `SetMaterial(this, const D3DMATERIAL8*)`: diffuse, ambient, specular, emissive, power.
fn set_material(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(1)?;
    let f: [f32; 17] = read_floats(m, p)?;
    let col = |i: usize| [f[i], f[i + 1], f[i + 2], f[i + 3]];
    let mat = Material {
        diffuse: col(0),
        ambient: col(4),
        specular: col(8),
        emissive: col(12),
        power: f[16],
    };
    let d = st(m);
    d.material = mat;
    if let Some(t) = &mut d.trace {
        t.line(&format!("SetMaterial({mat:?})"));
    }
    ret(m, D3D_OK, 2)
}

/// `SetLight(this, DWORD Index, const D3DLIGHT8*)`: type, diffuse, specular, ambient, position,
/// direction, range, falloff, attenuation 0..2, theta, phi.
fn set_light(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (i, p) = (m.arg(1)?, m.arg(2)?);
    let kind = m.mem().read_u32(p)?;
    let f: [f32; 25] = read_floats(m, p + 4)?;
    let light = Light {
        kind,
        diffuse: [f[0], f[1], f[2], f[3]],
        specular: [f[4], f[5], f[6], f[7]],
        ambient: [f[8], f[9], f[10], f[11]],
        position: [f[12], f[13], f[14]],
        direction: [f[15], f[16], f[17]],
        range: f[18],
        falloff: f[19],
        attenuation: [f[20], f[21], f[22]],
        theta: f[23],
        phi: f[24],
    };
    let d = st(m);
    d.lights.insert(i, light);
    if let Some(t) = &mut d.trace {
        t.line(&format!("SetLight({i}, {light:?})"));
    }
    ret(m, D3D_OK, 3)
}

/// `LightEnable(this, DWORD Index, BOOL)`
fn light_enable(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (i, on) = (m.arg(1)?, m.arg(2)? != 0);
    let d = st(m);
    if on {
        d.lights_on.insert(i);
    } else {
        d.lights_on.remove(&i);
    }
    if let Some(t) = &mut d.trace {
        t.line(&format!("LightEnable({i}, {on})"));
    }
    ret(m, D3D_OK, 3)
}

/// The lights and material a draw is lit with (only gathered while `LIGHTING` is on).
fn lighting_of(d: &D3dState) -> Lighting {
    if d.rs[137] == 0 {
        return Lighting::default();
    }
    let a = d.rs[139];
    let c = |sh: u32| ((a >> sh) & 0xFF) as f32 / 255.0;
    Lighting {
        ambient: [c(16), c(8), c(0), c(24)],
        material: d.material,
        lights: d
            .lights_on
            .iter()
            .filter_map(|i| d.lights.get(i).copied())
            .take(8)
            .collect(),
    }
}

/// `SetViewport(this, const D3DVIEWPORT8*)`
fn set_viewport(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(1)?;
    let r = |o| m.mem().read_u32(p + o);
    let vp = crate::renderer::Viewport {
        x: r(0)?,
        y: r(4)?,
        w: r(8)?,
        h: r(12)?,
        min_z: f32::from_bits(r(16)?),
        max_z: f32::from_bits(r(20)?),
    };
    st(m).viewport = vp;
    st(m).drawlog.viewport(vp);
    ret(m, D3D_OK, 2)
}

fn get_viewport(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(1)?;
    let v = st(m).viewport;
    for (i, x) in [v.x, v.y, v.w, v.h, v.min_z.to_bits(), v.max_z.to_bits()]
        .into_iter()
        .enumerate()
    {
        m.mem_mut().write_u32(p + 4 * i as u32, x)?;
    }
    ret(m, D3D_OK, 2)
}

/// `SetRenderState(this, D3DRENDERSTATETYPE, DWORD)`
fn set_render_state(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (s, v) = (m.arg(1)?, m.arg(2)?);
    let d = st(m);
    if let Some(slot) = d.rs.get_mut(s as usize) {
        *slot = v;
    }
    if let Some(t) = &mut d.trace {
        t.render_state(s, v);
    }
    ret(m, D3D_OK, 3)
}

fn get_render_state(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (s, out) = (m.arg(1)?, m.arg(2)?);
    let v = st(m).rs.get(s as usize).copied().unwrap_or(0);
    m.mem_mut().write_u32(out, v)?;
    ret(m, D3D_OK, 3)
}

/// `SetTexture(this, Stage, IDirect3DBaseTexture8*)`
fn set_texture(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (stage, tex) = (m.arg(1)? as usize, m.arg(2)?);
    let id = if tex == 0 {
        None
    } else {
        Some(res_id(m, tex)?)
    };
    let d = st(m);
    if let Some(slot) = d.textures.get_mut(stage) {
        *slot = id;
    }
    if let Some(t) = &mut d.trace {
        t.line(&format!(
            "SetTexture({stage}, {})",
            id.map_or("none".into(), |i| format!("#{i}"))
        ));
    }
    reap(m)?;
    ret(m, D3D_OK, 3)
}

/// `SetTextureStageState(this, Stage, Type, Value)`
fn set_texture_stage_state(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (stage, kind, v) = (m.arg(1)? as usize, m.arg(2)? as usize, m.arg(3)?);
    let d = st(m);
    if let Some(slot) = d.tss.get_mut(stage).and_then(|s| s.get_mut(kind)) {
        *slot = v;
    }
    if let Some(t) = &mut d.trace {
        t.line(&format!("SetTextureStageState({stage}, {kind}, {v})"));
    }
    ret(m, D3D_OK, 4)
}

fn get_texture_stage_state(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (stage, kind, out) = (m.arg(1)? as usize, m.arg(2)? as usize, m.arg(3)?);
    let v = st(m)
        .tss
        .get(stage)
        .and_then(|s| s.get(kind))
        .copied()
        .unwrap_or(0);
    m.mem_mut().write_u32(out, v)?;
    ret(m, D3D_OK, 4)
}

/// `ValidateDevice(this, DWORD* passes)`
fn validate_device(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(1)?;
    m.mem_mut().write_u32(out, 1)?;
    ret(m, D3D_OK, 2)
}

/// `SetVertexShader(this, Handle)`: an FVF code, or a handle from `CreateVertexShader`.
fn set_vertex_shader(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(1)?;
    if h <= crate::SHADER_BASE {
        let d = st(m);
        d.fvf = h;
        d.shader = None;
        return ret(m, D3D_OK, 2);
    }
    let Some(decl) = st(m).shaders.get(&h).cloned() else {
        return ret(m, D3DERR_INVALIDCALL, 2);
    };
    if decl.has_function {
        return Err(ExecError::Host(format!(
            "SetVertexShader(0x{h:x}): programmable vertex shaders are not supported yet"
        )));
    }
    let d = st(m);
    d.fvf = decl.fvf;
    d.shader = Some(h);
    ret(m, D3D_OK, 2)
}

/// `CreateVertexShader(this, const DWORD* decl, const DWORD* function, DWORD* handle, Usage)`
fn create_vertex_shader(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (pdecl, func, out) = (m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let mut tokens = Vec::new();
    for i in 0..1024 {
        let t = m.mem().read_u32(pdecl + 4 * i)?;
        tokens.push(t);
        if t == 0xFFFF_FFFF {
            break;
        }
    }
    let decl = crate::decl::parse(&tokens, func != 0);
    let d = st(m);
    let h = d.next_shader;
    d.next_shader += 1;
    if let Some(t) = &mut d.trace {
        t.line(&format!(
            "CreateVertexShader(0x{h:x}: fvf 0x{:x}, {} elements{})",
            decl.fvf,
            decl.elements.len(),
            if decl.has_function { ", program" } else { "" }
        ));
    }
    d.shaders.insert(h, decl);
    m.mem_mut().write_u32(out, h)?;
    ret(m, D3D_OK, 5)
}

/// `GetVertexShader(this, DWORD*)`
fn get_vertex_shader(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(1)?;
    let d = st(m);
    let h = d.shader.unwrap_or(d.fvf);
    m.mem_mut().write_u32(out, h)?;
    ret(m, D3D_OK, 2)
}

/// `DeleteVertexShader(this, Handle)`
fn delete_vertex_shader(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(1)?;
    let d = st(m);
    let found = d.shaders.remove(&h).is_some();
    for k in d.geometry.forget_decl(h) {
        d.renderer.cache_drop(k);
    }
    if d.shader == Some(h) {
        d.shader = None;
    }
    ret(m, if found { D3D_OK } else { D3DERR_INVALIDCALL }, 2)
}

/// The bound declaration, if a shader (not an FVF) is bound.
fn bound_decl(m: &mut Machine) -> Option<crate::decl::Decl> {
    let d = st(m);
    d.shader.and_then(|h| d.shaders.get(&h).cloned())
}

/// Vertices `first..first + n` of the bound streams, in the declaration's FVF layout.
fn gather(
    m: &mut Machine,
    decl: &crate::decl::Decl,
    first: u32,
    n: u32,
) -> Result<Vec<u8>, ExecError> {
    let mut streams = Vec::new();
    let top = decl
        .elements
        .iter()
        .map(|e| e.stream + 1)
        .max()
        .unwrap_or(0);
    for s in 0..top {
        let (vb, stride) = st(m).streams[s as usize];
        if !decl.elements.iter().any(|e| e.stream == s) || vb.is_none() {
            streams.push((Vec::new(), stride));
            continue;
        }
        let (ptr, len, _) = buffer(m, vb)?;
        let start = first * stride;
        let size = (n * stride).min(len.saturating_sub(start));
        streams.push((read_bytes(m, ptr + start, size)?, stride));
    }
    Ok(crate::decl::repack(decl, n, &streams))
}

/// `CreatePixelShader(this, const DWORD* function, DWORD* handle)`: the token stream is kept
/// and logged once. Draws translate it (the ps.1.4 subset in `gpu::shader`) or, when it uses
/// more than that, fall back to the fixed-function stages.
fn create_pixel_shader(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (func, out) = (m.arg(1)?, m.arg(2)?);
    let mut tokens = Vec::new();
    for i in 0..4096 {
        let t = m.mem().read_u32(func + 4 * i)?;
        tokens.push(t);
        if t == 0x0000_FFFF {
            break;
        }
    }
    let d = st(m);
    let h = d.next_shader;
    d.next_shader += 1;
    let hex: Vec<String> = tokens.iter().map(|t| format!("{t:08x}")).collect();
    eprintln!(
        "[d3d8] pixel shader 0x{h:x} (ps.{}.{}, {} tokens): {}",
        (tokens[0] >> 8) & 0xFF,
        tokens[0] & 0xFF,
        tokens.len(),
        hex.join(" ")
    );
    d.pixel_shaders.insert(h, tokens.into());
    m.mem_mut().write_u32(out, h)?;
    ret(m, D3D_OK, 3)
}

/// `SetPixelShader(this, Handle)`: 0 is fixed function; a created shader is recorded as bound
/// (draws carry its token stream in their state key).
fn set_pixel_shader(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(1)?;
    let d = st(m);
    if h != 0 && !d.pixel_shaders.contains_key(&h) {
        return ret(m, D3DERR_INVALIDCALL, 2);
    }
    d.pixel_shader = h;
    ret(m, D3D_OK, 2)
}

/// `GetPixelShader(this, DWORD*)`
fn get_pixel_shader(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(1)?;
    let h = st(m).pixel_shader;
    m.mem_mut().write_u32(out, h)?;
    ret(m, D3D_OK, 2)
}

/// `DeletePixelShader(this, Handle)`
fn delete_pixel_shader(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(1)?;
    let d = st(m);
    if d.pixel_shaders.remove(&h).is_none() {
        return ret(m, D3DERR_INVALIDCALL, 2);
    }
    if d.pixel_shader == h {
        d.pixel_shader = 0;
    }
    ret(m, D3D_OK, 2)
}

/// `SetPixelShaderConstant(this, Register, const void* data, Count)`: c0..c7.
fn set_pixel_shader_constant(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (reg, p, n) = (m.arg(1)?, m.arg(2)?, m.arg(3)?);
    if reg.saturating_add(n) > 8 {
        return ret(m, D3DERR_INVALIDCALL, 4);
    }
    for k in 0..n {
        let mut v = [0f32; 4];
        for (c, x) in v.iter_mut().enumerate() {
            *x = f32::from_bits(m.mem().read_u32(p + 16 * k + 4 * c as u32)?);
        }
        st(m).ps_consts[(reg + k) as usize] = v;
    }
    ret(m, D3D_OK, 4)
}

/// `SetStreamSource(this, Stream, IDirect3DVertexBuffer8*, Stride)`
fn set_stream_source(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (n, vb, stride) = (m.arg(1)?, m.arg(2)?, m.arg(3)?);
    if n >= 16 {
        return ret(m, D3DERR_INVALIDCALL, 4);
    }
    let id = if vb == 0 { None } else { Some(res_id(m, vb)?) };
    st(m).streams[n as usize] = (id, stride);
    st(m).stream_objs[n as usize] = vb;
    reap(m)?;
    ret(m, D3D_OK, 4)
}

/// Writes `obj` (with a new reference, as D3D hands out) to `out`; NULL when nothing is bound.
fn hand_out_bound(m: &mut Machine, obj: u32, out: u32) -> Result<(), ExecError> {
    if obj != 0 {
        let n = m.mem().read_u32(obj + 4)?.wrapping_add(1);
        m.mem_mut().write_u32(obj + 4, n)?;
    }
    m.mem_mut().write_u32(out, obj)?;
    Ok(())
}

/// `GetStreamSource(this, Stream, IDirect3DVertexBuffer8**, UINT* stride)`
fn get_stream_source(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (n, out, stride) = (m.arg(1)?, m.arg(2)?, m.arg(3)?);
    if n >= 16 {
        return ret(m, D3DERR_INVALIDCALL, 4);
    }
    let (obj, s) = (st(m).stream_objs[n as usize], st(m).streams[n as usize].1);
    hand_out_bound(m, obj, out)?;
    m.mem_mut()
        .write_u32(stride, if obj == 0 { 0 } else { s })?;
    ret(m, D3D_OK, 4)
}

/// `GetIndices(this, IDirect3DIndexBuffer8**, UINT* BaseVertexIndex)`
fn get_indices(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (out, base) = (m.arg(1)?, m.arg(2)?);
    let (obj, b) = (st(m).index_obj, st(m).indices.1);
    hand_out_bound(m, obj, out)?;
    m.mem_mut().write_u32(base, b)?;
    ret(m, D3D_OK, 3)
}

/// `SetIndices(this, IDirect3DIndexBuffer8*, BaseVertexIndex)`
fn set_indices(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (ib, base) = (m.arg(1)?, m.arg(2)?);
    let id = if ib == 0 { None } else { Some(res_id(m, ib)?) };
    st(m).indices = (id, base);
    st(m).index_obj = ib;
    reap(m)?;
    ret(m, D3D_OK, 3)
}

fn read_bytes(m: &Machine, p: u32, len: u32) -> Result<Vec<u8>, ExecError> {
    Ok(m.mem().read_vec(p, len as usize)?)
}

fn submit(
    m: &mut Machine,
    method: &'static str,
    prim: u32,
    count: u32,
    stride: u32,
    vertices: Vec<u8>,
    indices: Option<Vec<u16>>,
) {
    submit_with(m, method, prim, count, stride, vertices, indices, None);
}

#[allow(clippy::too_many_arguments)]
fn submit_with(
    m: &mut Machine,
    method: &'static str,
    prim: u32,
    count: u32,
    stride: u32,
    vertices: Vec<u8>,
    indices: Option<Vec<u16>>,
    cached: Option<crate::renderer::Cached>,
) {
    let d = st(m);
    if drawable_target(d).is_none() {
        // A plain render-target surface (not a texture level): not drawn yet.
        d.draws += 1;
        d.offscreen_draws += 1;
        d.drawlog.offscreen(method, prim, count, d.target);
        d.drawhash.offscreen(prim, count, d.target);
        if let Some(t) = &mut d.trace {
            t.draw(&format!("{method}(offscreen)"), prim, count);
        }
        return;
    }
    let bound = d
        .textures
        .iter()
        .enumerate()
        .fold(0u8, |b, (i, t)| if t.is_some() { b | (1 << i) } else { b });
    let cube = d
        .textures
        .iter()
        .enumerate()
        .filter(|(_, t)| t.is_some_and(|id| matches!(d.resources.get(&id), Some(Resource::Cube { .. }))))
        .fold(0u8, |b, (i, _)| b | (1 << i));
    let lighting = lighting_of(d);
    let mut call = DrawCall {
        state: StateKey::from_state(&d.rs, &d.tss, d.fvf, bound),
        prim,
        fvf: d.fvf,
        stride,
        vertices,
        indices,
        cached,
        textures: d.textures,
        transforms: d.transforms,
        lighting,
        viewport: d.viewport,
        tfactor: d.rs[60],
        alpha_ref: d.rs[24],
    };
    // Set in place (as `with_lights` and `with_ps` would): no copy of the key.
    call.state.cube = cube;
    call.state.lights = StateKey::light_bits(call.lighting.lights.iter().map(|l| l.kind));
    call.state.ps = d.pixel_shaders.get(&d.pixel_shader).cloned();
    let note = d.trace.is_some().then(|| {
        format!(
            "# fvf={:#x} lighting={} lights={} cv={} src(d,s,a,e)={},{},{},{} amb={:#x} bound={:#b}",
            call.fvf,
            d.rs[137],
            call.lighting.lights.len(),
            d.rs[141],
            d.rs[145],
            d.rs[146],
            d.rs[147],
            d.rs[148],
            d.rs[139],
            call.state.bound
        )
    });
    d.back_drawn |= d.target == d.back_surface;
    d.back_stale |= d.target == d.back_surface;
    d.drawlog.draw(method, false, count, &call);
    d.drawhash.draw(&call);
    d.renderer.draw(call);
    d.draws += 1;
    if let Some(t) = &mut d.trace {
        if let Some(n) = note {
            t.line(&n);
        }
        t.draw(method, prim, count);
    }
}

/// `DrawPrimitiveUP(this, PrimitiveType, PrimitiveCount, const void* data, Stride)`
fn draw_primitive_up(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (prim, count, data, stride) = (m.arg(1)?, m.arg(2)?, m.arg(3)?, m.arg(4)?);
    let n = vertex_count(prim, count);
    let mut v = read_bytes(m, data, n * stride)?;
    let mut stride = stride;
    if let Some(decl) = bound_decl(m) {
        v = crate::decl::repack(&decl, n, &[(v, stride)]);
        stride = decl.stride;
    }
    submit(m, "DrawPrimitiveUP", prim, count, stride, v, None);
    ret(m, D3D_OK, 5)
}

/// `n` indices at `p` (16-bit, or D3DFMT_INDEX32 narrowed), read in one copy.
fn read_indices(m: &Machine, p: u32, n: u32, format: u32) -> Result<Vec<u16>, ExecError> {
    if format != 102 {
        // n * 2 as u32, as the byte count always was: n halves below 2^31.
        return Ok(m.mem().read_u16s(p, (n.wrapping_mul(2) / 2) as usize)?);
    }
    let bytes = read_bytes(m, p, n * 4)?;
    let (words, _) = bytes.as_chunks::<4>();
    Ok(words.iter().map(|c| u32::from_le_bytes(*c) as u16).collect())
}

/// `DrawIndexedPrimitiveUP(this, PrimitiveType, MinVertexIndex, NumVertices, PrimitiveCount,
/// const void* indices, D3DFORMAT, const void* vertices, Stride)`
fn draw_indexed_primitive_up(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (prim, min, num, count) = (m.arg(1)?, m.arg(2)?, m.arg(3)?, m.arg(4)?);
    let (idx, fmt, data, stride) = (m.arg(5)?, m.arg(6)?, m.arg(7)?, m.arg(8)?);
    let indices = read_indices(m, idx, vertex_count(prim, count), fmt)?;
    let mut v = read_bytes(m, data, (min + num) * stride)?;
    let mut stride = stride;
    if let Some(decl) = bound_decl(m) {
        v = crate::decl::repack(&decl, min + num, &[(v, stride)]);
        stride = decl.stride;
    }
    submit(
        m,
        "DrawIndexedPrimitiveUP",
        prim,
        count,
        stride,
        v,
        Some(indices),
    );
    ret(m, D3D_OK, 9)
}

fn buffer(m: &mut Machine, id: Option<u32>) -> Result<(u32, u32, u32), ExecError> {
    match id.and_then(|i| st(m).resources.get(&i).cloned()) {
        Some(Resource::Buffer {
            ptr,
            len,
            fvf_or_format,
        }) => Ok((ptr, len, fvf_or_format)),
        _ => Err(ExecError::Host(
            "draw with no vertex/index buffer bound".into(),
        )),
    }
}

/// Draws whose indices reached outside the `MinIndex`/`NumVertices` range the game declared
/// (see [`cover_indices`]).
static INDEX_RANGE_FIXES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many draws so far had indices outside their declared vertex range.
pub fn index_range_fixes() -> u64 {
    INDEX_RANGE_FIXES.load(std::sync::atomic::Ordering::Relaxed)
}

/// The vertex range `(min, num)` a draw has to read: the declared `MinIndex`/`NumVertices`,
/// widened to the smallest and largest index the draw really uses.
///
/// D3D8 documents the range as "the vertices used by the call", and a driver reads whatever the
/// buffer holds at an index outside it, so a game that under-reports it draws correctly on
/// hardware. The renderer here copies or uploads only the declared range; an index outside it
/// would read zeros or a stale copy, which is a triangle from the mesh to a vertex at the origin
/// (a long thin streak), so the range follows the indices.
fn cover_indices(min: u32, num: u32, span: Option<(u32, u32)>) -> (u32, u32, bool) {
    let Some((lo, hi)) = span else {
        return (min, num, false);
    };
    let last = min.saturating_add(num).saturating_sub(1).max(min);
    let (new_min, new_last) = (min.min(lo), last.max(hi));
    if (new_min, new_last) == (min, last) && num != 0 {
        return (min, num, false);
    }
    (new_min, new_last - new_min + 1, true)
}

/// Logs the first few such draws, with what the game declared and what the indices span.
fn note_index_range(method: &str, min: u32, num: u32, span: Option<(u32, u32)>, count: u32, fvf_or_decl: u32) {
    let n = INDEX_RANGE_FIXES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if n < 12 {
        eprintln!(
            "[d3d8] {method}: indices span {span:?} outside the declared vertices {min}..{} ({count} primitives, layout {fvf_or_decl:#x}); drawing the span",
            min.saturating_add(num)
        );
    }
}

/// [`index_span_guest`] for the `n` indices from `start` of index buffer `ib` (at guest `iptr`):
/// scanned at the first draw after a write to the buffer, then kept ([`GeoCache::span`]).
/// With `RS3_GEOCHECK=1` a kept span is checked against a fresh scan on every draw.
///
/// [`GeoCache::span`]: crate::geocache::GeoCache::span
fn index_span_cached(m: &mut Machine, ib: u32, iptr: u32, start: u32, n: u32, format: u32) -> Result<Option<(u32, u32)>, ExecError> {
    let size = if format == 102 { 4 } else { 2 };
    let key = crate::geocache::SpanKey { start, n, format };
    if let Some(span) = st(m).geometry.span(ib, key) {
        if st(m).geo_shadow.is_some() {
            let fresh = index_span_guest(m, iptr + start * size, n, format)?;
            if fresh != span {
                let d = st(m);
                d.geo_mismatches += 1;
                if d.geo_mismatches <= 20 {
                    eprintln!("[geocheck] index buffer {ib} indices {start}+{n}: kept span {span:?}, guest memory {fresh:?}");
                }
            }
        }
        return Ok(span);
    }
    let span = index_span_guest(m, iptr + start * size, n, format)?;
    st(m).geometry.put_span(ib, key, span);
    Ok(span)
}

/// The smallest and largest of `n` indices at guest `p`, and none for zero.
fn index_span_guest(m: &Machine, p: u32, n: u32, format: u32) -> Result<Option<(u32, u32)>, ExecError> {
    if n == 0 {
        return Ok(None);
    }
    let size = if format == 102 { 4 } else { 2 };
    let bytes = read_bytes(m, p, n * size)?;
    let (mut lo, mut hi) = (u32::MAX, 0u32);
    if size == 4 {
        for c in bytes.as_chunks::<4>().0 {
            let v = u32::from_le_bytes(*c);
            (lo, hi) = (lo.min(v), hi.max(v));
        }
    } else {
        for c in bytes.as_chunks::<2>().0 {
            let v = u32::from(u16::from_le_bytes(*c));
            (lo, hi) = (lo.min(v), hi.max(v));
        }
    }
    Ok((lo <= hi).then_some((lo, hi)))
}

/// `DrawPrimitive(this, PrimitiveType, StartVertex, PrimitiveCount)`
fn draw_primitive(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (prim, start, count) = (m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let n = vertex_count(prim, count);
    if let Some(decl) = bound_decl(m) {
        let v = gather(m, &decl, start, n)?;
        submit(m, "DrawPrimitive", prim, count, decl.stride, v, None);
        return ret(m, D3D_OK, 4);
    }
    let (vb, stride) = st(m).streams[0];
    let (ptr, _, _) = buffer(m, vb)?;
    let v = read_bytes(m, ptr + start * stride, n * stride)?;
    submit(m, "DrawPrimitive", prim, count, stride, v, None);
    ret(m, D3D_OK, 4)
}

/// `DrawIndexedPrimitive(this, PrimitiveType, MinIndex, NumVertices, StartIndex, PrimCount)`
fn draw_indexed_primitive(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (prim, min, num, start, count) = (m.arg(1)?, m.arg(2)?, m.arg(3)?, m.arg(4)?, m.arg(5)?);
    if draw_cached(m, prim, min, num, start, count)? {
        return ret(m, D3D_OK, 6);
    }
    let (vb, mut stride) = st(m).streams[0];
    let (ib, base) = st(m).indices;
    let (iptr, _, ifmt) = buffer(m, ib)?;
    let isize = if ifmt == 102 { 4 } else { 2 };
    let mut indices = read_indices(m, iptr + start * isize, vertex_count(prim, count), ifmt)?;
    let span = (!indices.is_empty()).then(|| {
        let (lo, hi) = indices.iter().fold((u16::MAX, 0u16), |(l, h), &i| (l.min(i), h.max(i)));
        (u32::from(lo), u32::from(hi))
    });
    let (min, num, widened) = cover_indices(min, num, span);
    if widened {
        note_index_range("DrawIndexedPrimitive", min, num, span, count, st(m).fvf);
    }
    // The draw uses vertices base+min .. base+min+num (indices are relative to `base`): copy
    // only those and rebase the indices onto the copy. Games pack many meshes into one big
    // buffer, so copying from `base` would move megabytes per frame for nothing.
    let first = base + min;
    let low = u16::try_from(min).unwrap_or(u16::MAX);
    for i in &mut indices {
        *i = i.wrapping_sub(low);
    }
    let v = if let Some(decl) = bound_decl(m) {
        stride = decl.stride;
        gather(m, &decl, first, num)?
    } else {
        let (vptr, _, _) = buffer(m, vb)?;
        read_bytes(m, vptr + first * stride, num * stride)?
    };
    submit(
        m,
        "DrawIndexedPrimitive",
        prim,
        count,
        stride,
        v,
        Some(indices),
    );
    ret(m, D3D_OK, 6)
}

/// `RS3_GEOCHECK`: records bytes uploaded to GPU copy `key` at `at`.
fn shadow_write(d: &mut crate::D3dState, key: u64, at: u64, bytes: &[u8]) {
    if let Some(sh) = &mut d.geo_shadow {
        let v = sh.entry(key).or_default();
        let end = at as usize + bytes.len();
        if v.len() < end {
            v.resize(end, 0);
        }
        v[at as usize..end].copy_from_slice(bytes);
    }
}

/// `RS3_GEOCHECK`: the first offset where copy `key` differs from `fresh` at `at`, if any.
fn shadow_differs(d: &crate::D3dState, key: u64, at: u64, fresh: &[u8]) -> Option<usize> {
    let sh = d.geo_shadow.as_ref()?.get(&key);
    let have = sh.and_then(|v| v.get(at as usize..at as usize + fresh.len()));
    match have {
        Some(h) => h.iter().zip(fresh).position(|(a, b)| a != b),
        None => Some(0),
    }
}

/// An indexed triangle list with a vertex declaration bound, from GPU copies of its vertex and
/// index buffers ([`crate::geocache`]): only stale parts of the range it uses are repacked
/// and uploaded. False (nothing done) when the renderer has no cache or the draw doesn't fit
/// (another primitive type, no declaration, a range outside its buffers): the caller then
/// copies the draw's data as before.
fn draw_cached(
    m: &mut Machine,
    prim: u32,
    min: u32,
    num: u32,
    start: u32,
    count: u32,
) -> Result<bool, ExecError> {
    const TRIANGLE_LIST: u32 = 4;
    if prim != TRIANGLE_LIST || !st(m).renderer.caches_geometry() {
        return Ok(false);
    }
    let Some(h) = st(m).shader else {
        return Ok(false);
    };
    let Some(decl) = bound_decl(m) else {
        return Ok(false);
    };
    if decl.stride == 0 || !decl.stride.is_multiple_of(4) {
        return Ok(false);
    }
    // The streams the declaration reads, and how many whole vertices they all hold.
    let top = decl
        .elements
        .iter()
        .map(|e| e.stream + 1)
        .max()
        .unwrap_or(0);
    let mut streams = Vec::new();
    let mut verts = u32::MAX;
    for s in 0..top {
        if !decl.elements.iter().any(|e| e.stream == s) {
            continue;
        }
        let (vb, stride) = st(m).streams[s as usize];
        let Some(vb) = vb else { return Ok(false) };
        if stride == 0 {
            return Ok(false);
        }
        let (_, len, _) = buffer(m, Some(vb))?;
        verts = verts.min(len / stride);
        streams.push((vb, stride));
    }
    let (Some(ib), base) = st(m).indices else {
        return Ok(false);
    };
    let (iptr, ilen, ifmt) = buffer(m, Some(ib))?;
    // A dynamic index buffer is drawn by copying, which widens the range from the indices it
    // copies: scanning them here first would be wasted.
    if st(m).geometry.index_dynamic(ib) {
        return Ok(false);
    }
    let isize = if ifmt == 102 { 4 } else { 2 };
    let n_index = count * 3;
    // The declared range, widened to what the indices reach.
    let span = if n_index != 0 && start.checked_add(n_index).is_some_and(|e| e.saturating_mul(isize) <= ilen) {
        index_span_cached(m, ib, iptr, start, n_index, ifmt)?
    } else {
        None
    };
    let (min, num, widened) = cover_indices(min, num, span);
    if widened {
        note_index_range("DrawIndexedPrimitive(cached)", min, num, span, count, h);
    }
    let first = base + min;
    let (Some(i_end), Some(v_end)) = (
        start
            .checked_add(n_index)
            .and_then(|e| e.checked_mul(isize)),
        first.checked_add(num),
    ) else {
        return Ok(false);
    };
    if streams.is_empty() || verts == u32::MAX || v_end > verts || i_end > ilen || n_index == 0 {
        return Ok(false);
    }
    // Vertices: repack and upload the stale ones in first..first+num.
    let (key, made, stale) = {
        let d = st(m);
        let Some(k) = crate::geocache::VertexKey::new(h, &streams) else {
            return Ok(false);
        };
        let (c, made) = d.geometry.vertices(k, verts);
        if c.dynamic() {
            return Ok(false);
        }
        (c.key, made, c.stale.take(first..v_end))
    };
    if made {
        st(m)
            .renderer
            .cache_buffer(key, u64::from(verts) * u64::from(decl.stride), false);
    }
    for r in stale {
        let bytes = gather(m, &decl, r.start, r.end - r.start)?;
        let at = u64::from(r.start) * u64::from(decl.stride);
        shadow_write(st(m), key, at, &bytes);
        st(m).renderer.cache_write(key, at, &bytes);
    }
    // Indices: the stale bytes of the range, widened to whole 4-byte words.
    let i_start = start * isize;
    let (ikey, imade, istale) = {
        let d = st(m);
        let (c, made) = d.geometry.indices(ib, ilen);
        if c.dynamic() {
            return Ok(false);
        }
        (
            c.key,
            made,
            c.stale
                .take(i_start & !3..i_end.next_multiple_of(4).min(ilen)),
        )
    };
    if imade {
        st(m).renderer.cache_buffer(ikey, u64::from(ilen), true);
    }
    for r in istale {
        let (lo, hi) = (r.start & !3, r.end.next_multiple_of(4));
        let mut bytes = read_bytes(m, iptr + lo, hi.min(ilen) - lo)?;
        bytes.resize((hi - lo) as usize, 0);
        shadow_write(st(m), ikey, u64::from(lo), &bytes);
        st(m).renderer.cache_write(ikey, u64::from(lo), &bytes);
    }
    if st(m).geo_shadow.is_some() {
        let fresh_v = gather(m, &decl, first, num)?;
        let fresh_i = read_bytes(m, iptr + i_start, i_end - i_start)?;
        let vat = u64::from(first) * u64::from(decl.stride);
        let (vs, is_) = (streams.clone(), ib);
        let d = st(m);
        let bad_v = shadow_differs(d, key, vat, &fresh_v);
        let bad_i = shadow_differs(d, ikey, u64::from(i_start), &fresh_i);
        if bad_v.is_some() || bad_i.is_some() {
            d.geo_mismatches += 1;
            if d.geo_mismatches <= 20 {
                eprintln!(
                    "[geocheck] draw #{}: decl {h:#x} streams {vs:?} vertices {first}..{v_end} (first bad byte {bad_v:?}), index buffer {is_} bytes {i_start}..{i_end} (first bad {bad_i:?}), base {base}",
                    d.draws
                );
            }
        }
    }
    if st(m).drawhash.enabled() {
        // The call carries no bytes for a cached draw: hash what it reads from the buffers.
        let v = gather(m, &decl, first, num)?;
        let i = read_bytes(m, iptr + i_start, i_end - i_start)?;
        let g = crate::drawhash::fnv64(crate::drawhash::fnv64_of(&v), &i);
        st(m).drawhash.set_geometry(g);
    }
    let cached = crate::renderer::Cached {
        vertices: key,
        indices: ikey,
        first_index: start,
        index_count: n_index,
        base_vertex: base as i32,
        index32: isize == 4,
        vertex_bytes: u64::from(first) * u64::from(decl.stride)
            ..u64::from(v_end) * u64::from(decl.stride),
        index_bytes: u64::from(i_start)..u64::from(i_end),
    };
    submit_with(
        m,
        "DrawIndexedPrimitive",
        prim,
        count,
        decl.stride,
        Vec::new(),
        None,
        Some(cached),
    );
    Ok(true)
}

// ---------------------------------------------------------------- resources

fn alloc_resource(m: &mut Machine, r: Resource) -> u32 {
    let d = st(m);
    let id = d.next_id;
    d.next_id += 1;
    d.resources.insert(id, r);
    id
}

/// `CreateTexture(this, W, H, Levels, Usage, Format, Pool, IDirect3DTexture8**)`
/// Logs the first texture of each format (which formats a run uses; P8 draws white).
fn note_format(format: u32) {
    static SEEN: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
    let bit = 1u64 << (format % 64);
    let mut seen = SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if *seen & bit == 0 {
        *seen |= bit;
        eprintln!("[d3d8] first texture in format {format}");
    }
}

fn create_texture(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (w, h, levels, mut format, out) = (m.arg(1)?, m.arg(2)?, m.arg(3)?, m.arg(5)?, m.arg(7)?);
    if format == 0 {
        // A stopgap (the engine asks for D3DFMT_UNKNOWN, which real hardware refuses; which caps or format answer of ours
        // leads it there is open): one line per run with the guest caller's return address, to see when it is hit.
        static NOTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !NOTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            let ret_addr = m.mem().read_u32(m.cpu().gpr[4] /* ESP */).unwrap_or(0);
            eprintln!("[d3d8] CreateTexture: format 0 (UNKNOWN) taken as A8R8G8B8 (stopgap): {w}x{h} levels {levels} caller {ret_addr:#010x}");
        }
        format = 21;
    }
    if w == 0 || h == 0 || !FORMATS.contains(&format) {
        eprintln!("[d3d8] CreateTexture refused: {w}x{h} levels {levels} format {format} usage {:#x}", m.arg(4)?);
        return ret(m, D3DERR_INVALIDCALL, 8);
    }
    note_format(format);
    let full = 32 - w.max(h).leading_zeros();
    let levels = if levels == 0 { full } else { levels.min(full) };
    let mut lv = Vec::new();
    for l in 0..levels {
        let (lw, lh) = ((w >> l).max(1), (h >> l).max(1));
        let (pitch, rows) = level_shape(format, lw, lh);
        let ptr = win_api::alloc_guest(m, &vec![0u8; (pitch * rows) as usize])?;
        lv.push(Level {
            ptr,
            pitch,
            w: lw,
            h: lh,
            lock: None,
        });
    }
    let desc = TexDesc {
        width: w,
        height: h,
        levels,
        format,
    };
    let id = alloc_resource(m, Resource::Texture { desc, levels: lv });
    let usage = m.arg(4)?;
    let d = st(m);
    d.renderer.create_texture(id, desc);
    if let Some(t) = &mut d.trace {
        t.line(&format!(
            "CreateTexture(#{id} {w}x{h} levels {levels} fmt {format} usage {usage:#x})"
        ));
    }
    let obj = com::new_object(m, "IDirect3DTexture8", TEXTURE, 4)?;
    m.mem_mut().write_u32(com::object_data(obj), id)?;
    m.mem_mut().write_u32(out, obj)?;
    ret(m, D3D_OK, 8)
}

fn create_buffer(
    m: &mut Machine,
    iface: &'static str,
    methods: &[Method],
) -> Result<HostRet, ExecError> {
    let (len, tag, out) = (m.arg(1)?, m.arg(3)?, m.arg(5)?);
    let ptr = win_api::alloc_guest(m, &vec![0u8; len.max(1) as usize])?;
    let id = alloc_resource(
        m,
        Resource::Buffer {
            ptr,
            len,
            fvf_or_format: tag,
        },
    );
    let obj = com::new_object(m, iface, methods, 4)?;
    m.mem_mut().write_u32(com::object_data(obj), id)?;
    m.mem_mut().write_u32(out, obj)?;
    ret(m, D3D_OK, 6)
}

/// `CreateVertexBuffer(this, Length, Usage, FVF, Pool, IDirect3DVertexBuffer8**)`
fn create_vertex_buffer(m: &mut Machine) -> Result<HostRet, ExecError> {
    create_buffer(m, "IDirect3DVertexBuffer8", VERTEX_BUFFER)
}

/// `CreateIndexBuffer(this, Length, Usage, Format, Pool, IDirect3DIndexBuffer8**)`
fn create_index_buffer(m: &mut Machine) -> Result<HostRet, ExecError> {
    create_buffer(m, "IDirect3DIndexBuffer8", INDEX_BUFFER)
}

const RESOURCE_HEAD: [Method; 11] = [
    ("QueryInterface", Some(no_interface)),
    ("AddRef", Some(add_ref)),
    ("Release", Some(release_resource)),
    ("GetDevice", None),
    ("SetPrivateData", None),
    ("GetPrivateData", None),
    ("FreePrivateData", None),
    ("SetPriority", Some(ok2)),
    ("GetPriority", None),
    ("PreLoad", Some(dev_void1)),
    ("GetType", None),
];

fn dev_void1(_m: &mut Machine) -> Result<HostRet, ExecError> {
    Ok(HostRet::RetN(4))
}

pub(crate) const TEXTURE: &[Method] = &[
    RESOURCE_HEAD[0],
    RESOURCE_HEAD[1],
    RESOURCE_HEAD[2],
    RESOURCE_HEAD[3],
    RESOURCE_HEAD[4],
    RESOURCE_HEAD[5],
    RESOURCE_HEAD[6],
    RESOURCE_HEAD[7],
    RESOURCE_HEAD[8],
    RESOURCE_HEAD[9],
    RESOURCE_HEAD[10],
    ("SetLOD", Some(ok2)),
    ("GetLOD", Some(get_lod)),
    ("GetLevelCount", Some(get_level_count)),
    ("GetLevelDesc", Some(get_level_desc)),
    ("GetSurfaceLevel", Some(get_surface_level)),
    ("LockRect", Some(lock_rect)),
    ("UnlockRect", Some(unlock_rect)),
    ("AddDirtyRect", Some(ok2)),
];

fn get_lod(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0, 1)
}

fn texture(m: &mut Machine, obj: u32) -> Result<(u32, TexDesc, Vec<Level>), ExecError> {
    let id = res_id(m, obj)?;
    match st(m).resources.get(&id) {
        Some(Resource::Texture { desc, levels }) => Ok((id, *desc, levels.clone())),
        _ => Err(ExecError::Host(format!("not a texture: 0x{obj:08x}"))),
    }
}

fn get_level_count(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (_, desc, _) = texture(m, m.arg(0)?)?;
    ret(m, desc.levels, 1)
}

/// `GetLevelDesc(this, Level, D3DSURFACE_DESC*)`
fn get_level_desc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (obj, level, out) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let (_, desc, levels) = texture(m, obj)?;
    let Some(l) = levels.get(level as usize) else {
        return ret(m, D3DERR_INVALIDCALL, 3);
    };
    let (pitch, rows) = level_shape(desc.format, l.w, l.h);
    // Format, Type (TEXTURE = 3), Usage, Pool (MANAGED = 1), Size, MultiSampleType, W, H.
    for (i, v) in [desc.format, 3, 0, 1, pitch * rows, 0, l.w, l.h]
        .into_iter()
        .enumerate()
    {
        m.mem_mut().write_u32(out + 4 * i as u32, v)?;
    }
    ret(m, D3D_OK, 3)
}

/// `LockRect(this, Level, D3DLOCKED_RECT*, const RECT*, Flags)`
fn lock_rect(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (obj, level, out, prect) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let (id, desc, levels) = texture(m, obj)?;
    let Some(l) = levels.get(level as usize).cloned() else {
        return ret(m, D3DERR_INVALIDCALL, 5);
    };
    let rect = if prect == 0 {
        Rect {
            x: 0,
            y: 0,
            w: l.w,
            h: l.h,
        }
    } else {
        let r = |o| m.mem().read_u32(prect + o);
        let (x0, y0, x1, y1) = (r(0)?, r(4)?, r(8)?, r(12)?);
        Rect {
            x: x0,
            y: y0,
            w: x1.saturating_sub(x0),
            h: y1.saturating_sub(y0),
        }
    };
    let bits = match layout(desc.format) {
        (b, true) => l.ptr + (rect.y / 4) * l.pitch + (rect.x / 4) * b,
        (b, false) => l.ptr + rect.y * l.pitch + rect.x * b,
    };
    m.mem_mut().write_u32(out, l.pitch)?;
    m.mem_mut().write_u32(out + 4, bits)?;
    if let Some(Resource::Texture { levels, .. }) = st(m).resources.get_mut(&id) {
        levels[level as usize].lock = Some(rect);
    }
    ret(m, D3D_OK, 5)
}

/// `UnlockRect(this, Level)`: uploads the locked rectangle.
fn unlock_rect(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (obj, level) = (m.arg(0)?, m.arg(1)?);
    let (id, desc, levels) = texture(m, obj)?;
    let Some(l) = levels.get(level as usize).cloned() else {
        return ret(m, D3DERR_INVALIDCALL, 2);
    };
    let Some(rect) = l.lock else {
        return ret(m, D3DERR_INVALIDCALL, 2);
    };
    upload_rect(m, id, level, desc.format, l.ptr, l.pitch, rect)?;
    if let Some(Resource::Texture { levels, .. }) = st(m).resources.get_mut(&id) {
        levels[level as usize].lock = None;
    }
    ret(m, D3D_OK, 2)
}

/// Sends `rect` of a texture level's guest pixels to the renderer.
fn upload_rect(
    m: &mut Machine,
    id: u32,
    level: u32,
    format: u32,
    ptr: u32,
    pitch: u32,
    rect: Rect,
) -> Result<(), ExecError> {
    let (row_bytes, bytes) = rect_bytes(m, format, ptr, pitch, rect)?;
    st(m).renderer.upload(id, level, rect, row_bytes, &bytes);
    Ok(())
}

/// The rows of `rect` from a locked surface, tightly packed: (bytes per row, bytes).
pub(crate) fn rect_bytes(
    m: &mut Machine,
    format: u32,
    ptr: u32,
    pitch: u32,
    rect: Rect,
) -> Result<(u32, Vec<u8>), ExecError> {
    let mut bytes = Vec::new();
    let row_bytes = rect_bytes_into(m, format, ptr, pitch, rect, &mut bytes)?;
    Ok((row_bytes, bytes))
}

/// [`rect_bytes`] into `bytes` (replacing its contents, keeping its allocation): bytes per row.
fn rect_bytes_into(
    m: &Machine,
    format: u32,
    ptr: u32,
    pitch: u32,
    rect: Rect,
    bytes: &mut Vec<u8>,
) -> Result<u32, ExecError> {
    let (row_bytes, rows, first_row, first_col) = match layout(format) {
        (b, true) => (
            rect.w.div_ceil(4) * b,
            rect.h.div_ceil(4),
            rect.y / 4,
            (rect.x / 4) * b,
        ),
        (b, false) => (rect.w * b, rect.h, rect.y, rect.x * b),
    };
    bytes.clear();
    bytes.resize((row_bytes * rows) as usize, 0);
    if row_bytes > 0 {
        for (r, row) in bytes.chunks_mut(row_bytes as usize).enumerate() {
            m.mem()
                .read_bytes(ptr + (first_row + r as u32) * pitch + first_col, row)?;
        }
    }
    Ok(row_bytes)
}

const BUFFER_TAIL: [Method; 3] = [
    ("Lock", Some(buffer_lock)),
    ("Unlock", Some(ok1)),
    ("GetDesc", None),
];

pub(crate) const VERTEX_BUFFER: &[Method] = &[
    RESOURCE_HEAD[0],
    RESOURCE_HEAD[1],
    RESOURCE_HEAD[2],
    RESOURCE_HEAD[3],
    RESOURCE_HEAD[4],
    RESOURCE_HEAD[5],
    RESOURCE_HEAD[6],
    RESOURCE_HEAD[7],
    RESOURCE_HEAD[8],
    RESOURCE_HEAD[9],
    RESOURCE_HEAD[10],
    BUFFER_TAIL[0],
    BUFFER_TAIL[1],
    BUFFER_TAIL[2],
];

pub(crate) const INDEX_BUFFER: &[Method] = VERTEX_BUFFER;

/// `Lock(this, OffsetToLock, SizeToLock, BYTE** data, Flags)`: the buffer's guest memory.
fn buffer_lock(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (obj, offset, size, out) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let id = res_id(m, obj)?;
    let (ptr, len, _) = buffer(m, Some(id))?;
    if offset > len {
        return ret(m, D3DERR_INVALIDCALL, 5);
    }
    // The game may write anything in the locked range: its GPU copies are stale there.
    let end = if size == 0 {
        len
    } else {
        offset.saturating_add(size).min(len)
    };
    st(m).geometry.invalidate(id, offset..end);
    m.mem_mut().write_u32(out, ptr + offset)?;
    ret(m, D3D_OK, 5)
}

/// Stride from the FVF, for callers that need it (renderers).
pub fn stride_of(fvf: u32) -> u32 {
    fvf_stride(fvf)
}

// ---------------------------------------------------------------- surfaces

pub(crate) const SURFACE: &[Method] = &[
    ("QueryInterface", Some(no_interface)),
    ("AddRef", Some(add_ref)),
    ("Release", Some(release_surface)),
    ("GetDevice", None),
    ("SetPrivateData", None),
    ("GetPrivateData", None),
    ("FreePrivateData", None),
    ("GetContainer", None),
    ("GetDesc", Some(surface_get_desc)),
    ("LockRect", Some(surface_lock_rect)),
    ("UnlockRect", Some(surface_unlock_rect)),
];

/// A surface resource; `lockable` ones get guest pixels.
fn new_surface(
    m: &mut Machine,
    format: u32,
    w: u32,
    h: u32,
    lockable: bool,
    tex: Option<(u32, u32, u32, u32)>,
) -> Result<u32, ExecError> {
    let (ptr, pitch, tex) = match tex {
        Some((id, level, ptr, pitch)) => (ptr, pitch, Some((id, level))),
        None if lockable => {
            let (pitch, rows) = level_shape(format, w, h);
            let ptr = win_api::alloc_guest(m, &vec![0u8; (pitch * rows).max(4) as usize])?;
            (ptr, pitch, None)
        }
        None => (0, 0, None),
    };
    Ok(alloc_resource(
        m,
        Resource::Surface {
            format,
            w,
            h,
            ptr,
            pitch,
            tex,
            lock: None,
        },
    ))
}

/// A new COM reference to surface resource `id`, written to `out`. An `owns` reference frees
/// the surface on its last `Release`; others (the device's back buffer, depth buffer and
/// render target, texture levels) only view it.
fn hand_out_surface(m: &mut Machine, id: u32, out: u32, owns: bool) -> Result<(), ExecError> {
    let obj = com::new_object(m, "IDirect3DSurface8", SURFACE, 8)?;
    m.mem_mut().write_u32(com::object_data(obj), id)?;
    m.mem_mut()
        .write_u32(com::object_data(obj) + 4, u32::from(owns))?;
    m.mem_mut().write_u32(out, obj)?;
    Ok(())
}

#[allow(clippy::type_complexity)]
fn surface(
    m: &mut Machine,
    obj: u32,
) -> Result<
    (
        u32,
        u32,
        u32,
        u32,
        u32,
        u32,
        Option<(u32, u32)>,
        Option<Rect>,
    ),
    ExecError,
> {
    let id = res_id(m, obj)?;
    match st(m).resources.get(&id) {
        Some(&Resource::Surface {
            format,
            w,
            h,
            ptr,
            pitch,
            tex,
            lock,
        }) => Ok((id, format, w, h, ptr, pitch, tex, lock)),
        _ => Err(ExecError::Host(format!("not a surface: 0x{obj:08x}"))),
    }
}

/// `GetDirect3D(this, IDirect3D8**)`: a fresh `IDirect3D8`.
fn get_direct3d(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(1)?;
    let obj = com::new_object(m, "IDirect3D8", D3D8, 0)?;
    m.mem_mut().write_u32(out, obj)?;
    ret(m, D3D_OK, 2)
}

/// `GetBackBuffer(this, BackBuffer, Type, IDirect3DSurface8**)`
fn get_back_buffer(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(3)?;
    let id = st(m).back_surface;
    hand_out_surface(m, id, out, false)?;
    ret(m, D3D_OK, 4)
}

/// `GetRenderTarget(this, IDirect3DSurface8**)`
fn get_render_target(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(1)?;
    let id = st(m).target;
    hand_out_surface(m, id, out, false)?;
    ret(m, D3D_OK, 2)
}

/// `GetDepthStencilSurface(this, IDirect3DSurface8**)`
fn get_depth_stencil_surface(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(1)?;
    let id = st(m).depth_surface;
    hand_out_surface(m, id, out, false)?;
    ret(m, D3D_OK, 2)
}

/// `SetRenderTarget(this, IDirect3DSurface8* target, IDirect3DSurface8* depth)`: NULL keeps the
/// current target.
fn set_render_target(m: &mut Machine) -> Result<HostRet, ExecError> {
    let target = m.arg(1)?;
    if target != 0 {
        let id = res_id(m, target)?;
        let d = st(m);
        d.target = id;
        if let Some(t) = drawable_target(d)
            && t != d.bound_target
        {
            d.bound_target = t;
            d.renderer.set_target(t);
        }
        if let Some(t) = &mut d.trace {
            let what = if id == d.back_surface {
                "back".to_owned()
            } else {
                match d.resources.get(&id) {
                    Some(Resource::Surface {
                        w, h, tex, format, ..
                    }) => format!(
                        "offscreen #{id} {w}x{h} fmt {format} tex {}",
                        tex.map_or("none".into(), |(t, l)| format!("#{t} level {l}"))
                    ),
                    _ => format!("offscreen #{id}"),
                }
            };
            t.line(&format!("SetRenderTarget({what})"));
        }
    }
    reap(m)?;
    ret(m, D3D_OK, 3)
}

/// What the renderer draws into for the current target: `Some(None)` for the back buffer,
/// `Some(Some((texture, level)))` for a texture level, `None` for a target we can't draw into
/// yet (a plain render-target surface).
fn drawable_target(d: &crate::D3dState) -> Option<Option<(u32, u32)>> {
    if d.target == d.back_surface {
        return Some(None);
    }
    match d.resources.get(&d.target) {
        Some(Resource::Surface { tex: Some(t), .. }) => Some(Some(*t)),
        _ => None,
    }
}

/// `CreateRenderTarget(this, W, H, Format, MultiSample, Lockable, IDirect3DSurface8**)`
fn create_render_target(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (w, h, f, lockable, out) = (m.arg(1)?, m.arg(2)?, m.arg(3)?, m.arg(5)?, m.arg(6)?);
    let id = new_surface(m, f, w, h, lockable != 0, None)?;
    hand_out_surface(m, id, out, true)?;
    ret(m, D3D_OK, 7)
}

/// `CreateDepthStencilSurface(this, W, H, Format, MultiSample, IDirect3DSurface8**)`
fn create_depth_stencil_surface(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (w, h, f, out) = (m.arg(1)?, m.arg(2)?, m.arg(3)?, m.arg(5)?);
    let id = new_surface(m, f, w, h, false, None)?;
    hand_out_surface(m, id, out, true)?;
    ret(m, D3D_OK, 6)
}

/// `CreateImageSurface(this, W, H, Format, IDirect3DSurface8**)`: system-memory pixels.
fn create_image_surface(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (w, h, f, out) = (m.arg(1)?, m.arg(2)?, m.arg(3)?, m.arg(4)?);
    if w == 0 || h == 0 {
        return ret(m, D3DERR_INVALIDCALL, 5);
    }
    let id = new_surface(m, f, w, h, true, None)?;
    hand_out_surface(m, id, out, true)?;
    ret(m, D3D_OK, 5)
}

/// `GetSurfaceLevel(this, Level, IDirect3DSurface8**)`: a surface over the level's pixels.
fn get_surface_level(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (obj, level, out) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let (id, desc, levels) = texture(m, obj)?;
    let Some(l) = levels.get(level as usize).cloned() else {
        return ret(m, D3DERR_INVALIDCALL, 3);
    };
    let sid = match st(m).level_surfaces.get(&(id, level)) {
        Some(&sid) => sid,
        None => {
            let view = Some((id, level, l.ptr, l.pitch));
            let sid = new_surface(m, desc.format, l.w, l.h, true, view)?;
            st(m).level_surfaces.insert((id, level), sid);
            sid
        }
    };
    hand_out_surface(m, sid, out, false)?;
    ret(m, D3D_OK, 3)
}

/// `GetDesc(this, D3DSURFACE_DESC*)`
fn surface_get_desc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (obj, out) = (m.arg(0)?, m.arg(1)?);
    let (_, format, w, h, _, _, _, _) = surface(m, obj)?;
    let (pitch, rows) = level_shape(format, w, h);
    // Format, Type (SURFACE = 1), Usage, Pool, Size, MultiSampleType, Width, Height.
    for (i, v) in [format, 1, 0, 0, pitch * rows, 0, w, h]
        .into_iter()
        .enumerate()
    {
        m.mem_mut().write_u32(out + 4 * i as u32, v)?;
    }
    ret(m, D3D_OK, 2)
}

fn read_rect(m: &Machine, p: u32, w: u32, h: u32) -> Result<Rect, ExecError> {
    if p == 0 {
        return Ok(Rect { x: 0, y: 0, w, h });
    }
    let r = |o| m.mem().read_u32(p + o);
    let (x0, y0, x1, y1) = (r(0)?, r(4)?, r(8)?, r(12)?);
    Ok(Rect {
        x: x0,
        y: y0,
        w: x1.saturating_sub(x0),
        h: y1.saturating_sub(y0),
    })
}

/// Guest address of texel (x, y) (block-aligned for DXT).
fn texel_addr(format: u32, ptr: u32, pitch: u32, x: u32, y: u32) -> u32 {
    match layout(format) {
        (b, true) => ptr + (y / 4) * pitch + (x / 4) * b,
        (b, false) => ptr + y * pitch + x * b,
    }
}

/// `D3DLOCK_READONLY`: the game only reads the locked pixels.
const D3DLOCK_READONLY: u32 = 0x10;

/// `LockRect(this, D3DLOCKED_RECT*, const RECT*, Flags)`
fn surface_lock_rect(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (obj, out, prect, flags) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let (id, format, w, h, ptr, pitch, _, locked) = surface(m, obj)?;
    if ptr == 0 {
        return ret(m, D3DERR_INVALIDCALL, 4);
    }
    // A second lock of a locked back buffer fails, as in D3D8 (it would also take the first
    // lock's marker pixels for the game's copy).
    if id == st(m).back_surface && locked.is_some() {
        return ret(m, D3DERR_INVALIDCALL, 4);
    }
    let rect = read_rect(m, prect, w, h)?;
    m.mem_mut().write_u32(out, pitch)?;
    m.mem_mut()
        .write_u32(out + 4, texel_addr(format, ptr, pitch, rect.x, rect.y))?;
    let writable = id == st(m).back_surface && flags & D3DLOCK_READONLY == 0;
    // D3DDrv's PushHit or PopHit, batched (see `crate::hitbatch`): no read-back, GPU copies.
    if writable
        && prect == 0
        && let Some(kind) = st(m).hit.next.take()
        && let Some(r) = back_lock_hint(m).and_then(|r| inside(r, rect))
    {
        crate::hitbatch::lock(m, kind, r, format, ptr, pitch)?;
        if let Some(Resource::Surface { lock, .. }) = st(m).resources.get_mut(&id) {
            *lock = Some(r);
        }
        return ret(m, D3D_OK, 4);
    }
    // The whole surface is handed out, but a hinted lock is tracked over the hinted part only.
    let rect = if writable && prect == 0 {
        let (bw, bh) = st(m).backbuffer;
        let video = st(m).video_place.map(|p| cut_to(p.from, (bw, bh)));
        let hinted = back_lock_hint(m).or(video);
        if hinted.is_none() || video.is_some() {
            st(m).video_calls += 1;
        }
        hinted.map_or(Some(rect), |r| inside(r, rect))
    } else {
        Some(rect)
    };
    let Some(rect) = rect else {
        // The hint names nothing inside the surface: nothing to track.
        if let Some(Resource::Surface { lock, .. }) = st(m).resources.get_mut(&id) {
            *lock = Some(Rect { x: 0, y: 0, w: 0, h: 0 });
        }
        return ret(m, D3D_OK, 4);
    };
    // Where the game wrote this frame (`back_written`), the guest copy matches the renderer, once
    // read back if draws went over it (`fresh`). Read-only locks read nothing back: D3DDrv's
    // Present makes one every frame (ReadPixels into nothing, the ReduceMouseLag stall), right
    // after a movie frame was written and drawn over.
    let written = st(m).back_written;
    let mut fresh = written.filter(|_| writable).and_then(|r| inside(r, rect));
    if writable && st(m).back_stale {
        let refreshed = match fresh {
            Some(r) => refresh_back_copy(m, format, ptr, pitch, r)?,
            None => true,
        };
        if !refreshed {
            // Not current there after all: those pixels are marked like the rest.
            fresh = None;
        }
        // Current wherever the game wrote: what it writes during this lock reaches the renderer
        // at unlock, so only later draws make the copy stale again.
        if refreshed && written.is_none_or(|r| inside(r, rect) == Some(r)) {
            st(m).back_stale = false;
        }
    }
    if writable {
        // Remember what the game's copy held, to see what it changes (it is read back from the
        // GPU only where the game wrote this frame, so it is stale everywhere else). The locked
        // pixels then hold a marker, so unlock also sees what the game wrote with unchanged
        // values. The pixels the game wrote this frame (`fresh`, read back above if draws went
        // over them) keep their values instead: the game may read them (hit testing compares
        // them with its own marker), and as they match the renderer, a write of an equal value
        // needs no upload.
        let mut snap = std::mem::take(&mut st(m).back_spare[0]);
        let row_bytes = rect_bytes_into(m, format, ptr, pitch, rect, &mut snap)? as usize;
        if let Some(mark) = unwritten_mark(format) {
            let fill = mark_row(m, &mark, row_bytes);
            let bpp = layout(format).0;
            for r in 0..rect.h {
                let at = ptr + (rect.y + r) * pitch + rect.x * bpp;
                m.mem_mut().write_bytes(at, &fill[..row_bytes])?;
                if let Some(f) = fresh
                    && (f.y..f.y + f.h).contains(&(rect.y + r))
                {
                    let from = r as usize * row_bytes + ((f.x - rect.x) * bpp) as usize;
                    let len = (f.w * bpp) as usize;
                    m.mem_mut()
                        .write_bytes(at + (f.x - rect.x) * bpp, &snap[from..from + len])?;
                }
            }
            st(m).back_mark_row = (mark, fill);
        }
        st(m).back_lock = Some((flags, snap));
    }
    if let Some(Resource::Surface { lock, .. }) = st(m).resources.get_mut(&id) {
        *lock = Some(rect);
    }
    ret(m, D3D_OK, 4)
}

/// The back buffer lock hint's rectangle for this lock (see [`crate::set_back_lock_hint`]).
fn back_lock_hint(m: &mut Machine) -> Option<Rect> {
    let hint = st(m).back_lock_hint.take()?;
    let r = hint(m);
    st(m).back_lock_hint = Some(hint);
    r
}

/// Brings `rect` of the back buffer's guest copy up to date with what the renderer drew over
/// it. D3DDrv's hit testing (UViewport hit detection, which planning clicks use) writes a marker
/// colour into the hit rectangle, draws an actor and locks again to see whether any marker pixel
/// changed; on real hardware the lock shows the drawn pixels. Only the pixels the game wrote this
/// frame are read back (see `back_written`), and only for locks that may write, so the
/// per-frame `DisplayVideo` and `ReadPixels` locks don't wait for the GPU. Only colour bits come
/// from the renderer: a pixel whose colour the draws did not change keeps its exact bytes (the
/// unused X bits included), so an untouched marker still compares equal. Formats without a known
/// layout are left alone. False when nothing was read back.
fn refresh_back_copy(
    m: &mut Machine,
    format: u32,
    ptr: u32,
    pitch: u32,
    rect: Rect,
) -> Result<bool, ExecError> {
    if from_rgba(format, [0; 4], &mut [0u8; 4]).is_none() || rect.w == 0 || rect.h == 0 {
        return Ok(false);
    }
    st(m).back_read_backs += 1;
    let Some(img) = st(m).renderer.read_back_rect(rect) else {
        return Ok(false);
    };
    if (img.w, img.h) != (rect.w, rect.h) {
        return Ok(false);
    }
    let (row_bytes, mut bytes) = rect_bytes(m, format, ptr, pitch, rect)?;
    let bpp = layout(format).0 as usize;
    for (px, rgba) in bytes.chunks_mut(bpp).zip(img.rgba.chunks(4)) {
        from_rgba(format, [rgba[0], rgba[1], rgba[2], rgba[3]], px);
    }
    for (r, row) in bytes.chunks(row_bytes as usize).enumerate() {
        m.mem_mut()
            .write_bytes(ptr + (rect.y + r as u32) * pitch + rect.x * bpp as u32, row)?;
    }
    Ok(true)
}

/// The smallest rectangle covering `a` and `b`.
pub(crate) fn union(a: Rect, b: Rect) -> Rect {
    let (x0, y0) = (a.x.min(b.x), a.y.min(b.y));
    let (x1, y1) = ((a.x + a.w).max(b.x + b.w), (a.y + a.h).max(b.y + b.h));
    Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
}

/// `r` cut to `bounds` (None when nothing is left).
fn inside(r: Rect, bounds: Rect) -> Option<Rect> {
    let (x0, y0) = (r.x.max(bounds.x), r.y.max(bounds.y));
    let x1 = (r.x + r.w).min(bounds.x + bounds.w);
    let y1 = (r.y + r.h).min(bounds.y + bounds.h);
    (x1 > x0 && y1 > y0).then(|| Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
}

/// Puts an RGBA8 colour into pixel `px` of a back buffer `format`, keeping the bits the format
/// does not use for colour (X8, X1). None for formats it does not know.
pub(crate) fn from_rgba(format: u32, [r, g, b, a]: [u8; 4], px: &mut [u8]) -> Option<()> {
    // Nearest `bits`-bit value: the inverse of the 8-bit expansion uploads use.
    let q = |c: u8, bits: u32| -> u16 {
        let max = (1u32 << bits) - 1;
        ((u32::from(c) * max + 127) / 255) as u16
    };
    match format {
        21 => px.get_mut(..4)?.copy_from_slice(&[b, g, r, a]),
        22 => px.get_mut(..3)?.copy_from_slice(&[b, g, r]),
        23 => {
            let c = q(r, 5) << 11 | q(g, 6) << 5 | q(b, 5);
            px.get_mut(..2)?.copy_from_slice(&c.to_le_bytes());
        }
        24 | 25 => {
            let old = u16::from_le_bytes([*px.first()?, *px.get(1)?]);
            let top = if format == 25 {
                u16::from(a >= 0x80) << 15
            } else {
                old & 0x8000
            };
            let c = top | q(r, 5) << 10 | q(g, 5) << 5 | q(b, 5);
            px[..2].copy_from_slice(&c.to_le_bytes());
        }
        _ => return None,
    }
    Some(())
}

/// The smallest rectangle (in pixels, relative to `rect`) covering every pixel of `now` that
/// differs from `was`; both are `rect.h` rows of `rect.w` pixels of `bpp` bytes.
fn changed_box(was: &[u8], now: &[u8], rect: Rect, bpp: u32) -> Option<Rect> {
    let (rb, bpp) = ((rect.w * bpp) as usize, bpp as usize);
    if rb == 0 || was.len() != now.len() {
        return None;
    }
    let (mut x0, mut x1, mut y0, mut y1) = (usize::MAX, 0usize, usize::MAX, 0usize);
    for (row, (a, b)) in was.chunks(rb).zip(now.chunks(rb)).enumerate() {
        if a == b {
            continue;
        }
        let first = a.iter().zip(b).position(|(p, q)| p != q)? / bpp;
        let last = a.iter().zip(b).rposition(|(p, q)| p != q)? / bpp;
        x0 = x0.min(first);
        x1 = x1.max(last);
        y0 = y0.min(row);
        y1 = y1.max(row);
    }
    (y0 != usize::MAX).then(|| Rect {
        x: rect.x + x0 as u32,
        y: rect.y + y0 as u32,
        w: (x1 - x0 + 1) as u32,
        h: (y1 - y0 + 1) as u32,
    })
}

/// The marker [`surface_lock_rect`] fills a back buffer lock with: a pixel still holding it at
/// unlock was not written. None for block formats. Its padding byte is 0x5A, and Bink's 32-bit
/// copies write 0 there (every changed pixel of the loading emblem and a briefing movie, traced),
/// so a written 32-bit pixel does not read as unwritten. In a 16-bit format a written pixel of
/// exactly this value is taken as unwritten and keeps its old value.
///
/// Code that locks the back buffer without `READONLY` to read it sees the marker, except where
/// the game wrote this frame (read back from the renderer first if draws went over it). That is
/// what D3DDrv's hit testing reads (`PushHit`/`PopHit`: `GetRenderTarget`, `LockRect(NULL, 0)`,
/// a 0xFE0D sentinel in the hit box), and the planning map's clicks depend on it (see
/// `docs/re/planning-click-notes.md`).
fn unwritten_mark(format: u32) -> Option<Vec<u8>> {
    match layout(format) {
        (_, true) => None,
        (b, false) => Some(
            [0xC3, 0xA5, 0x3C, 0x5A]
                .iter()
                .copied()
                .cycle()
                .take(b as usize)
                .collect(),
        ),
    }
}

/// At least `len` bytes of `mark` over and over: the kept row when it was made from this very
/// mark (a row made for another pixel size would put a different marker in every other pixel),
/// else a new one. The caller puts it back in `back_mark_row` with its mark.
fn mark_row(m: &mut Machine, mark: &[u8], len: usize) -> Vec<u8> {
    let (kept_mark, row) = std::mem::take(&mut st(m).back_mark_row);
    if kept_mark == mark && row.len() >= len {
        return row;
    }
    mark.iter().copied().cycle().take(len).collect()
}

/// What a back buffer lock did, from [`take_written`].
struct LockWrites {
    /// The smallest rectangle (absolute, like the lock's) covering the pixels the game wrote.
    written: Option<Rect>,
    /// The same for the pixels whose value changed.
    changed: Option<Rect>,
    /// The rows (relative to the lock) that held marker pixels: restored in `now`, they must be
    /// written back to the guest.
    restored: Vec<u32>,
}

/// A bounding box of pixels (columns x0..=x1, rows y0..=y1), grown a row at a time.
#[derive(Default)]
struct BoxAcc(Option<(usize, usize, usize, usize)>);

impl BoxAcc {
    fn add(&mut self, row: usize, span: Option<(usize, usize)>) {
        let Some((first, last)) = span else { return };
        let b = self.0.get_or_insert((first, last, row, row));
        (b.0, b.1, b.3) = (b.0.min(first), b.1.max(last), row);
    }

    fn rect(&self, at: Rect) -> Option<Rect> {
        self.0.map(|(x0, x1, y0, y1)| Rect {
            x: at.x + x0 as u32,
            y: at.y + y0 as u32,
            w: (x1 - x0 + 1) as u32,
            h: (y1 - y0 + 1) as u32,
        })
    }
}

/// Grows a row's first..=last column span by `col`.
fn note(span: &mut Option<(usize, usize)>, col: usize) {
    span.get_or_insert((col, col)).1 = col;
}

/// Splits an unlocked rectangle's pixels into what the game wrote: puts the old value back in
/// every pixel of `now` still holding `mark` (`mark_row` is at least a row of the marker).
/// None when the two copies differ in size: then `now` may still hold marker pixels and must
/// not be written back or sent.
fn take_written(
    now: &mut [u8],
    was: &[u8],
    mark: &[u8],
    mark_row: &[u8],
    rect: Rect,
) -> Option<LockWrites> {
    debug_assert_eq!(
        now.len(),
        was.len(),
        "lock and unlock copies differ in size"
    );
    let bpp = mark.len();
    let rb = rect.w as usize * bpp;
    if rb == 0 || now.len() != was.len() || mark_row.len() < rb {
        return None;
    }
    let (mut written, mut changed) = (BoxAcc::default(), BoxAcc::default());
    let mut restored = Vec::new();
    for (row, (n, w)) in now
        .chunks_exact_mut(rb)
        .zip(was.chunks_exact(rb))
        .enumerate()
    {
        if *n == mark_row[..rb] {
            // Untouched (most rows of a whole-buffer lock): one compare, then the old row.
            n.copy_from_slice(w);
            restored.push(row as u32);
            continue;
        }
        let (mut wr, mut ch, mut any_mark) = (None, None, false);
        if let Ok(m4) = <[u8; 4]>::try_from(mark) {
            let m4 = u32::from_ne_bytes(m4);
            let pixels = n.as_chunks_mut::<4>().0.iter_mut();
            for (col, (p, o)) in pixels.zip(w.as_chunks::<4>().0).enumerate() {
                let (pv, ov) = (u32::from_ne_bytes(*p), u32::from_ne_bytes(*o));
                if pv == m4 {
                    *p = *o;
                    any_mark = true;
                } else {
                    note(&mut wr, col);
                    if pv != ov {
                        note(&mut ch, col);
                    }
                }
            }
        } else {
            for (col, (p, o)) in n.chunks_exact_mut(bpp).zip(w.chunks_exact(bpp)).enumerate() {
                if p == mark {
                    p.copy_from_slice(o);
                    any_mark = true;
                } else {
                    note(&mut wr, col);
                    if p != o {
                        note(&mut ch, col);
                    }
                }
            }
        }
        written.add(row, wr);
        changed.add(row, ch);
        if any_mark {
            restored.push(row as u32);
        }
    }
    Some(LockWrites {
        written: written.rect(rect),
        changed: changed.rect(rect),
        restored,
    })
}

/// `r` (left, top, width, height) as far as it is in a picture of `w` x `h`.
fn cut_to(r: [i32; 4], (w, h): (u32, u32)) -> Rect {
    let (x0, y0) = (r[0].clamp(0, w as i32), r[1].clamp(0, h as i32));
    let (x1, y1) = ((r[0] + r[2]).clamp(x0, w as i32), (r[1] + r[3]).clamp(y0, h as i32));
    Rect { x: x0 as u32, y: y0 as u32, w: (x1 - x0) as u32, h: (y1 - y0) as u32 }
}

/// Sends the video frame in `now`, the pixels of `rect` of the back buffer, to its `place`.
fn send_video(m: &mut Machine, format: u32, rect: Rect, now: &[u8], place: crate::VideoPlace) {
    let (bw, bh) = st(m).backbuffer;
    let (from, to) = (cut_to(place.from, (bw, bh)), cut_to(place.to, (bw, bh)));
    let Some(from) = inside(from, rect).filter(|r| r.w > 0 && r.h > 0 && to.w > 0 && to.h > 0) else { return };
    let (bpp, row) = (layout(format).0 as usize, rect.w as usize * layout(format).0 as usize);
    let mut bytes = Vec::with_capacity(from.w as usize * from.h as usize * bpp);
    for y in from.y - rect.y..from.y - rect.y + from.h {
        let at = y as usize * row + (from.x - rect.x) as usize * bpp;
        bytes.extend_from_slice(&now[at..at + from.w as usize * bpp]);
    }
    let s = st(m);
    s.renderer.video_frame(format, (from.w, from.h), &bytes, to, place.alone);
    s.back_writes += 1;
}

/// Whether `RS3_TRACE_MOVIE` is set (read once): one log line per back buffer write.
fn trace_movie() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("RS3_TRACE_MOVIE").is_some())
}

/// `UnlockRect(this)`: a texture level's rectangle is uploaded. The back buffer's guest copy
/// is only what the game wrote into it (Bink video frames). Only the part that changed since
/// `LockRect` goes to the renderer, or, after the game drew over the back buffer, everything this
/// lock wrote (the GPU copy lost the unchanged pixels too); nothing for a read-only lock.
fn surface_unlock_rect(m: &mut Machine) -> Result<HostRet, ExecError> {
    let obj = m.arg(0)?;
    let (id, format, _, _, ptr, pitch, tex, lock) = surface(m, obj)?;
    let Some(rect) = lock else {
        return ret(m, D3DERR_INVALIDCALL, 1);
    };
    if let Some((tex_id, level)) = tex {
        upload_rect(m, tex_id, level, format, ptr, pitch, rect)?;
    } else if id == st(m).back_surface
        && let Some((kind, r)) = st(m).hit.locked.take()
    {
        crate::hitbatch::unlock(m, kind, r, format, ptr, pitch)?;
    } else if id == st(m).back_surface
        && let Some((_, was)) = st(m).back_lock.take()
    {
        let mut now = std::mem::take(&mut st(m).back_spare[1]);
        let row_bytes = rect_bytes_into(m, format, ptr, pitch, rect, &mut now)?;
        let bpp = layout(format).0;
        let marked = unwritten_mark(format).map(|mark| {
            let fill = mark_row(m, &mark, row_bytes as usize);
            let w = take_written(&mut now, &was, &mark, &fill, rect);
            st(m).back_mark_row = (mark, fill);
            w
        });
        let (written, changed) = match marked {
            Some(Some(w)) => {
                // Put the pixels the game did not write back as they were.
                for &r in &w.restored {
                    let at = (r * row_bytes) as usize;
                    let row = &now[at..at + row_bytes as usize];
                    m.mem_mut()
                        .write_bytes(ptr + (rect.y + r) * pitch + rect.x * bpp, row)?;
                }
                (w.written, w.changed)
            }
            // The copies don't line up: `now` may hold markers, so nothing is sent.
            Some(None) => (None, None),
            None => {
                let c = changed_box(&was, &now, rect, bpp);
                (c, c)
            }
        };
        if let Some(place) = st(m).video_place {
            // The guest's copy keeps the frame at the game's size, the renderer has it elsewhere: this is
            // not a part of the back buffer that both hold.
            send_video(m, format, rect, &now, place);
            st(m).back_spare = [was, now];
            if let Some(Resource::Surface { lock, .. }) = st(m).resources.get_mut(&id) {
                *lock = None;
            }
            return ret(m, D3D_OK, 1);
        }
        if let Some(c) = written {
            let w = &mut st(m).back_written;
            *w = Some(w.map_or(c, |w| union(w, c)));
        }
        let redraw = std::mem::take(&mut st(m).back_drawn);
        let dirty = if redraw { written } else { changed };
        if let Some(dirty) = dirty {
            let (sub_row, mut bytes) = (dirty.w * bpp, Vec::new());
            for r in dirty.y - rect.y..dirty.y - rect.y + dirty.h {
                let at = (r * row_bytes + (dirty.x - rect.x) * bpp) as usize;
                bytes.extend_from_slice(&now[at..at + sub_row as usize]);
            }
            st(m)
                .renderer
                .write_back_buffer(format, dirty, sub_row, &bytes);
            let s = st(m);
            s.back_writes += 1;
            if trace_movie() {
                static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
                eprintln!(
                    "[movie] frame {} {}x{} at {:.3} s",
                    s.back_writes,
                    dirty.w,
                    dirty.h,
                    T0.get_or_init(std::time::Instant::now).elapsed().as_secs_f64()
                );
            }
        }
        st(m).back_spare = [was, now];
    }
    if let Some(Resource::Surface { lock, .. }) = st(m).resources.get_mut(&id) {
        *lock = None;
    }
    ret(m, D3D_OK, 1)
}

/// `CopyRects(this, src, const RECT* rects, count, dst, const POINT* points)`: copies pixels
/// between lockable surfaces of one format (whole surface when `rects` is NULL); a texture
/// level destination is uploaded.
fn copy_rects(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (src, prects, n, dst, ppoints) = (m.arg(1)?, m.arg(2)?, m.arg(3)?, m.arg(4)?, m.arg(5)?);
    let (sid, did) = (res_id(m, src)?, res_id(m, dst)?);
    if let Some(t) = &mut st(m).trace {
        t.line(&format!("CopyRects(#{sid} -> #{did}, {n} rects)"));
    }
    let (_, sf, sw, sh, sptr, spitch, _, _) = surface(m, src)?;
    let (_, df, dw, dh, dptr, dpitch, dtex, _) = surface(m, dst)?;
    if sf != df || sptr == 0 || dptr == 0 {
        return ret(m, D3DERR_INVALIDCALL, 6);
    }
    let rects: Vec<Rect> = if prects == 0 {
        vec![Rect {
            x: 0,
            y: 0,
            w: sw,
            h: sh,
        }]
    } else {
        (0..n.min(1024))
            .map(|i| read_rect(m, prects + 16 * i, sw, sh))
            .collect::<Result<_, _>>()?
    };
    for (i, r) in rects.iter().enumerate() {
        let (dx, dy) = if ppoints == 0 {
            (r.x, r.y)
        } else {
            let p = ppoints + 8 * i as u32;
            (m.mem().read_u32(p)?, m.mem().read_u32(p + 4)?)
        };
        let w = r.w.min(sw.saturating_sub(r.x)).min(dw.saturating_sub(dx));
        let h = r.h.min(sh.saturating_sub(r.y)).min(dh.saturating_sub(dy));
        let (row_bytes, rows, step) = match layout(sf) {
            (b, true) => (w.div_ceil(4) * b, h.div_ceil(4), 4),
            (b, false) => (w * b, h, 1),
        };
        for row in 0..rows {
            let from = texel_addr(sf, sptr, spitch, r.x, r.y + row * step);
            let to = texel_addr(df, dptr, dpitch, dx, dy + row * step);
            let bytes = read_bytes(m, from, row_bytes)?;
            m.mem_mut().write_bytes(to, &bytes)?;
        }
        if let Some((tex_id, level)) = dtex {
            let rect = Rect { x: dx, y: dy, w, h };
            upload_rect(m, tex_id, level, df, dptr, dpitch, rect)?;
        }
    }
    ret(m, D3D_OK, 6)
}

// ---------------------------------------------------------------- lifetime

/// Whether the device still has resource `id` bound (stream, indices, texture stage, target).
fn is_bound(d: &D3dState, id: u32) -> bool {
    d.streams.iter().any(|s| s.0 == Some(id))
        || d.indices.0 == Some(id)
        || d.textures.contains(&Some(id))
        || d.target == id
        || d.back_surface == id
        || d.depth_surface == id
}

/// Frees the orphans that are no longer bound (after a binding changed).
fn reap(m: &mut Machine) -> Result<(), ExecError> {
    let d = st(m);
    let free: Vec<u32> = d
        .orphans
        .iter()
        .copied()
        .filter(|&id| !is_bound(d, id))
        .collect();
    for id in free {
        st(m).orphans.remove(&id);
        free_resource(m, id)?;
    }
    Ok(())
}

/// Removes resource `id`: frees its guest memory and tells the renderer. A resource the device
/// still has bound waits (as an orphan) until it is unbound.
fn free_resource(m: &mut Machine, id: u32) -> Result<(), ExecError> {
    if is_bound(st(m), id) {
        st(m).orphans.insert(id);
        return Ok(());
    }
    let Some(r) = st(m).resources.remove(&id) else {
        return Ok(());
    };
    match r {
        Resource::Texture { levels, .. } => {
            for l in levels {
                win_api::free_guest(m, l.ptr)?;
            }
            let d = st(m);
            d.renderer.destroy(id);
            let keys: Vec<(u32, u32)> = d
                .level_surfaces
                .keys()
                .filter(|(t, _)| *t == id)
                .copied()
                .collect();
            for k in keys {
                if let Some(v) = d.level_surfaces.remove(&k) {
                    d.resources.remove(&v);
                }
            }
        }
        Resource::Buffer { ptr, .. } => {
            win_api::free_guest(m, ptr)?;
            let d = st(m);
            for k in d.geometry.forget_buffer(id) {
                d.renderer.cache_drop(k);
            }
        }
        Resource::Surface { ptr, tex: None, .. } if ptr != 0 => win_api::free_guest(m, ptr)?,
        Resource::Surface { .. } => {}
        Resource::Cube { faces, .. } => {
            for l in faces.into_iter().flatten() {
                win_api::free_guest(m, l.ptr)?;
            }
            let d = st(m);
            d.renderer.destroy(id);
            let keys: Vec<(u32, u32)> = d
                .level_surfaces
                .keys()
                .filter(|(t, _)| *t == id)
                .copied()
                .collect();
            for k in keys {
                if let Some(v) = d.level_surfaces.remove(&k) {
                    d.resources.remove(&v);
                }
            }
        }
    }
    Ok(())
}

/// `ULONG Release(this)` for textures and buffers: the last one frees the resource.
fn release_resource(m: &mut Machine) -> Result<HostRet, ExecError> {
    let this = m.arg(0)?;
    if m.mem().read_u32(this + 4)? == 1 {
        let id = res_id(m, this)?;
        free_resource(m, id)?;
        // The object itself is freed now: a binding keeps the resource (an orphan), but
        // `GetStreamSource`/`GetIndices` no longer hand the object out.
        let d = st(m);
        for o in d.stream_objs.iter_mut().filter(|o| **o == this) {
            *o = 0;
        }
        if d.index_obj == this {
            d.index_obj = 0;
        }
    }
    release(m)
}

/// `ULONG Release(this)` for surfaces: only an owning reference frees the surface.
fn release_surface(m: &mut Machine) -> Result<HostRet, ExecError> {
    let this = m.arg(0)?;
    if m.mem().read_u32(this + 4)? == 1 && m.mem().read_u32(com::object_data(this) + 4)? != 0 {
        let id = res_id(m, this)?;
        free_resource(m, id)?;
    }
    release(m)
}

// ---------------------------------------------------------------- cube textures

pub(crate) const CUBE_TEXTURE: &[Method] = &[
    RESOURCE_HEAD[0],
    RESOURCE_HEAD[1],
    RESOURCE_HEAD[2],
    RESOURCE_HEAD[3],
    RESOURCE_HEAD[4],
    RESOURCE_HEAD[5],
    RESOURCE_HEAD[6],
    RESOURCE_HEAD[7],
    RESOURCE_HEAD[8],
    RESOURCE_HEAD[9],
    RESOURCE_HEAD[10],
    ("SetLOD", Some(ok2)),
    ("GetLOD", Some(get_lod)),
    ("GetLevelCount", Some(cube_level_count)),
    ("GetLevelDesc", Some(cube_level_desc)),
    ("GetCubeMapSurface", Some(cube_map_surface)),
    ("LockRect", Some(cube_lock_rect)),
    ("UnlockRect", Some(cube_unlock_rect)),
    ("AddDirtyRect", Some(ok3)),
];

/// `CreateCubeTexture(this, EdgeLength, Levels, Usage, Format, Pool, IDirect3DCubeTexture8**)`:
/// six faces of guest-memory levels.
fn create_cube_texture(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (edge, levels, format, out) = (m.arg(1)?, m.arg(2)?, m.arg(4)?, m.arg(6)?);
    if edge == 0 || !FORMATS.contains(&format) {
        return ret(m, D3DERR_INVALIDCALL, 7);
    }
    let full = 32 - edge.leading_zeros();
    let levels = if levels == 0 { full } else { levels.min(full) };
    let mut faces = Vec::new();
    for _ in 0..6 {
        let mut lv = Vec::new();
        for l in 0..levels {
            let e = (edge >> l).max(1);
            let (pitch, rows) = level_shape(format, e, e);
            let ptr = win_api::alloc_guest(m, &vec![0u8; (pitch * rows) as usize])?;
            lv.push(Level {
                ptr,
                pitch,
                w: e,
                h: e,
                lock: None,
            });
        }
        faces.push(lv);
    }
    let desc = TexDesc {
        width: edge,
        height: edge,
        levels,
        format,
    };
    let id = alloc_resource(m, Resource::Cube { desc, faces });
    st(m).renderer.create_cube_texture(id, desc);
    let obj = com::new_object(m, "IDirect3DCubeTexture8", CUBE_TEXTURE, 4)?;
    m.mem_mut().write_u32(com::object_data(obj), id)?;
    m.mem_mut().write_u32(out, obj)?;
    ret(m, D3D_OK, 7)
}

fn cube(m: &mut Machine, obj: u32) -> Result<(u32, TexDesc, Vec<Vec<Level>>), ExecError> {
    let id = res_id(m, obj)?;
    match st(m).resources.get(&id) {
        Some(Resource::Cube { desc, faces }) => Ok((id, *desc, faces.clone())),
        _ => Err(ExecError::Host(format!("not a cube texture: 0x{obj:08x}"))),
    }
}

fn cube_level_count(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (_, desc, _) = cube(m, m.arg(0)?)?;
    ret(m, desc.levels, 1)
}

/// `GetLevelDesc(this, Level, D3DSURFACE_DESC*)`
fn cube_level_desc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (obj, level, out) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let (_, desc, faces) = cube(m, obj)?;
    let Some(l) = faces[0].get(level as usize) else {
        return ret(m, D3DERR_INVALIDCALL, 3);
    };
    let (pitch, rows) = level_shape(desc.format, l.w, l.h);
    // Format, Type (SURFACE = 1), Usage, Pool (MANAGED = 1), Size, MultiSampleType, W, H.
    for (i, v) in [desc.format, 1, 0, 1, pitch * rows, 0, l.w, l.h]
        .into_iter()
        .enumerate()
    {
        m.mem_mut().write_u32(out + 4 * i as u32, v)?;
    }
    ret(m, D3D_OK, 3)
}

/// `GetCubeMapSurface(this, Face, Level, IDirect3DSurface8**)`: a view of that face level.
fn cube_map_surface(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (obj, face, level, out) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let (id, desc, faces) = cube(m, obj)?;
    let Some(l) = faces
        .get(face as usize)
        .and_then(|f| f.get(level as usize))
        .cloned()
    else {
        return ret(m, D3DERR_INVALIDCALL, 4);
    };
    let key = (id, face_level(face, level));
    let sid = match st(m).level_surfaces.get(&key) {
        Some(&sid) => sid,
        None => {
            let view = Some((id, key.1, l.ptr, l.pitch));
            let sid = new_surface(m, desc.format, l.w, l.h, true, view)?;
            st(m).level_surfaces.insert(key, sid);
            sid
        }
    };
    hand_out_surface(m, sid, out, false)?;
    ret(m, D3D_OK, 4)
}

/// `LockRect(this, Face, Level, D3DLOCKED_RECT*, const RECT*, Flags)`
fn cube_lock_rect(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (obj, face, level, out, prect) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?, m.arg(4)?);
    let (id, desc, faces) = cube(m, obj)?;
    let Some(l) = faces
        .get(face as usize)
        .and_then(|f| f.get(level as usize))
        .cloned()
    else {
        return ret(m, D3DERR_INVALIDCALL, 6);
    };
    let r = read_rect(m, prect, l.w, l.h)?;
    m.mem_mut().write_u32(out, l.pitch)?;
    m.mem_mut()
        .write_u32(out + 4, texel_addr(desc.format, l.ptr, l.pitch, r.x, r.y))?;
    if let Some(Resource::Cube { faces, .. }) = st(m).resources.get_mut(&id) {
        faces[face as usize][level as usize].lock = Some(r);
    }
    ret(m, D3D_OK, 6)
}

/// `UnlockRect(this, Face, Level)`: uploads the locked rectangle of that face.
fn cube_unlock_rect(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (obj, face, level) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let (id, desc, faces) = cube(m, obj)?;
    let Some(l) = faces.get(face as usize).and_then(|f| f.get(level as usize)).cloned() else {
        return ret(m, D3DERR_INVALIDCALL, 3);
    };
    let Some(rect) = l.lock else {
        return ret(m, D3DERR_INVALIDCALL, 3);
    };
    upload_rect(m, id, face_level(face, level), desc.format, l.ptr, l.pitch, rect)?;
    if let Some(Resource::Cube { faces, .. }) = st(m).resources.get_mut(&id) {
        faces[face as usize][level as usize].lock = None;
    }
    ret(m, D3D_OK, 3)
}

#[cfg(test)]
mod cover_tests {
    use super::cover_indices;

    #[test]
    fn a_range_that_holds_its_indices_is_left_alone() {
        assert_eq!(cover_indices(10, 20, Some((10, 29))), (10, 20, false));
        assert_eq!(cover_indices(10, 20, Some((12, 25))), (10, 20, false));
        assert_eq!(cover_indices(10, 20, None), (10, 20, false));
    }

    #[test]
    fn indices_past_the_declared_range_widen_it() {
        assert_eq!(cover_indices(10, 20, Some((10, 40))), (10, 31, true));
        assert_eq!(cover_indices(10, 20, Some((4, 29))), (4, 26, true));
        assert_eq!(cover_indices(10, 20, Some((4, 40))), (4, 37, true));
    }

    #[test]
    fn a_declared_zero_count_is_covered_too() {
        assert_eq!(cover_indices(5, 0, Some((5, 9))), (5, 5, true));
    }
}

/// Cost of finding 2,000 draws' index spans (300 16-bit indices each, from one static index
/// buffer): scanning guest memory every draw against the kept spans. Indicative only:
///
///     cargo test --release -p d3d8 --lib index_span_cost_bench -- --ignored --nocapture
/// Draw data read from guest memory: the guest's bytes and errors, in a buffer that is not
/// zero-filled first (the copy overwrites all of it), and 16-bit indices in one allocation.
#[cfg(test)]
mod guest_reads {
    use super::{read_bytes, read_indices};
    use crate::alloc_count::{allocations, zeroed_allocations};

    const AT: u32 = 0x1000_0000;

    fn machine() -> x86_jit::Machine {
        let mut mem = guest_mem::GuestMemory::new().unwrap();
        mem.map(AT, 0x3000, guest_mem::Prot::RW).unwrap();
        let data: Vec<u8> = (0..0x3000u32).map(|i| (i * 31 + 7) as u8).collect();
        mem.write_bytes(AT, &data).unwrap();
        x86_jit::Machine::new(mem).unwrap()
    }

    fn guest(m: &x86_jit::Machine, p: u32, len: u32) -> Vec<u8> {
        let mut b = vec![0u8; len as usize];
        m.mem().read_bytes(p, &mut b).unwrap();
        b
    }

    #[test]
    fn reads_return_the_guest_bytes_and_errors() {
        let m = machine();
        for (p, len) in [(AT, 0), (AT + 1, 7), (AT + 0xFF0, 0x40), (AT, 0x3000)] {
            assert_eq!(read_bytes(&m, p, len).unwrap(), guest(&m, p, len));
        }
        for (p, n) in [(AT, 0), (AT + 0xFFE, 3), (AT + 6, 0x600)] {
            let b = guest(&m, p, 2 * n);
            let want: Vec<u16> = b.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            assert_eq!(read_indices(&m, p, n, 101).unwrap(), want);
            let b = guest(&m, p, 4 * n);
            let want: Vec<u16> = b.chunks(4).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            assert_eq!(read_indices(&m, p, n, 102).unwrap(), want);
        }
        let mut buf = vec![0u8; 0x20];
        let err = m.mem().read_bytes(AT + 0x2FF0, &mut buf).unwrap_err();
        let want = format!("{:?}", x86_jit::ExecError::from(err));
        assert_eq!(format!("{:?}", read_bytes(&m, AT + 0x2FF0, 0x20).unwrap_err()), want);
        assert_eq!(format!("{:?}", read_indices(&m, AT + 0x2FF0, 0x10, 101).unwrap_err()), want);
    }

    #[test]
    fn reads_zero_fill_nothing_and_16_bit_indices_allocate_once() {
        let m = machine();
        let (a, z) = (allocations(), zeroed_allocations());
        read_bytes(&m, AT + 0x10, 0x1800).unwrap();
        read_indices(&m, AT + 0x10, 0x400, 101).unwrap();
        assert_eq!(zeroed_allocations() - z, 0, "zero-filled buffers");
        assert_eq!(allocations() - a, 2, "allocations for one read and one 16-bit index read");
    }
}

#[cfg(test)]
mod span_bench {
    use super::index_span_guest;
    use crate::geocache::{GeoCache, SpanKey};

    #[test]
    #[ignore]
    fn index_span_cost_bench() {
        const DRAWS: u32 = 2000;
        const N: u32 = 300;
        const AT: u32 = 0x1000_0000;
        let mut mem = guest_mem::GuestMemory::new().unwrap();
        mem.map(AT, 2 * DRAWS * N, guest_mem::Prot::RW).unwrap();
        let idx: Vec<u8> = (0..DRAWS * N).flat_map(|i| ((i * 7919) as u16).to_le_bytes()).collect();
        mem.write_bytes(AT, &idx).unwrap();
        let m = x86_jit::Machine::new(mem).unwrap();
        let frames = 200u32;
        let t = std::time::Instant::now();
        let mut sum = 0u64;
        for _ in 0..frames {
            for d in 0..DRAWS {
                let s = index_span_guest(&m, AT + 2 * d * N, N, 101).unwrap().unwrap();
                sum += u64::from(s.1);
            }
        }
        let scan = t.elapsed().as_secs_f64() / f64::from(frames);
        let mut g = GeoCache::default();
        for d in 0..DRAWS {
            let s = index_span_guest(&m, AT + 2 * d * N, N, 101).unwrap();
            g.put_span(1, SpanKey { start: d * N, n: N, format: 101 }, s);
        }
        let t = std::time::Instant::now();
        for _ in 0..frames {
            for d in 0..DRAWS {
                let s = g.span(1, SpanKey { start: d * N, n: N, format: 101 }).unwrap().unwrap();
                sum += u64::from(s.1);
            }
        }
        let kept = t.elapsed().as_secs_f64() / f64::from(frames);
        eprintln!(
            "index spans, 2000 draws of {N} indices: scan {:.1} us a frame ({:.0} ns a draw), kept {:.1} us a frame ({:.0} ns a draw) [{sum}]",
            scan * 1e6,
            scan * 1e9 / f64::from(DRAWS),
            kept * 1e6,
            kept * 1e9 / f64::from(DRAWS)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::from_rgba;
    use crate::gpu::texture::to_rgba;

    /// A pixel the renderer got from the guest comes back as exactly the same bytes, so an
    /// undrawn hit-test marker still compares equal after a read-back.
    #[test]
    fn sixteen_bit_pixels_survive_the_round_trip() {
        for format in [23u32, 24, 25] {
            for v in 0..=u16::MAX {
                let bytes = v.to_le_bytes();
                let rgba = to_rgba(format, 1, 1, 2, &bytes);
                let mut px = bytes;
                from_rgba(format, [rgba[0], rgba[1], rgba[2], rgba[3]], &mut px).unwrap();
                assert_eq!(px, bytes, "format {format} pixel {v:#06x}");
            }
        }
    }

    #[test]
    fn x8_bytes_are_kept_and_a8_is_taken() {
        let mut px = [0x0D, 0xFE, 0x00, 0x00];
        from_rgba(22, [0x00, 0xFE, 0x0D, 0xFF], &mut px).unwrap();
        assert_eq!(px, [0x0D, 0xFE, 0x00, 0x00]);
        from_rgba(21, [0x11, 0x22, 0x33, 0x44], &mut px).unwrap();
        assert_eq!(px, [0x33, 0x22, 0x11, 0x44]);
        assert!(from_rgba(0x3154_5844, [0; 4], &mut px).is_none(), "DXT1");
    }
}
