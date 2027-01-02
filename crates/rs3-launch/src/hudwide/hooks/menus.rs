//! The menus of a running mission at the screen's size (`menu_size = "screen"`).
//!
//! The Escape menu, the Options opened from it, the operative selector and the debriefing are
//! laid out for 640x480 and drawn one unit a pixel: at 3840x2160 they stand small in the middle.
//! The window code has a scale of its own for this, `Root.GUIScale`, which 1.60 leaves at 1: it
//! multiplies every window's origin and clip and every stretched texture. This sets it to the
//! largest factor at which 640x480 fits the screen, puts the windows back in the middle, and
//! makes up for what the scale forgets: text, raw tiles, the pointer, and a text measurement.
//!
//! The main menus, planning and the debriefing are the same windows. With `render_size` they get the
//! mission's picture size too (`nativesize`), and their 640x480 stands in the 4:3 middle: the canvas gets the
//! middle's corner as its origin while the windows are drawn, and the sides are black. What works in
//! pixels beside the windows is moved there on its own: the planning view, a click on the plan, the loading
//! screen and the videos.
//!
//! The training instruction box gets the size of the HUD (`hud_scale`), at the top of the screen.
//!
//! The method is **EnhancedRS3**'s (MIT, `menu_resolution.cpp` and `hud_widescreen.cpp`; see
//! `CREDITS.md`), written anew for this engine. Differences: windows go back to their old place when the
//! menu closes, and the pointer keeps its place on the screen when the scale changes.

use std::collections::HashMap;

use x86_jit::{ExecError, HostRet, Machine};

use super::*;
use crate::devenv::guest_reflect::{Prop, PropKind, Reflect};

const TEXT_CLIPPED: u32 = 0x8_b7b0; // UCanvas::execDrawTextClipped
const TILE_CLIPPED: u32 = 0x8_9140; // UCanvas::execDrawTileClipped
const CLIP_TEXT: u32 = 0x8_c810; // UCanvas::execClipTextNative
/// Where the text worker returns to in it.
const CLIP_TEXT_DRAW: u32 = 0x8_ca27;
/// The end of `UCanvas::execTextSize`: `[ebp+8]` is the script frame, `[ebp-0x2c]` and
/// `[ebp-0x34]` point at the width and the height it gives back.
const TEXT_SIZE_END: u32 = 0x8_bba0;
/// `UViewport::Console`.
const VIEWPORT_CONSOLE: u32 = 0x38;
/// `UViewport::Canvas`.
const VIEWPORT_CANVAS: u32 = 0x7c;

/// `UEngine::InputEvent(viewport, key, action, delta)`, its axis action and the mouse's two axes.
const INPUT_EVENT: u32 = 0x9_2870;
const ACTION_AXIS: u32 = 4;
const KEY_MOUSE_AXES: [u32; 2] = [228, 229];
/// `UGameEngine::PaintProgress(const FURL&)`: the loading screen.
const PAINT_PROGRESS: u32 = LOADING_SCREEN.start;
/// In `UGameEngine::Draw` (EBX is the viewport): the level is drawn and the windows are next, and the
/// windows are drawn.
const BEFORE_WINDOWS: u32 = 0xa_ca1f;
const AFTER_WINDOWS: u32 = 0xa_ca2f;
/// `AActor::execRenderLevelFromMe` leaves the planning view here for the next `Draw`: left, top, width and
/// height, then the actor that is the camera (none once it is drawn).
const VIEW_RECT: u32 = 0x36_677c;
const VIEW_ACTOR: u32 = 0x36_678c;
/// R6Game.dll, a click on the plan: `execGetClickResult` and `execGetXYPoint` past their arguments, and the
/// operands of the four instructions that zoom about (320, 240).
const CLICK_ARGS: u32 = 0x8672;
const POINT_ARGS: u32 = 0x8277;
const PIVOT_X: [u32; 2] = [0x872d, 0x8739];
const PIVOT_Y: [u32; 2] = [0x8742, 0x874b];
const CONST_320: u32 = 0x1_8110;
const CONST_240: u32 = 0x1_810c;
/// D3DDrv.dll: `UD3DRenderDevice::DisplayVideo(canvas, handle, in a window)`.
const DISPLAY_VIDEO: u32 = 0xc6f0;
/// `UCanvas`: the open video, whether it plays and where it stands.
const CANVAS_BINK: u32 = 0x80;
const CANVAS_PLAYING: u32 = 0x84;
const CANVAS_VIDEO_X: u32 = 0x88;
const CANVAS_VIDEO_Y: u32 = 0x8c;
/// A Bink handle's `OpenFlags`: its frames are given enlarged by one of these. Width and height are the
/// enlarged ones.
const BINK_OPEN_FLAGS: u32 = 0x20;
const BINK_SCALE: u32 = 0x7000_0000;
const BINK_2X_HEIGHT: u32 = 0x1000_0000;
const BINK_2X_WIDTH: u32 = 0x3000_0000;
/// `UViewport::RenDev`, and its `IDirect3DDevice8`.
const VIEWPORT_REN_DEV: u32 = 0x8c;
const REN_DEV_DEVICE: u32 = 0x468c;

const SHELL_CLASS: &str = "R6MenuRootWindow";
const DEBRIEFING: &str = "m_DebriefingWidget";
const ROOT_CLASS: &str = "R6MenuInGameRootWindow";
/// The root's windows that are laid out for the whole 640x480.
const WIDGETS: [&str; 4] =
    ["m_EscMenuWidget", "m_DebriefingWidget", "m_OptionsWidget", "m_InGameOperativeSelectorWidget"];
const INSTRUCTIONS: &str = "m_pInstructionWidget";
/// The instruction box's `m_fYInstructionTextPos` (1.60's default): its top at 640x480.
const INSTRUCTIONS_TOP: f32 = 35.0;
/// These multiply their numbers by `GUIScale` themselves before they call a canvas native.
const IN_PIXELS: &str = "DrawStretchedTextureSegmentRot";
const MEASURES: &str = "TextSize";
/// No root has more windows than this: a bound for a bad chain.
const MOST_WINDOWS: usize = 256;

pub(super) struct Menus {
    text_clipped: Detour,
    tile_clipped: Detour,
    clip_text: Detour,
    engine_draw: Detour,
    input_event: Detour,
    reflect: Option<Reflect>,
    /// The console's root window, and which one it is.
    root: u32,
    kind: Root,
    /// `GUIScale` as set by us: 1.0 when no window of ours is open.
    scale: f32,
    /// Fields by class, and script functions by address. Both are for one root: a new one comes with a
    /// new level, and an address may be another object's then.
    props: HashMap<(u32, &'static str), Option<Prop>>,
    functions: HashMap<u32, Function>,
    /// While the clipped text native of a scaled window runs.
    clip_scale: Option<f32>,
    /// The main menus: where their 640x480 stands in the picture.
    corner: [f32; 2],
    /// `menu_fill`: the main menus and the debriefing go to the edges of the picture.
    fills: bool,
    /// How much wider and higher the open menu is than its scale says: 1.0 when it keeps its shape.
    fill: [f32; 2],
    /// While the windows of a filled menu are drawn: the viewport, its own size and the size it has for them.
    narrowed: Option<(u32, [u32; 2], [u32; 2])>,
    /// The debriefing is open: the level behind it is not drawn.
    debriefing: bool,
    /// The canvas's origin while the main menus are drawn from their corner: canvas, x, y.
    origin: Option<(u32, f32, f32)>,
    /// The planning view as last moved.
    view_rect: [i32; 4],
    /// The planning pop-ups that were open.
    popups: [bool; 2],
    mouse_way: rules::MouseWay,
    pointer: Pointer,
    paint_progress: Detour,
    /// While the loading screen is drawn.
    loading: Option<Place>,
    /// Two floats for the plan's zoom in place of its (320, 240).
    pivot: u32,
    display_video: Option<Detour>,
}

impl Menus {
    /// Another root window is open: nothing of ours is set in it yet.
    fn begin(&mut self, root: u32, kind: Root) {
        (self.root, self.kind, self.scale, self.corner, self.debriefing) = (root, kind, 1.0, [0.0; 2], false);
        self.fill = [1.0; 2];
        self.pointer = Pointer::default();
        self.props.clear();
        self.functions.clear();
    }
}

/// The main menus' pointer in their units: where it is, and where the windows were told it is.
#[derive(Debug, Clone, Copy, Default)]
struct Pointer {
    at: [f32; 2],
    shown: [f32; 2],
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Root {
    #[default]
    Other,
    /// The main menus, with planning.
    Shell,
    Mission,
}

/// The picture and the 640x480 in it: a point of the menu is at (corner + point * scale) * fill.
#[derive(Debug, Clone, Copy)]
struct Place {
    size: [f32; 2],
    scale: f32,
    corner: [f32; 2],
    fill: [f32; 2],
}

impl Place {
    /// 640x480 in the middle of a `size` picture, in its shape or (`fills`) as large as the picture.
    fn new(size: [f32; 2], fills: bool) -> Self {
        let scale = rules::menu_scale(size[0], size[1]);
        let fill = if fills { rules::menu_fill(size[0], size[1]) } else { [1.0; 2] };
        let base = [rules::BASE_W, rules::BASE_H];
        let corner = [0, 1].map(|i| (size[i] / fill[i] - base[i] * scale) * 0.5);
        Self { size, scale, corner, fill }
    }

    /// The menu is as the game draws it.
    fn is_stock(&self) -> bool {
        self.scale == 1.0 && self.corner == [0.0; 2] && self.fill == [1.0; 2]
    }

    /// Pixels a unit of the menu is wide and high.
    fn unit(&self) -> [f32; 2] {
        self.fill.map(|f| f * self.scale)
    }
}

fn picture(m: &Machine, viewport: u32) -> Result<Option<[f32; 2]>, ExecError> {
    let w = m.mem().read_u32(viewport + VIEWPORT_SIZE_X)? as i32 as f32;
    let h = m.mem().read_u32(viewport + VIEWPORT_SIZE_Y)? as i32 as f32;
    Ok((w > 0.0 && h > 0.0).then_some([w, h]))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Function {
    InPixels,
    Measures,
    Other,
}

/// What the pen is in when a script calls a canvas native.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pen {
    /// 640x480 units.
    Units,
    /// Pixels, and the clip's width is in units already (`ClipTextWidth` leaves the scale out of it).
    Pixels,
}

/// The picture's size also while the windows of a filled menu are drawn.
fn whole_picture(m: &Machine, viewport: u32) -> Result<Option<[f32; 2]>, ExecError> {
    match st(m).menus.as_ref().and_then(|s| s.narrowed) {
        Some((v, size, _)) if v == viewport => Ok(Some(size.map(|v| v as f32))),
        _ => picture(m, viewport),
    }
}

/// The engine maps the canvas to the picture by the viewport's size on every draw: with the size of the
/// 4:3 layout there, all of a filled menu's windows are stretched to the picture's edges (EnhancedRS3's way).
fn narrow(m: &mut Machine, viewport: u32, now: Place) -> Result<(), ExecError> {
    let size = [m.mem().read_u32(viewport + VIEWPORT_SIZE_X)?, m.mem().read_u32(viewport + VIEWPORT_SIZE_Y)?];
    let layout = [0, 1].map(|i| (now.size[i] / now.fill[i]).round() as u32);
    m.mem_mut().write_u32(viewport + VIEWPORT_SIZE_X, layout[0])?;
    m.mem_mut().write_u32(viewport + VIEWPORT_SIZE_Y, layout[1])?;
    menus(m).narrowed = Some((viewport, size, layout));
    Ok(())
}

/// Gives the viewport its own size back, unless the game gave it a new one since.
fn widen(m: &mut Machine) -> Result<(), ExecError> {
    if let Some((viewport, size, layout)) = menus(m).narrowed.take() {
        let at = [viewport + VIEWPORT_SIZE_X, viewport + VIEWPORT_SIZE_Y];
        if m.mem().read_u32(at[0])? == layout[0] && m.mem().read_u32(at[1])? == layout[1] {
            m.mem_mut().write_u32(at[0], size[0])?;
            m.mem_mut().write_u32(at[1], size[1])?;
        }
    }
    Ok(())
}

fn menus(m: &mut Machine) -> &mut Menus {
    st_mut(m).menus.as_mut().expect("asked only when installed")
}

/// The scale of the open menu; `None` when nothing is scaled.
fn open(m: &Machine) -> Option<f32> {
    st(m).menus.as_ref().map(|s| s.scale).filter(|&s| s != 1.0)
}

fn prop(m: &mut Machine, obj: u32, name: &'static str) -> Result<Option<Prop>, ExecError> {
    if obj == 0 {
        return Ok(None);
    }
    let class = m.mem().read_u32(obj + OBJ_CLASS)?;
    if let Some(p) = menus(m).props.get(&(class, name)) {
        return Ok(*p);
    }
    let Some(reflect) = menus(m).reflect.take().or_else(|| Reflect::new(m)) else { return Ok(None) };
    let found = reflect.find_property(m, class, name);
    let s = menus(m);
    s.reflect = Some(reflect);
    s.props.insert((class, name), found);
    Ok(found)
}

fn word(m: &mut Machine, obj: u32, name: &'static str) -> Result<u32, ExecError> {
    match prop(m, obj, name)? {
        Some(p) => Ok(m.mem().read_u32(obj + p.offset)?),
        None => Ok(0),
    }
}

fn float(m: &mut Machine, obj: u32, name: &'static str) -> Result<f32, ExecError> {
    word(m, obj, name).map(f32::from_bits)
}

fn flag(m: &mut Machine, obj: u32, name: &'static str) -> Result<bool, ExecError> {
    match prop(m, obj, name)? {
        Some(p) => Ok(m.mem().read_u32(obj + p.offset)? & p.bitmask != 0),
        None => Ok(false),
    }
}

fn set(m: &mut Machine, obj: u32, name: &'static str, v: f32) -> Result<(), ExecError> {
    if let Some(p) = prop(m, obj, name)? {
        put_f32(m, obj + p.offset, v)?;
    }
    Ok(())
}

fn is_a(m: &mut Machine, obj: u32, name: &str) -> Result<bool, ExecError> {
    if obj == 0 {
        return Ok(false);
    }
    let mut class = m.mem().read_u32(obj + OBJ_CLASS)?;
    for _ in 0..32 {
        if class == 0 {
            break;
        }
        if name_of(m, class)?.as_deref() == Some(name) {
            return Ok(true);
        }
        class = m.mem().read_u32(class + SUPER_FIELD)?;
    }
    Ok(false)
}

/// `UGameEngine::Draw(viewport, ...)`: the windows get their size before the frame is drawn.
fn engine_draw(m: &mut Machine) -> Result<HostRet, ExecError> {
    let saved = m.cpu().gpr;
    let original = menus(m).engine_draw.original;
    let viewport = m.mem().read_u32(saved[4] + 4)?;
    // A frame drawn from within a window.
    widen(m)?;
    if viewport != 0 {
        let size = |at| m.mem().read_u32(viewport + at);
        let size = (size(VIEWPORT_SIZE_X)?, size(VIEWPORT_SIZE_Y)?);
        crate::nativesize::already_open(m, viewport, size)?;
        fit(m, viewport)?;
    }
    Ok(pass_as_called(m, original, saved))
}

fn fit(m: &mut Machine, viewport: u32) -> Result<(), ExecError> {
    let console = m.mem().read_u32(viewport + VIEWPORT_CONSOLE)?;
    let root = word(m, console, "Root")?;
    if root != menus(m).root {
        let kind = if is_a(m, root, SHELL_CLASS)? {
            Root::Shell
        } else if is_a(m, root, ROOT_CLASS)? {
            Root::Mission
        } else {
            Root::Other
        };
        menus(m).begin(root, kind);
    }
    let kind = menus(m).kind;
    let Some([w, h]) = picture(m, viewport)?.filter(|_| kind != Root::Other) else { return Ok(()) };
    if kind == Root::Shell {
        let now = Place::new([w, h], menus(m).fills);
        return fit_shell(m, console, root, now);
    }
    let mut widget = false;
    for name in WIDGETS {
        let window = word(m, root, name)?;
        widget |= flag(m, window, "bWindowVisible")?;
    }
    let debriefing = word(m, root, DEBRIEFING)?;
    let debriefing = flag(m, debriefing, "bWindowVisible")?;
    menus(m).debriefing = debriefing;
    let instructions = word(m, root, INSTRUCTIONS)?;
    let scale = if widget {
        rules::menu_scale(w, h)
    } else if flag(m, instructions, "bWindowVisible")? {
        engine_scale(m, viewport)?
    } else {
        1.0
    };
    // Only the debriefing: the others stand over the mission's picture.
    let fill = if debriefing && menus(m).fills { rules::menu_fill(w, h) } else { [1.0; 2] };
    let was = std::mem::replace(&mut menus(m).scale, scale);
    let had = std::mem::replace(&mut menus(m).fill, fill);
    if scale == 1.0 && was == 1.0 && fill == [1.0; 2] && had == [1.0; 2] {
        return Ok(());
    }
    let (unit, old) = (fill.map(|f| f * scale), had.map(|f| f * was));
    set(m, root, "GUIScale", scale)?;
    // A new size of the picture while a menu is open: the console would size the root by the scale, and
    // the windows would be moved from where they stand unscaled.
    size_root(m, console, root, [w, h], [w, h])?;
    // Where the windows stand unscaled (1.60 keeps it in each of them, and moves one only when it
    // changes), and where they stand now. Drop-down lists place themselves.
    let home = [(w - rules::BASE_W) * 0.5, (h - rules::BASE_H) * 0.5];
    let mut now = [(w / unit[0] - rules::BASE_W) * 0.5, (h / unit[1] - rules::BASE_H) * 0.5];
    if !widget {
        // The instruction box is drawn from the top of the picture wherever its window is (1.60's
        // `WindowEvent` sets the canvas's origin to 0), and the window still cuts it: with a large HUD the
        // window would start above the picture and take the top of the box away.
        now[1] = now[1].max(0.0);
    }
    let mut child = word(m, root, "FirstChildWindow")?;
    for _ in 0..MOST_WINDOWS {
        if child == 0 {
            break;
        }
        if !flag(m, child, "bTransient")? {
            for (name, v) in [("WinLeft", now[0]), ("WinTop", now[1]), ("OrgXOffset", home[0]), ("OrgYOffset", home[1])] {
                set(m, child, name, v)?;
            }
        }
        child = word(m, child, "NextSiblingWindow")?;
    }
    // The script multiplies it by the height / 480.
    set(m, instructions, "m_fYInstructionTextPos", INSTRUCTIONS_TOP / scale)?;
    // The pointer is in the windows' units.
    for (i, (name, size)) in [("MouseX", w), ("MouseY", h)].into_iter().enumerate() {
        let v = float(m, console, name)? * old[i] / unit[i];
        set(m, console, name, v.clamp(0.0, size / unit[i]))?;
    }
    st_mut(m).stats.menu_frames += 1;
    Ok(())
}

/// `UEngine::InputEvent(viewport, key, action, delta)`, before the console and the windows see it. The console
/// has one factor for the mouse's way on both axes: in a menu that is `fill` times wider, the way is brought down.
fn input_event(m: &mut Machine) -> Result<HostRet, ExecError> {
    let saved = m.cpu().gpr;
    let (esp, fill, original) = (saved[4], menus(m).fill, menus(m).input_event.original);
    let (key, action) = (m.mem().read_u32(esp + 8)?, m.mem().read_u32(esp + 12)?);
    if fill != [1.0; 2]
        && action == ACTION_AXIS
        && let Some(i) = KEY_MOUSE_AXES.iter().position(|&k| k == key)
    {
        let way = f32_at(m, esp + 16)?;
        put_f32(m, esp + 16, way / fill[i])?;
    }
    Ok(pass_as_called(m, original, saved))
}

/// The main menus: the root stays 640x480 units large and only its scale changes, so the scripts, which use
/// its units for their pages, never see the sides.
fn fit_shell(m: &mut Machine, console: u32, root: u32, now: Place) -> Result<(), ExecError> {
    let Place { size, scale, corner, fill } = now;
    let s = menus(m);
    let was = Place { size, scale: s.scale, corner: s.corner, fill: s.fill };
    (s.scale, s.corner, s.fill) = (scale, corner, fill);
    // The plan's zoom goes about the middle of the picture. Also for a stock one: a new root starts as stock,
    // and the plan before it may have been drawn in a larger picture.
    let pivot = s.pivot;
    put_f32(m, pivot, size[0] * 0.5)?;
    put_f32(m, pivot + 4, size[1] * 0.5)?;
    if now.is_stock() && was.is_stock() {
        return Ok(());
    }
    set(m, root, "GUIScale", scale)?;
    set(m, root, "RealWidth", rules::BASE_W * scale)?;
    set(m, root, "RealHeight", rules::BASE_H * scale)?;
    size_root(m, console, root, size, [rules::BASE_W, rules::BASE_H])?;
    // The pointer goes over the sides too, as the host's own does: else the two would part there. The
    // windows see it at their edge.
    let Pointer { mut at, mut shown } = Pointer::default();
    for (i, (name, most)) in [("MouseX", rules::BASE_W), ("MouseY", rules::BASE_H)].into_iter().enumerate() {
        let side = corner[i] / scale;
        at[i] = float(m, console, name)?.clamp(-side, most + side);
        shown[i] = at[i].clamp(0.0, most);
        set(m, console, name, shown[i])?;
    }
    menus(m).pointer = Pointer { at, shown };
    let (view, engine) = (menus(m).view_rect, st(m).engine);
    // The planning view was asked for in 640x480 units.
    let mut rect = [0i32; 4];
    for (i, v) in rect.iter_mut().enumerate() {
        *v = m.mem().read_u32(engine + VIEW_RECT + 4 * i as u32)? as i32;
    }
    if m.mem().read_u32(engine + VIEW_ACTOR)? != 0 && rect != view {
        for (i, v) in rect.iter_mut().enumerate() {
            let from = if i < 2 { corner[i] } else { 0.0 };
            *v = ((from + *v as f32 * scale) * fill[i % 2]) as i32;
            m.mem_mut().write_u32(engine + VIEW_RECT + 4 * i as u32, *v as u32)?;
        }
        menus(m).view_rect = rect;
    }
    planning_popups(m, console, root)?;
    st_mut(m).stats.menu_frames += 1;
    Ok(())
}

/// Makes the root `units` large in a picture of `size`, in the console's place: it does that itself, by the
/// scale, when the canvas is not the size it remembers.
fn size_root(m: &mut Machine, console: u32, root: u32, size: [f32; 2], units: [f32; 2]) -> Result<(), ExecError> {
    set(m, root, "WinWidth", units[0])?;
    set(m, root, "WinHeight", units[1])?;
    if let Some(at) = clipping_region(m, root)? {
        m.mem_mut().write_u32(root + at + 8, units[0] as u32)?;
        m.mem_mut().write_u32(root + at + 12, units[1] as u32)?;
    }
    set(m, console, "OldClipX", size[0])?;
    set(m, console, "OldClipY", size[1])
}

/// `ClippingRegion`'s place in a window: left, top, width, height.
fn clipping_region(m: &mut Machine, window: u32) -> Result<Option<u32>, ExecError> {
    let class = m.mem().read_u32(window + OBJ_CLASS)?;
    let Some(reflect) = menus(m).reflect.take().or_else(|| Reflect::new(m)) else { return Ok(None) };
    let key = (class, "ClippingRegion");
    let found = match menus(m).props.get(&key) {
        Some(p) => p.map(|p| p.offset),
        None => {
            let at = reflect.find_struct(m, class, "ClippingRegion");
            let p = at.map(|offset| Prop { offset, kind: PropKind::Int, bitmask: 0 });
            menus(m).props.insert(key, p);
            at
        }
    };
    menus(m).reflect = Some(reflect);
    Ok(found)
}

/// The plan's pop-up is placed by the pixels that the click natives get, in the root's units: it is
/// placed again, by the pointer, when it opens.
fn planning_popups(m: &mut Machine, console: u32, root: u32) -> Result<(), ExecError> {
    const POPUPS: [(&str, &str); 2] = [("m_bPopUpMenuPoint", "m_PopUpMenuPoint"), ("m_bPopUpMenuSpeed", "m_PopUpMenuMode")];
    let planning = word(m, root, "m_PlanningWidget")?;
    for (i, (open, window)) in POPUPS.into_iter().enumerate() {
        let open = flag(m, planning, open)?;
        let was = std::mem::replace(&mut menus(m).popups[i], open);
        let popup = word(m, planning, window)?;
        if !open || was || popup == 0 {
            continue;
        }
        let edge = |m: &mut Machine, window: &'static str, field: &'static str| -> Result<f32, ExecError> {
            let w = word(m, planning, window)?;
            float(m, w, field)
        };
        let (mut x, mut y) = (float(m, console, "MouseX")?, float(m, console, "MouseY")?);
        let wide = edge(m, "m_Right", "WinLeft")? - edge(m, "m_Left", "WinWidth")?;
        let high = edge(m, "m_Bottom", "WinTop")? - edge(m, "m_Top", "WinHeight")?;
        let (left, mut up) = (x / wide > 0.5, y / high > 0.5);
        // Over the 3D view it stands below the view's frame, where the script puts it.
        let three_d = word(m, planning, "m_3DButton")?;
        if flag(m, three_d, "m_bSelected")? {
            (y, up) = (200.0, false);
        }
        for (name, on) in [("m_bDisplayLeft", left), ("m_bDisplayUp", up)] {
            if let Some(p) = prop(m, popup, name)? {
                let bits = m.mem().read_u32(popup + p.offset)?;
                let bits = if on { bits | p.bitmask } else { bits & !p.bitmask };
                m.mem_mut().write_u32(popup + p.offset, bits)?;
            }
        }
        x -= if left { float(m, popup, "WinWidth")? } else { 0.0 };
        y -= if up { float(m, popup, "WinHeight")? } else { 0.0 };
        set(m, popup, "WinLeft", x)?;
        set(m, popup, "WinTop", y)?;
    }
    Ok(())
}

/// The parts of a `size` picture beside its 640x480 middle, as left, top, right, bottom.
fn sides(size: [f32; 2], corner: [f32; 2]) -> Vec<[i32; 4]> {
    let ([w, h], [x, y]) = (size.map(|v| v as i32), corner.map(|v| v.ceil() as i32));
    let mut out = Vec::new();
    if x > 0 {
        out.extend([[0, 0, x, h], [w - x, 0, w, h]]);
    }
    if y > 0 {
        out.extend([[0, 0, w, y], [0, h - y, w, h]]);
    }
    out
}

/// Before the windows are drawn: black sides and the main menus' corner as the origin, or a filled menu's stretch.
fn before_windows(m: &mut Machine) -> Result<HostRet, ExecError> {
    let saved = m.cpu().gpr;
    let viewport = saved[3];
    let console = m.mem().read_u32(viewport + VIEWPORT_CONSOLE)?;
    if console != 0 {
        let now = float(m, console, "MouseScale")?;
        if let Some(own) = menus(m).mouse_way.before_draw(now) {
            set(m, console, "MouseScale", own)?;
        }
    }
    let (shell, debriefing) = (menus(m).kind == Root::Shell, menus(m).debriefing);
    if let Some(size) = picture(m, viewport)?.filter(|_| shell || debriefing) {
        let now = Place::new(size, menus(m).fills);
        let corner = now.corner;
        let sides = sides(size, corner);
        if !sides.is_empty() {
            let ren_dev = m.mem().read_u32(viewport + VIEWPORT_REN_DEV)?;
            let device = if ren_dev == 0 { 0 } else { m.mem().read_u32(ren_dev + REN_DEV_DEVICE)? };
            if device != 0 {
                crate::center_optics::clear_black(m, device, &sides)?;
            }
            if shell {
                let canvas = m.mem().read_u32(viewport + VIEWPORT_CANVAS)?;
                menus(m).origin = Some((canvas, f32_at(m, canvas + CANVAS_ORG_X)?, f32_at(m, canvas + CANVAS_ORG_Y)?));
                put_f32(m, canvas + CANVAS_ORG_X, corner[0])?;
                put_f32(m, canvas + CANVAS_ORG_Y, corner[1])?;
            }
        }
        if now.fill != [1.0; 2] {
            narrow(m, viewport, now)?;
        }
    }
    m.cpu_mut().gpr = saved;
    Ok(HostRet::Ret)
}

fn after_windows(m: &mut Machine) -> Result<HostRet, ExecError> {
    widen(m)?;
    if let Some((canvas, x, y)) = menus(m).origin.take() {
        put_f32(m, canvas + CANVAS_ORG_X, x)?;
        put_f32(m, canvas + CANVAS_ORG_Y, y)?;
    }
    // The console adds this times the mouse's way to a pointer in the windows' units: the pointer keeps its
    // way in pixels.
    let (scale, viewport) = (menus(m).scale, m.cpu().gpr[3]);
    let console = m.mem().read_u32(viewport + VIEWPORT_CONSOLE)?;
    if scale != 1.0 && console != 0 {
        let own = float(m, console, "MouseScale")?;
        let ours = menus(m).mouse_way.after_draw(own, scale);
        set(m, console, "MouseScale", ours)?;
    }
    if menus(m).kind == Root::Shell && console != 0 {
        // A page put the pointer somewhere (planning holds it inside the laptop's frame): there it is.
        // Else the console goes on from its real place, so that a click on the black sides hits nothing.
        for (i, name) in ["MouseX", "MouseY"].into_iter().enumerate() {
            let v = float(m, console, name)?;
            let p = &mut menus(m).pointer;
            if v != p.shown[i] {
                (p.at[i], p.shown[i]) = (v, v);
            }
            let at = p.at[i];
            set(m, console, name, at)?;
        }
    }
    Ok(HostRet::Ret)
}

/// The plan's click natives get pixels from the main menus' corner: `x` and `y` are where they keep them.
fn plan_point(m: &mut Machine, x: u32, y: u32) -> Result<HostRet, ExecError> {
    if menus(m).kind == Root::Shell {
        let (corner, fill) = (menus(m).corner, menus(m).fill);
        for (i, at) in [x, y].into_iter().enumerate() {
            let v = f32_at(m, at)?;
            put_f32(m, at, (v + corner[i]) * fill[i])?;
        }
    }
    Ok(HostRet::Ret)
}

fn click_args(m: &mut Machine) -> Result<HostRet, ExecError> {
    let ebp = m.cpu().gpr[5];
    plan_point(m, ebp - 0x24, ebp + 8)
}

fn point_args(m: &mut Machine) -> Result<HostRet, ExecError> {
    let ebp = m.cpu().gpr[5];
    plan_point(m, ebp - 0x18, ebp + 8)
}

/// The loading screen is laid out for the whole picture: it is drawn in the 640x480 middle. The canvas is
/// stretched for its text; its two background tiles and its video go past the canvas and are moved by
/// [`loading_tile`] and [`display_video`].
fn paint_progress(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, esp) = (m.cpu().gpr[1], m.cpu().gpr[4]);
    let url = m.mem().read_u32(esp + 4)?;
    let original = menus(m).paint_progress.original;
    // UGameEngine::Client, and the first of UClient::Viewports.
    let client = m.mem().read_u32(this + 0x44)?;
    let viewport = if client != 0 && m.mem().read_u32(client + 0x34)? as i32 > 0 {
        let first = m.mem().read_u32(client + 0x30)?;
        m.mem().read_u32(first)?
    } else {
        0
    };
    let size = if viewport == 0 { None } else { picture(m, viewport)? };
    let fills = menus(m).fills;
    menus(m).loading = size.map(|s| Place::new(s, fills)).filter(|l| !l.is_stock());
    let r = m.call_this(original, this, &[url]);
    menus(m).loading = None;
    r?;
    Ok(HostRet::RetN(4))
}

fn loading_call(m: &Machine) -> Result<Option<Place>, ExecError> {
    let Some(now) = st(m).menus.as_ref().and_then(|s| s.loading) else { return Ok(None) };
    let from = m.mem().read_u32(m.cpu().gpr[4])?.wrapping_sub(st(m).engine);
    Ok(LOADING_SCREEN.contains(&from).then_some(now))
}

/// A tile of the loading screen, on its way into `FCanvasUtil::DrawTile`: its corners go to the middle.
pub(super) fn loading_tile(m: &mut Machine) -> Result<(), ExecError> {
    let Some(now) = loading_call(m)? else { return Ok(()) };
    let unit = now.unit();
    let esp = m.cpu().gpr[4];
    for i in 0..4u32 {
        let axis = (i % 2) as usize;
        let k = [rules::BASE_W, rules::BASE_H][axis] * unit[axis] / now.size[axis];
        let v = f32_at(m, esp + 4 + 4 * i)?;
        put_f32(m, esp + 4 + 4 * i, now.corner[axis] * now.fill[axis] + v * k)?;
    }
    Ok(())
}

/// The loading screen's text, on its way into the text worker: the scale, and the pen in pixels. The game centres the
/// text at its native width and puts it at a part of the picture's height. A measurement (at 0, 0) is let be.
pub(super) fn loading_text(m: &Machine, x: u32, y: u32) -> Result<Option<([f32; 2], u32, u32)>, ExecError> {
    let Some(now) = loading_call(m)? else { return Ok(None) };
    if x == 0 && y == 0 {
        return Ok(None);
    }
    let Place { size, scale, corner, fill } = now;
    let left = (corner[0] + (x as i32 as f32 - (size[0] - rules::BASE_W) * 0.5) * scale) * fill[0];
    let top = (corner[1] + y as i32 as f32 * rules::BASE_H / size[1] * scale) * fill[1];
    Ok(Some((now.unit(), left as i32 as u32, top as i32 as u32)))
}

/// `DisplayVideo`: the game writes a frame of the video into the back buffer at its own size, and the
/// renderer puts it where the menu, the loading screen or the whole picture has it.
fn display_video(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, esp) = (m.cpu().gpr[1], m.cpu().gpr[4]);
    let args = [m.mem().read_u32(esp + 4)?, m.mem().read_u32(esp + 8)?, m.mem().read_u32(esp + 12)?];
    let original = menus(m).display_video.expect("installed").original;
    let place = video_place(m, args[0], args[2] != 0)?;
    d3d8::set_video_place(m, place);
    let r = m.call_this(original, this, &args);
    d3d8::set_video_place(m, None);
    r?;
    Ok(HostRet::RetN(12))
}

fn video_place(m: &mut Machine, canvas: u32, in_window: bool) -> Result<Option<d3d8::VideoPlace>, ExecError> {
    let viewport = m.mem().read_u32(canvas + CANVAS_VIEWPORT)?;
    let bink = m.mem().read_u32(canvas + CANVAS_BINK)?;
    if viewport == 0 || bink == 0 || m.mem().read_u32(canvas + CANVAS_PLAYING)? == 0 {
        return Ok(None);
    }
    let Some(size) = whole_picture(m, viewport)? else { return Ok(None) };
    let loading = menus(m).loading.is_some();
    // One that has the picture to itself (the logos, a mission's film) keeps its shape.
    let now = Place::new(size, menus(m).fills && (in_window || loading));
    if now.is_stock() {
        return Ok(None);
    }
    let (unit, corner) = (now.unit(), [0, 1].map(|i| now.corner[i] * now.fill[i]));
    let video = [m.mem().read_u32(bink)?, m.mem().read_u32(bink + 4)?];
    let at = [m.mem().read_u32(canvas + CANVAS_VIDEO_X)? as i32, m.mem().read_u32(canvas + CANVAS_VIDEO_Y)? as i32];
    let mode = m.mem().read_u32(bink + BINK_OPEN_FLAGS)? & BINK_SCALE;
    let twice = [mode >= BINK_2X_WIDTH, mode >= BINK_2X_HEIGHT && mode != BINK_2X_WIDTH];
    let mut to = [0i32; 4];
    for i in 0..2 {
        let base = [rules::BASE_W, rules::BASE_H][i];
        let long = video[i] as f32 / if twice[i] { 2.0 } else { 1.0 } * unit[i];
        let start = if loading {
            // Its middle is a part of the picture.
            corner[i] + (at[i] as f32 + video[i] as f32 * 0.5) * base / size[i] * unit[i] - long * 0.5
        } else if in_window {
            corner[i] + at[i] as f32 * unit[i]
        } else {
            (size[i] - long) * 0.5
        };
        (to[i], to[i + 2]) = (start as i32, long as i32);
    }
    let whole = !in_window && !loading;
    Ok(Some(d3d8::VideoPlace { from: [at[0], at[1], video[0] as i32, video[1] as i32], to, alone: whole }))
}

/// What the running script function is, as far as the scale goes.
fn function(m: &mut Machine, frame: u32) -> Result<Function, ExecError> {
    let node = m.mem().read_u32(frame + FRAME_NODE)?;
    if let Some(f) = menus(m).functions.get(&node) {
        return Ok(*f);
    }
    let f = match name_of(m, node)?.as_deref() {
        Some(IN_PIXELS) => Function::InPixels,
        Some(MEASURES) => Function::Measures,
        _ => Function::Other,
    };
    menus(m).functions.insert(node, f);
    Ok(f)
}

/// The scale for what the script at `frame` draws: that of the open menu when the object is one of
/// its windows, or the root itself (`true`).
fn window(m: &mut Machine, frame: u32) -> Result<Option<(f32, bool)>, ExecError> {
    let Some(scale) = open(m) else { return Ok(None) };
    let obj = m.mem().read_u32(frame + FRAME_OBJECT)?;
    let root = menus(m).root;
    if obj == 0 || root == 0 {
        return Ok(None);
    }
    if obj == root {
        return Ok(Some((scale, true)));
    }
    let class = m.mem().read_u32(obj + OBJ_CLASS)?;
    // `Root` means the root window only in a window: the console has one too.
    Ok((class_kind(m, class)?.window && word(m, obj, "Root")? == root).then_some((scale, false)))
}

/// Runs a canvas native with the canvas stretched by `scale`: the origin and the clip, which are in
/// pixels, come down by it.
fn stretched(
    m: &mut Machine,
    original: u32,
    (canvas, frame, result): (u32, u32, u32),
    scale: f32,
    pen: Pen,
) -> Result<HostRet, ExecError> {
    const FIELDS: [u32; 6] = [CANVAS_STRETCH_X, CANVAS_STRETCH_Y, CANVAS_ORG_X, CANVAS_ORG_Y, CANVAS_CLIP_X, CANVAS_CLIP_Y];
    let mut was = [0f32; 6];
    for (v, f) in was.iter_mut().zip(FIELDS) {
        *v = f32_at(m, canvas + f)?;
    }
    let clip_x = if pen == Pen::Pixels { was[4] } else { was[4] / scale };
    let pixels = pen == Pen::Pixels;
    let now = [scale, scale, was[2] / scale, was[3] / scale, clip_x, was[5] / scale];
    for (v, f) in now.into_iter().zip(FIELDS) {
        put_f32(m, canvas + f, v)?;
    }
    let move_pen = |m: &mut Machine, by: f32| -> Result<(), ExecError> {
        for f in [CANVAS_CUR_X, CANVAS_CUR_Y] {
            let v = f32_at(m, canvas + f)?;
            put_f32(m, canvas + f, v * by)?;
        }
        Ok(())
    };
    if pixels {
        move_pen(m, 1.0 / scale)?;
    }
    let r = exec_original(m, original, canvas, frame, result);
    if pixels {
        move_pen(m, scale)?;
    }
    for (v, f) in was.into_iter().zip(FIELDS) {
        put_f32(m, canvas + f, v)?;
    }
    st_mut(m).stats.menu_draws += 1;
    r
}

/// The main menus' pointer. Their root multiplies its place by the scale and takes the arrow's tip off in
/// texels, and clips it to the 640x480, which would cut it wrongly at the sides: it is drawn at its own
/// place in the whole picture.
fn shell_pointer(m: &mut Machine, original: u32, (canvas, frame, result): (u32, u32, u32), scale: f32) -> Result<HostRet, ExecError> {
    const FIELDS: [u32; 8] = [
        CANVAS_STRETCH_X, CANVAS_STRETCH_Y, CANVAS_ORG_X, CANVAS_ORG_Y, CANVAS_CLIP_X, CANVAS_CLIP_Y, CANVAS_CUR_X, CANVAS_CUR_Y,
    ];
    let mut was = [0f32; 8];
    for (v, f) in was.iter_mut().zip(FIELDS) {
        *v = f32_at(m, canvas + f)?;
    }
    let viewport = m.mem().read_u32(canvas + CANVAS_VIEWPORT)?;
    let size = picture(m, viewport)?.unwrap_or([rules::BASE_W, rules::BASE_H]);
    let (corner, Pointer { at, shown }) = (menus(m).corner, menus(m).pointer);
    let pen = |i: usize| corner[i] / scale + at[i] - (shown[i] * scale - was[6 + i]);
    let now = [scale, scale, 0.0, 0.0, size[0] / scale, size[1] / scale, pen(0), pen(1)];
    for (v, f) in now.into_iter().zip(FIELDS) {
        put_f32(m, canvas + f, v)?;
    }
    let r = exec_original(m, original, canvas, frame, result);
    for (v, f) in was.into_iter().zip(FIELDS) {
        put_f32(m, canvas + f, v)?;
    }
    st_mut(m).stats.menu_draws += 1;
    r
}

/// `execDrawTile` of a scaled window, or `None` for the others. `pass_as_called` after `None`: the look
/// changes registers.
pub(super) fn draw_tile(m: &mut Machine) -> Result<Option<HostRet>, ExecError> {
    let args = exec_args(m)?;
    let Some((scale, root)) = window(m, args.1)? else { return Ok(None) };
    if !root && function(m, args.1)? == Function::InPixels {
        return Ok(None);
    }
    let original = st(m).exec_draw_tile.original;
    stretched(m, original, args, scale, Pen::Units).map(Some)
}

/// `execDrawText`, as [`draw_tile`].
pub(super) fn draw_text(m: &mut Machine) -> Result<Option<HostRet>, ExecError> {
    let args = exec_args(m)?;
    let Some((scale, _)) = window(m, args.1)? else { return Ok(None) };
    let original = st(m).exec_draw_text.original;
    stretched(m, original, args, scale, Pen::Units).map(Some)
}

fn text_clipped(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (saved, args) = (m.cpu().gpr, exec_args(m)?);
    let original = menus(m).text_clipped.original;
    match window(m, args.1)? {
        Some((scale, _)) => stretched(m, original, args, scale, Pen::Pixels),
        None => Ok(pass_as_called(m, original, saved)),
    }
}

/// Only the root's: it draws the pointer. A window's clipped tiles are the engine's own, scaled.
fn tile_clipped(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (saved, args) = (m.cpu().gpr, exec_args(m)?);
    let original = menus(m).tile_clipped.original;
    match window(m, args.1)? {
        Some((scale, true)) => {
            if menus(m).kind == Root::Shell {
                shell_pointer(m, original, args, scale)
            } else {
                stretched(m, original, args, scale, Pen::Units)
            }
        }
        _ => Ok(pass_as_called(m, original, saved)),
    }
}

/// `execClipTextNative` scales the place of its text and the clip, and leaves the letters: the text worker
/// asks [`clip_text_scale`].
fn clip_text(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (saved, (canvas, frame, result)) = (m.cpu().gpr, exec_args(m)?);
    let original = menus(m).clip_text.original;
    let Some((scale, _)) = window(m, frame)? else { return Ok(pass_as_called(m, original, saved)) };
    menus(m).clip_scale = Some(scale);
    let r = exec_original(m, original, canvas, frame, result);
    menus(m).clip_scale = None;
    st_mut(m).stats.menu_draws += 1;
    r
}

/// The scale for the text worker, called with the return address on top of the stack.
pub(super) fn clip_text_scale(m: &Machine) -> Result<Option<f32>, ExecError> {
    let Some(scale) = st(m).menus.as_ref().and_then(|s| s.clip_scale) else { return Ok(None) };
    let from = m.mem().read_u32(m.cpu().gpr[4])?.wrapping_sub(st(m).engine);
    Ok((from == CLIP_TEXT_DRAW).then_some(scale))
}

/// The script's `TextSize` divides the native's result by the scale, for letters that stay small. Ours
/// grow, so the result is multiplied first. Windows that call the native themselves want it as it is.
fn text_size(m: &mut Machine) -> Result<HostRet, ExecError> {
    let ebp = m.cpu().gpr[5];
    let saved = m.cpu().gpr;
    let frame = m.mem().read_u32(ebp + 8)?;
    if let Some((scale, _)) = window(m, frame)?
        && function(m, frame)? == Function::Measures
    {
        for out in [ebp - 0x2c, ebp - 0x34] {
            let at = m.mem().read_u32(out)?;
            let v = f32_at(m, at)?;
            put_f32(m, at, v * scale)?;
        }
    }
    m.cpu_mut().gpr = saved;
    Ok(HostRet::Ret)
}

/// Adds the menus to the installed HUD hooks. False, with nothing changed, without them, without the name
/// lookup, or when a site is not build 412's. With `fills` the main menus and the debriefing go to the picture's edges.
pub fn install(m: &mut Machine, fills: bool) -> Result<bool, ExecError> {
    use Mnemonic::{Call, Mov, Push, Test};
    let Some(s) = m.ext::<State>() else { return Ok(false) };
    let (e, g) = (s.engine, s.r6game);
    let entry = [Push, Mov, Push, Push];
    let known = [TEXT_CLIPPED, TILE_CLIPPED, CLIP_TEXT, ENGINE_DRAW.start, INPUT_EVENT].iter().all(|at| starts_with(m, e + at, &entry))
        && starts_with(m, e + TEXT_SIZE_END, &[Mov, Call])
        && starts_with(m, e + CLIP_TEXT_DRAW - 5, &[Call])
        && starts_with(m, e + PAINT_PROGRESS, &entry)
        && starts_with(m, e + BEFORE_WINDOWS, &[Mov, Test])
        && starts_with(m, e + AFTER_WINDOWS, &[Mov, Mov])
        && starts_with(m, g + CLICK_ARGS, &[Mov, Mov, Mov])
        && starts_with(m, g + POINT_ARGS, &[Mov, Mov, Push])
        && PIVOT_X.iter().all(|at| m.mem().read_u32(g + at).is_ok_and(|v| v == g + CONST_320))
        && PIVOT_Y.iter().all(|at| m.mem().read_u32(g + at).is_ok_and(|v| v == g + CONST_240));
    if s.cfg.name_entry == 0 || s.menus.is_some() || !known {
        return Ok(false);
    }
    // The plan's zoom starts with the numbers it had.
    let mut centre = [0u8; 8];
    centre[..4].copy_from_slice(&320f32.to_le_bytes());
    centre[4..].copy_from_slice(&240f32.to_le_bytes());
    let pivot = win_api::alloc_guest(m, &centre)?;
    let state = Menus {
        text_clipped: detour::entry(m, e + TEXT_CLIPPED, "MenusTextClipped", text_clipped)?,
        tile_clipped: detour::entry(m, e + TILE_CLIPPED, "MenusTileClipped", tile_clipped)?,
        clip_text: detour::entry(m, e + CLIP_TEXT, "MenusClipText", clip_text)?,
        engine_draw: detour::entry(m, e + ENGINE_DRAW.start, "MenusEngineDraw", engine_draw)?,
        input_event: detour::entry(m, e + INPUT_EVENT, "MenusInputEvent", input_event)?,
        reflect: None,
        root: 0,
        kind: Root::Other,
        scale: 1.0,
        props: HashMap::new(),
        functions: HashMap::new(),
        clip_scale: None,
        corner: [0.0; 2],
        fills,
        fill: [1.0; 2],
        narrowed: None,
        debriefing: false,
        origin: None,
        view_rect: [0; 4],
        popups: [false; 2],
        mouse_way: rules::MouseWay::default(),
        pointer: Pointer::default(),
        paint_progress: detour::entry(m, e + PAINT_PROGRESS, "MenusPaintProgress", paint_progress)?,
        loading: None,
        pivot,
        display_video: None,
    };
    detour::mid(m, e + TEXT_SIZE_END, "MenusTextSize", text_size)?;
    detour::mid(m, e + BEFORE_WINDOWS, "MenusBeforeWindows", before_windows)?;
    detour::mid(m, e + AFTER_WINDOWS, "MenusAfterWindows", after_windows)?;
    detour::mid(m, g + CLICK_ARGS, "MenusClickArgs", click_args)?;
    detour::mid(m, g + POINT_ARGS, "MenusPointArgs", point_args)?;
    for (at, to) in PIVOT_X.map(|at| (at, pivot)).into_iter().chain(PIVOT_Y.map(|at| (at, pivot + 4))) {
        m.mem_mut().write_u32(g + at, to)?;
    }
    m.forget_translations();
    st_mut(m).menus = Some(state);
    Ok(true)
}

/// The menus are scaled.
pub fn installed(m: &Machine) -> bool {
    m.ext::<State>().is_some_and(|s| s.menus.is_some())
}

/// Adds the videos, once D3DDrv.dll (at `d3ddrv`) is there. False without the menus or on another build.
pub fn install_videos(m: &mut Machine, d3ddrv: u32) -> Result<bool, ExecError> {
    let Some(none) = m.ext::<State>().and_then(|s| s.menus.as_ref()).map(|s| s.display_video.is_none()) else { return Ok(false) };
    if !none || !identity::image_is_412(m, d3ddrv, "D3DDrv.dll") || !starts_with(m, d3ddrv + DISPLAY_VIDEO, &[Mnemonic::Mov, Mnemonic::Push]) {
        return Ok(false);
    }
    let d = detour::entry(m, d3ddrv + DISPLAY_VIDEO, "MenusDisplayVideo", display_video)?;
    menus(m).display_video = Some(d);
    Ok(true)
}

/// The scale of the menu that is open now, for the telemetry (1 without one).
pub fn scale(m: &Machine) -> f32 {
    m.ext::<State>().and_then(|_| open(m)).unwrap_or(1.0)
}

/// How much wider and higher the open menu is than its scale says, for the telemetry.
pub fn fill(m: &Machine) -> [f32; 2] {
    m.ext::<State>().and_then(|s| s.menus.as_ref()).map_or([1.0; 2], |s| s.fill)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_root_does_not_get_the_pointer_of_the_one_before() {
        let hook = Detour { entry: 0, original: 0 };
        let mut s = Menus {
            text_clipped: hook,
            tile_clipped: hook,
            clip_text: hook,
            engine_draw: hook,
            input_event: hook,
            reflect: None,
            root: 1,
            kind: Root::Shell,
            scale: 2.0,
            props: HashMap::new(),
            functions: HashMap::new(),
            clip_scale: None,
            corner: [160.0, 0.0],
            fills: false,
            fill: [1.0; 2],
            narrowed: None,
            debriefing: true,
            origin: None,
            view_rect: [0; 4],
            popups: [false; 2],
            mouse_way: rules::MouseWay::default(),
            // On the black side, left of the menu.
            pointer: Pointer { at: [-50.0, 100.0], shown: [0.0, 100.0] },
            paint_progress: hook,
            loading: None,
            pivot: 0,
            display_video: None,
        };
        s.begin(2, Root::Shell);
        assert_eq!((s.root, s.scale, s.corner, s.debriefing), (2, 1.0, [0.0; 2], false));
        assert_eq!((s.pointer.at, s.pointer.shown), ([0.0; 2], [0.0; 2]));
    }
}
