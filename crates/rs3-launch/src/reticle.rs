//! The widescreen reticle (`widescreen_reticle` in `settings.toml`): the hip reticle scaled with
//! the HUD, as the Community Edition's EnhancedRS3 1.5 `WidescreenReticle` draws it. See
//! The stock reticles (`R6WithWeaponReticule` and its helmet-camera dot subclass, and
//! `R6CrossReticule`) call `Canvas.UseVirtualSize(false)` and draw in viewport pixels, so at
//! 1080p the ticks are 8 px long and 1 px wide. Two hooks, both on build 412's bytes only:
//!
//! - Engine.dll `UCanvas::execUseVirtualSize` calls `UCanvas::UseVirtualSize` at +0x8a7c2 with
//!   the script frame in ESI (`FFrame::Object` at +8: the reticle). After the engine resets the
//!   canvas stretch to 1 for `bUse` false, a reticle's draw gets `StretchX/Y` (+0x94/+0x98) set
//!   to the HUD scale. `UCanvas::DrawTile` multiplies every position and size by them.
//! - R6Weapons.dll calls `AR6Reticule::UpdateReticule(controller, accuracy)` once, at +0x4269.
//!   The native copies the controller's reticle position (`m_fCurrRetPosX/Y`, +0x874/+0x878,
//!   viewport pixels) into the reticle's `m_fReticuleOffsetX/Y` (+0x3a8/+0x3ac). After it, the
//!   offsets are rewritten in HUD units ([`offsets`]) so the scaled reticle lands on the same
//!   pixel. The controller keeps pixels: the firing direction and auto-aim read it.

use std::collections::HashMap;

use x86_jit::{ExecError, HostRet, Machine};

use crate::hle::identity::{self, Span, shape};

/// The reticle scripts lay out against 640x480 (`C.SizeX / 640`, `C.SizeY / 480`).
const DESIGN_W: f32 = 640.0;
const DESIGN_H: f32 = 480.0;

/// Engine.dll `UCanvas::execUseVirtualSize`: it loads and pushes the three arguments and puts
/// the canvas in ECX, then at `VSIZE_CALL` the `call` to `UseVirtualSize` (build 412).
const EXEC_USE_VIRTUAL_SIZE: u32 = 0x8a700;
const VSIZE_CALL: u32 = 0x8a7c2;
const USE_VIRTUAL_SIZE: u32 = 0x89fd0;

/// R6Weapons.dll `AR6Weapons::TickAuthoritative`: it loads `m_ReticuleInstance`, skips the rest
/// when there is none, pushes the accuracy and the controller, then at `UPDATE_CALL` the `call`
/// to `UpdateReticule` (build 412).
const TICK_AUTHORITATIVE: u32 = 0x4030;
const UPDATE_CALL: u32 = 0x4269;
const UPDATE_RETICULE: u32 = 0x3d70;
const RETICULE_INSTANCE: i32 = 0x598;
const RETICULE_ACCURACY: i32 = 0x578;

/// `FFrame::Object`.
const FRAME_OBJECT: u32 = 0x8;
/// `UObject::Name` and `UObject::Class`; `UField::SuperField` (Core's `UStruct::IsChildOf`
/// walks it).
const OBJ_NAME: u32 = 0x20;
const OBJ_CLASS: u32 = 0x24;
const SUPER_FIELD: u32 = 0x2c;
/// `UCanvas::Viewport`, `StretchX`, `StretchY`; `UViewport::SizeX/SizeY` (ints).
const CANVAS_VIEWPORT: u32 = 0x7c;
/// `UCanvas::ClipX`, `ClipY`.
const CANVAS_CLIP_X: u32 = 0x40;
const CANVAS_CLIP_Y: u32 = 0x44;
const CANVAS_STRETCH_X: u32 = 0x94;
const CANVAS_STRETCH_Y: u32 = 0x98;
const VIEWPORT_SIZE_X: u32 = 0xa4;
const VIEWPORT_SIZE_Y: u32 = 0xa8;
/// `AR6PlayerController::m_fCurrRetPosX/Y`; `AR6Reticule::m_fReticuleOffsetX/Y`.
const CURR_RET_POS: u32 = 0x874;
const RETICULE_OFFSET: u32 = 0x3a8;

/// A reticle class the scaling applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `R6WithWeaponReticule` (and subclasses): the hip reticle, centre dot and four ticks.
    Weapon,
    /// `R6CrossReticule` (and subclasses): four ticks, no dot.
    Cross,
    /// The pack's `LegacyHolo` sight (the Eotech 2018). Not an `AR6Reticule`: its script sizes
    /// the reticle tile from `C.ClipX / C.ClipY`, see [`holo_virtual_x`].
    Holo,
}

/// The HUD scale at a viewport `view_h` pixels high: EnhancedRS3's with its `fHUDScale = 1`.
pub fn hud_scale(view_h: f32) -> f32 {
    view_h / DESIGN_H
}

/// The kind of reticle a class of this exact name is (subclasses: walk the class chain).
pub fn kind_of(class_name: &str) -> Option<Kind> {
    match class_name {
        "R6WithWeaponReticule" => Some(Kind::Weapon),
        "R6CrossReticule" => Some(Kind::Cross),
        "LegacyHolo" => Some(Kind::Holo),
        _ => None,
    }
}

/// The reticle's offsets in HUD units for a reticle position `pos` in viewport pixels (an axis
/// still 0, before the controller's first reticle tick, is the viewport centre) on a `view`
/// viewport. Times the scale, they land on `pos`. The weapon reticle's script adds
/// `C.SizeX / 640` (`SizeY / 480`) as a centre nudge: that comes off, and half a unit more
/// centres its one-unit dot.
pub fn offsets(kind: Kind, pos: (f32, f32), view: (f32, f32)) -> (f32, f32) {
    let s = hud_scale(view.1);
    let x = if pos.0 != 0.0 { pos.0 } else { view.0 * 0.5 };
    let y = if pos.1 != 0.0 { pos.1 } else { view.1 * 0.5 };
    match kind {
        Kind::Weapon => (x / s - (view.0 / DESIGN_W + 0.5), y / s - (view.1 / DESIGN_H + 0.5)),
        Kind::Cross | Kind::Holo => (x / s, y / s),
    }
}

/// The width of the virtual space (`UseVirtualSize(true, x, y)`) that makes the pack's Eotech
/// 2018 reticle round, for a viewport `view`, the canvas clip `clip` the script read, and the
/// virtual height `vy`.
///
/// `LegacyHolo.xPostRender` reads `C.ClipX / C.ClipY` *before* it calls `UseVirtualSize(true,
/// 640, 480)` and draws the tile `W = 66 / (ClipX / (ClipY * 4/3))` units wide and 66 high. It
/// takes the clip to be the screen's, so W is 66 * 3/4 units on a 16:9 screen and the stretch
/// (screen width / 640 against height / 480) makes the tile a square. But the canvas still holds
/// the 800x600 virtual space the HUD left (the nested `UseVirtualSize(true)` calls keep it
/// through the restore), so the clip reads 4:3, W is 66 and the tile is 4/3 as wide as it is
/// high: the ring is an oval. The original game with EnhancedRS3 reads a 16:9 clip there,
/// because EnhancedRS3 widens every stock virtual space to the screen's aspect.
///
/// The tile has to be as wide as it is tall: W * stretch_x = 66 * stretch_y, so
/// `stretch_x = stretch_y * ClipX / (ClipY * 4/3)` and the width is `view.0 / stretch_x`. A clip
/// of the screen's aspect gives 640 back, so the script sees no change when it read a right one.
pub fn holo_virtual_x(view: (f32, f32), clip: (f32, f32), vy: f32) -> Option<f32> {
    if view.0 <= 0.0 || view.1 <= 0.0 || clip.0 <= 0.0 || clip.1 <= 0.0 || vy <= 0.0 {
        return None;
    }
    let stretch_y = view.1 / vy;
    let stretch_x = stretch_y * clip.0 / (clip.1 * 1.333_333_4);
    Some(view.0 / stretch_x)
}

/// What the hooks did, for `live.json` and the F10 panel.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stats {
    /// The scale of the last scaled draw (0 before one).
    pub scale: f32,
    /// Reticle draws given the HUD scale.
    pub draws: u64,
    /// Reticle updates whose offsets were rewritten in HUD units.
    pub updates: u64,
    /// Eotech 2018 tiles whose virtual space was widened to make the ring round.
    pub holo_draws: u64,
    /// Reticle tiles drawn while zoomed (`hide_crosshair_zoomed` looks at these).
    pub zoomed_tiles: u64,
    /// Of those, the tiles collapsed by `hide_crosshair_zoomed`.
    pub collapsed: u64,
}

/// Engine.dll `FCanvasUtil::DrawTileRotated` (thiscall; X1, Y1, X2, Y2 first): every
/// `Canvas.DrawRect`/`DrawTile` of a script reaches it, the reticle's included.
const DRAW_TILE_ROTATED: u32 = 0x11_6010;

/// Whether `hide_crosshair_zoomed`'s `mode` drops a tile `rect` (X1, Y1, X2, Y2) of a reticle
/// of `kind` while `zoomed` (EnhancedRS3's rule): 2 drops every tile of the hip reticles; 1 drops
/// the weapon reticle's square tile, its centre dot (the four ticks are long in one axis).
pub fn collapse(kind: Kind, zoomed: bool, mode: u8, rect: [f32; 4]) -> bool {
    if !zoomed || kind == Kind::Holo {
        return false;
    }
    match mode {
        2 => true,
        1 => kind == Kind::Weapon && rect[2] - rect[0] == rect[3] - rect[1],
        _ => false,
    }
}

/// Whether the reticle hook needs its own `DrawTileRotated` detour: only to hide a crosshair,
/// and only when the widescreen HUD's detour (which calls [`filter_tile`]) is not installed.
pub fn own_rotated_detour(hudwide_installed: bool, hide: u8) -> bool {
    !hudwide_installed && hide != 0
}

/// What the reticle hooks do (`install_with`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Opts {
    /// Scale the hip reticle with the HUD (`widescreen_reticle` with the widescreen HUD).
    pub scale: bool,
    /// `hide_crosshair_zoomed`: 0, 1 or 2.
    pub hide: u8,
    /// Install a `DrawTileRotated` detour of its own (see [`own_rotated_detour`]).
    pub own_rotated: bool,
}

struct Hook {
    use_virtual_size: u32,
    update_reticule: u32,
    get_entry: u32,
    /// Verdicts per `UClass` address.
    kinds: HashMap<u32, Option<Kind>>,
    /// The viewport size at the last reticle draw.
    view: Option<(f32, f32)>,
    stats: Stats,
    opts: Opts,
    /// The hip reticle drawing now (set by its `UseVirtualSize(false)`, cleared by another
    /// object's), as EnhancedRS3's `aiming`.
    aiming: Option<Kind>,
    /// The local controller's `m_bHelmetCameraOn` at the last reticle update.
    zoomed: bool,
    /// `m_bHelmetCameraOn` (offset, bit) per controller class.
    helmet: HashMap<u32, Option<(u32, u32)>>,
    reflect: Option<crate::devenv::guest_reflect::Reflect>,
    /// The own `DrawTileRotated` detour's original, when installed.
    rotated: Option<u32>,
}

/// Whether Engine.dll at `engine` and R6Weapons.dll at `r6weapons` are build 412's (their
/// headers) with the two call sites as described at [`VSIZE_CALL`] and [`UPDATE_CALL`].
fn sites_are_412(m: &Machine, engine: u32, r6weapons: u32) -> bool {
    use iced_x86::Register::{EAX, EBP, ECX, EDI, EDX, ESI};
    use iced_x86::{Code, Mnemonic};
    if !identity::image_is_412(m, engine, "Engine.dll") || !identity::image_is_412(m, r6weapons, "R6Weapons.dll") {
        return false;
    }
    let vsize = Span::decode(m, engine + EXEC_USE_VIRTUAL_SIZE, engine + VSIZE_CALL + 5).is_some_and(|s| {
        s.before(engine + VSIZE_CALL, 7).zip(s.at(engine + VSIZE_CALL, 1)).is_some_and(|(b, c)| {
            shape::load(&b[0], EAX, EBP, 8)
                && shape::load(&b[1], ECX, EBP, -0x14)
                && shape::load(&b[2], EDX, EBP, -0x18)
                && shape::push_reg(&b[3], EAX)
                && shape::push_reg(&b[4], ECX)
                && shape::push_reg(&b[5], EDX)
                && shape::mov_reg(&b[6], ECX, EDI)
                && shape::call(&c[0], engine + USE_VIRTUAL_SIZE)
        })
    });
    let update = Span::decode(m, r6weapons + TICK_AUTHORITATIVE, r6weapons + UPDATE_CALL + 5).is_some_and(|s| {
        s.before(r6weapons + UPDATE_CALL, 6).zip(s.at(r6weapons + UPDATE_CALL, 1)).is_some_and(|(b, c)| {
            shape::load(&b[0], ECX, ESI, RETICULE_INSTANCE)
                && b[1].code() == Code::Test_rm32_r32
                && b[1].op0_register() == ECX
                && b[1].op1_register() == ECX
                && b[2].mnemonic() == Mnemonic::Je
                && shape::load(&b[3], EDX, ESI, RETICULE_ACCURACY)
                && shape::push_reg(&b[4], EDX)
                && shape::push_reg(&b[5], EDI)
                && shape::call(&c[0], r6weapons + UPDATE_RETICULE)
        })
    });
    vsize && update
}

fn point_call(m: &mut Machine, site: u32, name: &str, host: x86_jit::HostFn) -> Result<(), ExecError> {
    let hook = m.register_host("rs3", name, host);
    let rel = hook.wrapping_sub(site.wrapping_add(5));
    m.mem_mut().write_bytes(site + 1, &rel.to_le_bytes())?;
    Ok(())
}

/// Points Engine.dll's `UseVirtualSize` call (module at `engine`) and R6Weapons.dll's
/// `UpdateReticule` call (at `r6weapons`) at the hooks. `get_entry` is Core's
/// `FName::GetEntry`. False, with nothing changed, unless both modules are build 412's with
/// the instructions build 412 has at both sites.
pub fn install(m: &mut Machine, engine: u32, r6weapons: u32, get_entry: u32) -> Result<bool, ExecError> {
    install_with(m, engine, r6weapons, get_entry, Opts { scale: true, hide: 0, own_rotated: false })
}

/// [`install`] with what to do: scale the reticle, hide it while zoomed, or both.
pub fn install_with(m: &mut Machine, engine: u32, r6weapons: u32, get_entry: u32, opts: Opts) -> Result<bool, ExecError> {
    if !sites_are_412(m, engine, r6weapons) {
        return Ok(false);
    }
    let rotated_ok = || {
        use iced_x86::Mnemonic::{Mov, Push};
        identity::instructions(m, engine + DRAW_TILE_ROTATED, 4).is_some_and(|i| {
            i.iter().map(|i| i.mnemonic()).collect::<Vec<_>>() == [Push, Mov, Push, Push]
        })
    };
    if opts.own_rotated && !rotated_ok() {
        return Ok(false);
    }
    m.set_ext(Hook {
        use_virtual_size: engine + USE_VIRTUAL_SIZE,
        update_reticule: r6weapons + UPDATE_RETICULE,
        get_entry,
        kinds: HashMap::new(),
        view: None,
        stats: Stats::default(),
        opts,
        aiming: None,
        zoomed: false,
        helmet: HashMap::new(),
        reflect: None,
        rotated: None,
    });
    point_call(m, engine + VSIZE_CALL, "UseVirtualSizeReticle", use_virtual_size)?;
    point_call(m, r6weapons + UPDATE_CALL, "UpdateReticuleWidescreen", update_reticule)?;
    if opts.own_rotated {
        let d = crate::hle::detour::entry(m, engine + DRAW_TILE_ROTATED, "ReticleDrawTileRotated", rotated_tile)?;
        m.ext_mut::<Hook>().expect("set above").rotated = Some(d.original);
    }
    // Either call site may already be translated.
    m.forget_translations();
    Ok(true)
}

/// The kind of reticle `obj` is, by its class chain's names (cached per class).
fn object_kind(m: &mut Machine, obj: u32) -> Result<Option<Kind>, ExecError> {
    if obj == 0 {
        return Ok(None);
    }
    let class = m.mem().read_u32(obj + OBJ_CLASS)?;
    let hook = m.ext::<Hook>().expect("installed with the hook");
    if let Some(&k) = hook.kinds.get(&class) {
        return Ok(k);
    }
    let get_entry = hook.get_entry;
    let mut kind = None;
    let mut c = class;
    // A class chain is short (Object, Actor, R6Reticule, ...): the bound only stops a bad read.
    for _ in 0..32 {
        if c == 0 {
            break;
        }
        let index = m.mem().read_u32(c + OBJ_NAME)?;
        let entry = m.call(get_entry, &[index])?;
        if entry != 0
            && let Ok(name) = win_api::read_wstr(m, entry + 0xc)
            && let Some(k) = kind_of(&name)
        {
            kind = Some(k);
            break;
        }
        c = m.mem().read_u32(c + SUPER_FIELD)?;
    }
    m.ext_mut::<Hook>().expect("installed with the hook").kinds.insert(class, kind);
    Ok(kind)
}

/// Stands in for `UCanvas::UseVirtualSize(bUse, X, Y)` (thiscall, `ret 0xc`) inside
/// `execUseVirtualSize`, whose script frame is in ESI.
fn use_virtual_size(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (canvas, frame, esp) = (m.cpu().gpr[1], m.cpu().gpr[6], m.cpu().gpr[4]);
    let b_use = m.mem().read_u32(esp + 4)?;
    let (x, y) = (m.mem().read_u32(esp + 8)?, m.mem().read_u32(esp + 12)?);
    let native = m.ext::<Hook>().expect("installed with the hook").use_virtual_size;
    let obj = m.mem().read_u32(frame + FRAME_OBJECT)?;
    let kind = object_kind(m, obj)?;
    let scale = {
        let hook = m.ext_mut::<Hook>().expect("installed with the hook");
        // EnhancedRS3's `aiming`: a hip reticle's own draw starts it, any other object ends it.
        match kind {
            Some(k @ (Kind::Weapon | Kind::Cross)) if b_use == 0 => hook.aiming = Some(k),
            Some(Kind::Weapon | Kind::Cross) => {}
            _ => hook.aiming = None,
        }
        hook.opts.scale
    };
    if !scale {
        m.call_this(native, canvas, &[b_use, x, y])?;
        return Ok(HostRet::RetN(12));
    }
    if b_use != 0 {
        let (fx, fy) = (f32::from_bits(x), f32::from_bits(y));
        let mut x = x;
        if fx > 0.0 && fy > 0.0 && kind == Some(Kind::Holo) {
            let viewport = m.mem().read_u32(canvas + CANVAS_VIEWPORT)?;
            if viewport != 0 {
                let f = |a: u32| m.mem().read_u32(a).map(f32::from_bits);
                let view = (
                    m.mem().read_u32(viewport + VIEWPORT_SIZE_X)? as i32 as f32,
                    m.mem().read_u32(viewport + VIEWPORT_SIZE_Y)? as i32 as f32,
                );
                let clip = (f(canvas + CANVAS_CLIP_X)?, f(canvas + CANVAS_CLIP_Y)?);
                if let Some(w) = holo_virtual_x(view, clip, fy) {
                    x = w.to_bits();
                    m.ext_mut::<Hook>().expect("installed with the hook").stats.holo_draws += 1;
                }
            }
        }
        m.call_this(native, canvas, &[b_use, x, y])?;
        return Ok(HostRet::RetN(12));
    }
    m.call_this(native, canvas, &[b_use, x, y])?;
    if !matches!(kind, Some(Kind::Weapon | Kind::Cross)) {
        return Ok(HostRet::RetN(12));
    }
    let viewport = m.mem().read_u32(canvas + CANVAS_VIEWPORT)?;
    if viewport == 0 {
        return Ok(HostRet::RetN(12));
    }
    let w = m.mem().read_u32(viewport + VIEWPORT_SIZE_X)? as i32;
    let h = m.mem().read_u32(viewport + VIEWPORT_SIZE_Y)? as i32;
    if w <= 0 || h <= 0 {
        return Ok(HostRet::RetN(12));
    }
    let s = hud_scale(h as f32);
    m.mem_mut().write_u32(canvas + CANVAS_STRETCH_X, s.to_bits())?;
    m.mem_mut().write_u32(canvas + CANVAS_STRETCH_Y, s.to_bits())?;
    let hook = m.ext_mut::<Hook>().expect("installed with the hook");
    hook.view = Some((w as f32, h as f32));
    hook.stats.scale = s;
    hook.stats.draws += 1;
    Ok(HostRet::RetN(12))
}

/// Stands in for `AR6Reticule::UpdateReticule(controller, accuracy)` (thiscall, `ret 8`).
fn update_reticule(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (reticle, esp) = (m.cpu().gpr[1], m.cpu().gpr[4]);
    let controller = m.mem().read_u32(esp + 4)?;
    let accuracy = m.mem().read_u32(esp + 8)?;
    let hook = m.ext::<Hook>().expect("installed with the hook");
    let (native, view, scale) = (hook.update_reticule, hook.view, hook.opts.scale);
    m.call_this(native, reticle, &[controller, accuracy])?;
    if controller == 0 {
        return Ok(HostRet::RetN(8));
    }
    // EnhancedRS3 reads the optic state here (`m_bHelmetCameraOn`), after the update; read in
    // every mode so the telemetry counts zoomed reticle tiles in mode 0 too.
    let zoomed = helmet_on(m, controller)?;
    m.ext_mut::<Hook>().expect("installed with the hook").zoomed = zoomed;
    if !scale {
        return Ok(HostRet::RetN(8));
    }
    let Some(view) = view else { return Ok(HostRet::RetN(8)) };
    let Some(kind) = object_kind(m, reticle)?.filter(|k| *k != Kind::Holo) else { return Ok(HostRet::RetN(8)) };
    let f = |m: &Machine, a: u32| m.mem().read_u32(a).map(f32::from_bits);
    let pos = (f(m, controller + CURR_RET_POS)?, f(m, controller + CURR_RET_POS + 4)?);
    let (x, y) = offsets(kind, pos, view);
    m.mem_mut().write_u32(reticle + RETICULE_OFFSET, x.to_bits())?;
    m.mem_mut().write_u32(reticle + RETICULE_OFFSET + 4, y.to_bits())?;
    m.ext_mut::<Hook>().expect("installed with the hook").stats.updates += 1;
    Ok(HostRet::RetN(8))
}

/// The controller's `m_bHelmetCameraOn` (resolved per class through the guest's reflection data;
/// false when it cannot be read).
fn helmet_on(m: &mut Machine, controller: u32) -> Result<bool, ExecError> {
    let class = m.mem().read_u32(controller + OBJ_CLASS)?;
    let cached = m.ext::<Hook>().and_then(|h| h.helmet.get(&class).copied());
    let at = match cached {
        Some(at) => at,
        None => {
            let mut reflect = m.ext_mut::<Hook>().and_then(|h| h.reflect.take());
            if reflect.is_none() {
                reflect = crate::devenv::guest_reflect::Reflect::new(m);
            }
            let at = reflect
                .as_ref()
                .and_then(|r| r.find_property(m, class, "m_bHelmetCameraOn"))
                .filter(|p| p.bitmask != 0)
                .map(|p| (p.offset, p.bitmask));
            let hook = m.ext_mut::<Hook>().expect("installed with the hook");
            hook.reflect = reflect;
            hook.helmet.insert(class, at);
            at
        }
    };
    Ok(match at {
        Some((off, bit)) => m.mem().read_u32(controller + off)? & bit != 0,
        None => false,
    })
}

/// `hide_crosshair_zoomed` on a `FCanvasUtil::DrawTileRotated` call whose stack is at `esp` (the
/// return address at `esp`, X1, Y1, X2, Y2 after it): while a hip reticle draws zoomed, a tile
/// the mode drops is collapsed to its first corner, which draws nothing. Called by the
/// widescreen HUD's detour of that function, or by this module's own.
pub fn filter_tile(m: &mut Machine, esp: u32) -> Result<(), ExecError> {
    let Some((kind, zoomed, mode)) = m.ext::<Hook>().and_then(|h| h.aiming.map(|k| (k, h.zoomed, h.opts.hide))) else {
        return Ok(());
    };
    if !zoomed {
        return Ok(());
    }
    let f = |m: &Machine, a: u32| m.mem().read_u32(a).map(f32::from_bits);
    let rect = [f(m, esp + 4)?, f(m, esp + 8)?, f(m, esp + 12)?, f(m, esp + 16)?];
    let drop = collapse(kind, zoomed, mode, rect);
    if drop {
        m.mem_mut().write_u32(esp + 12, rect[0].to_bits())?;
        m.mem_mut().write_u32(esp + 16, rect[1].to_bits())?;
    }
    let hook = m.ext_mut::<Hook>().expect("checked above");
    hook.stats.zoomed_tiles += 1;
    hook.stats.collapsed += u64::from(drop);
    Ok(())
}

/// The own `DrawTileRotated` detour (no widescreen HUD): the filter, then the function.
fn rotated_tile(m: &mut Machine) -> Result<HostRet, ExecError> {
    let esp = m.cpu().gpr[4];
    filter_tile(m, esp)?;
    let original = m.ext::<Hook>().and_then(|h| h.rotated).expect("installed with the detour");
    Ok(crate::hle::detour::pass(m, original))
}

/// What the hooks did, if installed.
pub fn stats(m: &Machine) -> Option<Stats> {
    m.ext::<Hook>().map(|h| h.stats)
}

/// One line for the F10 panel.
pub fn status_line(m: &Machine) -> String {
    match stats(m) {
        Some(s) if s.draws > 0 => format!(
            "reticle: x{:.2}, {} draws, {} offset updates",
            s.scale, s.draws, s.updates
        ),
        Some(_) => "reticle: widescreen, no reticle drawn yet".into(),
        None => "reticle: stock size".into(),
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn mode_one_drops_only_the_square_dot() {
        let dot = [959.0, 539.0, 961.25, 541.25];
        let tick = [959.0, 520.0, 961.25, 538.0];
        assert!(collapse(Kind::Weapon, true, 1, dot));
        assert!(!collapse(Kind::Weapon, true, 1, tick), "the ticks stay");
        assert!(!collapse(Kind::Cross, true, 1, dot), "the cross reticle has no dot to drop");
    }

    #[test]
    fn mode_two_drops_every_tile() {
        for k in [Kind::Weapon, Kind::Cross] {
            assert!(collapse(k, true, 2, [0.0, 0.0, 4.0, 1.0]));
            assert!(collapse(k, true, 2, [0.0, 0.0, 2.0, 2.0]));
        }
    }

    #[test]
    fn nothing_when_not_zoomed_or_mode_zero() {
        for mode in [0, 1, 2] {
            assert!(!collapse(Kind::Weapon, false, mode, [0.0, 0.0, 2.0, 2.0]));
        }
        assert!(!collapse(Kind::Weapon, true, 0, [0.0, 0.0, 2.0, 2.0]));
    }

    #[test]
    fn holo_is_never_collapsed() {
        assert!(!collapse(Kind::Holo, true, 2, [0.0, 0.0, 2.0, 2.0]));
    }

    #[test]
    fn the_filter_runs_without_hudwide() {
        // The widescreen HUD's own DrawTileRotated detour calls the filter; without it the
        // reticle hook installs one of its own, but only when there is something to hide.
        assert!(own_rotated_detour(false, 1));
        assert!(own_rotated_detour(false, 2));
        assert!(!own_rotated_detour(true, 2));
        assert!(!own_rotated_detour(false, 0));
    }
    use super::*;

    #[test]
    fn the_scale_is_the_viewport_height_over_480() {
        assert_eq!(hud_scale(1080.0), 2.25);
        assert_eq!(hud_scale(720.0), 1.5);
        assert_eq!(hud_scale(600.0), 1.25);
        assert_eq!(hud_scale(480.0), 1.0);
    }

    #[test]
    fn only_the_hip_reticle_classes_scale() {
        assert_eq!(kind_of("R6WithWeaponReticule"), Some(Kind::Weapon));
        assert_eq!(kind_of("R6CrossReticule"), Some(Kind::Cross));
        assert_eq!(kind_of("LegacyHolo"), Some(Kind::Holo));
        for other in ["R6Reticule", "R6CircleReticule", "R6SniperReticule", "R6WithWeaponDotReticule", ""] {
            assert_eq!(kind_of(other), None, "{other}");
        }
    }

    #[test]
    fn the_eotech_tile_is_as_wide_as_it_is_tall_whatever_clip_the_script_read() {
        // The script's tile is 66 / (clip_x / (clip_y * 4/3)) units wide, 66 high; the virtual
        // space is `vx` x 480 on a 1920x1080 view.
        let view = (1920.0f32, 1080.0f32);
        for clip in [(800.0f32, 600.0f32), (640.0, 480.0), (1920.0, 1080.0), (1280.0, 720.0), (1024.0, 768.0)] {
            let vx = holo_virtual_x(view, clip, 480.0).unwrap();
            let w_units = 66.0 / (clip.0 / (clip.1 * 1.333_333_4));
            let (px_w, px_h) = (w_units * view.0 / vx, 66.0 * view.1 / 480.0);
            assert!((px_w - px_h).abs() < 0.01, "clip {clip:?}: {px_w} x {px_h}");
        }
        // A clip of the screen's own aspect keeps the stock 640 wide space.
        let vx = holo_virtual_x(view, (1920.0, 1080.0), 480.0).unwrap();
        assert!((vx - 640.0).abs() < 0.01, "{vx}");
        // The stale 800x600 clip widens it to the screen's aspect.
        let vx = holo_virtual_x(view, (800.0, 600.0), 480.0).unwrap();
        assert!((vx - 480.0 * 16.0 / 9.0).abs() < 0.01, "{vx}");
        assert_eq!(holo_virtual_x(view, (0.0, 600.0), 480.0), None);
        assert_eq!(holo_virtual_x((0.0, 0.0), (800.0, 600.0), 480.0), None);
    }

    #[test]
    fn offsets_land_the_scaled_reticle_on_the_same_pixel() {
        let view = (1920.0, 1080.0);
        let (x, y) = offsets(Kind::Weapon, (960.0, 540.0), view);
        assert!((x - (960.0 / 2.25 - 3.5)).abs() < 1e-4 && (y - 237.25).abs() < 1e-4, "{x} {y}");
        // The script draws the dot at (offset + size / 640) * scale, one unit wide: centred.
        let s = hud_scale(view.1);
        let left = (x + view.0 / 640.0) * s;
        assert!((left + s / 2.0 - 960.0).abs() < 1e-3, "{left}");
        let (x, y) = offsets(Kind::Cross, (960.0, 540.0), view);
        assert!((x - 960.0 / 2.25).abs() < 1e-4 && (y - 240.0).abs() < 1e-4);
        // A position not yet set (0) is the viewport centre, per axis.
        assert_eq!(offsets(Kind::Cross, (0.0, 0.0), view), offsets(Kind::Cross, (960.0, 540.0), view));
        assert_eq!(offsets(Kind::Cross, (100.0, 0.0), view).0, 100.0 / 2.25);
    }
}
