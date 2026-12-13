//! IDirect3D8 / IDirect3DDevice8 over the recording renderer.

mod common;

use common::{D3D, DEV, call, device, env};
use win_api::testing::scratch;

const D3DFMT_X8R8G8B8: u32 = 22;

#[test]
fn create_device_and_present() {
    let mut e = env(None);
    let (d3d, dev) = device(&mut e.m);
    assert_eq!(call(&mut e.m, D3D, "GetAdapterCount", &[d3d]), 1);
    let n = call(&mut e.m, D3D, "GetAdapterModeCount", &[d3d, 0]);
    let mode = scratch(&mut e.m, &[0u8; 16]);
    let modes: Vec<(u32, u32, u32)> = (0..n)
        .map(|i| {
            assert_eq!(
                call(&mut e.m, D3D, "EnumAdapterModes", &[d3d, 0, i, mode]),
                0
            );
            let r = |o| e.m.mem().read_u32(mode + o).unwrap();
            (r(0), r(4), r(12))
        })
        .collect();
    assert!(modes.contains(&(800, 600, D3DFMT_X8R8G8B8)), "{modes:?}");
    // The default desktop: the six modes the game has always been given, 1920x1080 the largest.
    assert_eq!(modes.len(), win_api::window::modes_for(&[]).len(), "{modes:?}");
    assert!(modes.windows(2).all(|w| w[0] < w[1]), "sorted, unique: {modes:?}");
    assert_eq!(modes.last(), Some(&(1920, 1080, D3DFMT_X8R8G8B8)));
    // A larger desktop (a real monitor's size) adds its modes, and is the display mode.
    win_api::window::set_desktop(&mut e.m, (3440, 1440));
    let n = call(&mut e.m, D3D, "GetAdapterModeCount", &[d3d, 0]);
    assert_eq!(n as usize, win_api::window::display_modes(&e.m).len());
    assert!(n > 15);
    assert_eq!(call(&mut e.m, D3D, "EnumAdapterModes", &[d3d, 0, n - 1, mode]), 0);
    assert_eq!((e.m.mem().read_u32(mode).unwrap(), e.m.mem().read_u32(mode + 4).unwrap()), (3440, 1440));
    assert_ne!(call(&mut e.m, D3D, "EnumAdapterModes", &[d3d, 0, n, mode]), 0);
    assert_eq!(call(&mut e.m, D3D, "GetAdapterDisplayMode", &[d3d, 0, mode]), 0);
    assert_eq!((e.m.mem().read_u32(mode).unwrap(), e.m.mem().read_u32(mode + 4).unwrap()), (3440, 1440));
    win_api::window::set_desktop(&mut e.m, win_api::window::DEFAULT_DESKTOP);
    assert_eq!(
        call(
            &mut e.m,
            DEV,
            "Clear",
            &[dev, 0, 0, 1, 0xFF00_00FF, 0x3F80_0000, 0]
        ),
        0
    );
    assert_eq!(call(&mut e.m, DEV, "Present", &[dev, 0, 0, 0, 0]), 0);
    let log = e.log.borrow();
    assert_eq!(log.clears.len(), 1);
    assert_eq!(log.clears[0].1, 0xFF00_00FF);
    assert_eq!(log.presents, 1);
    assert_eq!(log.size, (640, 480));
}

/// D3D8 clears the current viewport (or the listed rectangles inside it), never the whole target.
/// The planning screen's 3D preview clears its small viewport to the zone's background colour
/// after the menu and the map are drawn; a whole-target clear wiped them (a grey screen).
fn set_viewport(e: &mut common::Env, dev: u32, x: u32, y: u32, w: u32, h: u32) {
    let vp: Vec<u8> = [x, y, w, h, 0, 0x3F80_0000]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let vp = scratch(&mut e.m, &vp);
    assert_eq!(call(&mut e.m, DEV, "SetViewport", &[dev, vp]), 0);
}

fn colour_of(d: &d3d8::DrawCall) -> u32 {
    u32::from_le_bytes(d.vertices[16..20].try_into().unwrap())
}

#[test]
fn a_colour_clear_of_a_sub_viewport_fills_only_that_viewport() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    set_viewport(&mut e, dev, 100, 50, 200, 150);
    assert_eq!(
        call(&mut e.m, DEV, "Clear", &[dev, 0, 0, 1, 0xFF37_3940, 0, 0]),
        0
    );
    let log = e.log.borrow();
    assert!(
        log.clears.is_empty(),
        "no whole-target clear: {:?}",
        log.clears
    );
    assert_eq!(log.draws.len(), 1, "one filled rectangle");
    let d = &log.draws[0];
    assert_eq!((d.fvf, d.stride, d.vertices.len()), (0x44, 20, 4 * 20));
    assert_eq!(
        (d.viewport.x, d.viewport.y, d.viewport.w, d.viewport.h),
        (100, 50, 200, 150)
    );
    assert_eq!(colour_of(d), 0xFF37_3940);
    let key = &d.state;
    assert_eq!(key.render(7), Some(0), "no depth test");
    assert_eq!(key.render(14), Some(0), "no depth write");
    assert_eq!(key.render(27), Some(0), "no blending");
}

#[test]
fn a_clear_of_the_whole_viewport_stays_a_target_clear() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    assert_eq!(
        call(
            &mut e.m,
            DEV,
            "Clear",
            &[dev, 0, 0, 7, 0xFF37_3940, 0x3F80_0000, 0]
        ),
        0
    );
    let log = e.log.borrow();
    assert_eq!(log.clears, vec![(7, 0xFF37_3940, 1.0, 0)]);
    assert!(log.draws.is_empty());
}

#[test]
fn a_viewport_left_over_from_a_larger_target_does_not_limit_a_clear() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    // The back buffer is 640x480: a 512x512 render-target texture keeps its 640x480 viewport
    // (the game has not set one) and its colour clear still covers the whole texture.
    let p = scratch(&mut e.m, &[0u8; 4]);
    assert_eq!(
        call(
            &mut e.m,
            DEV,
            "CreateTexture",
            &[dev, 512, 512, 1, 1, 21, 0, p]
        ),
        0
    );
    let tex = e.m.mem().read_u32(p).unwrap();
    assert_eq!(
        call(&mut e.m, common::TEX, "GetSurfaceLevel", &[tex, 0, p]),
        0
    );
    let level = e.m.mem().read_u32(p).unwrap();
    assert_eq!(call(&mut e.m, DEV, "SetRenderTarget", &[dev, level, 0]), 0);
    assert_eq!(
        call(&mut e.m, DEV, "Clear", &[dev, 0, 0, 1, 0xFFFF_0000, 0, 0]),
        0
    );
    let log = e.log.borrow();
    assert_eq!(log.clears.len(), 1);
    assert!(log.draws.is_empty());
}

#[test]
fn a_clear_with_rectangles_fills_each_rectangle_inside_the_viewport() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    // Two RECTs (left, top, right, bottom): one inside, one reaching past the right edge.
    let rects: Vec<u8> = [10i32, 20, 110, 70, 600, 400, 700, 500]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let rects = scratch(&mut e.m, &rects);
    assert_eq!(
        call(
            &mut e.m,
            DEV,
            "Clear",
            &[dev, 2, rects, 1, 0xFF00_FF00, 0, 0]
        ),
        0
    );
    let log = e.log.borrow();
    assert!(log.clears.is_empty());
    let vps: Vec<_> = log
        .draws
        .iter()
        .map(|d| (d.viewport.x, d.viewport.y, d.viewport.w, d.viewport.h))
        .collect();
    assert_eq!(vps, vec![(10, 20, 100, 50), (600, 400, 40, 80)]);
}

#[test]
fn a_depth_clear_of_a_sub_viewport_still_clears_the_depth_buffer() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    set_viewport(&mut e, dev, 100, 50, 200, 150);
    // Colour + depth: the colour part is a rectangle, the depth part keeps its whole clear.
    assert_eq!(
        call(
            &mut e.m,
            DEV,
            "Clear",
            &[dev, 0, 0, 3, 0xFF11_2233, 0x3F80_0000, 0]
        ),
        0
    );
    let log = e.log.borrow();
    assert_eq!(log.clears, vec![(2, 0xFF11_2233, 1.0, 0)]);
    assert_eq!(log.draws.len(), 1);
}

#[test]
fn adapter_identity_matches_the_oracle() {
    let mut e = env(None);
    let (d3d, _) = device(&mut e.m);
    let id = scratch(&mut e.m, &[0u8; 1068]);
    assert_eq!(
        call(&mut e.m, D3D, "GetAdapterIdentifier", &[d3d, 0, 0, id]),
        0
    );
    assert_eq!(e.m.mem().read_u32(id + 1032).unwrap(), 0x8086, "VendorId");
    assert_eq!(e.m.mem().read_u32(id + 1036).unwrap(), 0x0162, "DeviceId");
    let caps = scratch(&mut e.m, &[0u8; 212]);
    assert_eq!(call(&mut e.m, D3D, "GetDeviceCaps", &[d3d, 0, 1, caps]), 0);
    assert_eq!(
        e.m.mem().read_u32(caps + 148).unwrap(),
        8,
        "MaxTextureBlendStages"
    );
    assert_eq!(
        e.m.mem().read_u32(caps + 204).unwrap(),
        0xFFFF_0104,
        "PS 1.4"
    );
}

#[test]
fn draw_primitive_up_records_vertices() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    // FVF XYZRHW | DIFFUSE | TEX1, stride 28.
    assert_eq!(
        call(&mut e.m, DEV, "SetVertexShader", &[dev, 0x4 | 0x40 | 0x100]),
        0
    );
    let verts = scratch(&mut e.m, &[0u8; 84]);
    assert_eq!(
        call(&mut e.m, DEV, "DrawPrimitiveUP", &[dev, 4, 1, verts, 28]),
        0
    );
    let log = e.log.borrow();
    assert_eq!(log.draws.len(), 1);
    let d = &log.draws[0];
    assert_eq!(
        (d.prim, d.fvf, d.stride, d.vertices.len()),
        (4, 0x144, 28, 84)
    );
    assert!(d.indices.is_none());
}

#[test]
fn render_state_reaches_state_key() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    call(&mut e.m, DEV, "SetRenderState", &[dev, 27, 1]); // ALPHABLENDENABLE
    call(&mut e.m, DEV, "SetTextureStageState", &[dev, 0, 1, 4]); // COLOROP = MODULATE
    let out = scratch(&mut e.m, &[0u8; 4]);
    call(&mut e.m, DEV, "GetRenderState", &[dev, 27, out]);
    assert_eq!(e.m.mem().read_u32(out).unwrap(), 1);
    call(&mut e.m, DEV, "SetVertexShader", &[dev, 0x44]);
    let verts = scratch(&mut e.m, &[0u8; 60]);
    call(&mut e.m, DEV, "DrawPrimitiveUP", &[dev, 4, 1, verts, 20]);
    let log = e.log.borrow();
    let s = &log.draws[0].state;
    assert_eq!(s.render(27), Some(1));
    assert_eq!(s.stage(0, 1), Some(4));
}

#[test]
fn test_cooperative_level_always_ok() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    assert_eq!(call(&mut e.m, DEV, "TestCooperativeLevel", &[dev]), 0);
}

#[test]
fn trace_writes_calls_and_states() {
    let dir = std::env::temp_dir().join(format!("rs3-d3d8-trace-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("trace.txt");
    {
        let mut e = env(Some(path.clone()));
        let (_, dev) = device(&mut e.m);
        call(&mut e.m, DEV, "SetRenderState", &[dev, 27, 1]);
        call(&mut e.m, DEV, "SetVertexShader", &[dev, 0x44]);
        let verts = scratch(&mut e.m, &[0u8; 60]);
        call(&mut e.m, DEV, "DrawPrimitiveUP", &[dev, 4, 1, verts, 20]);
        d3d8::flush_trace(&mut e.m);
    }
    let t = std::fs::read_to_string(&path).unwrap();
    assert!(t.contains("SetRenderState(ALPHABLENDENABLE, 1)"), "{t}");
    assert!(t.contains("DrawPrimitiveUP(TRIANGLELIST, 1)"), "{t}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn directdraw_reports_video_memory() {
    let mut e = common::env(None);
    let out = win_api::testing::scratch(&mut e.m, &[0u8; 4]);
    assert_eq!(
        common::call(&mut e.m, "ddraw.dll", "DirectDrawCreateEx", &[0, out, 0, 0]),
        0
    );
    let dd = e.m.mem().read_u32(out).unwrap();
    let caps = win_api::testing::scratch(&mut e.m, &[0u8; 16]);
    let (total, free) = (
        win_api::testing::scratch(&mut e.m, &[0u8; 4]),
        win_api::testing::scratch(&mut e.m, &[0u8; 4]),
    );
    assert_eq!(
        common::call(
            &mut e.m,
            "com:IDirectDraw7",
            "GetAvailableVidMem",
            &[dd, caps, total, free]
        ),
        0
    );
    // As the oracle's game log reports: "4096M of video memory".
    assert_eq!(e.m.mem().read_u32(total).unwrap(), 0xFFFF_FFFF);
    assert_eq!(e.m.mem().read_u32(free).unwrap(), 0xFFFF_FFFF);
    assert_eq!(
        common::call(&mut e.m, "com:IDirectDraw7", "Release", &[dd]),
        0
    );
}

#[test]
fn present_while_minimized_does_not_show() {
    let mut e = common::env(None);
    let (_, dev) = common::device(&mut e.m);
    win_api::window::push_event(&mut e.m, win_api::window::HostEvent::Minimized(true));
    win_api::window::pump_input(&mut e.m);
    assert_eq!(
        common::call(&mut e.m, common::DEV, "Present", &[dev, 0, 0, 0, 0]),
        0
    );
    assert_eq!(
        common::call(&mut e.m, common::DEV, "TestCooperativeLevel", &[dev]),
        0
    );
    win_api::window::push_event(&mut e.m, win_api::window::HostEvent::Minimized(false));
    win_api::window::pump_input(&mut e.m);
    common::call(&mut e.m, common::DEV, "Present", &[dev, 0, 0, 0, 0]);
    let log = e.log.borrow();
    assert_eq!(log.presents, 2, "frames still complete");
    assert_eq!(log.hidden_presents, 1, "the minimized one is not shown");
}

/// A renderer that records being dropped.
struct DropFlag(std::rc::Rc<std::cell::Cell<bool>>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.set(true);
    }
}

impl d3d8::Renderer for DropFlag {
    fn resize(&mut self, _: u32, _: u32) {}
    fn create_texture(&mut self, _: u32, _: d3d8::TexDesc) {}
    fn upload(&mut self, _: u32, _: u32, _: d3d8::Rect, _: u32, _: &[u8]) {}
    fn destroy(&mut self, _: u32) {}
    fn clear(&mut self, _: u32, _: u32, _: f32, _: u32) {}
    fn draw(&mut self, _: d3d8::DrawCall) {}
    fn present(&mut self, _: bool) {}
    fn read_back(&mut self) -> Option<d3d8::Image> {
        None
    }
}

#[test]
fn shutdown_drops_the_renderer_before_the_window() {
    let mut e = common::env(None);
    let dropped = std::rc::Rc::new(std::cell::Cell::new(false));
    d3d8::install(&mut e.m, Box::new(DropFlag(dropped.clone())), None);
    d3d8::shutdown(&mut e.m);
    assert!(
        dropped.get(),
        "the renderer (and its window surface) is gone"
    );
}

#[test]
fn pixel_shaders_are_kept_and_bound_until_translated() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    // ps.1.1: tex t0; mov r0, t0; end.
    let tokens: Vec<u8> = [
        0xFFFF_0101u32,
        0x42,
        0xB00F_0000,
        0x1,
        0x800F_0000,
        0xB0E4_0000,
        0xFFFF,
    ]
    .iter()
    .flat_map(|t| t.to_le_bytes())
    .collect();
    let func = scratch(&mut e.m, &tokens);
    let out = scratch(&mut e.m, &[0u8; 4]);
    assert_eq!(
        call(&mut e.m, DEV, "CreatePixelShader", &[dev, func, out]),
        0
    );
    let h = e.m.mem().read_u32(out).unwrap();
    assert_ne!(h, 0);
    assert_eq!(call(&mut e.m, DEV, "SetPixelShader", &[dev, h]), 0);
    assert_eq!(call(&mut e.m, DEV, "GetPixelShader", &[dev, out]), 0);
    assert_eq!(e.m.mem().read_u32(out).unwrap(), h);
    let c = scratch(&mut e.m, &[0u8; 32]);
    assert_eq!(
        call(&mut e.m, DEV, "SetPixelShaderConstant", &[dev, 0, c, 2]),
        0
    );
    assert_eq!(call(&mut e.m, DEV, "SetPixelShader", &[dev, 0]), 0);
    assert_eq!(call(&mut e.m, DEV, "DeletePixelShader", &[dev, h]), 0);
    assert_ne!(
        call(&mut e.m, DEV, "DeletePixelShader", &[dev, h]),
        0,
        "already gone"
    );
    assert_ne!(
        call(&mut e.m, DEV, "SetPixelShader", &[dev, h]),
        0,
        "unknown handle"
    );
}

/// A renderer whose presents take a known time.
struct SlowPresent;

impl d3d8::Renderer for SlowPresent {
    fn resize(&mut self, _: u32, _: u32) {}
    fn create_texture(&mut self, _: u32, _: d3d8::TexDesc) {}
    fn upload(&mut self, _: u32, _: u32, _: d3d8::Rect, _: u32, _: &[u8]) {}
    fn destroy(&mut self, _: u32) {}
    fn clear(&mut self, _: u32, _: u32, _: f32, _: u32) {}
    fn draw(&mut self, _: d3d8::DrawCall) {}
    fn present(&mut self, _: bool) {
        std::thread::sleep(std::time::Duration::from_millis(3));
    }
    fn read_back(&mut self) -> Option<d3d8::Image> {
        None
    }
}

#[test]
fn present_time_accumulates() {
    let mut e = common::env(None);
    assert_eq!(d3d8::present_time(&e.m), std::time::Duration::ZERO);
    d3d8::install(&mut e.m, Box::new(SlowPresent), None);
    let (_, dev) = common::device(&mut e.m);
    common::call(&mut e.m, common::DEV, "Present", &[dev, 0, 0, 0, 0]);
    let one = d3d8::present_time(&e.m);
    assert!(one >= std::time::Duration::from_millis(3), "{one:?}");
    common::call(&mut e.m, common::DEV, "Present", &[dev, 0, 0, 0, 0]);
    assert!(d3d8::present_time(&e.m) >= one + std::time::Duration::from_millis(3));
}

/// Palettized textures are drawn without their palette, so the device must not offer P8:
/// D3DDrv then converts them to 32-bit itself (as on DXVK, where the original runs).
#[test]
fn palettized_textures_are_not_offered() {
    const D3DFMT_A8R8G8B8: u32 = 21;
    const D3DFMT_P8: u32 = 41;
    const D3DRTYPE_TEXTURE: u32 = 3;
    const D3DERR_NOTAVAILABLE: u32 = 0x8876_086A;
    let mut e = env(None);
    let (d3d, _dev) = device(&mut e.m);
    let check = |e: &mut common::Env, f: u32| {
        call(&mut e.m, D3D, "CheckDeviceFormat", &[d3d, 0, 1, D3DFMT_X8R8G8B8, 0, D3DRTYPE_TEXTURE, f])
    };
    assert_eq!(check(&mut e, D3DFMT_A8R8G8B8), 0);
    assert_eq!(check(&mut e, D3DFMT_P8), D3DERR_NOTAVAILABLE);
}

/// `SetGammaRamp` (the game's own brightness option) reaches the renderer; a straight ramp is
/// no ramp at all.
#[test]
fn set_gamma_ramp_reaches_the_renderer() {
    let mut e = env(None);
    let (_d3d, dev) = device(&mut e.m);
    let ramp = |f: &dyn Fn(u32) -> u16| -> Vec<u8> {
        (0..768u32)
            .flat_map(|i| f(i % 256).to_le_bytes())
            .collect()
    };
    // Brighter: the top half of the range is stretched.
    let bright = ramp(&|i| (i * 257 * 3 / 2).min(65535) as u16);
    let p = scratch(&mut e.m, &bright);
    assert_eq!(call(&mut e.m, DEV, "SetGammaRamp", &[dev, 0, p]), 0);
    {
        let log = e.log.borrow();
        let got = log.gamma.as_ref().expect("a ramp");
        assert_eq!(got[0], 0);
        assert_eq!(got[100], (100 * 257 * 3 / 2) as u16);
        assert_eq!(got[256 + 255], 65535, "green follows red");
        assert_eq!(log.gamma_sets, 1);
    }
    // Back to straight (both usual spellings of identity): no ramp.
    for f in [(|i: u32| (i * 257) as u16) as fn(u32) -> u16, |i| (i << 8) as u16] {
        let id = ramp(&f);
        let p = scratch(&mut e.m, &id);
        assert_eq!(call(&mut e.m, DEV, "SetGammaRamp", &[dev, 0, p]), 0);
        assert!(e.log.borrow().gamma.is_none());
    }
    assert_eq!(e.log.borrow().gamma_sets, 3);
}

/// The game asks D3D8 for its modes after its window exists; a screen the start read missed is
/// found by the first question (`GetAdapterModeCount`, `EnumAdapterModes`, `GetAdapterDisplayMode`
/// and the device's `GetDisplayMode` each ask).
#[test]
fn every_mode_question_finds_a_screen_the_start_read_missed() {
    use win_api::window::{HeadlessBackend, Screen};
    for question in 0..4 {
        let mut e = env(None);
        let (d3d, dev) = device(&mut e.m);
        let late = vec![Screen::new("late", (3440, 1440))];
        win_api::install_window(&mut e.m, Box::new(HeadlessBackend::new(640, 480).with_screens(late, 1)));
        assert_eq!(win_api::window::desktop(&e.m), win_api::window::DEFAULT_DESKTOP);
        let mode = scratch(&mut e.m, &[0u8; 16]);
        match question {
            0 => assert!(call(&mut e.m, D3D, "GetAdapterModeCount", &[d3d, 0]) > 15),
            1 => assert_eq!(call(&mut e.m, D3D, "EnumAdapterModes", &[d3d, 0, 15, mode]), 0),
            2 => assert_eq!(call(&mut e.m, D3D, "GetAdapterDisplayMode", &[d3d, 0, mode]), 0),
            _ => assert_eq!(call(&mut e.m, DEV, "GetDisplayMode", &[dev, mode]), 0),
        }
        assert_eq!(win_api::window::desktop(&e.m), (3440, 1440), "question {question}");
        if question >= 2 {
            assert_eq!((e.m.mem().read_u32(mode).unwrap(), e.m.mem().read_u32(mode + 4).unwrap()), (3440, 1440));
        }
    }
}
