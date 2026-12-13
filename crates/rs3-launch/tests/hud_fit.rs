//! The weapon-name fit (`hud_fit_weapon_name`) on synthetic code and data laid out like 1.60:
//! R6Game.dll's weapon-name draw in `AR6HUD::execDrawNativeHUD` (`SetClip(0, 557, 156, 32)`,
//! then `WrappedPrintf(m_FontRainbow6_14pt, centred, name)`), Engine.dll's glyph-size helper,
//! and `UFont` glyph tables. Glyph widths are made up; the rule is the engine's wrap test, a
//! sum of glyph widths (plus `SpaceX`) against `ClipX`. The modules carry build 412's header
//! numbers; their code is built with the assembler (`nop`s from each function's entry).

mod synth412;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use rs3_launch::hudfit;
use x86_jit::Machine;

// --- the width rule ---

/// Made-up widths: capitals 8, lower case 6, digits 7, space 4, `+` 6, `-` 5.
fn width(c: u16) -> u32 {
    match char::from_u32(u32::from(c)).unwrap() {
        'A'..='Z' => 8,
        'a'..='z' => 6,
        '0'..='9' => 7,
        ' ' => 4,
        '+' => 6,
        '-' => 5,
        _ => 0,
    }
}

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

#[test]
fn the_width_is_the_sum_of_the_glyphs() {
    assert_eq!(hudfit::text_width(&utf16("MK 18 + HHS-1"), 0.0, width), 84);
    assert_eq!(hudfit::text_width(&utf16("HK416A5 + S + Eotech 2018"), 0.0, width), 158);
    assert_eq!(hudfit::text_width(&utf16(""), 0.0, width), 0);
}

#[test]
fn the_width_stops_at_the_terminator_or_a_line_break() {
    let mut t = utf16("MK 18");
    t.push(0);
    t.extend(utf16("XXXX"));
    assert_eq!(hudfit::text_width(&t, 0.0, width), 8 + 8 + 4 + 7 + 7);
    assert_eq!(hudfit::text_width(&utf16("MK\nXXXX"), 0.0, width), 16);
}

#[test]
fn spacing_is_added_per_glyph_and_truncated_as_the_engine_does() {
    // The engine adds `SpaceX` to each glyph's width as a float and truncates to an integer.
    assert_eq!(hudfit::text_width(&utf16("AB"), 0.5, width), 16);
    assert_eq!(hudfit::text_width(&utf16("AB"), 1.0, width), 18);
    assert_eq!(hudfit::text_width(&utf16("AB"), 1.9, width), 18);
}

#[test]
fn only_a_name_wider_than_the_box_is_too_wide() {
    // The engine wraps once the running width passes `ClipX`; equal still fits.
    assert!(!hudfit::too_wide(84, 156.0));
    assert!(!hudfit::too_wide(156, 156.0));
    assert!(hudfit::too_wide(157, 156.0));
    assert!(hudfit::too_wide(158, 156.0));
}

// --- the hook on synthetic 1.60 code ---

const R6GAME: u32 = 0x1000_0000;
const ENGINE: u32 = 0x1100_0000;
const DATA: u32 = 0x2000_0000;
const HUD: u32 = DATA;
const CANVAS: u32 = DATA + 0x1000;
const VTABLE: u32 = DATA + 0x1100;
const FRAME: u32 = DATA + 0x1300;
const DRAWN_FONT: u32 = DATA + 0x1400;
const FIND_CLASS: u32 = DATA + 0x1404;
const FIND_NAME: u32 = DATA + 0x1408;
const FIND_CALLS: u32 = DATA + 0x140c;
const TEXT: u32 = DATA + 0x1800;
const FONT14: u32 = DATA + 0x2000;
const FONT12: u32 = DATA + 0x8000;
const FONT_CLASS: u32 = 0x5555_0000;
const WRAPPED_PRINTF: u32 = R6GAME + 0x100;
const FIND_OBJECT: u32 = R6GAME + 0x200;
const FIND_NOTHING: u32 = R6GAME + 0x300;

/// R6Game.dll `AR6HUD::execDrawNativeHUD`'s entry, and in it +0xe02b..+0xe066 (build 412):
/// `SetClip(0, 557, width, 32)` through the `WrappedPrintf` call, with the font load at +0xe056.
/// The import the code calls in between is at `import` (a relocated address, any value here).
const DRAW_NATIVE_HUD: u32 = R6GAME + 0xceb0;
const SITE_AT: u32 = R6GAME + 0xe02b;
const FONT_LOAD: u32 = R6GAME + 0xe056;
const SITE_END: u32 = R6GAME + 0xe066;

fn site(width: u32, import: u32) -> Vec<u8> {
    let c = synth412::asm(SITE_AT, |a| {
        a.push(32).unwrap();
        a.push(width).unwrap();
        a.mov(dword_ptr(ecx + 0x64), eax).unwrap();
        a.mov(ecx, dword_ptr(ebp - 0x14)).unwrap();
        a.mov(edx, dword_ptr(ecx)).unwrap();
        a.push(557).unwrap();
        a.push(0).unwrap();
        a.call(dword_ptr(edx + 0x88)).unwrap(); // SetClip
        a.lea(ecx, ptr(ebp - 0x2c)).unwrap();
        a.call(dword_ptr(import)).unwrap();
        a.mov(ecx, dword_ptr(ebp - 0x14)).unwrap(); // the canvas
        a.mov(edx, dword_ptr(ecx)).unwrap();
        a.push(eax).unwrap(); // the name
        a.mov(eax, dword_ptr(ebx + 0x3ec)).unwrap(); // the 14pt font
        a.push(1).unwrap(); // centred
        a.push(eax).unwrap();
        a.push(ecx).unwrap();
        a.call(dword_ptr(edx + 0x84)).unwrap(); // WrappedPrintf
    });
    assert_eq!(c.len() as u32, SITE_END - SITE_AT, "the site's layout");
    c
}

/// Engine.dll +0x12d9c0 (build 412): the glyph-size helper whose reads give the `UFont`
/// layout. Our stand-in (never run here) has its facts: 0x98 bytes, one callee at +0x1d6c0, one
/// import slot at +0x229038, and reads of the remap count (+0x50), characters per page
/// (`per_page`), the pages array (+0x30), 16-byte characters and `USize` (+8).
const GLYPH_SIZE: u32 = ENGINE + 0x12d9c0;

fn glyph_size(per_page: i32) -> Vec<u8> {
    let mut c = synth412::asm(GLYPH_SIZE, |a| {
        let mut skip = a.create_label();
        a.push(ebx).unwrap();
        a.mov(ebx, ecx).unwrap();
        a.mov(ecx, dword_ptr(ebx + 0x50)).unwrap();
        a.test(ecx, ecx).unwrap();
        a.je(skip).unwrap();
        a.lea(ecx, ptr(ebx + 0x3c)).unwrap();
        a.call(u64::from(ENGINE + 0x1d6c0)).unwrap();
        a.set_label(&mut skip).unwrap();
        a.mov(ecx, dword_ptr(ebx + per_page)).unwrap();
        a.add(ebx, 0x30).unwrap();
        a.call(dword_ptr(ENGINE + 0x229038)).unwrap();
        a.shl(esi, 4).unwrap();
        a.mov(edx, dword_ptr(esi + eax + 8)).unwrap();
        a.pop(ebx).unwrap();
        a.ret().unwrap();
    });
    c.resize(0x98, 0xCC);
    c
}

fn put(m: &mut Machine, at: u32, v: u32) {
    m.mem_mut().write_u32(at, v).unwrap();
}

fn get(m: &Machine, at: u32) -> u32 {
    m.mem().read_u32(at).unwrap()
}

/// A `UFont` at `at`: 64 glyphs a page, 4 pages, glyph widths from `w` (height 14).
fn font(m: &mut Machine, at: u32, w: fn(u16) -> u32) {
    let pages = at + 0x100;
    let chars = pages + 0x100;
    put(m, at + 0x2c, 64);
    put(m, at + 0x30, pages);
    put(m, at + 0x34, 4);
    put(m, at + 0x50, 0);
    for p in 0..4u32 {
        let table = chars + p * 64 * 16;
        put(m, pages + p * 20 + 8, table);
        put(m, pages + p * 20 + 12, 64);
        for i in 0..64u32 {
            let c = (p * 64 + i) as u16;
            let g = table + i * 16;
            let known = char::from_u32(u32::from(c)).is_some_and(|k| k.is_ascii_graphic() || k == ' ');
            put(m, g + 8, if known { w(c) } else { 0 });
            put(m, g + 12, 14);
        }
    }
}

/// The 12pt font's glyphs: one unit narrower than the 14pt ones.
fn width12(c: u16) -> u32 {
    width(c).saturating_sub(1)
}

/// The fake `StaticFindObject` (cdecl: class, outer, name, exact): records its class and name,
/// counts its calls, clobbers ECX and EDX as real code may, and returns `found`.
fn fake_find(found: u32) -> impl FnOnce(&mut CodeAssembler) {
    move |a: &mut CodeAssembler| {
        a.mov(eax, dword_ptr(esp + 4)).unwrap();
        a.mov(dword_ptr(FIND_CLASS), eax).unwrap();
        a.mov(eax, dword_ptr(esp + 0xc)).unwrap();
        a.mov(dword_ptr(FIND_NAME), eax).unwrap();
        a.inc(dword_ptr(FIND_CALLS)).unwrap();
        a.mov(ecx, 0x1111_1111u32).unwrap();
        a.mov(edx, 0x2222_2222u32).unwrap();
        a.mov(eax, found).unwrap();
        a.ret().unwrap();
    }
}

fn machine() -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(R6GAME, 0x2_0000, Prot::RWX).unwrap();
    mem.map(ENGINE, 0x13_0000, Prot::RWX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    synth412::header(&mut mem, R6GAME, "R6Game.dll");
    synth412::header(&mut mem, ENGINE, "Engine.dll");
    synth412::nops(&mut mem, DRAW_NATIVE_HUD, SITE_AT);
    mem.write_bytes(SITE_AT, &site(156, 0x1234_5678)).unwrap();
    // Where the real code goes on to restore the clip: drop the four arguments and return.
    synth412::put(&mut mem, SITE_END, |a| {
        a.add(esp, 0x10).unwrap();
        a.ret().unwrap();
    });
    mem.write_bytes(GLYPH_SIZE, &glyph_size(0x2c)).unwrap();
    // WrappedPrintf (cdecl: canvas, font, centre, text): records the font it was given.
    synth412::put(&mut mem, WRAPPED_PRINTF, |a| {
        a.mov(eax, dword_ptr(esp + 8)).unwrap();
        a.mov(dword_ptr(DRAWN_FONT), eax).unwrap();
        a.ret().unwrap();
    });
    synth412::put(&mut mem, FIND_OBJECT, fake_find(FONT12));
    synth412::put(&mut mem, FIND_NOTHING, fake_find(0));
    let mut m = Machine::new(mem).unwrap();
    put(&mut m, HUD + 0x3ec, FONT14);
    put(&mut m, CANVAS, VTABLE);
    put(&mut m, VTABLE + 0x84, WRAPPED_PRINTF);
    put(&mut m, CANVAS + 0x30, 0.0f32.to_bits());
    put(&mut m, CANVAS + 0x40, 156.0f32.to_bits());
    put(&mut m, FRAME - 0x14, CANVAS);
    font(&mut m, FONT14, width);
    font(&mut m, FONT12, width12);
    m
}

/// Runs the site from +0xe050 with `text` as the name, as `execDrawNativeHUD` reaches it, and
/// returns the font `WrappedPrintf` got.
fn draw(m: &mut Machine, text: &str) -> u32 {
    let mut bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    bytes.extend([0, 0]);
    m.mem_mut().write_bytes(TEXT, &bytes).unwrap();
    put(m, DRAWN_FONT, 0);
    let cpu = m.cpu_mut();
    cpu.gpr[0] = TEXT;
    cpu.gpr[3] = HUD;
    cpu.gpr[5] = FRAME;
    m.call(FONT_LOAD - 6, &[]).unwrap();
    get(m, DRAWN_FONT)
}

fn installed(find: u32) -> Machine {
    let mut m = machine();
    assert!(hudfit::install(&mut m, R6GAME, ENGINE, find, FONT_CLASS).unwrap());
    m
}

#[test]
fn a_name_that_fits_keeps_the_14pt_font() {
    let mut m = installed(FIND_OBJECT);
    assert_eq!(draw(&mut m, "MK 18 + HHS-1"), FONT14);
    let s = hudfit::stats(&m).unwrap();
    assert_eq!((s.draws, s.swaps), (1, 0));
    assert_eq!(get(&m, FIND_CALLS), 0, "nothing is looked up for a name that fits");
}

#[test]
fn a_name_wider_than_the_box_is_drawn_in_12pt() {
    let mut m = installed(FIND_OBJECT);
    assert_eq!(draw(&mut m, "HK416A5 + S + Eotech 2018"), FONT12);
    let s = hudfit::stats(&m).unwrap();
    assert_eq!((s.draws, s.swaps), (1, 1));
    // The font is the one HUD.PostBeginPlay would load by name, of class Font.
    assert_eq!(get(&m, FIND_CLASS), FONT_CLASS);
    let name = get(&m, FIND_NAME);
    let mut units = Vec::new();
    for i in 0.. {
        let mut b = [0u8; 2];
        m.mem().read_bytes(name + 2 * i, &mut b).unwrap();
        let u = u16::from_le_bytes(b);
        if u == 0 {
            break;
        }
        units.push(u);
    }
    assert_eq!(String::from_utf16(&units).unwrap(), "R6Font.Rainbow6_12pt");
}

#[test]
fn a_name_exactly_as_wide_as_the_box_is_unchanged() {
    let mut m = installed(FIND_OBJECT);
    // 19 capitals and a space: 19 * 8 + 4 = 156.
    assert_eq!(draw(&mut m, "AAAAAAAAAAAAAAAAAAA "), FONT14);
    assert_eq!(hudfit::stats(&m).unwrap().swaps, 0);
}

#[test]
fn a_name_too_wide_even_in_12pt_still_gets_12pt_and_wraps_as_the_original() {
    let mut m = installed(FIND_OBJECT);
    assert_eq!(draw(&mut m, "AAAAAAAAAA AAAAAAAAAA AAAAAAAAAA"), FONT12);
}

#[test]
fn the_registers_the_draw_goes_on_with_survive_the_lookup() {
    // ECX (the canvas) and EDX (its vtable) are pushed and called through right after the
    // hooked load; the stub draw above only records a font if they are intact.
    let mut m = installed(FIND_OBJECT);
    m.cpu_mut().gpr[7] = 0x7777;
    assert_eq!(draw(&mut m, "HK416A5 + S + Eotech 2018"), FONT12);
    assert_eq!(m.cpu().gpr[3], HUD);
    assert_eq!(m.cpu().gpr[5], FRAME);
    assert_eq!(m.cpu().gpr[7], 0x7777);
}

#[test]
fn without_the_12pt_font_the_name_is_drawn_as_the_original() {
    let mut m = installed(FIND_NOTHING);
    assert_eq!(draw(&mut m, "HK416A5 + S + Eotech 2018"), FONT14);
    let s = hudfit::stats(&m).unwrap();
    assert_eq!((s.swaps, s.no_font), (0, 1));
}

#[test]
fn the_box_comes_from_the_canvas() {
    // The wrap test reads the canvas's own ClipX and SpaceX, as the engine does.
    let mut m = installed(FIND_OBJECT);
    put(&mut m, CANVAS + 0x40, 200.0f32.to_bits());
    assert_eq!(draw(&mut m, "HK416A5 + S + Eotech 2018"), FONT14);
    put(&mut m, CANVAS + 0x30, 2.0f32.to_bits());
    // 13 glyphs, each 2 wider: 84 + 26 = 110 at a 100 clip.
    put(&mut m, CANVAS + 0x40, 100.0f32.to_bits());
    assert_eq!(draw(&mut m, "MK 18 + HHS-1"), FONT12);
}

fn font_load(m: &Machine) -> [u8; 6] {
    let mut b = [0u8; 6];
    m.mem().read_bytes(FONT_LOAD, &mut b).unwrap();
    b
}

/// A change made to a test machine before the hook is installed.
type Change = Box<dyn Fn(&mut Machine)>;

#[test]
fn other_code_at_the_draw_site_or_another_build_is_not_patched() {
    let changes: [(&str, Change); 3] = [
        // Another clip width: not the panel this rule was measured for.
        ("clip width 160", Box::new(|m: &mut Machine| m.mem_mut().write_bytes(SITE_AT, &site(160, 0x1234_5678)).unwrap())),
        ("R6Game's header", Box::new(|m: &mut Machine| synth412::restamp(m.mem_mut(), R6GAME))),
        ("Engine's header", Box::new(|m: &mut Machine| synth412::restamp(m.mem_mut(), ENGINE))),
    ];
    for (what, change) in &changes {
        let mut m = machine();
        change(&mut m);
        let before = font_load(&m);
        assert!(!hudfit::install(&mut m, R6GAME, ENGINE, FIND_OBJECT, FONT_CLASS).unwrap(), "{what}");
        assert_eq!(font_load(&m), before, "{what}");
        assert!(hudfit::stats(&m).is_none(), "{what}");
    }
}

#[test]
fn another_font_layout_in_engine_is_not_patched() {
    let mut m = machine();
    // CharactersPerPage read from +0x28 instead of +0x2c.
    m.mem_mut().write_bytes(GLYPH_SIZE, &glyph_size(0x28)).unwrap();
    assert!(!hudfit::install(&mut m, R6GAME, ENGINE, FIND_OBJECT, FONT_CLASS).unwrap());
    assert!(hudfit::stats(&m).is_none());
}

#[test]
fn a_relocated_import_address_still_matches() {
    let mut m = machine();
    m.mem_mut().write_bytes(SITE_AT, &site(156, 0x0403_0201)).unwrap();
    assert!(hudfit::install(&mut m, R6GAME, ENGINE, FIND_OBJECT, FONT_CLASS).unwrap());
}

#[test]
fn the_status_line_says_whether_it_runs_and_what_it_did() {
    let mut m = installed(FIND_OBJECT);
    draw(&mut m, "HK416A5 + S + Eotech 2018");
    draw(&mut m, "MK 18 + HHS-1");
    assert_eq!(hudfit::status_line(&m), "hud fit name: on, 1 of 2 draws in 12pt");
    assert_eq!(hudfit::status_line(&machine()), "hud fit name: off");
}
