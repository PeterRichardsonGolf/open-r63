//! The weapon-name fit (`hud_fit_weapon_name` in `settings.toml`, on by default, as a
//! QoL choice).
//!
//! The 1.60 HUD (`AR6HUD::execDrawNativeHUD`, R6Game.dll) draws the weapon panel's name as
//! `SetClip(0, 557, 156, 32)`, then `WrappedPrintf(m_FontRainbow6_14pt, centred, name)`. The
//! engine's `UCanvas::WrappedPrint` adds each glyph's width (plus the canvas `SpaceX`, truncated)
//! and breaks the line at the last space once the sum passes `ClipX`, so a long name such as
//! `HK416A5 + S + Eotech 2018` (173 units at 14pt) puts its last word on a second line, over the
//! ammo count. The original game and the CE pack do the same; see `docs/re/hud-weapon-panel.md`.
//!
//! The fix: the six-byte font load before that one `WrappedPrintf` call (R6Game +0xe056)
//! becomes a call to [`pick_font`]. It measures the name with the 14pt font's
//! glyph table exactly as the engine's wrap test does; when the name fits, it returns the 14pt
//! font unchanged. When it does not, it returns `R6Font.Rainbow6_12pt` (the 12pt font the menus
//! load), found by `UObject::StaticFindObject`. A name too wide even at 12pt still gets 12pt and
//! wraps as the original would. Nothing else in the HUD changes.
//!
//! Both DLLs are checked first: build 412's (their PE headers), with R6Game's draw site and
//! Engine's glyph-size helper (whose reads give the `UFont` layout read here) decoded to the
//! instructions build 412 has. Any other build leaves the game alone.

use x86_jit::{ExecError, HostRet, Machine};

use crate::hle::identity::{self, Facts, Span, shape};
use crate::hudwide::rules;

/// R6Game.dll `AR6HUD::execDrawNativeHUD` (build 412). At `SITE_AT` the weapon name's draw
/// starts: `SetClip(0, 557, 156, 32)` through the canvas's vtable; at `FONT_LOAD` the load of the
/// 14pt font (`AHUD::m_FontRainbow6_14pt`, 6 bytes, replaced) into EAX, then the arguments
/// (centred, the font, the canvas) and the virtual call of `WrappedPrintf` at `SITE_END - 6`.
const DRAW_NATIVE_HUD: u32 = 0xceb0;
const SITE_AT: u32 = 0xe02b;
const FONT_LOAD: u32 = 0xe056;
const SITE_END: u32 = 0xe066;
/// The clip box (x, y, width, height) and the canvas's vtable slots.
const CLIP: [u32; 4] = [0, 557, 156, 32];
const SET_CLIP: u32 = 0x88;
const WRAPPED_PRINTF: u32 = 0x84;

/// Engine.dll: the glyph-size helper `WrappedPrint` calls per character (build 412): its length,
/// its one direct callee and one import slot (RVAs). Its reads are the layout below.
const GLYPH_SIZE_AT: u32 = 0x12d9c0;
const GLYPH_SIZE_LEN: usize = 0x98;
const GLYPH_SIZE_CALLS: [u32; 1] = [0x1d6c0];
const GLYPH_SIZE_IMPORTS: [u32; 1] = [0x229038];

/// `UFont`: characters per page, the pages array (data, count), and the remap table's count
/// (non-zero: characters go through a remap first).
const FONT_PER_PAGE: u32 = 0x2c;
const FONT_PAGES: u32 = 0x30;
const FONT_REMAP_COUNT: u32 = 0x50;
/// `FFontPage` (20 bytes): its characters array (data, count) at +8.
const PAGE_SIZE: u32 = 20;
const PAGE_CHARS: u32 = 8;
/// `FFontCharacter` (16 bytes): `USize` at +8.
const CHAR_SIZE: u32 = 16;
const CHAR_USIZE: u32 = 8;
/// `UCanvas`: `SpaceX` and `ClipX`.
const CANVAS_SPACE_X: u32 = 0x30;
const CANVAS_CLIP_X: u32 = 0x40;
/// `AHUD::m_FontRainbow6_14pt`.
const HUD_FONT_14: u32 = 0x3ec;

/// The font drawn instead: the 12pt HUD font, which the menus keep loaded.
pub const SMALL_FONT: &str = "R6Font.Rainbow6_12pt";

/// Whether R6Game.dll at `r6game` is build 412's with the draw site described at [`SITE_AT`].
fn site_is_412(m: &Machine, r6game: u32) -> bool {
    use iced_x86::Register::{EAX, EBX, ECX};
    if !identity::image_is_412(m, r6game, "R6Game.dll") {
        return false;
    }
    let Some(span) = Span::decode(m, r6game + DRAW_NATIVE_HUD, r6game + SITE_END) else {
        return false;
    };
    // The clip pushes are the arguments in reverse: height and width first, then y and x
    // right before the call.
    let head = span.at(r6game + SITE_AT, 2).is_some_and(|i| {
        shape::push_imm(&i[0], CLIP[3]) && shape::push_imm(&i[1], CLIP[2])
    });
    let clip = span.range(r6game + SITE_AT, r6game + FONT_LOAD).windows(3).any(|w| {
        shape::push_imm(&w[0], CLIP[1]) && shape::push_imm(&w[1], CLIP[0]) && shape::call_vt(&w[2], SET_CLIP)
    });
    let draw = span.at(r6game + FONT_LOAD, 5).is_some_and(|i| {
        shape::load(&i[0], EAX, EBX, HUD_FONT_14 as i32)
            && i[0].len() == 6
            && shape::push_imm(&i[1], 1)
            && shape::push_reg(&i[2], EAX)
            && shape::push_reg(&i[3], ECX)
            && shape::call_vt(&i[4], WRAPPED_PRINTF)
            && i[4].next_ip32() == r6game + SITE_END
    });
    head && clip && draw
}

/// Whether Engine.dll at `engine` is build 412's with the glyph-size helper's facts (length,
/// callee, import) and reads that match the `UFont` layout here: the remap count, the
/// characters per page, the pages array, 16-byte characters, and `USize` at +8.
pub(crate) fn glyph_size_is_412(m: &Machine, engine: u32) -> Result<bool, ExecError> {
    use iced_x86::{Code, Mnemonic, OpKind, Register};
    if !identity::image_is_412(m, engine, "Engine.dll") {
        return Ok(false);
    }
    let ok = Facts { calls: &GLYPH_SIZE_CALLS, imports: &GLYPH_SIZE_IMPORTS, ..Facts::NONE };
    if !identity::facts(m, engine, GLYPH_SIZE_AT, GLYPH_SIZE_LEN, &ok)? {
        return Ok(false);
    }
    let Some(span) = Span::decode(m, engine + GLYPH_SIZE_AT, engine + GLYPH_SIZE_AT + GLYPH_SIZE_LEN as u32) else {
        return Ok(false);
    };
    let all = span.range(engine + GLYPH_SIZE_AT, engine + GLYPH_SIZE_AT + GLYPH_SIZE_LEN as u32);
    let reads = |disp: u32, indexed: bool| {
        all.iter().any(|i| {
            i.code() == Code::Mov_r32_rm32
                && i.memory_base() != Register::None
                && (i.memory_index() != Register::None) == indexed
                && i.memory_displacement32() == disp
        })
    };
    let imm = |mnemonic: Mnemonic, v: u32| {
        all.iter().any(|i| i.mnemonic() == mnemonic && i.op1_kind() != OpKind::Register && i.op1_kind() != OpKind::Memory && i.immediate(1) as u32 == v)
    };
    Ok(reads(FONT_REMAP_COUNT, false)
        && reads(FONT_PER_PAGE, false)
        && imm(Mnemonic::Add, FONT_PAGES)
        && imm(Mnemonic::Shl, CHAR_SIZE.trailing_zeros())
        && reads(CHAR_USIZE, true))
}

/// The widest the text gets on its first line, as `UCanvas::WrappedPrint` sums it: each glyph's
/// width plus `space_x`, truncated, up to the terminator or a line break.
pub fn text_width(text: &[u16], space_x: f32, mut glyph_width: impl FnMut(u16) -> u32) -> i32 {
    let mut sum = 0i32;
    let mut widest = 0;
    for &c in text.iter().take_while(|&&c| c != 0 && c != u16::from(b'\n')) {
        sum = sum.wrapping_add((glyph_width(c) as f32 + space_x) as i32);
        widest = widest.max(sum);
    }
    widest
}

/// Whether the engine would wrap a line this wide: it breaks once the sum passes `ClipX`.
pub fn too_wide(width: i32, clip_x: f32) -> bool {
    width as f32 > clip_x
}

/// What the fit did, for `live.json` and the F10 panel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Weapon-name draws that went through the check.
    pub draws: u64,
    /// Of those, the ones drawn in 12pt.
    pub swaps: u64,
    /// Too-wide names drawn in 14pt because the 12pt font was not found.
    pub no_font: u64,
}

struct Fit {
    find_object: u32,
    font_class: u32,
    stats: Stats,
    warned: bool,
}

/// Points the weapon-name draw in R6Game.dll (module at `r6game`) at [`pick_font`]. `engine` is
/// Engine.dll's base, `find_object` `UObject::StaticFindObject` and `font_class` `UFont`'s class.
/// False, with nothing changed, unless both DLLs are build 412's with the code described above.
pub fn install(
    m: &mut Machine,
    r6game: u32,
    engine: u32,
    find_object: u32,
    font_class: u32,
) -> Result<bool, ExecError> {
    if !site_is_412(m, r6game) || !glyph_size_is_412(m, engine)? {
        return Ok(false);
    }
    let hook = m.register_host("rs3", "HudFitWeaponName", pick_font);
    let site = r6game + FONT_LOAD;
    let rel = hook.wrapping_sub(site.wrapping_add(5));
    let mut patch = [0xE8, 0, 0, 0, 0, 0x90];
    patch[1..5].copy_from_slice(&rel.to_le_bytes());
    m.mem_mut().write_bytes(site, &patch)?;
    m.forget_translations();
    m.set_ext(Fit { find_object, font_class, stats: Stats::default(), warned: false });
    Ok(true)
}

/// What the fit did so far; `None` when it is not installed.
pub fn stats(m: &Machine) -> Option<Stats> {
    m.ext::<Fit>().map(|f| f.stats)
}

/// The F10 panel's line.
pub fn status_line(m: &Machine) -> String {
    match stats(m) {
        Some(s) => format!("hud fit name: on, {} of {} draws in 12pt", s.swaps, s.draws),
        None => "hud fit name: off".into(),
    }
}

/// Reads the UTF-16 text at `at`, up to its terminator (at most 256 units: the panel's names
/// are a few dozen).
fn read_text(m: &Machine, at: u32) -> Result<Vec<u16>, ExecError> {
    let mut out = Vec::new();
    let mut b = [0u8; 2];
    while out.len() < 256 {
        m.mem().read_bytes(at + 2 * out.len() as u32, &mut b)?;
        let u = u16::from_le_bytes(b);
        if u == 0 {
            break;
        }
        out.push(u);
    }
    Ok(out)
}

/// A glyph's `USize` in `font`, as the engine's glyph-size helper reads it (0 off the table).
pub(crate) fn glyph_width(m: &Machine, font: u32, c: u16) -> Result<u32, ExecError> {
    let mem = m.mem();
    let per_page = mem.read_u32(font + FONT_PER_PAGE)?;
    let (page, i) = (u32::from(c) / per_page, u32::from(c) % per_page);
    if page >= mem.read_u32(font + FONT_PAGES + 4)? {
        return Ok(0);
    }
    let page = mem.read_u32(font + FONT_PAGES)? + page * PAGE_SIZE;
    if i >= mem.read_u32(page + PAGE_CHARS + 4)? {
        return Ok(0);
    }
    Ok(mem.read_u32(mem.read_u32(page + PAGE_CHARS)? + i * CHAR_SIZE + CHAR_USIZE)?)
}

/// Whether `font`'s glyphs can be measured here: it has pages and no remap table.
pub(crate) fn measurable(m: &Machine, font: u32) -> Result<bool, ExecError> {
    Ok(font != 0 && m.mem().read_u32(font + FONT_PER_PAGE)? != 0 && m.mem().read_u32(font + FONT_REMAP_COUNT)? == 0)
}

/// [`text_width`] of `text` in `font` (a font that is [`measurable`]).
pub(crate) fn line_width(m: &Machine, font: u32, space_x: f32, text: &[u16]) -> Result<i32, ExecError> {
    let mut err = None;
    let width = text_width(text, space_x, |c| {
        glyph_width(m, font, c).unwrap_or_else(|e| {
            err.get_or_insert(e);
            0
        })
    });
    match err {
        Some(e) => Err(e),
        None => Ok(width),
    }
}

/// Whether the name at `text` would wrap in `font` on `canvas`. `None` when the font cannot be
/// measured here (no pages, or a remap table): the caller then keeps the original font.
///
/// This is the label fit ([`rules::fit_label`]) for one case: one line, from the 14pt size.
/// The name's width in the smaller size plays no part (a name too wide for both gets 12pt).
fn wraps(m: &Machine, font: u32, canvas: u32, text: u32) -> Result<Option<bool>, ExecError> {
    if !measurable(m, font)? {
        return Ok(None);
    }
    let text = read_text(m, text)?;
    let line = &text[..text.iter().position(|&c| c == u16::from(b'\n')).unwrap_or(text.len())];
    let space_x = m.mem().read_f32(canvas + CANVAS_SPACE_X)?;
    let clip_x = m.mem().read_f32(canvas + CANVAS_CLIP_X)?;
    const FROM_14PT: usize = 1;
    let mut err = None;
    let (size, _) = rules::fit_label(line, clip_x, 1, FROM_14PT, |_, s| {
        line_width(m, font, space_x, s).unwrap_or_else(|e| {
            err.get_or_insert(e);
            0
        }) as f32
    });
    match err {
        Some(e) => Err(e),
        None => Ok(Some(size < FROM_14PT)),
    }
}

/// `UObject::StaticFindObject(UFont, NULL, name, 0)`, with the name on the guest stack below
/// the hook's frame. 0 when no such font is loaded.
pub(crate) fn find_font(m: &mut Machine, find: u32, class: u32, name: &str) -> Result<u32, ExecError> {
    let esp = m.cpu().gpr[4];
    let name: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let at = (esp - 0x40 - name.len() as u32) & !3;
    m.mem_mut().write_bytes(at, &name)?;
    m.cpu_mut().gpr[4] = at;
    let r = m.call(find, &[class, 0, at, 0]);
    m.cpu_mut().gpr[4] = esp;
    r
}

/// Stands in for the 14pt font load before the weapon name's `WrappedPrintf` (EBX: the HUD,
/// ECX: the canvas, `[esp+4]`: the name just pushed). Returns the font in EAX; every other
/// register is as it was.
fn pick_font(m: &mut Machine) -> Result<HostRet, ExecError> {
    let saved = m.cpu().gpr;
    let (hud, canvas, esp) = (saved[3], saved[1], saved[4]);
    let font14 = m.mem().read_u32(hud + HUD_FONT_14)?;
    let text = m.mem().read_u32(esp + 4)?;
    let mut font = font14;
    if let Some(Fit { find_object, font_class, .. }) = m.ext::<Fit>() {
        let (find, class) = (*find_object, *font_class);
        let wide = wraps(m, font14, canvas, text)?.unwrap_or(false);
        let small = if wide { find_font(m, find, class, SMALL_FONT)? } else { 0 };
        m.cpu_mut().gpr = saved;
        let f = m.ext_mut::<Fit>().expect("checked above");
        f.stats.draws += 1;
        if small != 0 {
            f.stats.swaps += 1;
            font = small;
        } else if wide {
            f.stats.no_font += 1;
            if !f.warned {
                f.warned = true;
                eprintln!("[hud] {SMALL_FONT} not found: long weapon names keep the 14pt font");
            }
        }
    }
    m.cpu_mut().gpr[0] = font;
    Ok(HostRet::Ret)
}
