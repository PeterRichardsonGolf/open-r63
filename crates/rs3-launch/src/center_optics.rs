//! CenterOptics (`center_optics` in `settings.toml`): the optic overlays and the night-vision
//! cone drawn on the screen centre, as the Community Edition's EnhancedRS3 1.5 draws them with
//! `CenterOptics = 1`.
//!
//! Ubisoft's scope, thermal and device overlays are 512x512 textures drawn with a 511 x 511
//! source rect (`UL = VL = 511.0`), which puts the texture's centre half a texel off the
//! tile's. Two hooks, on build 412 only:
//!
//! - Engine.dll calls `FCanvasUtil::DrawTile` for the scope mask, the scope add, the thermal
//!   mask and the thermal add at four `call rel32` sites. Each now reaches a stand-in that, for
//!   a tile whose material is a `FinalBlend` over a texture of package `Inventory_t` (the
//!   shipped 4:3 overlays; a mod's own overlays are not), draws it with `UL` and `VL` one larger.
//! - D3DDrv.dll's `UD3DRenderDevice::HandleFullScreenEffects` draws the night-vision cone as
//!   fixed-function quads. Four 6-byte loads of a device field in it become `call stand-in; nop`;
//!   the stand-in sets the device's world matrix to a half-pixel translation for the cone's
//!   mask and add passes, to identity for its scene copy and at the join, then performs the
//!   load itself with every other register as it found it. More loads follow each one, so no
//!   flags are live.
//!
//! Both hooks install only over build 412's modules (their PE headers) with the instructions
//! build 412 has at every site, checked decoded from the function's entry.

use win_api::read_wstr;
use iced_x86::Register;
use x86_jit::{ExecError, HostFn, HostRet, Machine};

use crate::hle::identity::{self, Span, shape};

/// Engine.dll: `FCanvasUtil::DrawTile` (thiscall, 11 stack words, `ret 0x2c`).
const DRAW_TILE: u32 = 0x115c20;
/// Its four optic callers, as the offsets of their `call rel32`.
const TILE_CALLS: [u32; 4] = [0xa6090, 0xa6115, 0xa6ec1, 0xa6f4e];
/// `UGameEngine::PostRenderFullScreenEffects`, which holds the four callers.
const POST_RENDER_EFFECTS: u32 = 0xa5c00;
/// Bytes before each call where the pushes of the source rect start (z, VL, UL, V, U).
const TILE_PUSHES_BEFORE: u32 = 46;
const TILE_PUSHES: [f32; 5] = [1.0, 511.0, 511.0, 0.0, 0.0];
/// The tile's material (a `FinalBlend`) and its words in the stack arguments: `UL`, `VL`, the
/// material.
const ARG_UL: u32 = 6;
const ARG_VL: u32 = 7;
const ARG_MATERIAL: u32 = 9;
const TILE_WORDS: usize = 11;
/// `UFinalBlend::Material` (`UModifier::Material`).
const BLEND_MATERIAL: u32 = 0x58;
/// `UObject::Outer` and `Name`; the name entry's text.
const OBJ_OUTER: u32 = 0x18;
const OBJ_NAME: u32 = 0x20;
const ENTRY_TEXT: u32 = 0xc;
/// The package of every shipped overlay.
const OVERLAY_PACKAGE: &str = "Inventory_t";

/// D3DDrv.dll's `UD3DRenderDevice::HandleFullScreenEffects`.
const HANDLE_EFFECTS: u32 = 0x9b00;

/// A cone site: the 6-byte load of the device field at `disp` into `dst`, at `at`, that the
/// stand-in replaces, followed by the load of `dst`'s vtable.
struct ConeSite {
    at: u32,
    dst: Register,
    disp: i32,
}

const CONE_SITES: [ConeSite; 4] = [
    // After SetStreamSource, before the first mask draw.
    ConeSite { at: 0xa1bb, dst: Register::ECX, disp: 0xa4 },
    // Before the noise and the scene copy.
    ConeSite { at: 0xa264, dst: Register::ECX, disp: 0xac },
    // Before the second mask and the add (the load of the device).
    ConeSite { at: 0xa4af, dst: Register::EAX, disp: UD3D_DEVICE as i32 },
    // The join: after a call through an import, the load of the device again.
    ConeSite { at: 0xa632, dst: Register::EAX, disp: UD3D_DEVICE as i32 },
];

/// `UD3DRenderDevice::m_pDevice` (the `IDirect3DDevice8*`), and the device's vtable slots.
const UD3D_DEVICE: u32 = 0x468c;
const DEV_CLEAR: u32 = 0x90;
const DEV_SET_TRANSFORM: u32 = 0x94;
const DEV_GET_VIEWPORT: u32 = 0xa4;
const D3DTS_WORLD: u32 = 256;
const D3DCLEAR_TARGET: u32 = 1;
const OPAQUE_BLACK: u32 = 0xff00_0000;

/// Which parts run. `center` is CenterOptics (`center_optics`): the overlays' source rect a texel
/// larger and the cone half a pixel left and up. `confine` is the widescreen HUD
/// (`widescreen_hud`, EnhancedRS3's `VisionCone*` hooks): the cone squeezed to the screen's 4:3
/// middle, so it stays round, and the strips beside it cleared black. The cone's hooks serve both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    pub center: bool,
    pub confine: bool,
}

/// CenterOptics alone.
pub const CENTER: Mode = Mode { center: true, confine: false };

const IDENTITY: [f32; 16] = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];

/// An optic overlay's source rect with its half-texel correction: `UL` and `VL` one texel larger.
pub fn shift_uv(ul: f32, vl: f32) -> (f32, f32) {
    (ul + 1.0, vl + 1.0)
}

/// The world matrix for the night-vision cone's mask and add quads on a `w` x `h` viewport: the
/// clip-space translation of half a pixel left and half a pixel up (clip space is two units
/// across the viewport and Y points up), which is `FCanvasUtil::DrawTile`'s alignment.
pub fn cone_world(w: f32, h: f32) -> [f32; 16] {
    let mut m = IDENTITY;
    m[12] = -1.0 / w;
    m[13] = 1.0 / h;
    m
}

/// The cone's world matrix on a `w` x `h` viewport for `mode`, or `None` when it would be the
/// identity (a 4:3 screen without CenterOptics). Confined, the quad is narrowed to the 4:3 middle
/// with a pixel of overhang each way (the quad loses its top row and left column to the sample
/// grid; EnhancedRS3's numbers); centred, it moves half a pixel left and up as in [`cone_world`].
pub fn cone_world_for(w: f32, h: f32, mode: Mode) -> Option<[f32; 16]> {
    let confine = mode.confine && w * 3.0 > h * 4.0;
    if !confine && !mode.center {
        return None;
    }
    let mut m = if mode.center { cone_world(w, h) } else { IDENTITY };
    if confine {
        m[0] = (h * 4.0 / 3.0 + 2.0) / w;
        m[5] = (h + 2.0) / h;
    }
    Some(m)
}

/// The columns beside a confined cone, as `D3DRECT`s (x1, y1, x2, y2), rounded so they meet the
/// quad from the outside; none on a screen no wider than 4:3.
pub fn cone_strips(w: u32, h: u32) -> Vec<[i32; 4]> {
    let inset = ((w as f32 - h as f32 * 4.0 / 3.0) * 0.5).ceil() as i32;
    if inset <= 0 {
        return Vec::new();
    }
    let (w, h) = (w as i32, h as i32);
    vec![[0, 0, inset, h], [w - inset, 0, w, h]]
}

/// What the hooks did, for `live.json` and the F10 panel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Overlay tiles drawn with the corrected source rect.
    pub tiles: u64,
    /// Night-vision cone frames drawn with a changed world matrix.
    pub cones: u64,
    /// Night-vision cone frames whose strips were cleared black (confined).
    pub strips: u64,
}

struct Hook {
    mode: Mode,
    engine: u32,
    /// An optic overlay tile is on its way to the engine's `DrawTile` (other hooks on that
    /// function leave it alone).
    drawing: bool,
    /// The RVA the engine's own call to `DrawTile` returns to, for the tile being drawn.
    site: u32,
    draw_tile: u32,
    get_entry: u32,
    /// Inside a cone's passes, and the matrix its mask and add passes use.
    in_cone: bool,
    world: [f32; 16],
    stats: Stats,
}

/// Whether Engine.dll at `engine` and D3DDrv.dll at `d3ddrv` are build 412's (their headers)
/// with build 412's instructions at every site: each optic caller pushes the 511 x 511 source
/// rect 46 bytes before its `call DrawTile`, and each cone site is its load followed by another.
fn sites_are_412(m: &Machine, engine: u32, d3ddrv: u32) -> bool {
    if !identity::image_is_412(m, engine, "Engine.dll") || !identity::image_is_412(m, d3ddrv, "D3DDrv.dll") {
        return false;
    }
    let last_call = engine + TILE_CALLS[3] + 5;
    let tiles = Span::decode(m, engine + POST_RENDER_EFFECTS, last_call).is_some_and(|s| {
        TILE_CALLS.iter().all(|&call| {
            let pushes = s.at(engine + call - TILE_PUSHES_BEFORE, TILE_PUSHES.len()).is_some_and(|p| {
                p.iter().zip(TILE_PUSHES).all(|(i, v)| shape::push_imm(i, v.to_bits()))
            });
            pushes && s.at(engine + call, 1).is_some_and(|c| shape::call(&c[0], engine + DRAW_TILE))
        })
    });
    let last_site = d3ddrv + CONE_SITES[3].at + 6;
    let cones = Span::decode(m, d3ddrv + HANDLE_EFFECTS, last_site + 2).is_some_and(|s| {
        CONE_SITES.iter().all(|c| {
            s.at(d3ddrv + c.at, 2).is_some_and(|i| {
                shape::load(&i[0], c.dst, Register::ESI, c.disp)
                    && i[0].len() == 6
                    && i[1].code() == iced_x86::Code::Mov_r32_rm32
                    && shape::mem(&i[1], c.dst, 0)
            })
        })
    });
    tiles && cones
}

/// Points Engine.dll's four optic `DrawTile` calls (module at `engine`) and D3DDrv.dll's four
/// cone sites (at `d3ddrv`) at the stand-ins. `get_entry` is Core's `FName::GetEntry`. False,
/// with nothing changed, unless both modules are build 412's with build 412's instructions at
/// every site.
pub fn install(m: &mut Machine, engine: u32, d3ddrv: u32, get_entry: u32, mode: Mode) -> Result<bool, ExecError> {
    if !(mode.center || mode.confine) || !sites_are_412(m, engine, d3ddrv) {
        return Ok(false);
    }
    m.set_ext(Hook {
        mode,
        engine,
        drawing: false,
        site: 0,
        draw_tile: engine + DRAW_TILE,
        get_entry,
        in_cone: false,
        world: IDENTITY,
        stats: Stats::default(),
    });
    // The overlay tiles' callers only for CenterOptics: the widescreen HUD confines those tiles
    // in its own `DrawTile` hook.
    if mode.center {
        let tile = m.register_host("rs3", "CenterOpticsDrawTile", draw_tile);
        for &call in &TILE_CALLS {
            let at = engine + call;
            m.mem_mut().write_bytes(at + 1, &tile.wrapping_sub(at + 5).to_le_bytes())?;
        }
    }
    let hosts: [(&str, HostFn); 4] = [
        ("CenterOpticsConeBegin", |m| cone_site(m, 0)),
        ("CenterOpticsConeScene", |m| cone_site(m, 1)),
        ("CenterOpticsConeResume", |m| cone_site(m, 2)),
        ("CenterOpticsConeEnd", |m| cone_site(m, 3)),
    ];
    for (s, (name, host)) in CONE_SITES.iter().zip(hosts) {
        let at = d3ddrv + s.at;
        let thunk = m.register_host("rs3", name, host);
        let mut patch = [0x90u8; 6];
        patch[0] = 0xE8;
        patch[1..5].copy_from_slice(&thunk.wrapping_sub(at + 5).to_le_bytes());
        m.mem_mut().write_bytes(at, &patch)?;
    }
    // Any of the sites may already be translated.
    m.forget_translations();
    Ok(true)
}

/// Whether `blend` is a `FinalBlend` over a texture from the shipped overlay package: the
/// texture's outermost `Outer` is named `Inventory_t`.
fn is_shipped_overlay(m: &mut Machine, blend: u32) -> Result<bool, ExecError> {
    if blend == 0 {
        return Ok(false);
    }
    let Ok(mut object) = m.mem().read_u32(blend + BLEND_MATERIAL) else { return Ok(false) };
    if object == 0 {
        return Ok(false);
    }
    // A package chain is short (texture, group, package): the bound only stops a bad read.
    for _ in 0..16 {
        match m.mem().read_u32(object + OBJ_OUTER) {
            Ok(0) => break,
            Ok(outer) => object = outer,
            Err(_) => return Ok(false),
        }
    }
    let Ok(index) = m.mem().read_u32(object + OBJ_NAME) else { return Ok(false) };
    let get_entry = m.ext::<Hook>().expect("installed with the hook").get_entry;
    let entry = m.call(get_entry, &[index])?;
    Ok(entry != 0
        && read_wstr(m, entry + ENTRY_TEXT).is_ok_and(|n| n.eq_ignore_ascii_case(OVERLAY_PACKAGE)))
}

/// Whether an optic overlay's tile is being drawn right now.
pub fn drawing(m: &Machine) -> bool {
    m.ext::<Hook>().is_some_and(|h| h.drawing)
}

/// While an optic overlay's tile is drawn through this module: the Engine.dll RVA its caller's
/// `call` returns to (+0xa6095, +0xa611a, +0xa6ec6 or +0xa6f53), which tells the mask from the add.
pub fn drawing_site(m: &Machine) -> Option<u32> {
    m.ext::<Hook>().filter(|h| h.drawing).map(|h| h.site)
}

/// Stands in for `FCanvasUtil::DrawTile` (thiscall, `ret 0x2c`) at the four optic callers.
fn draw_tile(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (util, esp) = (m.cpu().gpr[1], m.cpu().gpr[4]);
    let site = m.mem().read_u32(esp)?.wrapping_sub(m.ext::<Hook>().expect("installed with the hook").engine);
    let mut words = [0u32; TILE_WORDS];
    for (i, w) in words.iter_mut().enumerate() {
        *w = m.mem().read_u32(esp + 4 + 4 * i as u32)?;
    }
    if is_shipped_overlay(m, words[ARG_MATERIAL as usize])? {
        let (ul, vl) = shift_uv(
            f32::from_bits(words[ARG_UL as usize]),
            f32::from_bits(words[ARG_VL as usize]),
        );
        words[ARG_UL as usize] = ul.to_bits();
        words[ARG_VL as usize] = vl.to_bits();
        m.ext_mut::<Hook>().expect("installed with the hook").stats.tiles += 1;
    }
    let native = m.ext::<Hook>().expect("installed with the hook").draw_tile;
    let hook = m.ext_mut::<Hook>().expect("installed with the hook");
    hook.drawing = true;
    hook.site = site;
    let r = m.call_this(native, util, &words);
    m.ext_mut::<Hook>().expect("installed with the hook").drawing = false;
    r?;
    Ok(HostRet::RetN(4 * TILE_WORDS as u32))
}

/// Scratch space below the guest stack, for what the device calls take by pointer. The caller
/// lowers ESP to `base` first so the call's own pushes land below it.
fn scratch(m: &Machine) -> u32 {
    (m.cpu().gpr[4].wrapping_sub(0x200)) & !0xf
}

/// The device's viewport size, if it reports a real one.
fn viewport(m: &mut Machine, device: u32) -> Result<Option<(u32, u32)>, ExecError> {
    let (sp, base) = (m.cpu().gpr[4], scratch(m));
    let slot = m.mem().read_u32(m.mem().read_u32(device)? + DEV_GET_VIEWPORT)?;
    m.cpu_mut().gpr[4] = base;
    let r = m.call(slot, &[device, base + 0x20]);
    m.cpu_mut().gpr[4] = sp;
    if (r? as i32) < 0 {
        return Ok(None);
    }
    let (w, h) = (m.mem().read_u32(base + 0x28)?, m.mem().read_u32(base + 0x2c)?);
    Ok((w > 0 && h > 0).then_some((w, h)))
}

fn set_world(m: &mut Machine, device: u32, world: &[f32; 16]) -> Result<(), ExecError> {
    let (sp, base) = (m.cpu().gpr[4], scratch(m));
    let slot = m.mem().read_u32(m.mem().read_u32(device)? + DEV_SET_TRANSFORM)?;
    for (i, v) in world.iter().enumerate() {
        m.mem_mut().write_u32(base + 0x20 + 4 * i as u32, v.to_bits())?;
    }
    m.cpu_mut().gpr[4] = base;
    let r = m.call(slot, &[device, D3DTS_WORLD, base + 0x20]);
    m.cpu_mut().gpr[4] = sp;
    r.map(|_| ())
}

/// The work at cone site `i` (0 begin, 1 scene copy, 2 mask and add, 3 join).
/// Clears the columns beside a confined cone to black (`IDirect3DDevice8::Clear` with two rects).
fn clear_strips(m: &mut Machine, device: u32, rects: &[[i32; 4]]) -> Result<(), ExecError> {
    let (sp, base) = (m.cpu().gpr[4], scratch(m));
    let slot = m.mem().read_u32(m.mem().read_u32(device)? + DEV_CLEAR)?;
    for (i, v) in rects.iter().flatten().enumerate() {
        m.mem_mut().write_u32(base + 0x20 + 4 * i as u32, *v as u32)?;
    }
    m.cpu_mut().gpr[4] = base;
    let r = m.call(slot, &[device, rects.len() as u32, base + 0x20, D3DCLEAR_TARGET, OPAQUE_BLACK, 1f32.to_bits(), 0]);
    m.cpu_mut().gpr[4] = sp;
    r.map(|_| ())
}

fn cone_work(m: &mut Machine, i: usize, device: u32) -> Result<(), ExecError> {
    let hook = m.ext::<Hook>().expect("installed with the hook");
    let (in_cone, world, mode) = (hook.in_cone, hook.world, hook.mode);
    match i {
        0 => {
            let Some((w, h)) = viewport(m, device)? else { return Ok(()) };
            let Some(world) = cone_world_for(w as f32, h as f32, mode) else { return Ok(()) };
            set_world(m, device, &world)?;
            let hook = m.ext_mut::<Hook>().expect("installed with the hook");
            hook.world = world;
            hook.in_cone = true;
            hook.stats.cones += 1;
        }
        // The noise and the amplified scene copy are the picture itself: screen aligned.
        1 if in_cone => set_world(m, device, &IDENTITY)?,
        2 if in_cone => set_world(m, device, &world)?,
        3 if in_cone => {
            m.ext_mut::<Hook>().expect("installed with the hook").in_cone = false;
            set_world(m, device, &IDENTITY)?;
            // The HUD's own panels draw later and land on the strips.
            if mode.confine
                && let Some((w, h)) = viewport(m, device)?
            {
                let rects = cone_strips(w, h);
                if !rects.is_empty() {
                    clear_strips(m, device, &rects)?;
                    m.ext_mut::<Hook>().expect("installed with the hook").stats.strips += 1;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// Stands in for the load of a device field at cone site `i`, called in its place (the
/// `nop` after the call is the instruction's sixth byte). ESI is the render device.
fn cone_site(m: &mut Machine, i: usize) -> Result<HostRet, ExecError> {
    let saved = m.cpu().gpr;
    let esi = saved[6];
    let (reg, disp) = (CONE_SITES[i].dst.number(), CONE_SITES[i].disp as u32);
    let device = m.mem().read_u32(esi + UD3D_DEVICE)?;
    if device != 0 {
        cone_work(m, i, device)?;
    }
    // The guest calls the device made clobbered the scratch registers: put them all back, then
    // do the load.
    m.cpu_mut().gpr = saved;
    let v = m.mem().read_u32(esi + disp)?;
    m.cpu_mut().gpr[reg] = v;
    Ok(HostRet::Ret)
}

/// What the hooks did, if installed.
pub fn stats(m: &Machine) -> Option<Stats> {
    m.ext::<Hook>().map(|h| h.stats)
}

/// One line for the F10 panel.
pub fn status_line(m: &Machine) -> String {
    match stats(m) {
        Some(s) => format!(
            "optics: {} overlay tiles centred, {} night-vision frames changed, {} with black strips",
            s.tiles, s.cones, s.strips
        ),
        None => "optics: stock".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_confined_cone_is_4_3_wide_with_a_pixel_of_overhang() {
        let confine = Mode { center: false, confine: true };
        let m = cone_world_for(1920.0, 1080.0, confine).unwrap();
        assert!((m[0] - (1442.0 / 1920.0)).abs() < 1e-6, "{}", m[0]);
        assert!((m[5] - (1082.0 / 1080.0)).abs() < 1e-6, "{}", m[5]);
        assert_eq!((m[12], m[13]), (0.0, 0.0));
        // Both: the squeeze and the half-pixel shift.
        let both = cone_world_for(1920.0, 1080.0, Mode { center: true, confine: true }).unwrap();
        assert_eq!((both[0], both[5]), (m[0], m[5]));
        assert_eq!((both[12], both[13]), (-1.0 / 1920.0, 1.0 / 1080.0));
        // At 4:3 confining changes nothing; without CenterOptics there is no matrix to set.
        assert_eq!(cone_world_for(640.0, 480.0, confine), None);
        assert_eq!(cone_world_for(640.0, 480.0, CENTER), Some(cone_world(640.0, 480.0)));
    }

    #[test]
    fn the_strips_meet_the_4_3_middle_from_outside() {
        assert_eq!(cone_strips(1920, 1080), vec![[0, 0, 240, 1080], [1680, 0, 1920, 1080]]);
        assert_eq!(cone_strips(3440, 1440), vec![[0, 0, 760, 1440], [2680, 0, 3440, 1440]]);
        assert!(cone_strips(640, 480).is_empty());
        assert!(cone_strips(1280, 1024).is_empty());
    }

    #[test]
    fn the_source_rect_grows_by_one_texel() {
        assert_eq!(shift_uv(511.0, 511.0), (512.0, 512.0));
        assert_eq!(shift_uv(1023.0, 255.0), (1024.0, 256.0));
    }

    #[test]
    fn the_cone_world_is_half_a_pixel_left_and_up_in_clip_space() {
        let w = cone_world(1920.0, 1080.0);
        // Two clip units span the viewport, so one pixel is 2 / size and half a pixel 1 / size.
        assert_eq!((w[12], w[13]), (-1.0 / 1920.0, 1.0 / 1080.0));
        let mut rest = w;
        (rest[12], rest[13]) = (0.0, 0.0);
        assert_eq!(rest, IDENTITY);
        // In pixels, whatever the size.
        for (vw, vh) in [(640.0f32, 480.0f32), (1280.0, 720.0), (3840.0, 2160.0)] {
            let w = cone_world(vw, vh);
            assert!((w[12] * vw / 2.0 + 0.5).abs() < 1e-5 && (w[13] * vh / 2.0 - 0.5).abs() < 1e-5);
        }
    }

    #[test]
    fn each_cone_site_loads_a_general_register_from_esi() {
        for s in &CONE_SITES {
            assert!(s.dst.is_gpr32() && s.dst.number() < 8 && s.disp > 0, "{:#x}", s.at);
        }
    }
}
