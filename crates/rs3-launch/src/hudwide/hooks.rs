//! The widescreen HUD's hooks on the game's code (1.60 build 412 only).
//!
//! The native HUD (`AR6HUD::execDrawNativeHUD`, R6Game.dll) lays itself out in an 800x600 space
//! and stretches it to the screen per axis: its tiles are computed with `m_fScaleX` and
//! `m_fScaleY` and handed to `FCanvasUtil::DrawTile` in pixels, and its text goes through the
//! canvas with `SetStretch(m_fScaleX, m_fScaleY)`. While the native HUD draws, these hooks make
//! the stretch one factor on both axes and move each tile and each text by its block's anchor
//! ([`rules::View`]); nothing else that uses the same engine functions is touched: the hooks act
//! only between the HUD's entry and its return, and only for callers inside R6Game.dll.

use std::collections::HashMap;
use std::ops::Range;

use iced_x86::Mnemonic;
use x86_jit::{ExecError, HostRet, Machine};

use super::rules::{self, Anchor, View};
use crate::hle::detour::{self, Detour};
use crate::hle::identity;
use crate::hudfit;

pub mod menus;

/// R6Game.dll: `AR6HUD::execDrawNativeHUD` (thiscall, `ret 8`), the module's size, and the
/// waypoint draw's two sites: where it resets the canvas stretch per axis by hand, and where it
/// loads the label's font just before pushing the label's X (in EAX).
const DRAW_NATIVE_HUD: u32 = 0xceb0;
const R6GAME_SIZE: u32 = 0x2_8000;
const WAYPOINT_STRETCH: u32 = 0xea3f;
const WAYPOINT_LABEL: u32 = 0xf284;
/// `AR6HUD::m_fScaleX` and `m_fScaleY`.
const HUD_SCALE_X: u32 = 0x530;
const HUD_SCALE_Y: u32 = 0x534;
/// `UViewport::SizeX` and `SizeY` (pixels).
const VIEWPORT_SIZE_X: u32 = 0xa4;
const VIEWPORT_SIZE_Y: u32 = 0xa8;
/// `UViewport::RI`, the render interface a `FCanvasUtil` draws through.
const VIEWPORT_RI: u32 = 0x164;
/// `UFont`: characters per page and the pages array (data, count). A page is 20 bytes: a
/// non-null word, its material at +4, its glyphs array (data, count) at +8. A glyph is 16
/// bytes: its texels' left, top, width and height.
const FONT_PER_PAGE: u32 = 0x2c;
const FONT_PAGES: u32 = 0x30;
const PAGE_SIZE: u32 = 20;
const PAGE_MATERIAL: u32 = 4;
const PAGE_GLYPHS: u32 = 8;
const GLYPH_SIZE: u32 = 16;
/// A `FCanvasUtil`'s size, and how many the sharp text keeps (one per font page).
const UTIL_SIZE: u32 = 0xca8;
const UTILS: u32 = 8;

/// Engine.dll (RVAs of exports, build 412).
const SET_STRETCH: u32 = 0x8_83f0; // UCanvas::SetStretch(float, float), thiscall, ret 8
const DRAW_TILE: u32 = 0x11_5c20; // FCanvasUtil::DrawTile(x0, y0, x1, y1, ...), thiscall
const DRAW_TILE_ROTATED: u32 = 0x11_6010; // FCanvasUtil::DrawTileRotated
const DRAW_STRING: u32 = 0x8_b130; // UCanvas::_DrawString(font, x, y, text, ...), thiscall
const WRAPPED_PRINTF: u32 = 0x8_b500; // UCanvas::WrappedPrintf(font, centre, fmt, ...), cdecl
const WRAPPED_PRINT: u32 = 0x8_b180; // UCanvas::WrappedPrint(self, style, xl, yl, font, centre, text), cdecl
const WRAPPED_STRLENF: u32 = 0x8_b450; // UCanvas::WrappedStrLenf(font, xl, yl, fmt, ...), cdecl
/// The worker every text draw ends in: (canvas, font, x, y, text, colour as four floats, three
/// more), cdecl; returns the width drawn, in the canvas's units.
const DRAW_STRING_WORKER: u32 = 0x8_ac40;
/// `UGameEngine::Draw`: the code that draws the engine's own text (the two message lists, the
/// kill feed, server messages).
const ENGINE_DRAW: Range<u32> = 0xa_a6e0..0xa_e6ea;
/// In it, the push of the clip width (EAX; EBX is the viewport) it gives the message lists.
const MESSAGE_CLIP: u32 = 0xa_ccba;
/// The left margin `UGameEngine::Draw` gives a message line, in pixels.
const MESSAGE_LEFT: f32 = 4.0;
/// `AActor::execAddMessageToConsole`: one instruction before its test of a message line's
/// width (ECX, summed from the glyphs at their own size) against the viewport's width
/// (`[ebp-0x30]` is the viewport).
const MESSAGE_WRAP: u32 = 0x12_dbef;
const CANVAS_UPDATE: u32 = 0x8_88e0; // UCanvas::Update(), thiscall: sets the canvas up for a frame
/// `DrawTile` callers (return addresses) whose tiles keep their texels as they are: the
/// worker's glyphs, the optic and device overlays (full-screen art with rules of its own), and
/// the loading screen's code.
const GLYPH_TILE: u32 = 0x8_b07c;
const OVERLAY_TILES: [u32; 7] = [0xa_6095, 0xa_611a, 0xa_6ec6, 0xa_6f53, 0xa_bf6c, 0xa_c089, 0xa_c1a6];
/// Of those: the scope's and the thermal view's mask (each the first of its pair: the strips are
/// filled once a mode), and the three device masks (always the game's own art).
const SCOPE_MASK: u32 = 0xa_6095;
const THERMAL_MASK: u32 = 0xa_6ec6;
const DEVICE_MASKS: [u32; 3] = [0xa_bf6c, 0xa_c089, 0xa_c1a6];
/// A `FinalBlend`'s `Material`; the package the shipped 4:3 overlays live in.
const BLEND_MATERIAL: u32 = 0x58;
const OVERLAY_PACKAGE: &str = "Inventory_t";
const LOADING_SCREEN: Range<u32> = 0xa_1d60..0xa_292d;

/// `UCanvas`: the glyph spacing, the origin, the clip, the pen, its size in pixels, its
/// viewport, the stretch.
const CANVAS_SPACE_X: u32 = 0x30;
const CANVAS_ORG_X: u32 = 0x38;
const CANVAS_ORG_Y: u32 = 0x3c;
const CANVAS_CLIP_X: u32 = 0x40;
const CANVAS_CLIP_Y: u32 = 0x44;
const CANVAS_CUR_X: u32 = 0x50;
const CANVAS_CUR_Y: u32 = 0x54;
const CANVAS_STYLE: u32 = 0x5c; // a byte; 0 measures only
const CANVAS_FONT: u32 = 0x2c;
const CANVAS_SMALL_FONT: u32 = 0x74;
const CANVAS_SIZE_X: u32 = 0x6c;
const CANVAS_SIZE_Y: u32 = 0x70;
const CANVAS_VIEWPORT: u32 = 0x7c;
const CANVAS_STRETCH_X: u32 = 0x94;
const CANVAS_STRETCH_Y: u32 = 0x98;
const CANVAS_VIRTUAL_RES_Y: u32 = 0xa0;

/// Engine.dll: the script natives the stock script pieces draw through (thiscall
/// `(FFrame&, void* result)`, `ret 8`), and `UCanvas::UseVirtualSize(int, float, float)`
/// (thiscall, `ret 0xc`).
const EXEC_USE_VIRTUAL_SIZE: u32 = 0x8_a700;
const USE_VIRTUAL_SIZE: u32 = 0x8_9fd0;
const EXEC_DRAW_TILE: u32 = 0x8_89b0;
const EXEC_STR_LEN: u32 = 0x8_8210;
const EXEC_DRAW_TEXT: u32 = 0x8_b5c0;
/// `FFrame::Node` (the running function) and `FFrame::Object`; `UObject::Outer`, `Name`,
/// `Class`; `UField::SuperField`; a `FNameEntry`'s wide text.
const FRAME_NODE: u32 = 0x4;
const FRAME_OBJECT: u32 = 0x8;
const OBJ_OUTER: u32 = 0x18;
const OBJ_NAME: u32 = 0x20;
const OBJ_CLASS: u32 = 0x24;
const SUPER_FIELD: u32 = 0x2c;
const NAME_TEXT: u32 = 0xc;
/// The packages whose script lays the HUD out for 640x480 (EnhancedRS3's list): script of any
/// other package (a mod's, ours) is never widened or moved.
const STOCK_PACKAGES: [&str; 4] = ["R6Weapons", "R6Game", "R6Engine", "R6Menu"];
/// The stock rose's class; its stock subclasses (the circumstantial action) are the rose too.
const ROSE_CLASS: &str = "R6InteractionRoseDesVents";
/// Engine's console: its typing state draws the typed line from script (`StrLen`, `DrawText`).
const CONSOLE_CLASS: &str = "Console";
/// The base class of every window of the menus.
const WINDOW_CLASS: &str = "UWindowWindow";

/// The settings the hooks use.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    pub hud_scale: f32,
    pub max_aspect: f32,
    /// Core.dll's `FName::GetEntry` (static, cdecl), for the class and package names the stock
    /// script pieces are told by; 0 leaves those pieces as the game draws them.
    pub name_entry: u32,
}

/// What the hooks did, for `live.json`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Native HUD draws.
    pub huds: u64,
    /// Tiles moved.
    pub tiles: u64,
    /// Text draws moved.
    pub texts: u64,
    /// Wrapped HUD labels that were measured for their fit.
    pub wraps: u64,
    /// Of those, the ones drawn a font size smaller so that no word is split.
    pub refits: u64,
    /// Of those, the ones with a word wider than the box even at the smallest size: drawn line
    /// by line, the word whole.
    pub forced: u64,
    /// Engine text draws and measurements scaled (the message lists, the kill feed).
    pub engine_texts: u64,
    /// Enlarged strings drawn from a larger font size.
    pub sharp_draws: u64,
    /// Enlarged tiles drawn as pieces with clamped edges.
    pub splits: u64,
    /// Stock script virtual spaces widened to the screen's aspect.
    pub widened: u64,
    /// The stock rose's tiles and labels drawn round and at the HUD's scale.
    pub rose_tiles: u64,
    pub rose_texts: u64,
    /// Optic and device overlays confined to the 4:3 middle.
    pub overlays: u64,
    /// Frames with a mission's menu open at the screen's size, and the texts and tiles scaled in them.
    pub menu_frames: u64,
    pub menu_draws: u64,
}

/// `UObject::StaticFindObject` and `UFont`'s class: how the label fit finds the smaller sizes
/// and the sharp text the larger ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fonts {
    pub find_object: u32,
    pub font_class: u32,
    /// What sharp text draws its glyphs with; `None`: enlarged text stays a magnified bitmap.
    pub sharp: Option<Sharp>,
}

/// Engine and Core functions the sharp text uses (all thiscall).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sharp {
    /// `UObject::AddToRoot()`.
    pub add_to_root: u32,
    /// `FColor::FColor(const FPlane&)`.
    pub color_from_plane: u32,
    /// `FCanvasUtil::FCanvasUtil(viewport, render interface, int, int)` and its destructor.
    pub canvas_util: u32,
    pub canvas_util_end: u32,
}

/// The guest stubs one install needs (ten entries, four sites), [`detour::STUB_MAX`] bytes each.
pub const STUBS: usize = 19;
/// The guest memory one install needs: the stubs, then the sharp text's scratch (its
/// `FCanvasUtil`s and a colour's two ends).
pub const BLOCK: usize = STUBS * detour::STUB_MAX + (UTILS * UTIL_SIZE) as usize + 32;

struct State {
    cfg: Config,
    engine: u32,
    r6game: u32,
    /// The HUD object while `execDrawNativeHUD` runs, else 0.
    hud: u32,
    /// The canvas whose stretch the HUD set, to be put back after it.
    stretched: u32,
    /// What a gated `WrappedPrintf` or `WrappedStrLenf` left for the `WrappedPrint` it forwards to.
    pending: Option<Pending>,
    /// How the label fit finds fonts; `None`: no fit (the lookup or the font layout is not build
    /// 412's).
    fonts: Option<Fonts>,
    /// The Rainbow6 sizes (0: not loaded), looked up at most once per HUD draw.
    sizes: Option<[u32; 6]>,
    /// The forced-label line was logged.
    warned: bool,
    /// Sharp text's functions; `None`: off.
    sharp: Option<Sharp>,
    /// Its guest scratch: [`UTILS`] `FCanvasUtil`s, then a colour plane (16 bytes) and the
    /// colour made from it (4).
    scratch: u32,
    /// The six Rainbow6 sizes and `SmallFont`, found and rooted: the font and its line height
    /// (0, 0 until found; a font can be found before it is loaded, with no height yet).
    rooted: [(u32, i32); 7],
    /// All seven have a height; until then they are looked for again every [`ROOT_RETRY`]
    /// frames (`frames` counts canvas updates).
    rooted_all: bool,
    root_wait: u32,
    /// The screen is larger than 640x480 lines (from the canvas's viewport, once a frame):
    /// only then are enlarged tiles given clean edges, so a 640x480 frame stays the game's.
    enlarged: bool,
    /// While a stock script calls `UseVirtualSize`: its space is widened to the screen's aspect.
    widen: bool,
    /// The canvas lays out in a virtual space (the last `UseVirtualSize`'s flag).
    virtual_size: bool,
    /// While the stock rose draws a tile: its 4:3 squeeze (scale, offset) on X.
    rose: Option<(f32, f32)>,
    /// While the stock rose measures or draws a label: the scale it is drawn at.
    rose_text: Option<f32>,
    /// While the console measures or draws its typed line: engine text.
    console_text: bool,
    /// What a class is, by its address.
    classes: HashMap<u32, ClassKind>,
    native_hud: Detour,
    set_stretch: Detour,
    draw_tile: Detour,
    draw_tile_rotated: Detour,
    draw_string: Detour,
    wrapped_printf: Detour,
    wrapped_print: Detour,
    wrapped_strlenf: Detour,
    worker: Detour,
    canvas_update: Detour,
    exec_use_virtual_size: Detour,
    use_virtual_size: Detour,
    exec_draw_tile: Detour,
    exec_str_len: Detour,
    exec_draw_text: Detour,
    /// The mission's menus at the screen's size; `None`: as large as the game draws them.
    menus: Option<menus::Menus>,
    stats: Stats,
}

/// A script class as the stock-piece hooks see it.
#[derive(Debug, Clone, Copy, Default)]
struct ClassKind {
    /// Its package is one of [`STOCK_PACKAGES`].
    stock: bool,
    /// It is the stock rose or a subclass of it.
    rose: bool,
    /// It is the console or a subclass of it (the game's `R6Console`, a mod's console).
    console: bool,
    /// It is a window of the menus.
    window: bool,
}

/// Frames between two looks for a font size that is not loaded yet.
const ROOT_RETRY: u32 = 60;

/// A wrapped print on its way to `WrappedPrint`.
#[derive(Debug, Clone, Copy)]
enum Pending {
    /// Of the native HUD: the pen shift of the print's block, in design units (0 for a
    /// measurement: its width counts from the pen).
    Hud { shift: f32 },
    /// Of `UGameEngine::Draw`: engine text, a measurement or a draw.
    Engine { measure: bool },
}

fn st(m: &Machine) -> &State {
    m.ext::<State>().expect("installed with the hooks")
}

fn st_mut(m: &mut Machine) -> &mut State {
    m.ext_mut::<State>().expect("installed with the hooks")
}

fn f32_at(m: &Machine, at: u32) -> Result<f32, ExecError> {
    Ok(f32::from_bits(m.mem().read_u32(at)?))
}

fn put_f32(m: &mut Machine, at: u32, v: f32) -> Result<(), ExecError> {
    m.mem_mut().write_u32(at, v.to_bits())?;
    Ok(())
}

/// The screen as the HUD being drawn sees it; `None` outside the native HUD, with a HUD that
/// has no size yet, or when there is nothing to correct.
fn view(m: &Machine) -> Result<Option<View>, ExecError> {
    let s = st(m);
    if s.hud == 0 {
        return Ok(None);
    }
    let (sx, sy) = (f32_at(m, s.hud + HUD_SCALE_X)?, f32_at(m, s.hud + HUD_SCALE_Y)?);
    if !(sx > 0.0 && sy > 0.0) {
        return Ok(None);
    }
    let v = View {
        w: sx * rules::DESIGN_W,
        h: sy * rules::DESIGN_H,
        hud_scale: s.cfg.hud_scale,
        max_aspect: s.cfg.max_aspect,
    };
    // A 4:3 screen at the default size: every hook stands aside, so the frame is the stock one.
    Ok((!v.is_stock()).then_some(v))
}

/// The caller's RVA in R6Game.dll when the function was called from there while the native HUD
/// draws (the return address is on top of the stack at a function's entry).
fn hud_caller(m: &Machine) -> Result<Option<u32>, ExecError> {
    let s = st(m);
    if s.hud == 0 {
        return Ok(None);
    }
    let ret = m.mem().read_u32(m.cpu().gpr[4])?;
    Ok((s.r6game..s.r6game + R6GAME_SIZE).contains(&ret).then(|| ret - s.r6game))
}

/// What a design-space text position gains in design units, by its block's anchor.
fn text_shift(v: &View, anchor: Anchor, yd: f32) -> (f32, f32) {
    let u = v.uniform();
    let (x0, _) = v.correct_x(0.0, 0.0, anchor);
    let slack = v.h - rules::DESIGN_H * u;
    (x0 / u, rules::v_weight(yd) * slack / u)
}

/// `AR6HUD::execDrawNativeHUD`: the HUD is "being drawn" for its length, and the canvas gets its
/// own stretch back afterwards (the scripts that draw after it expect it).
fn native_hud(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, esp) = (m.cpu().gpr[1], m.cpu().gpr[4]);
    let args = [m.mem().read_u32(esp + 4)?, m.mem().read_u32(esp + 8)?];
    let original = {
        let s = st_mut(m);
        s.hud = this;
        s.stretched = 0;
        s.pending = None;
        s.sizes = None;
        s.stats.huds += 1;
        s.native_hud.original
    };
    let r = m.call_this(original, this, &args);
    let (stretched, hud) = {
        let s = st_mut(m);
        let got = (s.stretched, s.hud);
        s.hud = 0;
        s.stretched = 0;
        s.pending = None;
        s.sizes = None;
        got
    };
    r?;
    if stretched != 0 {
        let sx = f32_at(m, hud + HUD_SCALE_X)?;
        put_f32(m, stretched + CANVAS_STRETCH_X, sx)?;
    }
    Ok(HostRet::RetN(8))
}

/// `UCanvas::SetStretch(x, y)` inside the native HUD: one factor on both axes.
fn set_stretch(m: &mut Machine) -> Result<HostRet, ExecError> {
    let original = st(m).set_stretch.original;
    if let Some(v) = view(m)? {
        let (this, esp) = (m.cpu().gpr[1], m.cpu().gpr[4]);
        let (x, y) = (f32_at(m, esp + 4)?, f32_at(m, esp + 8)?);
        // The HUD's own stretch becomes the uniform one; any other pair (a reset to 1, 1)
        // keeps its Y on both axes, as EnhancedRS3 does.
        let own = (x - v.scale_x()).abs() < 1e-4 && (y - v.scale_y()).abs() < 1e-4;
        let to = if own { v.uniform() } else { y };
        // Written only when it changes something, so a 4:3 screen keeps the game's own bits.
        if to != x {
            put_f32(m, esp + 4, to)?;
        }
        if to != y {
            put_f32(m, esp + 8, to)?;
        }
        st_mut(m).stretched = this;
    }
    Ok(detour::pass(m, original))
}

/// `FCanvasUtil::DrawTile(x0, y0, x1, y1, u1, v1, u2, v2, z, material, colour)` and
/// `DrawTileRotated` (the same and an angle), both thiscall.
///
/// - **The native HUD's tiles** move with their block ([`View::correct_x`]).
/// - **Clean edges** ([`clamp_edges`]): any tile drawn larger than its texels, on a screen
///   larger than 640x480 (at that size the frame stays the game's own, pixel for pixel).
fn tile(m: &mut Machine, rotated: bool) -> Result<HostRet, ExecError> {
    let original = if rotated { st(m).draw_tile_rotated.original } else { st(m).draw_tile.original };
    let esp = m.cpu().gpr[4];
    let caller = m.mem().read_u32(esp)?.wrapping_sub(st(m).engine);
    // CenterOptics draws the overlay tiles from its own stand-in: it says whose tile it is.
    let site = crate::center_optics::drawing_site(m).unwrap_or(caller);
    if !rotated {
        menus::loading_tile(m)?;
    }
    if !rotated && OVERLAY_TILES.contains(&site) {
        let saved = m.cpu().gpr;
        overlay(m, site, original)?;
        m.cpu_mut().gpr = saved;
    } else if let Some((k, off)) = st(m).rose {
        // The stock rose: squeezed to the 4:3 middle on X, so it is round (EnhancedRS3's `Rose`).
        for at in [esp + 4, esp + 12] {
            let x = f32_at(m, at)?;
            put_f32(m, at, x * k + off)?;
        }
        st_mut(m).stats.rose_tiles += 1;
    } else if let (Some(rva), Some(v)) = (hud_caller(m)?, view(m)?) {
        // A turned tile in the HUD is a marker on a projected point.
        let anchor = if rotated { Anchor::World } else { rules::anchor_for(rva) };
        let (x0, y0) = (f32_at(m, esp + 4)?, f32_at(m, esp + 8)?);
        let (x1, y1) = (f32_at(m, esp + 12)?, f32_at(m, esp + 16)?);
        let (nx0, nx1) = v.correct_x(x0, x1, anchor);
        let (ny0, ny1) = if anchor == Anchor::World { (y0, y1) } else { v.correct_y(y0, y1) };
        put_f32(m, esp + 4, nx0)?;
        put_f32(m, esp + 8, ny0)?;
        put_f32(m, esp + 12, nx1)?;
        put_f32(m, esp + 16, ny1)?;
        st_mut(m).stats.tiles += 1;
    }
    let rva = caller;
    let kept = !st(m).enlarged
        || rva == GLYPH_TILE
        || OVERLAY_TILES.contains(&rva)
        || LOADING_SCREEN.contains(&rva)
        || crate::center_optics::drawing(m)
        // Pieces of a turned tile would each turn about their own centre.
        || (rotated && f32_at(m, esp + 48)? != 0.0);
    if !kept && clamp_edges(m, rotated, original)? {
        return Ok(HostRet::RetN(if rotated { 48 } else { 44 }));
    }
    Ok(detour::pass(m, original))
}

/// Whether `blend` is a `FinalBlend` over a texture of the shipped overlay package (Ubisoft's
/// overlays are 4:3 art; a mod's own overlays have their own layout and are left alone).
fn shipped_overlay(m: &mut Machine, blend: u32) -> Result<bool, ExecError> {
    if blend == 0 {
        return Ok(false);
    }
    let texture = m.mem().read_u32(blend + BLEND_MATERIAL)?;
    if texture == 0 {
        return Ok(false);
    }
    let package = package_of(m, texture)?;
    Ok(name_of(m, package)?.is_some_and(|n| n.eq_ignore_ascii_case(OVERLAY_PACKAGE)))
}

/// An optic or device overlay (EnhancedRS3's `ConfineTo43` and `FillOutside`): a square texture
/// on a screen-sized quad goes oval on a wider screen, so the quad is confined to the 4:3 middle,
/// and for a mask the strips beside it are filled with black tiles through the same primitive
/// (the field of view is hor+: the vertical extent is already right). At 4:3 nothing changes.
fn overlay(m: &mut Machine, site: u32, original: u32) -> Result<(), ExecError> {
    let (util, esp) = (m.cpu().gpr[1], m.cpu().gpr[4]);
    let device = DEVICE_MASKS.contains(&site);
    let blend = m.mem().read_u32(esp + 4 + 4 * 9)?;
    if !device && !shipped_overlay(m, blend)? {
        return Ok(());
    }
    let r = [f32_at(m, esp + 4)?, f32_at(m, esp + 8)?, f32_at(m, esp + 12)?, f32_at(m, esp + 16)?];
    let c = rules::confine_43(r);
    if c == r {
        return Ok(());
    }
    for (i, v) in c.into_iter().enumerate() {
        put_f32(m, esp + 4 + 4 * i as u32, v)?;
    }
    if device || site == SCOPE_MASK || site == THERMAL_MASK {
        let z = m.mem().read_u32(esp + 4 + 4 * 8)?;
        for s in rules::strips(c, r[2], r[3]) {
            let [x0, y0, x1, y1] = s.map(f32::to_bits);
            m.call_this(original, util, &[x0, y0, x1, y1, 0, 0, 0, 0, z, blend, 0xff00_0000])?;
        }
    }
    st_mut(m).stats.overlays += 1;
    Ok(())
}

/// Clean edges on an enlarged tile (EnhancedRS3's `ClampTileEdges`): the HUD's and the menus'
/// pieces sit side by side in shared textures, and a piece drawn larger than its texels is
/// filtered across its border, so its edge rows take colour from the neighbouring piece (dark
/// or bright lines along panel edges above 640x480). Each axis is split
/// ([`rules::split_axis`]): edge strips sampled at the edge texel's centre and a middle that
/// stays inside. Returns true when it drew the tile itself, as pieces through the original
/// (which is not this hook, so a piece is not split again); false when the game's own call
/// draws it, with its texels pulled in where one piece is enough.
fn clamp_edges(m: &mut Machine, rotated: bool, original: u32) -> Result<bool, ExecError> {
    let (util, esp) = (m.cpu().gpr[1], m.cpu().gpr[4]);
    let mut a = [0u32; 11];
    for (i, w) in a.iter_mut().enumerate() {
        *w = m.mem().read_u32(esp + 4 + 4 * i as u32)?;
    }
    if a[9] == 0 {
        return Ok(false);
    }
    let f = |i: usize| f32::from_bits(a[i]);
    let xs = rules::split_axis(f(0), f(2), f(4), f(6));
    let ys = rules::split_axis(f(1), f(3), f(5), f(7));
    if let ([x], [y]) = (xs.as_slice(), ys.as_slice()) {
        for (i, v) in [(4, x.t1), (6, x.t2), (5, y.t1), (7, y.t2)] {
            if v != f(i) {
                put_f32(m, esp + 4 + 4 * i as u32, v)?;
            }
        }
        return Ok(false);
    }
    for y in &ys {
        for x in &xs {
            let piece = [x.p1, y.p1, x.p2, y.p2, x.t1, y.t1, x.t2, y.t2].map(f32::to_bits);
            let mut args = [0u32; 12];
            args[..8].copy_from_slice(&piece);
            args[8..11].copy_from_slice(&a[8..11]);
            m.call_this(original, util, &args[..if rotated { 12 } else { 11 }])?;
        }
    }
    st_mut(m).stats.splits += 1;
    Ok(true)
}

fn draw_tile(m: &mut Machine) -> Result<HostRet, ExecError> {
    tile(m, false)
}

fn draw_tile_rotated(m: &mut Machine) -> Result<HostRet, ExecError> {
    // `hide_crosshair_zoomed` first (it only collapses a hip reticle's tile; nothing else).
    let esp = m.cpu().gpr[4];
    crate::reticle::filter_tile(m, esp)?;
    tile(m, true)
}

/// `UCanvas::_DrawString(font, x, y, ...)` from the native HUD: the pen moves with the block.
/// A waypoint's label comes in projected pixels and goes back to the canvas's units.
fn draw_string(m: &mut Machine) -> Result<HostRet, ExecError> {
    let original = st(m).draw_string.original;
    if let (Some(rva), Some(v)) = (hud_caller(m)?, view(m)?) {
        let esp = m.cpu().gpr[4];
        let (x, y) = (m.mem().read_u32(esp + 8)? as i32, m.mem().read_u32(esp + 12)? as i32);
        let anchor = rules::anchor_for(rva);
        let (nx, ny) = if anchor == Anchor::World {
            let u = v.uniform();
            ((x as f32 / u) as i32, (y as f32 / u) as i32)
        } else {
            let (dx, dy) = text_shift(&v, anchor, y as f32);
            (x + dx as i32, y + dy as i32)
        };
        m.mem_mut().write_u32(esp + 8, nx as u32)?;
        m.mem_mut().write_u32(esp + 12, ny as u32)?;
        st_mut(m).stats.texts += 1;
    }
    Ok(detour::pass(m, original))
}

/// `UCanvas::WrappedPrintf` from the native HUD: variadic, and it forwards to `WrappedPrint`,
/// which takes the shift left here.
fn wrapped_printf(m: &mut Machine) -> Result<HostRet, ExecError> {
    let original = st(m).wrapped_printf.original;
    if st(m).rose_text.is_some() {
        // A stock rose label: at the HUD's scale, as engine text is (EnhancedRS3's `roseText`).
        st_mut(m).pending = Some(Pending::Engine { measure: true });
    } else if let Some(rva) = hud_caller(m)? {
        // The pen's height is not known here: a wrapped print's block is told by its region.
        // On a 4:3 screen nothing moves, but the label is still fitted.
        let shift = view(m)?.map_or(0.0, |v| text_shift(&v, rules::anchor_for(rva), 0.0).0);
        st_mut(m).pending = Some(Pending::Hud { shift });
    } else if engine_caller(m)? {
        st_mut(m).pending = Some(Pending::Engine { measure: false });
    }
    Ok(detour::pass(m, original))
}

/// `UCanvas::WrappedStrLenf` from the native HUD: the measurement of a label goes through the
/// same fit as its draw, so what is measured is what is drawn.
fn wrapped_strlenf(m: &mut Machine) -> Result<HostRet, ExecError> {
    let original = st(m).wrapped_strlenf.original;
    if st(m).rose_text.is_some() {
        st_mut(m).pending = Some(Pending::Engine { measure: true });
    } else if hud_caller(m)?.is_some() {
        st_mut(m).pending = Some(Pending::Hud { shift: 0.0 });
    } else if engine_caller(m)? {
        st_mut(m).pending = Some(Pending::Engine { measure: true });
    }
    Ok(detour::pass(m, original))
}

/// A wrapped label as it will be drawn.
struct Layout {
    /// The font it is drawn in: the caller's, or a smaller Rainbow6 size.
    font: u32,
    /// The text and its lines (ranges of it), each with its width in `font`.
    text: Vec<u16>,
    lines: Vec<(Range<usize>, i32)>,
    /// Every word fits the box in `font`: the engine's own wrap gives these lines.
    whole: bool,
}

/// The text at `at` up to its terminator. `None` for a text the fit leaves to the engine: one
/// with a line break (the engine ends the print there) or longer than a label is.
fn label_text(m: &Machine, at: u32) -> Result<Option<Vec<u16>>, ExecError> {
    const LONGEST: usize = 256;
    let mut out = Vec::new();
    let mut b = [0u8; 2];
    loop {
        m.mem().read_bytes(at + 2 * out.len() as u32, &mut b)?;
        match u16::from_le_bytes(b) {
            0 => return Ok(Some(out)),
            c if c == u16::from(b'\n') || out.len() == LONGEST => return Ok(None),
            c => out.push(c),
        }
    }
}

/// The six Rainbow6 sizes as loaded fonts (0: not loaded), looked up once per HUD draw: a font
/// may be gone by the next one.
fn sizes(m: &mut Machine, fonts: Fonts) -> Result<[u32; 6], ExecError> {
    if let Some(known) = st(m).sizes {
        return Ok(known);
    }
    let mut found = [0u32; 6];
    for (slot, (name, ..)) in found.iter_mut().zip(rules::RAINBOW6) {
        *slot = hudfit::find_font(m, fonts.find_object, fonts.font_class, name)?;
    }
    st_mut(m).sizes = Some(found);
    Ok(found)
}

/// How the label `text` in `font` goes into the canvas's clip box (the smart label fit): its
/// lines break at spaces only. When a word is wider than the box, the label steps down through
/// the Rainbow6 sizes until every word fits; at the smallest size (or in a font that is not a
/// Rainbow6 size) such a word keeps a line to itself, whole. `None`: not fitted (no font
/// lookup, a font that cannot be measured, a text left to the engine).
///
/// The widths are the engine's: each glyph's width plus the canvas's `SpaceX`, truncated, summed
/// (`UCanvas::WrappedPrint`, Engine.dll +0x8b180; it starts its sum at the pen, so the box is
/// the clip's width less the pen's whole part).
fn layout(m: &mut Machine, canvas: u32, font: u32, text: u32) -> Result<Option<Layout>, ExecError> {
    let Some(fonts) = st(m).fonts else { return Ok(None) };
    if !hudfit::measurable(m, font)? {
        return Ok(None);
    }
    let Some(text) = label_text(m, text)? else { return Ok(None) };
    let space_x = f32_at(m, canvas + CANVAS_SPACE_X)?;
    let box_w = f32_at(m, canvas + CANVAS_CLIP_X)? - f32_at(m, canvas + CANVAS_CUR_X)?.trunc();
    let mut err = None;
    let mut measure = |m: &Machine, font: u32, s: &[u16]| {
        hudfit::line_width(m, font, space_x, s).unwrap_or_else(|e| {
            err.get_or_insert(e);
            0
        })
    };
    // The common case first: every word fits as it is, and nothing is looked up.
    let stock = rules::wrap_words(&text, box_w, |s| measure(m, font, s) as f32);
    let (font, lines, whole) = match stock {
        Some(lines) => (font, lines, true),
        None => {
            let known = sizes(m, fonts)?;
            let mut usable = [false; 6];
            for (ok, &f) in usable.iter_mut().zip(&known) {
                *ok = f != 0 && hudfit::measurable(m, f)?;
            }
            // A step down needs the label's own size among the six and the smallest one loaded.
            match known.iter().position(|&f| f == font).filter(|_| usable[0]) {
                Some(from) => {
                    let (size, lines) = rules::fit_label(&text, box_w, usize::MAX, from, |size, s| {
                        if usable[size] { measure(m, known[size], s) as f32 } else { f32::INFINITY }
                    });
                    let whole = rules::wrap_words(&text, box_w, |s| measure(m, known[size], s) as f32).is_some();
                    (known[size], lines, whole)
                }
                None => {
                    let (_, lines) = rules::fit_label(&text, box_w, usize::MAX, 0, |_, s| measure(m, font, s) as f32);
                    (font, lines, false)
                }
            }
        }
    };
    let lines = lines.into_iter().map(|l| (l.clone(), measure(m, font, &text[l]))).collect();
    match err {
        Some(e) => Err(e),
        None => Ok(Some(Layout { font, text, lines, whole })),
    }
}

/// `UCanvas::WrappedPrint(canvas, style, xl, yl, font, centre, text)` for a wrapped print or
/// measurement of the native HUD.
///
/// - **The move:** centred text is placed between the pen and the clip's edge, so the two move
///   together by the block's shift; the clip is put back, the pen is the print's own afterwards.
/// - **The fit** ([`layout`]): a label whose words all fit is wrapped by the engine itself, in
///   the caller's font or a smaller size. The engine draws a following line from the box's left
///   edge, which is not the moved one, and splits a word wider than the box: a moved text of
///   several lines and a label with such a word are drawn line by line, one call each, a wide
///   line's box grown by its overhang (to both sides when centred).
fn wrapped_print(m: &mut Machine) -> Result<HostRet, ExecError> {
    let original = st(m).wrapped_print.original;
    let shift = match st_mut(m).pending.take() {
        // A stock rose label: build 412's `execDrawText` calls this function itself, not
        // through `WrappedPrintf` (Engine.dll +0x8b6d8), so the rose's flag is read here.
        None if st(m).rose_text.is_some() => return engine_print(m, true),
        // The console's typed line, the same way: engine text, on the whole canvas only.
        None if st(m).console_text => return engine_print(m, false),
        None => return Ok(detour::pass(m, original)),
        Some(Pending::Engine { measure }) => return engine_print(m, measure),
        Some(Pending::Hud { shift }) => shift,
    };
    let saved = m.cpu().gpr;
    let esp = saved[4];
    let mut args = [0u32; 7];
    for (i, a) in args.iter_mut().enumerate() {
        *a = m.mem().read_u32(esp + 4 + 4 * i as u32)?;
    }
    let (canvas, font, centred) = (args[0], args[4], args[5] != 0);
    let fitted = layout(m, canvas, font, args[6])?;
    if let Some(l) = &fitted {
        let s = st_mut(m);
        s.stats.wraps += 1;
        s.stats.refits += u64::from(l.font != font);
        s.stats.forced += u64::from(!l.whole);
        if !l.whole && !s.warned {
            s.warned = true;
            let word = String::from_utf16_lossy(&l.text);
            eprintln!("[hudwide] a word of the label {word:?} is wider than its box at the smallest size: drawn whole on its own line");
        }
    }
    let by_line = fitted.as_ref().is_some_and(|l| !l.whole || (shift != 0.0 && l.lines.len() > 1));
    let font = fitted.as_ref().map_or(font, |l| l.font);
    // A label in the HUD's middle or bottom third moves down with its block's tiles when the HUD
    // does not fill the height ([`rules::View::correct_y`]); its third is told by the origin and
    // the pen together (the weapon name sets its clip's origin, then prints at pen 0).
    let cur_y = f32_at(m, canvas + CANVAS_CUR_Y)?;
    let org_y = f32_at(m, canvas + CANVAS_ORG_Y)?;
    let dy = view(m)?.map_or(0.0, |v| text_shift(&v, Anchor::World, org_y + cur_y).1);
    if shift == 0.0 && dy == 0.0 && font == args[4] && !by_line {
        // Nothing to change: the game's own call, registers as they came.
        m.cpu_mut().gpr = saved;
        return Ok(detour::pass(m, original));
    }
    args[4] = font;
    let clip = f32_at(m, canvas + CANVAS_CLIP_X)?;
    let cur = f32_at(m, canvas + CANVAS_CUR_X)?;
    put_f32(m, canvas + CANVAS_CUR_Y, cur_y + dy)?;
    let eax = match fitted.filter(|_| by_line) {
        None => {
            put_f32(m, canvas + CANVAS_CUR_X, cur + shift)?;
            put_f32(m, canvas + CANVAS_CLIP_X, clip + shift)?;
            m.call(original, &args)?
        }
        Some(l) => {
            let box_w = clip - cur.trunc();
            let longest = l.lines.iter().map(|(r, _)| r.len()).max().unwrap_or(0) as u32;
            // Each line's text, terminated, on the guest stack below this call's frame.
            let scratch = (esp - 0x40 - 2 * (longest + 1)) & !3;
            let (mut xl, mut yl, mut eax) = (0i32, 0i32, 0);
            for (i, (line, width)) in l.lines.iter().enumerate() {
                let bytes: Vec<u8> = l.text[line.clone()].iter().chain(&[0]).flat_map(|c| c.to_le_bytes()).collect();
                m.mem_mut().write_bytes(scratch, &bytes)?;
                // The engine starts a following line at the box's left edge.
                let start = if i == 0 { cur } else { 0.0 };
                let over = (*width as f32 - box_w).max(0.0);
                // One unit of slack with an overhang, so the engine's own test lets the last
                // glyph in whatever the pen's fraction.
                let slack = if over > 0.0 { 1.0 } else { 0.0 };
                let (left, right) = if centred { (over / 2.0, over / 2.0 + slack) } else { (0.0, over + slack) };
                put_f32(m, canvas + CANVAS_CUR_X, start + shift - left)?;
                put_f32(m, canvas + CANVAS_CLIP_X, clip + shift + right)?;
                args[6] = scratch;
                m.cpu_mut().gpr[4] = scratch;
                let r = m.call(original, &args);
                m.cpu_mut().gpr[4] = esp;
                eax = r?;
                // The engine zeroes its two results at each call: the widest line, the heights' sum.
                xl = xl.max(m.mem().read_u32(args[2])? as i32);
                yl += m.mem().read_u32(args[3])? as i32;
            }
            m.mem_mut().write_u32(args[2], xl as u32)?;
            m.mem_mut().write_u32(args[3], yl as u32)?;
            eax
        }
    };
    put_f32(m, canvas + CANVAS_CLIP_X, clip)?;
    // The pen goes on from where the print left it, in the caller's terms.
    let after = f32_at(m, canvas + CANVAS_CUR_Y)?;
    put_f32(m, canvas + CANVAS_CUR_Y, after - dy)?;
    if shift != 0.0 || dy != 0.0 {
        st_mut(m).stats.texts += 1;
    }
    m.cpu_mut().gpr[0] = eax;
    Ok(HostRet::Ret)
}

/// Whether the function was called from `UGameEngine::Draw` (the return address is on top of
/// the stack at a function's entry).
fn engine_caller(m: &Machine) -> Result<bool, ExecError> {
    let ret = m.mem().read_u32(m.cpu().gpr[4])?;
    Ok(ENGINE_DRAW.contains(&ret.wrapping_sub(st(m).engine)))
}

/// The size of engine text on `viewport` against its native size ([`View::scale`]): 1.0 at
/// 640x480 or without a viewport.
fn engine_scale(m: &Machine, viewport: u32) -> Result<f32, ExecError> {
    if viewport == 0 {
        return Ok(1.0);
    }
    let cfg = st(m).cfg;
    let w = m.mem().read_u32(viewport + VIEWPORT_SIZE_X)? as i32 as f32;
    let h = m.mem().read_u32(viewport + VIEWPORT_SIZE_Y)? as i32 as f32;
    Ok(View { w, h, hud_scale: cfg.hud_scale, max_aspect: cfg.max_aspect }.scale())
}

/// The tallest glyph of `font`: its line height (0 while it has no pages).
fn font_height(m: &Machine, font: u32) -> Result<i32, ExecError> {
    let mem = m.mem();
    let (pages, count) = (mem.read_u32(font + FONT_PAGES)?, mem.read_u32(font + FONT_PAGES + 4)?);
    let mut tallest = 0;
    for page in 0..count.min(64) {
        let entry = pages + page * PAGE_SIZE;
        let (glyphs, n) = (mem.read_u32(entry + PAGE_GLYPHS)?, mem.read_u32(entry + PAGE_GLYPHS + 4)?);
        for i in 0..n.min(1024) {
            tallest = tallest.max(mem.read_u32(glyphs + i * GLYPH_SIZE + 12)? as i32);
        }
    }
    Ok(tallest)
}

/// Finds the Rainbow6 sizes and `SmallFont` that are not known yet (EnhancedRS3's `FindSizes`):
/// found rather than loaded, so nothing is pulled in mid-frame, and rooted, so a map change
/// cannot collect a size nothing else holds.
fn find_rooted(m: &mut Machine) -> Result<(), ExecError> {
    let s = st(m);
    let (Some(fonts), Some(fns)) = (s.fonts, s.sharp) else { return Ok(()) };
    if s.rooted_all || s.root_wait > 0 {
        return Ok(());
    }
    let mut rooted = s.rooted;
    let names = rules::RAINBOW6.iter().map(|r| r.0).chain([rules::SMALL_FONT]);
    for (slot, name) in rooted.iter_mut().zip(names) {
        if slot.1 != 0 {
            continue;
        }
        if slot.0 == 0 {
            slot.0 = hudfit::find_font(m, fonts.find_object, fonts.font_class, name)?;
            if slot.0 != 0 {
                m.call_this(fns.add_to_root, slot.0, &[])?;
            }
        }
        if slot.0 != 0 && hudfit::measurable(m, slot.0)? {
            slot.1 = font_height(m, slot.0)?;
        }
    }
    let all = rooted.iter().all(|r| r.1 != 0);
    let s = st_mut(m);
    if all && !s.rooted_all {
        let h: Vec<String> = rooted.iter().map(|r| r.1.to_string()).collect();
        eprintln!("[hudwide] sharp text: Rainbow6 line heights {}, SmallFont {}", h[..6].join(" "), h[6]);
    }
    s.rooted = rooted;
    s.rooted_all = all;
    s.root_wait = if all { 0 } else { ROOT_RETRY };
    Ok(())
}

/// `c`'s glyph in `font` as the worker finds it (no remap table: the fonts used here have
/// none): its page and its texels' left, top, width and height. `None` where the worker draws
/// nothing.
fn glyph(m: &Machine, font: u32, c: u16) -> Result<Option<(u32, [i32; 4])>, ExecError> {
    let mem = m.mem();
    let per_page = mem.read_u32(font + FONT_PER_PAGE)?;
    if per_page == 0 || per_page > 0x1_0000 {
        return Ok(None);
    }
    let (page, slot) = (u32::from(c) / per_page, u32::from(c) % per_page);
    if page >= mem.read_u32(font + FONT_PAGES + 4)? {
        return Ok(None);
    }
    let entry = mem.read_u32(font + FONT_PAGES)? + page * PAGE_SIZE;
    if mem.read_u32(entry)? == 0 || slot >= mem.read_u32(entry + PAGE_GLYPHS + 4)? {
        return Ok(None);
    }
    let at = mem.read_u32(entry + PAGE_GLYPHS)? + slot * GLYPH_SIZE;
    let mut g = [0i32; 4];
    for (i, v) in g.iter_mut().enumerate() {
        *v = mem.read_u32(at + 4 * i as u32)? as i32;
    }
    Ok(Some((page, g)))
}

/// Enlarged text from a larger font size (EnhancedRS3's `DrawSharp`), in the place of the
/// worker for one string: `Some(width)` when it drew it, `None` when the worker should (text
/// at its own size, a measurement, a font that is not a Rainbow6 size, no larger size loaded).
///
/// A bitmap font enlarged by the canvas's stretch blurs; shrunk, it stays sharp. So the string
/// is drawn from the smallest size at least as tall as the text will be ([`rules::sharper`]).
/// Each glyph of that size is drawn on the requested glyph's cell, at the proportion that puts
/// its caps and baseline on the requested size's ([`rules::RAINBOW6`]'s ink rows): the layout
/// and the advances stay the requested font's, so what was measured is what is drawn. Glyphs go
/// out as the worker sends them: one `FCanvasUtil` per font page, `FCanvasUtil::DrawTile` per
/// glyph at (position + origin) * stretch, clipped with their texels when the worker would clip.
fn draw_sharp(m: &mut Machine, args: &[u32; 12]) -> Result<Option<i32>, ExecError> {
    let Some(fns) = st(m).sharp else { return Ok(None) };
    let (canvas, font) = (args[0], args[1]);
    if canvas == 0 || font == 0 {
        return Ok(None);
    }
    let stretch_y = f32_at(m, canvas + CANVAS_STRETCH_Y)?;
    let mut style = [0u8; 1];
    m.mem().read_bytes(canvas + CANVAS_STYLE, &mut style)?;
    // Under a pixel of enlargement is the worker's; so is a measurement (style 0).
    if stretch_y.partial_cmp(&1.0) != Some(std::cmp::Ordering::Greater) || style[0] == 0 {
        return Ok(None);
    }
    find_rooted(m)?;
    let rooted = st(m).rooted;
    let Some(from) = rooted[..6].iter().position(|r| r.0 == font && r.1 > 0) else { return Ok(None) };
    let mut heights = [0i32; 6];
    for (h, r) in heights.iter_mut().zip(&rooted) {
        *h = r.1;
    }
    let Some((to, _)) = rules::sharper(&heights, from, stretch_y) else { return Ok(None) };
    let big = rooted[to].0;
    let (pages, page_count) = (m.mem().read_u32(big + FONT_PAGES)?, m.mem().read_u32(big + FONT_PAGES + 4)?);
    if page_count == 0 || page_count > UTILS {
        return Ok(None);
    }
    // The text, as long as a HUD or message line is; an ampersand underlines the glyph after
    // it when the caller asks for hot keys (`args[10]`): the worker's own business.
    const LONGEST: usize = 1024;
    let mut text = Vec::new();
    let mut b = [0u8; 2];
    loop {
        m.mem().read_bytes(args[4] + 2 * text.len() as u32, &mut b)?;
        match u16::from_le_bytes(b) {
            0 => break,
            _ if text.len() == LONGEST => return Ok(None),
            c => text.push(c),
        }
    }
    if args[10] != 0 && text.contains(&u16::from(b'&')) {
        return Ok(None);
    }
    // The larger size's caps and baseline land on the requested size's.
    let (requested, sharp) = (rules::RAINBOW6[from], rules::RAINBOW6[to]);
    let ratio = (requested.2 - requested.1) as f32 / (sharp.2 - sharp.1) as f32;
    let drop = requested.2 as f32 - sharp.2 as f32 * ratio;

    let scratch = st(m).scratch;
    let (plane, colour) = (scratch + UTILS * UTIL_SIZE, scratch + UTILS * UTIL_SIZE + 16);
    for (i, v) in args[5..9].iter().enumerate() {
        m.mem_mut().write_u32(plane + 4 * i as u32, *v)?;
    }
    m.call_this(fns.color_from_plane, colour, &[plane])?;
    let colour = m.mem().read_u32(colour)?;
    let viewport = m.mem().read_u32(canvas + CANVAS_VIEWPORT)?;
    let ri = m.mem().read_u32(viewport + VIEWPORT_RI)?;
    // One per page, as the worker keeps them, so each page's glyphs batch together.
    for i in 0..page_count {
        m.call_this(fns.canvas_util, scratch + i * UTIL_SIZE, &[viewport, ri, 0, u32::from(i == 0)])?;
    }
    let draw_tile = st(m).draw_tile.original;
    let (x, y) = (args[2] as i32 as f32, args[3] as i32 as f32);
    let (clipped, advance) = (args[9] != 0, args[11] as i32);
    let (org_x, org_y) = (f32_at(m, canvas + CANVAS_ORG_X)?, f32_at(m, canvas + CANVAS_ORG_Y)?);
    let (clip_x, clip_y) = (f32_at(m, canvas + CANVAS_CLIP_X)?, f32_at(m, canvas + CANVAS_CLIP_Y)?);
    let stretch_x = f32_at(m, canvas + CANVAS_STRETCH_X)?;
    let space_x = f32_at(m, canvas + CANVAS_SPACE_X)?;
    let mut pen = 0i32;
    for &c in &text {
        let Some((_, cell)) = glyph(m, font, c)? else { continue };
        if let Some((page, g)) = glyph(m, big, c)? {
            let (w, h) = (g[2] as f32, g[3] as f32);
            let mut left = x + pen as f32 + (cell[2] as f32 - w * ratio) * 0.5;
            let mut top = y + drop;
            let (mut right, mut bottom) = (left + w * ratio, top + h * ratio);
            let (mut u1, mut v1) = (g[0] as f32, g[1] as f32);
            let (mut u2, mut v2) = (u1 + w, v1 + h);
            let visible = !clipped || (right > 0.0 && left <= clip_x && bottom > 0.0 && top <= clip_y);
            // Clipped as the worker clips, cropping the texels along with the glyph.
            if clipped && visible {
                if left < 0.0 {
                    u1 -= left / ratio;
                    left = 0.0;
                }
                if right > clip_x {
                    u2 -= (right - clip_x) / ratio;
                    right = clip_x;
                }
                if top < 0.0 {
                    v1 -= top / ratio;
                    top = 0.0;
                }
                if bottom > clip_y {
                    v2 -= (bottom - clip_y) / ratio;
                    bottom = clip_y;
                }
            }
            if visible {
                let material = m.mem().read_u32(pages + page * PAGE_SIZE + PAGE_MATERIAL)?;
                let corners = [
                    (left + org_x) * stretch_x,
                    (top + org_y) * stretch_y,
                    (right + org_x) * stretch_x,
                    (bottom + org_y) * stretch_y,
                    u1,
                    v1,
                    u2,
                    v2,
                    0.0,
                ];
                let mut tile = [0u32; 11];
                for (a, v) in tile.iter_mut().zip(corners) {
                    *a = v.to_bits();
                }
                tile[9] = material;
                tile[10] = colour;
                m.call_this(draw_tile, scratch + page * UTIL_SIZE, &tile)?;
            }
        }
        pen += if advance != 0 { advance } else { (cell[2] as f32 + space_x) as i32 };
    }
    for i in 0..page_count {
        m.call_this(fns.canvas_util_end, scratch + i * UTIL_SIZE, &[])?;
    }
    st_mut(m).stats.sharp_draws += 1;
    Ok(Some(pen))
}

/// The worker every text draw ends in.
///
/// - **Sharp text** ([`draw_sharp`]): a string enlarged by the canvas's stretch is drawn from a
///   larger font size.
/// - **The engine's own text** (EnhancedRS3's `DrawStringPrimitive`): `UGameEngine::Draw` places
///   its text in pixels and draws it at the glyphs' native size, so on a large screen it is
///   small. For a call from there the canvas is stretched by the scale for the length of the
///   draw, with the position, the origin and the clip brought down by it (the worker resolves a
///   glyph as (X + OrgX) * StretchX; it takes whole units, so the division's remainder goes
///   into the origin), and the width it returns is given back in pixels: the kill feed is
///   right-anchored and the server messages are centred with it.
fn draw_string_worker(m: &mut Machine) -> Result<HostRet, ExecError> {
    let original = st(m).worker.original;
    let saved = m.cpu().gpr;
    let esp = saved[4];
    let mut args = [0u32; 12];
    for (i, a) in args.iter_mut().enumerate() {
        *a = m.mem().read_u32(esp + 4 + 4 * i as u32)?;
    }
    let canvas = args[0];
    let [scale, scale_y] = if let Some(menu) = menus::clip_text_scale(m)? {
        [menu; 2]
    } else if let Some((loading, x, y)) = menus::loading_text(m, args[2], args[3])? {
        (args[2], args[3]) = (x, y);
        loading
    } else if canvas != 0 && engine_caller(m)? {
        let viewport = m.mem().read_u32(canvas + CANVAS_VIEWPORT)?;
        [engine_scale(m, viewport)?; 2]
    } else {
        [1.0; 2]
    };
    if scale == 1.0 && scale_y == 1.0 {
        return Ok(match draw_sharp(m, &args)? {
            Some(width) => {
                m.cpu_mut().gpr[0] = width as u32;
                HostRet::Ret
            }
            None => {
                m.cpu_mut().gpr = saved;
                detour::pass(m, original)
            }
        });
    }
    const FIELDS: [u32; 6] = [CANVAS_STRETCH_X, CANVAS_STRETCH_Y, CANVAS_CLIP_X, CANVAS_CLIP_Y, CANVAS_ORG_X, CANVAS_ORG_Y];
    let mut was = [0f32; 6];
    for (v, f) in was.iter_mut().zip(FIELDS) {
        *v = f32_at(m, canvas + f)?;
    }
    let (ux, uy) = (args[2] as i32 as f32 / scale, args[3] as i32 as f32 / scale_y);
    let org = [was[4] / scale + (ux - ux.floor()), was[5] / scale_y + (uy - uy.floor())];
    let now = [scale, scale_y, was[2] / scale, was[3] / scale_y, org[0], org[1]];
    for (v, f) in now.into_iter().zip(FIELDS) {
        put_f32(m, canvas + f, v)?;
    }
    args[2] = ux.floor() as i32 as u32;
    args[3] = uy.floor() as i32 as u32;
    let r = match draw_sharp(m, &args) {
        Ok(Some(width)) => Ok(width),
        Ok(None) => m.call(original, &args).map(|w| w as i32),
        Err(e) => Err(e),
    };
    for (v, f) in was.into_iter().zip(FIELDS) {
        put_f32(m, canvas + f, v)?;
    }
    st_mut(m).stats.engine_texts += 1;
    m.cpu_mut().gpr[0] = (r? as f32 * scale) as i32 as u32;
    Ok(HostRet::Ret)
}

/// `UCanvas::Update()`: once a frame. It hands the canvas `SmallFont`, a plainer face with no
/// other sizes; where engine text is enlarged, the Rainbow6 size of the same line height takes
/// its place (EnhancedRS3's `CanvasUpdate`), so that text is measured and laid out with the
/// spacing of the font it is then drawn from. At 640x480 the font stays the game's.
fn canvas_update(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (original, canvas) = (st(m).canvas_update.original, m.cpu().gpr[1]);
    m.call_this(original, canvas, &[])?;
    let viewport = m.mem().read_u32(canvas + CANVAS_VIEWPORT)?;
    let enlarged = engine_scale(m, viewport)? > 1.0;
    let s = st_mut(m);
    s.enlarged = enlarged;
    s.root_wait = s.root_wait.saturating_sub(1);
    if s.sharp.is_none() {
        return Ok(HostRet::Ret);
    }
    find_rooted(m)?;
    let rooted = st(m).rooted;
    let (small, stand_in) = (rooted[6].0, rooted[rules::SMALL_FONT_STAND_IN]);
    if small != 0 && stand_in.1 != 0 && enlarged {
        for slot in [CANVAS_FONT, CANVAS_SMALL_FONT] {
            if m.mem().read_u32(canvas + slot)? == small {
                m.mem_mut().write_u32(canvas + slot, stand_in.0)?;
            }
        }
    }
    Ok(HostRet::Ret)
}

/// `UCanvas::WrappedPrint` on `UGameEngine::Draw`'s behalf (EnhancedRS3's rule): the canvas is
/// stretched by the scale, the clip and the pen are brought down by it, and what comes back (the
/// pen, the measured width and height) is given in pixels again. A measurement is always
/// scaled, since the glyphs it is for are; a draw only on a whole, unstretched canvas.
fn engine_print(m: &mut Machine, measure: bool) -> Result<HostRet, ExecError> {
    let original = st(m).wrapped_print.original;
    let esp = m.cpu().gpr[4];
    let mut args = [0u32; 7];
    for (i, a) in args.iter_mut().enumerate() {
        *a = m.mem().read_u32(esp + 4 + 4 * i as u32)?;
    }
    let canvas = args[0];
    let viewport = m.mem().read_u32(canvas + CANVAS_VIEWPORT)?;
    // A stock rose label is drawn at the rose's own scale ([`rose_space`]), engine text at the HUD's.
    let scale = match st(m).rose_text {
        Some(rose) => rose,
        None => engine_scale(m, viewport)?,
    };
    const FIELDS: [u32; 4] = [CANVAS_STRETCH_X, CANVAS_STRETCH_Y, CANVAS_CLIP_X, CANVAS_CLIP_Y];
    let mut was = [0f32; 4];
    for (v, f) in was.iter_mut().zip(FIELDS) {
        *v = f32_at(m, canvas + f)?;
    }
    let size = [
        m.mem().read_u32(canvas + CANVAS_SIZE_X)? as i32 as f32,
        m.mem().read_u32(canvas + CANVAS_SIZE_Y)? as i32 as f32,
    ];
    let whole = was[0] == 1.0 && was[1] == 1.0 && was[2] == size[0] && was[3] == size[1];
    if scale == 1.0 || !(measure || whole) {
        return Ok(detour::pass(m, original));
    }
    for (v, f) in [scale, scale, was[2] / scale, was[3] / scale].into_iter().zip(FIELDS) {
        put_f32(m, canvas + f, v)?;
    }
    for pen in [CANVAS_CUR_X, CANVAS_CUR_Y] {
        let v = f32_at(m, canvas + pen)?;
        put_f32(m, canvas + pen, v / scale)?;
    }
    if st(m).rose_text.is_some() {
        // A stock rose label gets the smart label fit in the box it is drawn in: a word too wide for its sector steps the label down a size; one still too
        // wide at the smallest size keeps the game's own break. The measurement goes the same way.
        let fitted = layout(m, canvas, args[4], args[6]);
        if let Ok(Some(l)) = &fitted
            && l.whole
            && l.font != args[4]
        {
            args[4] = l.font;
            st_mut(m).stats.refits += 1;
        }
        if let Err(e) = fitted {
            for pen in [CANVAS_CUR_X, CANVAS_CUR_Y] {
                let v = f32_at(m, canvas + pen)?;
                put_f32(m, canvas + pen, v * scale)?;
            }
            for (v, f) in was.into_iter().zip(FIELDS) {
                put_f32(m, canvas + f, v)?;
            }
            return Err(e);
        }
    }
    let r = m.call(original, &args);
    for pen in [CANVAS_CUR_X, CANVAS_CUR_Y] {
        let v = f32_at(m, canvas + pen)?;
        put_f32(m, canvas + pen, v * scale)?;
    }
    for (v, f) in was.into_iter().zip(FIELDS) {
        put_f32(m, canvas + f, v)?;
    }
    let eax = r?;
    for out in [args[2], args[3]] {
        let v = m.mem().read_u32(out)? as i32 as f32;
        m.mem_mut().write_u32(out, (v * scale) as i32 as u32)?;
    }
    st_mut(m).stats.engine_texts += 1;
    m.cpu_mut().gpr[0] = eax;
    Ok(HostRet::Ret)
}

/// A new message's wrap test (EnhancedRS3's `ConsoleWrap`): the line's width is summed at the
/// glyphs' native size and tested against the viewport's width, so text drawn larger would
/// never wrap. Scaling the sum (ECX) is the same test as dividing the width down.
fn message_wrap(m: &mut Machine) -> Result<HostRet, ExecError> {
    let viewport = m.mem().read_u32(m.cpu().gpr[5].wrapping_sub(0x30))?;
    let scale = engine_scale(m, viewport)?;
    if scale > 1.0 {
        let width = m.cpu().gpr[1] as i32 as f32;
        m.cpu_mut().gpr[1] = (width * scale) as i32 as u32;
    }
    Ok(HostRet::Ret)
}

/// The message lists' clip width (EnhancedRS3's `MessageClip`): a fraction of the viewport's
/// width, while the glyphs scale with its height, so a wider screen would show more text than
/// 4:3 does. EAX, about to be pushed, becomes the 4:3 screen's width for this height; the left
/// margin stays in pixels, so the part of it the scale does not cover comes off as well.
fn message_clip(m: &mut Machine) -> Result<HostRet, ExecError> {
    let viewport = m.cpu().gpr[3];
    let scale = engine_scale(m, viewport)?;
    let w = m.mem().read_u32(viewport + VIEWPORT_SIZE_X)? as i32 as f32;
    let h = m.mem().read_u32(viewport + VIEWPORT_SIZE_Y)? as i32 as f32;
    let narrow = h * rules::DESIGN_W / rules::DESIGN_H;
    let mut clip = m.cpu().gpr[0] as i32 as f32;
    if w > narrow {
        clip = clip * narrow / w;
    }
    clip -= (MESSAGE_LEFT - (MESSAGE_LEFT / scale).floor()) * scale;
    m.cpu_mut().gpr[0] = clip as i32 as u32;
    Ok(HostRet::Ret)
}

/// The waypoint draw writes the canvas stretch per axis itself: the uniform factor instead.
/// The site's first instruction loads the canvas from `[ebp-0x14]`.
fn waypoint_stretch(m: &mut Machine) -> Result<HostRet, ExecError> {
    if let Some(v) = view(m)? {
        let canvas = m.mem().read_u32(m.cpu().gpr[5].wrapping_sub(0x14))?;
        if canvas != 0 {
            let u = v.uniform();
            put_f32(m, canvas + CANVAS_STRETCH_X, u)?;
            put_f32(m, canvas + CANVAS_STRETCH_Y, u)?;
        }
    }
    Ok(HostRet::Ret)
}

/// The waypoint's label is centred with a design-unit width against a pixel projection (it only
/// agrees at 800x600 in the stock game): EAX, about to be pushed as the label's X, becomes the
/// projected X (`[ebp-0x64]`, a float) less half the label's width (`[ebp-0x50]`) in pixels.
fn waypoint_label(m: &mut Machine) -> Result<HostRet, ExecError> {
    if let Some(v) = view(m)? {
        let ebp = m.cpu().gpr[5];
        let projected = f32_at(m, ebp.wrapping_sub(0x64))?;
        let width = m.mem().read_u32(ebp.wrapping_sub(0x50))? as i32 as f32;
        m.cpu_mut().gpr[0] = (projected - width * v.uniform() * 0.5) as i32 as u32;
    }
    Ok(HostRet::Ret)
}

/// Whether the code at `at` starts with instructions of these kinds, in this order.
/// The name an object (a class, a package) has; `None` without the name lookup.
fn name_of(m: &mut Machine, obj: u32) -> Result<Option<String>, ExecError> {
    let entry_fn = st(m).cfg.name_entry;
    if entry_fn == 0 || obj == 0 {
        return Ok(None);
    }
    let index = m.mem().read_u32(obj + OBJ_NAME)?;
    let entry = m.call(entry_fn, &[index])?;
    if entry == 0 {
        return Ok(None);
    }
    Ok(win_api::read_wstr(m, entry + NAME_TEXT).ok())
}

/// The package an object lives in: the last of its outers.
fn package_of(m: &Machine, obj: u32) -> Result<u32, ExecError> {
    let mut at = obj;
    // Outers are a short chain (function, state, class, package): the bound only stops a bad read.
    for _ in 0..8 {
        let outer = m.mem().read_u32(at + OBJ_OUTER)?;
        if outer == 0 {
            break;
        }
        at = outer;
    }
    Ok(at)
}

/// What the class at `class` is: from a stock package or not, the stock rose or not.
fn class_kind(m: &mut Machine, class: u32) -> Result<ClassKind, ExecError> {
    if class == 0 {
        return Ok(ClassKind::default());
    }
    if let Some(k) = st(m).classes.get(&class) {
        return Ok(*k);
    }
    let package = package_of(m, class)?;
    let stock = name_of(m, package)?.is_some_and(|n| STOCK_PACKAGES.contains(&n.as_str()));
    let (mut rose, mut console, mut window) = (false, false, false);
    let mut c = class;
    for _ in 0..32 {
        if c == 0 {
            break;
        }
        match name_of(m, c)?.as_deref() {
            Some(ROSE_CLASS) => rose = true,
            Some(CONSOLE_CLASS) => console = true,
            Some(WINDOW_CLASS) => window = true,
            _ => {}
        }
        if rose || console || window {
            break;
        }
        c = m.mem().read_u32(c + SUPER_FIELD)?;
    }
    let kind = ClassKind { stock, rose, console, window };
    st_mut(m).classes.insert(class, kind);
    Ok(kind)
}

/// An exec native's arguments at its entry: the canvas, the script frame, the result pointer.
fn exec_args(m: &Machine) -> Result<(u32, u32, u32), ExecError> {
    let esp = m.cpu().gpr[4];
    Ok((m.cpu().gpr[1], m.mem().read_u32(esp + 4)?, m.mem().read_u32(esp + 8)?))
}

/// Lets the original run with the registers the caller gave the hook: the class lookup calls
/// into the engine (`FName::GetEntry` may change ECX, the native's `this`, and EDX).
fn pass_as_called(m: &mut Machine, original: u32, saved: [u32; 8]) -> HostRet {
    m.cpu_mut().gpr = saved;
    detour::pass(m, original)
}

/// Runs an exec native's original with the hook's state set round it.
fn exec_original(m: &mut Machine, original: u32, canvas: u32, frame: u32, result: u32) -> Result<HostRet, ExecError> {
    m.call_this(original, canvas, &[frame, result])?;
    Ok(HostRet::RetN(8))
}

/// The stock rose's 4:3 squeeze on X (scale, offset) and the scale its labels are drawn at, on
/// `canvas`'s viewport; `None` without one. At 4:3 the squeeze is none.
fn rose_space(m: &Machine, canvas: u32) -> Result<Option<(f32, f32, f32)>, ExecError> {
    let viewport = m.mem().read_u32(canvas + CANVAS_VIEWPORT)?;
    if viewport == 0 {
        return Ok(None);
    }
    let sx = m.mem().read_u32(viewport + VIEWPORT_SIZE_X)? as i32 as f32;
    let sy = m.mem().read_u32(viewport + VIEWPORT_SIZE_Y)? as i32 as f32;
    if sx <= 0.0 || sy <= 0.0 {
        return Ok(None);
    }
    let width = sy * 4.0 / 3.0;
    let (k, off) = if sx > width { (width / sx, (sx - width) * 0.5) } else { (1.0, 0.0) };
    // The rose is not part of the HUD: it keeps its 640x480 proportion whatever `hud_scale` says,
    // so its labels use the viewport's own factor, as its tiles do.
    Ok(Some((k, off, (sy / rules::BASE_H).max(1.0))))
}

/// Whether the running script draws for the stock rose in viewport pixels: the frame's object
/// is the stock rose (a class of a stock package: a mod's or our pages that extend it are not)
/// and the canvas is not in a virtual space (the circumstantial action's centre icon is).
fn stock_rose(m: &mut Machine, frame: u32) -> Result<bool, ExecError> {
    if st(m).virtual_size {
        return Ok(false);
    }
    let obj = m.mem().read_u32(frame + FRAME_OBJECT)?;
    if obj == 0 {
        return Ok(false);
    }
    let class = m.mem().read_u32(obj + OBJ_CLASS)?;
    let k = class_kind(m, class)?;
    Ok(k.stock && k.rose)
}

/// Whether the running script is the console drawing its typed line: the frame's object is a
/// console and the canvas is not in a virtual space.
fn console(m: &mut Machine, frame: u32) -> Result<bool, ExecError> {
    if st(m).virtual_size {
        return Ok(false);
    }
    let obj = m.mem().read_u32(frame + FRAME_OBJECT)?;
    if obj == 0 {
        return Ok(false);
    }
    let class = m.mem().read_u32(obj + OBJ_CLASS)?;
    Ok(class_kind(m, class)?.console)
}

/// Runs a text native of the console's with its prints taken as engine text ([`engine_print`]:
/// the height's scale on the whole canvas, as the message lists).
fn console_original(m: &mut Machine, original: u32, canvas: u32, frame: u32, result: u32) -> Result<HostRet, ExecError> {
    st_mut(m).console_text = true;
    let r = exec_original(m, original, canvas, frame, result);
    st_mut(m).console_text = false;
    r
}

/// `UCanvas::execUseVirtualSize`: a stock script's virtual space is widened to the screen's
/// aspect (EnhancedRS3's `ExecUseVirtualSize`), so its stretch is one factor and `HalfClipX`
/// stays the screen's centre. Only when both the running function and the object are of the
/// stock packages: a mod's page (ours too) that runs a stock function keeps its space.
fn exec_use_virtual_size(m: &mut Machine) -> Result<HostRet, ExecError> {
    let original = st(m).exec_use_virtual_size.original;
    let (canvas, frame, result) = exec_args(m)?;
    let node = m.mem().read_u32(frame + FRAME_NODE)?;
    let obj = m.mem().read_u32(frame + FRAME_OBJECT)?;
    let node_stock = node != 0 && {
        let package = package_of(m, node)?;
        name_of(m, package)?.is_some_and(|n| STOCK_PACKAGES.contains(&n.as_str()))
    };
    let widen = node_stock && obj != 0 && {
        let class = m.mem().read_u32(obj + OBJ_CLASS)?;
        class_kind(m, class)?.stock
    };
    let was = std::mem::replace(&mut st_mut(m).widen, widen);
    let r = exec_original(m, original, canvas, frame, result);
    st_mut(m).widen = was;
    r
}

/// `UCanvas::UseVirtualSize(bUse, x, y)`: notes the canvas's mode; under a stock script's call
/// the width becomes the height times the screen's aspect (with no size given, the canvas's own
/// virtual height).
fn use_virtual_size(m: &mut Machine) -> Result<HostRet, ExecError> {
    let original = st(m).use_virtual_size.original;
    let (canvas, esp) = (m.cpu().gpr[1], m.cpu().gpr[4]);
    let b_use = m.mem().read_u32(esp + 4)? != 0;
    st_mut(m).virtual_size = b_use;
    if b_use && st(m).widen {
        let viewport = m.mem().read_u32(canvas + CANVAS_VIEWPORT)?;
        if viewport != 0 {
            let sx = m.mem().read_u32(viewport + VIEWPORT_SIZE_X)? as i32;
            let sy = m.mem().read_u32(viewport + VIEWPORT_SIZE_Y)? as i32;
            let x = f32_at(m, esp + 8)?;
            let mut y = f32_at(m, esp + 12)?;
            if x == 0.0 || y == 0.0 {
                y = f32_at(m, canvas + CANVAS_VIRTUAL_RES_Y)?;
            }
            if sx > 0 && sy > 0 && y > 0.0 {
                put_f32(m, esp + 8, y * sx as f32 / sy as f32)?;
                put_f32(m, esp + 12, y)?;
                st_mut(m).stats.widened += 1;
            }
        }
    }
    Ok(detour::pass(m, original))
}

/// `UCanvas::execDrawTile`: the stock rose's tiles are squeezed to the 4:3 middle ([`tile`]).
fn exec_draw_tile(m: &mut Machine) -> Result<HostRet, ExecError> {
    let original = st(m).exec_draw_tile.original;
    let saved = m.cpu().gpr;
    if let Some(done) = menus::draw_tile(m)? {
        return Ok(done);
    }
    m.cpu_mut().gpr = saved;
    let (canvas, frame, result) = exec_args(m)?;
    let space = if stock_rose(m, frame)? { rose_space(m, canvas)? } else { None };
    let Some((k, off, _)) = space else { return Ok(pass_as_called(m, original, saved)) };
    st_mut(m).rose = Some((k, off));
    let r = exec_original(m, original, canvas, frame, result);
    st_mut(m).rose = None;
    r
}

/// `UCanvas::execStrLen`: a stock rose label is measured against the box it is drawn in (the
/// clip squeezed like the tiles) and at the scale it is drawn at.
fn exec_str_len(m: &mut Machine) -> Result<HostRet, ExecError> {
    let original = st(m).exec_str_len.original;
    let saved = m.cpu().gpr;
    let (canvas, frame, result) = exec_args(m)?;
    let space = if stock_rose(m, frame)? { rose_space(m, canvas)? } else { None };
    let Some((k, _, scale)) = space else {
        if console(m, frame)? {
            return console_original(m, original, canvas, frame, result);
        }
        return Ok(pass_as_called(m, original, saved));
    };
    let clip = f32_at(m, canvas + CANVAS_CLIP_X)?;
    put_f32(m, canvas + CANVAS_CLIP_X, clip * k)?;
    st_mut(m).rose_text = Some(scale);
    let r = exec_original(m, original, canvas, frame, result);
    st_mut(m).rose_text = None;
    put_f32(m, canvas + CANVAS_CLIP_X, clip)?;
    r
}

/// `UCanvas::execDrawText`: a stock rose label (centred in its sector's box: origin and clip in
/// pixels) moves with the squeezed tiles and is drawn at the HUD's scale. The draw-string worker
/// multiplies the origin by the stretch, so the origin comes down by the scale here.
fn exec_draw_text(m: &mut Machine) -> Result<HostRet, ExecError> {
    let original = st(m).exec_draw_text.original;
    let saved = m.cpu().gpr;
    if let Some(done) = menus::draw_text(m)? {
        return Ok(done);
    }
    m.cpu_mut().gpr = saved;
    let (canvas, frame, result) = exec_args(m)?;
    let space = if stock_rose(m, frame)? { rose_space(m, canvas)? } else { None };
    let Some((k, off, scale)) = space else {
        if console(m, frame)? {
            return console_original(m, original, canvas, frame, result);
        }
        return Ok(pass_as_called(m, original, saved));
    };
    const FIELDS: [u32; 3] = [CANVAS_ORG_X, CANVAS_ORG_Y, CANVAS_CLIP_X];
    let mut was = [0f32; 3];
    for (v, f) in was.iter_mut().zip(FIELDS) {
        *v = f32_at(m, canvas + f)?;
    }
    let now = [(was[0] * k + off) / scale, was[1] / scale, was[2] * k];
    for (v, f) in now.into_iter().zip(FIELDS) {
        put_f32(m, canvas + f, v)?;
    }
    st_mut(m).rose_text = Some(scale);
    let r = exec_original(m, original, canvas, frame, result);
    st_mut(m).rose_text = None;
    for (v, f) in was.into_iter().zip(FIELDS) {
        put_f32(m, canvas + f, v)?;
    }
    st_mut(m).stats.rose_texts += 1;
    r
}

fn starts_with(m: &Machine, at: u32, want: &[Mnemonic]) -> bool {
    identity::instructions(m, at, want.len())
        .is_some_and(|got| got.iter().zip(want).all(|(i, w)| i.mnemonic() == *w))
}

/// Whether both modules are build 412's and every site has the instructions that build has.
pub fn sites_are_412(m: &Machine, engine: u32, r6game: u32) -> bool {
    use Mnemonic::{Call, Cmp, Jle, Mov, Push, Ret, Test};
    let frame = [Push, Mov, Push, Push];
    identity::image_is_412(m, engine, "Engine.dll")
        && identity::image_is_412(m, r6game, "R6Game.dll")
        && starts_with(m, r6game + DRAW_NATIVE_HUD, &frame)
        && starts_with(m, engine + SET_STRETCH, &[Mov, Mov, Mov, Mov, Ret])
        && starts_with(m, engine + DRAW_TILE, &frame)
        && starts_with(m, engine + DRAW_TILE_ROTATED, &frame)
        && starts_with(m, engine + DRAW_STRING, &[Mov, Mov, Push, Push])
        && starts_with(m, engine + WRAPPED_PRINTF, &frame)
        && starts_with(m, engine + WRAPPED_PRINT, &frame)
        && starts_with(m, engine + WRAPPED_STRLENF, &frame)
        && starts_with(m, engine + DRAW_STRING_WORKER, &[Push, Push, Mov, Push])
        && starts_with(m, engine + MESSAGE_CLIP, &[Push, Push, Push, Mov, Call])
        && starts_with(m, engine + MESSAGE_WRAP, &[Mov, Cmp, Jle])
        && starts_with(m, engine + CANVAS_UPDATE, &frame)
        && starts_with(m, engine + EXEC_USE_VIRTUAL_SIZE, &frame)
        && starts_with(m, engine + EXEC_DRAW_TILE, &frame)
        && starts_with(m, engine + EXEC_STR_LEN, &frame)
        && starts_with(m, engine + EXEC_DRAW_TEXT, &frame)
        && starts_with(m, engine + USE_VIRTUAL_SIZE, &[Push, Mov, Test, Push, Mov])
        && starts_with(m, r6game + WAYPOINT_STRETCH, &[Mov, Mov, Mov, Mov, Push])
        && starts_with(m, r6game + WAYPOINT_LABEL, &[Mov, Push, Push, Mov])
}

/// Installs the hooks over Engine.dll (`engine`) and R6Game.dll (`r6game`). False, with nothing
/// changed, unless both are build 412's with the code this was written against. With `fonts`,
/// wrapped HUD labels are also fitted (see [`wrapped_print`]). The stubs live on the guest's
/// process heap.
pub fn install(m: &mut Machine, engine: u32, r6game: u32, cfg: Config, fonts: Option<Fonts>) -> Result<bool, ExecError> {
    if !sites_are_412(m, engine, r6game) {
        return Ok(false);
    }
    let stubs = win_api::alloc_guest(m, &[0xCC; BLOCK])?;
    install_at(m, engine, r6game, cfg, fonts, stubs)
}

/// [`install`] with its guest memory at `stubs` ([`BLOCK`] bytes, executable).
pub fn install_at(
    m: &mut Machine,
    engine: u32,
    r6game: u32,
    cfg: Config,
    fonts: Option<Fonts>,
    stubs: u32,
) -> Result<bool, ExecError> {
    if !sites_are_412(m, engine, r6game) {
        return Ok(false);
    }
    // The fit reads glyph tables: only with the font layout build 412's glyph-size helper has.
    let fonts = if hudfit::glyph_size_is_412(m, engine)? { fonts } else { None };
    let mut next = stubs;
    let mut stub = || {
        let at = next;
        next += detour::STUB_MAX as u32;
        at
    };
    let state = State {
        cfg,
        engine,
        r6game,
        hud: 0,
        stretched: 0,
        pending: None,
        fonts,
        sizes: None,
        warned: false,
        sharp: fonts.and_then(|f| f.sharp),
        scratch: stubs + (STUBS * detour::STUB_MAX) as u32,
        rooted: [(0, 0); 7],
        rooted_all: false,
        root_wait: 0,
        enlarged: false,
        widen: false,
        virtual_size: false,
        rose: None,
        rose_text: None,
        console_text: false,
        classes: HashMap::new(),
        native_hud: detour::entry_at(m, r6game + DRAW_NATIVE_HUD, stub(), "HudWideNativeHud", native_hud)?,
        set_stretch: detour::entry_at(m, engine + SET_STRETCH, stub(), "HudWideSetStretch", set_stretch)?,
        draw_tile: detour::entry_at(m, engine + DRAW_TILE, stub(), "HudWideDrawTile", draw_tile)?,
        draw_tile_rotated: detour::entry_at(m, engine + DRAW_TILE_ROTATED, stub(), "HudWideDrawTileRotated", draw_tile_rotated)?,
        draw_string: detour::entry_at(m, engine + DRAW_STRING, stub(), "HudWideDrawString", draw_string)?,
        wrapped_printf: detour::entry_at(m, engine + WRAPPED_PRINTF, stub(), "HudWideWrappedPrintf", wrapped_printf)?,
        wrapped_print: detour::entry_at(m, engine + WRAPPED_PRINT, stub(), "HudWideWrappedPrint", wrapped_print)?,
        wrapped_strlenf: detour::entry_at(m, engine + WRAPPED_STRLENF, stub(), "HudWideWrappedStrLenf", wrapped_strlenf)?,
        worker: detour::entry_at(m, engine + DRAW_STRING_WORKER, stub(), "HudWideDrawStringWorker", draw_string_worker)?,
        canvas_update: detour::entry_at(m, engine + CANVAS_UPDATE, stub(), "HudWideCanvasUpdate", canvas_update)?,
        exec_use_virtual_size: detour::entry_at(m, engine + EXEC_USE_VIRTUAL_SIZE, stub(), "HudWideExecUseVirtualSize", exec_use_virtual_size)?,
        use_virtual_size: detour::entry_at(m, engine + USE_VIRTUAL_SIZE, stub(), "HudWideUseVirtualSize", use_virtual_size)?,
        exec_draw_tile: detour::entry_at(m, engine + EXEC_DRAW_TILE, stub(), "HudWideExecDrawTile", exec_draw_tile)?,
        exec_str_len: detour::entry_at(m, engine + EXEC_STR_LEN, stub(), "HudWideExecStrLen", exec_str_len)?,
        exec_draw_text: detour::entry_at(m, engine + EXEC_DRAW_TEXT, stub(), "HudWideExecDrawText", exec_draw_text)?,
        menus: None,
        stats: Stats::default(),
    };
    m.set_ext(state);
    detour::mid_at(m, r6game + WAYPOINT_STRETCH, stub(), "HudWideWaypointStretch", waypoint_stretch)?;
    detour::mid_at(m, r6game + WAYPOINT_LABEL, stub(), "HudWideWaypointLabel", waypoint_label)?;
    detour::mid_at(m, engine + MESSAGE_CLIP, stub(), "HudWideMessageClip", message_clip)?;
    detour::mid_at(m, engine + MESSAGE_WRAP, stub(), "HudWideMessageWrap", message_wrap)?;
    Ok(true)
}

/// What the hooks did so far; `None` when they are not installed.
pub fn stats(m: &Machine) -> Option<Stats> {
    m.ext::<State>().map(|s| s.stats)
}

/// The F10 panel's line.
pub fn status_line(m: &Machine) -> String {
    match stats(m) {
        Some(s) => format!(
            "widescreen hud: on, {} tiles and {} texts moved in {} draws, {} label{} refitted, {} sharp strings, menu x{:.2}",
            s.tiles,
            s.texts,
            s.huds,
            s.refits,
            if s.refits == 1 { "" } else { "s" },
            s.sharp_draws,
            menus::scale(m)
        ),
        None => "widescreen hud: off".into(),
    }
}
