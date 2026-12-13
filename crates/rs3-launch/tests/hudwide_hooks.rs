//! The widescreen HUD's text hooks (`hudwide::hooks`) on synthetic code laid out like 1.60 build
//! 412: R6Game.dll's `AR6HUD::execDrawNativeHUD` calling Engine.dll's `WrappedPrintf` and
//! `WrappedStrLenf`, which forward to a stand-in `UCanvas::WrappedPrint` that records what it was
//! given. Glyph widths are made up. The modules carry build 412's header numbers; their code is
//! built with the assembler. No game bytes.
//!
//! What is tested: the label fit (a label's words are never split: the label steps down a font
//! size, and at the smallest size a too-wide word gets a line of its own), that a measurement is
//! fitted like its draw, that every line of a moved block moves, and that another build is left
//! alone.

mod synth412;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use rs3_launch::hudwide::{self, rules};
use x86_jit::Machine;

const R6GAME: u32 = 0x1000_0000;
const ENGINE: u32 = 0x1100_0000;
const DATA: u32 = 0x2000_0000;
const STUBS: u32 = 0x3000_0000;

// R6Game.dll (build 412 RVAs).
const DRAW_NATIVE_HUD: u32 = R6GAME + 0xceb0;
const WAYPOINT_STRETCH: u32 = R6GAME + 0xea3f;
const WAYPOINT_LABEL: u32 = R6GAME + 0xf284;
/// Stand-in HUD code, by the region its return address falls in: the left blocks, the right
/// blocks, and a measurement in the left blocks.
const LEFT_PRINT: u32 = R6GAME + 0xe000;
const RIGHT_PRINT: u32 = R6GAME + 0xd400;
const LEFT_MEASURE: u32 = R6GAME + 0xe100;
const FIND_OBJECT: u32 = R6GAME + 0x200;
// Stand-ins for the functions sharp text draws with (any executable address).
const ADD_TO_ROOT: u32 = R6GAME + 0x300;
const COLOR_FROM_PLANE: u32 = R6GAME + 0x340;
const UTIL_NEW: u32 = R6GAME + 0x380;
const UTIL_END: u32 = R6GAME + 0x3c0;

// Engine.dll (build 412 RVAs).
const SET_STRETCH: u32 = ENGINE + 0x8_83f0;
const DRAW_TILE: u32 = ENGINE + 0x11_5c20;
const DRAW_TILE_ROTATED: u32 = ENGINE + 0x11_6010;
const DRAW_STRING: u32 = ENGINE + 0x8_b130;
const WRAPPED_PRINT: u32 = ENGINE + 0x8_b180;
const WRAPPED_STRLENF: u32 = ENGINE + 0x8_b450;
const WRAPPED_PRINTF: u32 = ENGINE + 0x8_b500;
const GLYPH_SIZE: u32 = ENGINE + 0x12_d9c0;
const WORKER: u32 = ENGINE + 0x8_ac40;
const MESSAGE_CLIP: u32 = ENGINE + 0xa_ccba;
const MESSAGE_WRAP: u32 = ENGINE + 0x12_dbef;
/// Stand-in code inside `UGameEngine::Draw`'s range (+0xaa6e0 to +0xae6ea): a text draw
/// through the worker, a measurement, a wrapped print; and the same draw from other code.
const ENGINE_DRAWS: u32 = ENGINE + 0xa_b000;
const ENGINE_MEASURES: u32 = ENGINE + 0xa_b100;
const ENGINE_PRINTS: u32 = ENGINE + 0xa_b200;
const OTHER_DRAWS: u32 = ENGINE + 0x9000;
const CLIP_TAKER: u32 = ENGINE + 0x9100;
const CANVAS_UPDATE: u32 = ENGINE + 0x8_88e0;
/// Stand-in code that draws a tile: from somewhere in the engine, from the worker's glyph site
/// (its `call` returns to +0x8b07c), and a turned tile.
const TILE_FROM_ANYWHERE: u32 = ENGINE + 0x9200;
const TILE_FROM_GLYPH_SITE: u32 = ENGINE + 0x8_b07c - 5 - 5 - 11 * 6;
const TURNED_TILE: u32 = ENGINE + 0x9300;
/// Stand-in overlay callers whose `call DrawTile` returns where the engine's do: the scope's mask
/// (+0xa6095) and add (+0xa611a), and a device mask (+0xabf6c).
const SCOPE_MASK_SITE: u32 = ENGINE + 0xa_6095 - 5 - 5 - 11 * 6;
const SCOPE_ADD_SITE: u32 = ENGINE + 0xa_611a - 5 - 5 - 11 * 6;
const DEVICE_SITE: u32 = ENGINE + 0xa_bf6c - 5 - 5 - 11 * 6;
/// The script natives the stock script pieces draw through, and `UCanvas::UseVirtualSize`.
const EXEC_USE_VIRTUAL_SIZE: u32 = ENGINE + 0x8_a700;
const USE_VIRTUAL_SIZE: u32 = ENGINE + 0x8_9fd0;
const EXEC_DRAW_TILE: u32 = ENGINE + 0x8_89b0;
const EXEC_STR_LEN: u32 = ENGINE + 0x8_8210;
const EXEC_DRAW_TEXT: u32 = ENGINE + 0x8_b5c0;
/// What the stand-in natives run: a label's draw and its measurement (as `DrawText` and
/// `StrLen` do: through `WrappedPrint` and `WrappedStrLenf`).
const TEXT_BODY: u32 = ENGINE + 0x9400;
const MEASURE_BODY: u32 = ENGINE + 0x9500;
/// `FName::GetEntry` (cdecl, index): entry `i` is at NAMES + 0x40 * i, its text at +0xc.
const NAME_ENTRY: u32 = R6GAME + 0x1000;

// Script objects (data): names, packages, classes, functions, objects, a script frame.
const NAMES: u32 = DATA + 0x1_8000;
const NAME_LIST: [&str; 12] = [
    "R6Engine",
    "SmartTarget",
    "R6InteractionRoseDesVents",
    "R6InteractionCircumstantialAction",
    "SmartTargetCA",
    "DrawTextCenteredInBox",
    "R6Weapons",
    "Inventory_t",
    "ScopeBlurTex_Aug",
    "Engine",
    "Console",
    "R6Console",
];
const OBJECTS: u32 = DATA + 0x1_9000; // 0x40 apart
const PKG_STOCK: u32 = OBJECTS;
const PKG_MOD: u32 = OBJECTS + 0x40;
const CLASS_ROSE: u32 = OBJECTS + 0x80;
const CLASS_CA: u32 = OBJECTS + 0xc0;
const CLASS_MOD: u32 = OBJECTS + 0x100;
const FUNC_STOCK: u32 = OBJECTS + 0x140;
const OBJ_STOCK: u32 = OBJECTS + 0x180;
const OBJ_MOD: u32 = OBJECTS + 0x1c0;
const FUNC_MOD: u32 = OBJECTS + 0x200;
/// Overlay materials: FinalBlends (Material +0x58) over a texture of `Inventory_t` and of a mod.
const PKG_INV: u32 = OBJECTS + 0x240;
const TEX_INV: u32 = OBJECTS + 0x280;
const TEX_MOD: u32 = OBJECTS + 0x300;
/// The blends sit 0x80 apart: their Material (+0x58) is past an object's first 0x40 bytes.
const BLEND_INV: u32 = OBJECTS + 0x400;
const BLEND_MOD: u32 = OBJECTS + 0x480;
/// The console: Engine's `Console`, the game's `R6Console` under it, the typing state's `PostRender`.
const PKG_ENGINE: u32 = OBJECTS + 0x540;
const CLASS_CONSOLE: u32 = OBJECTS + 0x580;
const CLASS_R6CONSOLE: u32 = OBJECTS + 0x5c0;
const FUNC_CONSOLE: u32 = OBJECTS + 0x600;
const OBJ_CONSOLE: u32 = OBJECTS + 0x640;
const SFRAME: u32 = DATA + 0x1_9800; // FFrame: Node +4, Object +8
const VS_ARGS: u32 = DATA + 0x1_9900; // what the stand-in execUseVirtualSize passes: bUse, x, y
const VS_SAW: u32 = DATA + 0x1_9910; // what UseVirtualSize got: bUse, x, y
const ORG_SEEN: u32 = 28; // in a WrappedPrint record: the canvas's OrgX
const NATIVE_THIS: u32 = DATA + 0x1_9920; // the `this` (ECX) each stand-in native last ran with

// Data.
const HUD: u32 = DATA;
const CANVAS: u32 = DATA + 0x1000;
const BODY: u32 = DATA + 0x1200; // the code the stand-in HUD calls
const TEXT_ARG: u32 = DATA + 0x1204;
const FONT_ARG: u32 = DATA + 0x1208;
const CENTRE_ARG: u32 = DATA + 0x120c;
const XL: u32 = DATA + 0x1210;
const YL: u32 = DATA + 0x1214;
const FIND_CALLS: u32 = DATA + 0x1218;
const LINE_HEIGHT: u32 = DATA + 0x121c;
const LOG_COUNT: u32 = DATA + 0x1220;
const X_ARG: u32 = DATA + 0x1224;
const Y_ARG: u32 = DATA + 0x1228;
const RESULT: u32 = DATA + 0x122c;
const WORKER_COUNT: u32 = DATA + 0x1230;
const CLIP_PUSHED: u32 = DATA + 0x1234;
const WRAP_WIDTH: u32 = DATA + 0x1238;
const WRAP_OVER: u32 = DATA + 0x123c;
const WORKER_SAW: u32 = DATA + 0x1240; // stretch x, y; clip x, y; origin x, y; x; y
const ROOT_CALLS: u32 = DATA + 0x1260;
const UTIL_NEWS: u32 = DATA + 0x1264;
const UTIL_ENDS: u32 = DATA + 0x1268;
const TILE_COUNT: u32 = DATA + 0x126c;
const SMALL_SLOT: u32 = DATA + 0x1270; // the font the lookup gives for `R6Font.SmallFont`
const HOT_KEYS_ARG: u32 = DATA + 0x1274;
const TURNED_COUNT: u32 = DATA + 0x1278;
const TILE_ARGS: u32 = DATA + 0x1280; // twelve words: DrawTile's eleven arguments and an angle
const UTIL: u32 = 0x6666_0000;
const VIEWPORT: u32 = DATA + 0x1600;
const RENDER_INTERFACE: u32 = 0x7777_0000;
const VTABLE: u32 = DATA + 0x1700;
const FRAME: u32 = DATA + 0x1e00;
const TEXT: u32 = DATA + 0x1400;
const FONT_TABLE: u32 = DATA + 0x1800; // by point size, for the fake lookup
const LOG: u32 = DATA + 0x2000; // 256 bytes a record
const FONTS: u32 = DATA + 0x8000; // 0x2000 apart
const OTHER_FONT: u32 = FONTS + 6 * 0x2000;
const SMALL_FONT: u32 = FONTS + 7 * 0x2000;
const UTIL_LOG: u32 = DATA + 0x1_8000; // 16 bytes a `FCanvasUtil` made: this, viewport, interface, first
const TILE_LOG: u32 = DATA + 0x1_9000; // 48 bytes a tile: this, then DrawTile's eleven arguments
const COLOUR: u32 = 0xAABB_CCDD;
const FONT_CLASS: u32 = 0x5555_0000;

/// The Rainbow6 sizes in points, smallest first (the order of `rules::RAINBOW6`).
const POINTS: [u32; 6] = [12, 14, 15, 17, 22, 36];

fn font_at(size: usize) -> u32 {
    FONTS + size as u32 * 0x2000
}

/// Made-up 14pt widths: capitals 8, lower case 6, digits 7, space 4, `&` 7.
fn base_width(c: u16) -> u32 {
    match char::from_u32(u32::from(c)).unwrap() {
        'A'..='Z' => 8,
        'a'..='z' => 6,
        '0'..='9' => 7,
        ' ' => 4,
        '&' => 7,
        _ => 0,
    }
}

/// A glyph's width at a point size: the 14pt width scaled, rounded down.
fn width(points: u32, c: u16) -> u32 {
    base_width(c) * points / 14
}

fn put(m: &mut Machine, at: u32, v: u32) {
    m.mem_mut().write_u32(at, v).unwrap();
}

fn put_f(m: &mut Machine, at: u32, v: f32) {
    put(m, at, v.to_bits());
}

fn get(m: &Machine, at: u32) -> u32 {
    m.mem().read_u32(at).unwrap()
}

fn get_f(m: &Machine, at: u32) -> f32 {
    f32::from_bits(get(m, at))
}

/// The material of page `page` of the font at `at` (a made-up handle).
fn material(at: u32, page: u32) -> u32 {
    at + 0x10 + page
}

/// A `UFont` at `at`: 64 glyphs a page, 4 pages, glyph widths for `points`.
fn font(m: &mut Machine, at: u32, points: u32) {
    let pages = at + 0x100;
    let chars = pages + 0x100;
    put(m, at + 0x2c, 64);
    put(m, at + 0x30, pages);
    put(m, at + 0x34, 4);
    put(m, at + 0x50, 0);
    for p in 0..4u32 {
        let table = chars + p * 64 * 16;
        put(m, pages + p * 20, 1);
        put(m, pages + p * 20 + 4, material(at, p));
        put(m, pages + p * 20 + 8, table);
        put(m, pages + p * 20 + 12, 64);
        for i in 0..64u32 {
            // The glyph's texels: left = its slot, top = 40 a page, as wide as it advances,
            // as tall as the size.
            let g = table + i * 16;
            put(m, g, i);
            put(m, g + 4, p * 40);
            put(m, g + 8, width(points, (p * 64 + i) as u16));
            put(m, g + 12, points);
        }
    }
}

/// Engine.dll +0x12d9c0 (build 412): the glyph-size helper whose reads give the `UFont` layout;
/// a stand-in with its facts (see `hud_fit.rs`), never run here.
fn glyph_size() -> Vec<u8> {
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
        a.mov(ecx, dword_ptr(ebx + 0x2c)).unwrap();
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

/// The frame build 412's functions here open with.
fn frame(a: &mut CodeAssembler) {
    a.push(ebp).unwrap();
    a.mov(ebp, esp).unwrap();
    a.push(esi).unwrap();
    a.push(edi).unwrap();
}

fn leave(a: &mut CodeAssembler) {
    a.pop(edi).unwrap();
    a.pop(esi).unwrap();
    a.pop(ebp).unwrap();
}

fn memory() -> GuestMemory {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(R6GAME, 0x2_8000, Prot::RWX).unwrap();
    mem.map(ENGINE, 0x13_0000, Prot::RWX).unwrap();
    mem.map(DATA, 0x2_0000, Prot::RW).unwrap();
    mem.map(STUBS, 0x8000, Prot::RWX).unwrap();
    synth412::header(&mut mem, R6GAME, "R6Game.dll");
    synth412::header(&mut mem, ENGINE, "Engine.dll");

    // execDrawNativeHUD (thiscall, ret 8): runs the code at [BODY].
    synth412::put(&mut mem, DRAW_NATIVE_HUD, |a| {
        frame(a);
        a.call(dword_ptr(BODY)).unwrap();
        leave(a);
        a.ret_1(8).unwrap();
    });
    // A HUD block's wrapped print: WrappedPrintf(canvas, font, centre, text), cdecl.
    for at in [LEFT_PRINT, RIGHT_PRINT] {
        synth412::put(&mut mem, at, |a| {
            a.push(dword_ptr(TEXT_ARG)).unwrap();
            a.push(dword_ptr(CENTRE_ARG)).unwrap();
            a.push(dword_ptr(FONT_ARG)).unwrap();
            a.push(CANVAS).unwrap();
            a.call(u64::from(WRAPPED_PRINTF)).unwrap();
            a.add(esp, 16).unwrap();
            a.ret().unwrap();
        });
    }
    // A HUD block's measurement: WrappedStrLenf(canvas, font, &xl, &yl, text), cdecl.
    synth412::put(&mut mem, LEFT_MEASURE, |a| {
        a.push(dword_ptr(TEXT_ARG)).unwrap();
        a.push(YL).unwrap();
        a.push(XL).unwrap();
        a.push(dword_ptr(FONT_ARG)).unwrap();
        a.push(CANVAS).unwrap();
        a.call(u64::from(WRAPPED_STRLENF)).unwrap();
        a.add(esp, 20).unwrap();
        a.ret().unwrap();
    });
    // The waypoint draw's two sites: only their first instructions matter (never run here).
    synth412::put(&mut mem, WAYPOINT_STRETCH, |a| {
        a.mov(eax, dword_ptr(ebp - 0x14)).unwrap();
        a.mov(ecx, dword_ptr(ebp - 0x18)).unwrap();
        a.mov(edx, dword_ptr(ebp - 0x1c)).unwrap();
        a.mov(esi, dword_ptr(ebp - 0x20)).unwrap();
        a.push(eax).unwrap();
        a.ret().unwrap();
    });
    synth412::put(&mut mem, WAYPOINT_LABEL, |a| {
        a.mov(eax, dword_ptr(ebp - 0x10)).unwrap();
        a.push(eax).unwrap();
        a.push(ecx).unwrap();
        a.mov(edx, dword_ptr(ebp - 0x14)).unwrap();
        a.ret().unwrap();
    });
    // StaticFindObject (cdecl: class, outer, name, exact): the font for the two digits after
    // `R6Font.Rainbow6_` in the name, from FONT_TABLE; counts its calls.
    synth412::put(&mut mem, FIND_OBJECT, |a| {
        let mut rainbow = a.create_label();
        a.inc(dword_ptr(FIND_CALLS)).unwrap();
        a.mov(eax, dword_ptr(esp + 0xc)).unwrap();
        // `R6Font.SmallFont`: an `S` after the dot.
        a.cmp(word_ptr(eax + 14), 0x53).unwrap();
        a.jne(rainbow).unwrap();
        a.mov(eax, dword_ptr(SMALL_SLOT)).unwrap();
        a.ret().unwrap();
        a.set_label(&mut rainbow).unwrap();
        a.movzx(ecx, word_ptr(eax + 32)).unwrap();
        a.movzx(edx, word_ptr(eax + 34)).unwrap();
        a.sub(ecx, 0x30).unwrap();
        a.sub(edx, 0x30).unwrap();
        a.imul_3(ecx, ecx, 10).unwrap();
        a.add(ecx, edx).unwrap();
        a.mov(eax, dword_ptr(ecx * 4 + FONT_TABLE)).unwrap();
        a.ret().unwrap();
    });

    // SetStretch(x, y), thiscall.
    synth412::put(&mut mem, SET_STRETCH, |a| {
        a.mov(eax, dword_ptr(esp + 4)).unwrap();
        a.mov(dword_ptr(ecx + 0x94), eax).unwrap();
        a.mov(eax, dword_ptr(esp + 8)).unwrap();
        a.mov(dword_ptr(ecx + 0x98), eax).unwrap();
        a.ret_1(8).unwrap();
    });
    // FCanvasUtil::DrawTile (thiscall, eleven arguments): records the util and the arguments.
    synth412::put(&mut mem, DRAW_TILE, |a| {
        frame(a);
        a.mov(edx, dword_ptr(TILE_COUNT)).unwrap();
        a.imul_3(edx, edx, 48).unwrap();
        a.add(edx, TILE_LOG).unwrap();
        a.mov(dword_ptr(edx), ecx).unwrap();
        for i in 0..11 {
            a.mov(eax, dword_ptr(ebp + 8 + 4 * i)).unwrap();
            a.mov(dword_ptr(edx + 4 + 4 * i), eax).unwrap();
        }
        a.inc(dword_ptr(TILE_COUNT)).unwrap();
        leave(a);
        a.ret_1(44).unwrap();
    });
    // FCanvasUtil::DrawTileRotated (thiscall, twelve arguments): counts its calls.
    synth412::put(&mut mem, DRAW_TILE_ROTATED, |a| {
        frame(a);
        a.inc(dword_ptr(TURNED_COUNT)).unwrap();
        leave(a);
        a.ret_1(48).unwrap();
    });
    // Code that draws the tile in TILE_ARGS on the util UTIL.
    for (at, target, words) in [
        (TILE_FROM_ANYWHERE, DRAW_TILE, 11),
        (TILE_FROM_GLYPH_SITE, DRAW_TILE, 11),
        (TURNED_TILE, DRAW_TILE_ROTATED, 12),
        (SCOPE_MASK_SITE, DRAW_TILE, 11),
        (SCOPE_ADD_SITE, DRAW_TILE, 11),
        (DEVICE_SITE, DRAW_TILE, 11),
    ] {
        synth412::put(&mut mem, at, |a| {
            for i in (0..words).rev() {
                a.push(dword_ptr(TILE_ARGS + 4 * i)).unwrap();
            }
            a.mov(ecx, UTIL).unwrap();
            a.call(u64::from(target)).unwrap();
            a.ret().unwrap();
        });
    }
    // The script natives (thiscall: frame, result; ret 8), each running its stand-in body.
    for (at, body) in [(EXEC_DRAW_TILE, TILE_FROM_ANYWHERE), (EXEC_DRAW_TEXT, TEXT_BODY), (EXEC_STR_LEN, MEASURE_BODY)] {
        synth412::put(&mut mem, at, |a| {
            frame(a);
            a.mov(dword_ptr(NATIVE_THIS), ecx).unwrap();
            a.call(u64::from(body)).unwrap();
            leave(a);
            a.ret_1(8).unwrap();
        });
    }
    synth412::put(&mut mem, EXEC_USE_VIRTUAL_SIZE, |a| {
        frame(a);
        a.push(dword_ptr(VS_ARGS + 8)).unwrap();
        a.push(dword_ptr(VS_ARGS + 4)).unwrap();
        a.push(dword_ptr(VS_ARGS)).unwrap();
        a.mov(ecx, CANVAS).unwrap();
        a.call(u64::from(USE_VIRTUAL_SIZE)).unwrap();
        leave(a);
        a.ret_1(8).unwrap();
    });
    // UseVirtualSize(bUse, x, y), thiscall, ret 0xc: opens as build 412's does, records.
    synth412::put(&mut mem, USE_VIRTUAL_SIZE, |a| {
        a.push(ecx).unwrap();
        a.mov(eax, dword_ptr(esp + 8)).unwrap();
        a.test(eax, eax).unwrap();
        a.push(esi).unwrap();
        a.mov(esi, ecx).unwrap();
        for i in 0..3u32 {
            a.mov(eax, dword_ptr(esp + 0xc + 4 * i)).unwrap();
            a.mov(dword_ptr(VS_SAW + 4 * i), eax).unwrap();
        }
        a.pop(esi).unwrap();
        a.pop(ecx).unwrap();
        a.ret_1(0xc).unwrap();
    });
    // A label's draw and measurement on CANVAS, as the natives make them.
    // Build 412's execDrawText calls WrappedPrint itself (Engine.dll +0x8b6d8), not WrappedPrintf.
    synth412::put(&mut mem, TEXT_BODY, |a| {
        a.push(dword_ptr(TEXT_ARG)).unwrap();
        a.push(dword_ptr(CENTRE_ARG)).unwrap();
        a.push(dword_ptr(FONT_ARG)).unwrap();
        a.push(YL).unwrap();
        a.push(XL).unwrap();
        a.push(1).unwrap();
        a.push(CANVAS).unwrap();
        a.call(u64::from(WRAPPED_PRINT)).unwrap();
        a.add(esp, 28).unwrap();
        a.ret().unwrap();
    });
    synth412::put(&mut mem, MEASURE_BODY, |a| {
        a.push(dword_ptr(TEXT_ARG)).unwrap();
        a.push(YL).unwrap();
        a.push(XL).unwrap();
        a.push(dword_ptr(FONT_ARG)).unwrap();
        a.push(CANVAS).unwrap();
        a.call(u64::from(WRAPPED_STRLENF)).unwrap();
        a.add(esp, 20).unwrap();
        a.ret().unwrap();
    });
    // Like any cdecl function, it may leave ECX and EDX changed.
    synth412::put(&mut mem, NAME_ENTRY, |a| {
        a.mov(ecx, 0xDEAD_0001u32).unwrap();
        a.mov(edx, 0xDEAD_0002u32).unwrap();
        a.mov(eax, dword_ptr(esp + 4)).unwrap();
        a.shl(eax, 6).unwrap();
        a.add(eax, NAMES).unwrap();
        a.ret().unwrap();
    });
    // UCanvas::Update (thiscall): hands the canvas the small font, as the game's does.
    synth412::put(&mut mem, CANVAS_UPDATE, |a| {
        frame(a);
        a.mov(eax, dword_ptr(SMALL_SLOT)).unwrap();
        a.mov(dword_ptr(ecx + 0x2c), eax).unwrap();
        a.mov(dword_ptr(ecx + 0x74), eax).unwrap();
        leave(a);
        a.ret().unwrap();
    });
    // What sharp text draws with: UObject::AddToRoot, FColor(FPlane), FCanvasUtil's two ends.
    synth412::put(&mut mem, ADD_TO_ROOT, |a| {
        a.inc(dword_ptr(ROOT_CALLS)).unwrap();
        a.ret().unwrap();
    });
    synth412::put(&mut mem, COLOR_FROM_PLANE, |a| {
        a.mov(dword_ptr(ecx), COLOUR).unwrap();
        a.mov(eax, ecx).unwrap();
        a.ret_1(4).unwrap();
    });
    synth412::put(&mut mem, UTIL_NEW, |a| {
        a.mov(edx, dword_ptr(UTIL_NEWS)).unwrap();
        a.shl(edx, 4).unwrap();
        a.add(edx, UTIL_LOG).unwrap();
        a.mov(dword_ptr(edx), ecx).unwrap();
        for (field, arg) in [(4, 4), (8, 8), (12, 16)] {
            a.mov(eax, dword_ptr(esp + arg)).unwrap();
            a.mov(dword_ptr(edx + field), eax).unwrap();
        }
        a.inc(dword_ptr(UTIL_NEWS)).unwrap();
        a.mov(eax, ecx).unwrap();
        a.ret_1(16).unwrap();
    });
    synth412::put(&mut mem, UTIL_END, |a| {
        a.inc(dword_ptr(UTIL_ENDS)).unwrap();
        a.ret().unwrap();
    });
    synth412::put(&mut mem, DRAW_STRING, |a| {
        a.mov(eax, dword_ptr(esp + 4)).unwrap();
        a.mov(edx, dword_ptr(esp + 8)).unwrap();
        a.push(esi).unwrap();
        a.push(edi).unwrap();
        a.pop(edi).unwrap();
        a.pop(esi).unwrap();
        a.ret().unwrap();
    });
    // WrappedPrintf(canvas, font, centre, text): WrappedPrint(canvas, 1, &xl, &yl, font, centre, text).
    synth412::put(&mut mem, WRAPPED_PRINTF, |a| {
        frame(a);
        a.push(dword_ptr(ebp + 0x14)).unwrap();
        a.push(dword_ptr(ebp + 0x10)).unwrap();
        a.push(dword_ptr(ebp + 0xc)).unwrap();
        a.push(YL).unwrap();
        a.push(XL).unwrap();
        a.push(1).unwrap();
        a.push(dword_ptr(ebp + 8)).unwrap();
        a.call(u64::from(WRAPPED_PRINT)).unwrap();
        a.add(esp, 0x1c).unwrap();
        leave(a);
        a.ret().unwrap();
    });
    // WrappedStrLenf(canvas, font, &xl, &yl, text): WrappedPrint(canvas, 0, xl, yl, font, 0, text).
    synth412::put(&mut mem, WRAPPED_STRLENF, |a| {
        frame(a);
        a.push(dword_ptr(ebp + 0x18)).unwrap();
        a.push(0).unwrap();
        a.push(dword_ptr(ebp + 0xc)).unwrap();
        a.push(dword_ptr(ebp + 0x14)).unwrap();
        a.push(dword_ptr(ebp + 0x10)).unwrap();
        a.push(0).unwrap();
        a.push(dword_ptr(ebp + 8)).unwrap();
        a.call(u64::from(WRAPPED_PRINT)).unwrap();
        a.add(esp, 0x1c).unwrap();
        leave(a);
        a.ret().unwrap();
    });
    // WrappedPrint(canvas, style, xl, yl, font, centre, text), cdecl: records the call (style,
    // font, centre, the pen and the clip as it finds them, the text), then does what the engine
    // does to its caller's state: XL = 100, YL = one line, the pen back to the left and one
    // line down.
    synth412::put(&mut mem, WRAPPED_PRINT, |a| {
        let mut copy = a.create_label();
        frame(a);
        a.push(ebx).unwrap();
        a.mov(ebx, dword_ptr(ebp + 8)).unwrap();
        a.mov(edx, dword_ptr(LOG_COUNT)).unwrap();
        a.shl(edx, 8).unwrap();
        a.add(edx, LOG).unwrap();
        for (field, arg) in [(0, 0xc), (4, 0x18), (8, 0x1c)] {
            a.mov(ecx, dword_ptr(ebp + arg)).unwrap();
            a.mov(dword_ptr(edx + field), ecx).unwrap();
        }
        for (field, canvas) in [(12, 0x50), (16, 0x40), (20, 0x54), (24, 0x94), (ORG_SEEN, 0x38)] {
            a.mov(ecx, dword_ptr(ebx + canvas)).unwrap();
            a.mov(dword_ptr(edx + field), ecx).unwrap();
        }
        a.mov(esi, dword_ptr(ebp + 0x20)).unwrap();
        a.lea(edi, ptr(edx + 32)).unwrap();
        a.set_label(&mut copy).unwrap();
        a.movzx(ecx, word_ptr(esi)).unwrap();
        a.mov(word_ptr(edi), cx).unwrap();
        a.add(esi, 2).unwrap();
        a.add(edi, 2).unwrap();
        a.test(ecx, ecx).unwrap();
        a.jne(copy).unwrap();
        a.inc(dword_ptr(LOG_COUNT)).unwrap();
        a.mov(ecx, dword_ptr(ebp + 0x10)).unwrap();
        a.mov(dword_ptr(ecx), 100).unwrap();
        a.mov(ecx, dword_ptr(ebp + 0x14)).unwrap();
        a.mov(dword_ptr(ecx), 14).unwrap();
        a.mov(dword_ptr(ebx + 0x50), 0).unwrap();
        a.fld(dword_ptr(ebx + 0x54)).unwrap();
        a.fadd(dword_ptr(LINE_HEIGHT)).unwrap();
        a.fstp(dword_ptr(ebx + 0x54)).unwrap();
        a.pop(ebx).unwrap();
        leave(a);
        a.ret().unwrap();
    });
    mem.write_bytes(GLYPH_SIZE, &glyph_size()).unwrap();

    // The draw-string worker (canvas, font, x, y, text, four floats, three more), cdecl: records
    // the canvas as it finds it and its position, and returns a width of 50.
    synth412::put(&mut mem, WORKER, |a| {
        a.push(-1).unwrap();
        a.push(0x1234_5678).unwrap();
        a.mov(eax, dword_ptr(WORKER_COUNT)).unwrap();
        a.push(eax).unwrap();
        a.add(esp, 12).unwrap();
        a.mov(edx, dword_ptr(esp + 4)).unwrap();
        for (i, canvas) in [0x94, 0x98, 0x40, 0x44, 0x38, 0x3c].into_iter().enumerate() {
            a.mov(ecx, dword_ptr(edx + canvas)).unwrap();
            a.mov(dword_ptr(WORKER_SAW + 4 * i as u32), ecx).unwrap();
        }
        for (i, arg) in [12, 16].into_iter().enumerate() {
            a.mov(ecx, dword_ptr(esp + arg)).unwrap();
            a.mov(dword_ptr(WORKER_SAW + 24 + 4 * i as u32), ecx).unwrap();
        }
        a.inc(dword_ptr(WORKER_COUNT)).unwrap();
        a.mov(eax, 50).unwrap();
        a.ret().unwrap();
    });
    // A text draw as UGameEngine::Draw makes it, and the same from other code.
    for at in [ENGINE_DRAWS, OTHER_DRAWS] {
        synth412::put(&mut mem, at, |a| {
            a.push(0).unwrap();
            a.push(dword_ptr(HOT_KEYS_ARG)).unwrap();
            a.push(1).unwrap();
            a.sub(esp, 16).unwrap();
            a.push(TEXT).unwrap();
            a.push(dword_ptr(Y_ARG)).unwrap();
            a.push(dword_ptr(X_ARG)).unwrap();
            a.push(dword_ptr(FONT_ARG)).unwrap();
            a.push(CANVAS).unwrap();
            a.call(u64::from(WORKER)).unwrap();
            a.add(esp, 0x30).unwrap();
            a.mov(dword_ptr(RESULT), eax).unwrap();
            a.ret().unwrap();
        });
    }
    synth412::put(&mut mem, ENGINE_MEASURES, |a| {
        a.push(TEXT).unwrap();
        a.push(YL).unwrap();
        a.push(XL).unwrap();
        a.push(dword_ptr(FONT_ARG)).unwrap();
        a.push(CANVAS).unwrap();
        a.call(u64::from(WRAPPED_STRLENF)).unwrap();
        a.add(esp, 20).unwrap();
        a.ret().unwrap();
    });
    synth412::put(&mut mem, ENGINE_PRINTS, |a| {
        a.push(TEXT).unwrap();
        a.push(0).unwrap();
        a.push(dword_ptr(FONT_ARG)).unwrap();
        a.push(CANVAS).unwrap();
        a.call(u64::from(WRAPPED_PRINTF)).unwrap();
        a.add(esp, 16).unwrap();
        a.ret().unwrap();
    });
    // The message lists' clip: the width (EAX) is pushed for SetClip(0, 0, width, ...), called
    // through the canvas's vtable; the stand-in SetClip records the width it got.
    synth412::put(&mut mem, MESSAGE_CLIP, |a| {
        a.push(eax).unwrap();
        a.push(0).unwrap();
        a.push(0).unwrap();
        a.mov(ecx, edi).unwrap();
        a.call(dword_ptr(esi + 0x88)).unwrap();
        a.ret().unwrap();
    });
    synth412::put(&mut mem, CLIP_TAKER, |a| {
        a.mov(eax, dword_ptr(esp + 12)).unwrap();
        a.mov(dword_ptr(CLIP_PUSHED), eax).unwrap();
        a.ret_1(12).unwrap();
    });
    // A new message's wrap test: the line's width (ECX) against the viewport's width.
    synth412::put(&mut mem, MESSAGE_WRAP, |a| {
        let mut fits = a.create_label();
        a.mov(edx, dword_ptr(ebp - 0x30)).unwrap();
        a.cmp(ecx, dword_ptr(edx + 0xa4)).unwrap();
        a.jle(fits).unwrap();
        a.mov(dword_ptr(WRAP_OVER), 1).unwrap();
        a.set_label(&mut fits).unwrap();
        a.mov(dword_ptr(WRAP_WIDTH), ecx).unwrap();
        a.ret().unwrap();
    });
    mem
}

/// A machine with the synthetic modules and fonts, a screen of `screen` pixels and a clip box
/// `box_w` wide.
fn machine(screen: (f32, f32), box_w: f32) -> Machine {
    let mut m = Machine::new(memory()).unwrap();
    put_f(&mut m, HUD + 0x530, screen.0 / 800.0);
    put_f(&mut m, HUD + 0x534, screen.1 / 600.0);
    put_f(&mut m, CANVAS + 0x30, 0.0);
    put_f(&mut m, CANVAS + 0x40, box_w);
    put_f(&mut m, CANVAS + 0x44, 600.0);
    put_f(&mut m, LINE_HEIGHT, 14.0);
    // A whole, unstretched canvas on a viewport of the screen's size.
    put_f(&mut m, CANVAS + 0x94, 1.0);
    put_f(&mut m, CANVAS + 0x98, 1.0);
    put(&mut m, CANVAS + 0x6c, screen.0 as u32);
    put(&mut m, CANVAS + 0x70, screen.1 as u32);
    put(&mut m, CANVAS + 0x7c, VIEWPORT);
    put(&mut m, VIEWPORT + 0xa4, screen.0 as u32);
    put(&mut m, VIEWPORT + 0xa8, screen.1 as u32);
    put(&mut m, VTABLE + 0x88, CLIP_TAKER);
    put(&mut m, FRAME - 0x30, VIEWPORT);
    for (i, points) in POINTS.into_iter().enumerate() {
        font(&mut m, font_at(i), points);
        put(&mut m, FONT_TABLE + points * 4, font_at(i));
    }
    font(&mut m, OTHER_FONT, 14);
    font(&mut m, SMALL_FONT, 14);
    put(&mut m, SMALL_SLOT, SMALL_FONT);
    // A canvas that draws (style 1), on a viewport with a render interface.
    m.mem_mut().write_bytes(CANVAS + 0x5c, &[1]).unwrap();
    put(&mut m, VIEWPORT + 0x164, RENDER_INTERFACE);
    for (i, name) in NAME_LIST.into_iter().enumerate() {
        let mut bytes: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        bytes.extend([0, 0]);
        m.mem_mut().write_bytes(NAMES + 0x40 * i as u32 + 0xc, &bytes).unwrap();
    }
    let name = |n: &str| NAME_LIST.iter().position(|x| *x == n).unwrap() as u32;
    // (object, outer, name, class, super)
    for (obj, outer, n, class, sup) in [
        (PKG_STOCK, 0, name("R6Engine"), 0, 0),
        (PKG_MOD, 0, name("SmartTarget"), 0, 0),
        (CLASS_ROSE, PKG_STOCK, name("R6InteractionRoseDesVents"), 0, 0),
        (CLASS_CA, PKG_STOCK, name("R6InteractionCircumstantialAction"), 0, CLASS_ROSE),
        (CLASS_MOD, PKG_MOD, name("SmartTargetCA"), 0, CLASS_CA),
        (FUNC_STOCK, CLASS_ROSE, name("DrawTextCenteredInBox"), 0, 0),
        (FUNC_MOD, CLASS_MOD, name("DrawTextCenteredInBox"), 0, 0),
        (OBJ_STOCK, 0, name("R6InteractionCircumstantialAction"), CLASS_CA, 0),
        (OBJ_MOD, 0, name("SmartTargetCA"), CLASS_MOD, 0),
        (PKG_INV, 0, name("Inventory_t"), 0, 0),
        (TEX_INV, PKG_INV, name("ScopeBlurTex_Aug"), 0, 0),
        (TEX_MOD, PKG_MOD, name("ScopeBlurTex_Aug"), 0, 0),
        (PKG_ENGINE, 0, name("Engine"), 0, 0),
        (CLASS_CONSOLE, PKG_ENGINE, name("Console"), 0, 0),
        (CLASS_R6CONSOLE, PKG_STOCK, name("R6Console"), 0, CLASS_CONSOLE),
        (FUNC_CONSOLE, CLASS_CONSOLE, name("Console"), 0, 0),
        (OBJ_CONSOLE, 0, name("R6Console"), CLASS_R6CONSOLE, 0),
    ] {
        put(&mut m, obj + 0x18, outer);
        put(&mut m, obj + 0x20, n);
        put(&mut m, obj + 0x24, class);
        put(&mut m, obj + 0x2c, sup);
    }
    put(&mut m, BLEND_INV + 0x58, TEX_INV);
    put(&mut m, BLEND_MOD + 0x58, TEX_MOD);
    // The canvas's own virtual height (UCanvas +0xa0).
    put_f(&mut m, CANVAS + 0xa0, 600.0);
    m
}

const CFG: hudwide::Config = hudwide::Config { hud_scale: 1.0, max_aspect: 16.0 / 9.0, name_entry: NAME_ENTRY };
const DRAWS_WITH: hudwide::Sharp = hudwide::Sharp {
    add_to_root: ADD_TO_ROOT,
    color_from_plane: COLOR_FROM_PLANE,
    canvas_util: UTIL_NEW,
    canvas_util_end: UTIL_END,
};
const LOOKUP: hudwide::Fonts = hudwide::Fonts { find_object: FIND_OBJECT, font_class: FONT_CLASS, sharp: Some(DRAWS_WITH) };
/// Where the hooks keep their `FCanvasUtil`s: after the stubs, one per font page.
const UTILS_AT: u32 = STUBS + (hudwide::BLOCK - 8 * 0xca8 - 32) as u32;

fn installed(screen: (f32, f32), box_w: f32) -> Machine {
    let mut m = machine(screen, box_w);
    assert!(hudwide::install_at(&mut m, ENGINE, R6GAME, CFG, Some(LOOKUP), STUBS).unwrap());
    m
}

/// One call of the stand-in `WrappedPrint`.
#[derive(Debug, PartialEq)]
struct Call {
    style: u32,
    font: u32,
    centre: u32,
    cur_x: f32,
    clip_x: f32,
    cur_y: f32,
    stretch_x: f32,
    text: String,
}

fn calls(m: &Machine) -> Vec<Call> {
    (0..get(m, LOG_COUNT))
        .map(|i| {
            let r = LOG + i * 256;
            let mut units = Vec::new();
            loop {
                let mut b = [0u8; 2];
                m.mem().read_bytes(r + 32 + 2 * units.len() as u32, &mut b).unwrap();
                match u16::from_le_bytes(b) {
                    0 => break,
                    u => units.push(u),
                }
            }
            Call {
                style: get(m, r),
                font: get(m, r + 4),
                centre: get(m, r + 8),
                cur_x: get_f(m, r + 12),
                clip_x: get_f(m, r + 16),
                cur_y: get_f(m, r + 20),
                stretch_x: get_f(m, r + 24),
                text: String::from_utf16(&units).unwrap(),
            }
        })
        .collect()
}

fn set_text(m: &mut Machine, text: &str) {
    let mut bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    bytes.extend([0, 0]);
    m.mem_mut().write_bytes(TEXT, &bytes).unwrap();
    put(m, TEXT_ARG, TEXT);
}

/// Draws the native HUD once with `body` as its one block: `text` in `font`, centred or not.
/// Returns what `WrappedPrint` was called with.
fn hud(m: &mut Machine, body: u32, text: &str, font: u32, centre: bool) -> Vec<Call> {
    set_text(m, text);
    put(m, BODY, body);
    put(m, FONT_ARG, font);
    put(m, CENTRE_ARG, u32::from(centre));
    put(m, LOG_COUNT, 0);
    put_f(m, CANVAS + 0x50, 0.0);
    put_f(m, CANVAS + 0x54, 0.0);
    m.call_this(DRAW_NATIVE_HUD, HUD, &[0, 0]).unwrap();
    calls(m)
}

fn stats(m: &Machine) -> hudwide::Stats {
    hudwide::stats(m).unwrap()
}

const SMALL: (f32, f32) = (640.0, 480.0);
const WIDE: (f32, f32) = (1920.0, 1080.0);

// --- the label fit ---

#[test]
fn a_label_that_fits_is_drawn_as_the_game_draws_it() {
    let mut m = installed(SMALL, 156.0);
    let got = hud(&mut m, LEFT_PRINT, "Open Door", font_at(1), true);
    assert_eq!(
        got,
        [Call { style: 1, font: font_at(1), centre: 1, cur_x: 0.0, clip_x: 156.0, cur_y: 0.0, stretch_x: 1.0, text: "Open Door".into() }]
    );
    let s = stats(&m);
    assert_eq!((s.wraps, s.refits, s.forced), (1, 0, 0));
    assert_eq!(get(&m, FIND_CALLS), 0, "nothing is looked up for a label that fits");
}

#[test]
fn a_word_wider_than_its_box_steps_the_label_down_a_size() {
    // "Grenade" is 51 units at 17pt (9 + 6 * 7), 44 at 15pt (8 + 6 * 6): only the second fits 48.
    let mut m = installed(SMALL, 48.0);
    let got = hud(&mut m, LEFT_PRINT, "Open & Grenade", font_at(3), true);
    assert_eq!(got.len(), 1, "the engine wraps it itself once every word fits: {got:?}");
    assert_eq!(got[0].font, font_at(2), "the 15pt size");
    assert_eq!(got[0].text, "Open & Grenade");
    assert_eq!((got[0].cur_x, got[0].clip_x), (0.0, 48.0));
    let s = stats(&m);
    assert_eq!((s.wraps, s.refits, s.forced), (1, 1, 0));
}

#[test]
fn the_sizes_are_looked_up_once_a_draw() {
    let mut m = installed(SMALL, 48.0);
    hud(&mut m, LEFT_PRINT, "Open & Grenade", font_at(3), true);
    assert_eq!(get(&m, FIND_CALLS), 6);
    hud(&mut m, LEFT_PRINT, "Open & Grenade", font_at(3), true);
    assert_eq!(get(&m, FIND_CALLS), 12, "and again in the next draw: a font may be gone by then");
}

#[test]
fn at_the_smallest_size_a_too_wide_word_is_drawn_whole_on_its_own_line() {
    // At 12pt "Open" is 21 units (6 + 3 * 5) and "Grenade" 36 (6 + 6 * 5); the box is 30.
    let mut m = installed(SMALL, 30.0);
    let got = hud(&mut m, LEFT_PRINT, "Open Grenade", font_at(1), true);
    let lines: Vec<&str> = got.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(lines, ["Open", "Grenade"], "one call a line, no word split");
    assert!(got.iter().all(|c| c.font == font_at(0)), "both in 12pt: {got:?}");
    assert_eq!((got[0].cur_x, got[0].clip_x), (0.0, 30.0));
    // The wide line's box grows by its overhang (6), half to each side, so it stays centred;
    // one unit more to the right, so the engine's own test lets the last glyph in.
    assert_eq!((got[1].cur_x, got[1].clip_x), (-3.0, 34.0));
    assert_eq!((got[0].cur_y, got[1].cur_y), (0.0, 14.0), "the engine moves the pen down a line");
    assert_eq!(get_f(&m, CANVAS + 0x40), 30.0, "the clip is the caller's again");
    let s = stats(&m);
    assert_eq!((s.wraps, s.refits, s.forced), (1, 1, 1));
}

#[test]
fn a_left_aligned_wide_line_grows_to_the_right_only() {
    let mut m = installed(SMALL, 30.0);
    let got = hud(&mut m, LEFT_PRINT, "Open Grenade", font_at(1), false);
    assert_eq!((got[1].cur_x, got[1].clip_x), (0.0, 37.0));
}

#[test]
fn a_font_that_is_not_a_rainbow6_size_is_never_swapped() {
    let mut m = installed(SMALL, 30.0);
    let got = hud(&mut m, LEFT_PRINT, "Open Grenade", OTHER_FONT, true);
    let lines: Vec<&str> = got.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(lines, ["Open", "Grenade"]);
    assert!(got.iter().all(|c| c.font == OTHER_FONT), "{got:?}");
    let s = stats(&m);
    assert_eq!((s.refits, s.forced), (0, 1));
}

#[test]
fn a_text_with_a_line_break_is_left_to_the_engine() {
    let mut m = installed(SMALL, 30.0);
    let got = hud(&mut m, LEFT_PRINT, "Open\nGrenade", font_at(1), true);
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].font, got[0].text.as_str()), (font_at(1), "Open\nGrenade"));
    assert_eq!(stats(&m).wraps, 0);
}

#[test]
fn a_measurement_is_fitted_like_its_draw() {
    let mut m = installed(SMALL, 48.0);
    let got = hud(&mut m, LEFT_MEASURE, "Open & Grenade", font_at(3), false);
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].style, got[0].font), (0, font_at(2)), "measured in the size it is drawn in");
    assert_eq!((get(&m, XL), get(&m, YL)), (100, 14));
}

#[test]
fn a_measurement_of_forced_lines_adds_them_up() {
    let mut m = installed(SMALL, 30.0);
    let got = hud(&mut m, LEFT_MEASURE, "Open Grenade", font_at(1), false);
    assert_eq!(got.len(), 2);
    // The widest line and the sum of the heights, as one call of the engine's would give.
    assert_eq!((get(&m, XL), get(&m, YL)), (100, 28));
}

#[test]
fn without_the_font_lookup_labels_are_not_fitted() {
    let mut m = machine(SMALL, 48.0);
    assert!(hudwide::install_at(&mut m, ENGINE, R6GAME, CFG, None, STUBS).unwrap());
    let got = hud(&mut m, LEFT_PRINT, "Open & Grenade", font_at(3), true);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].font, font_at(3));
    assert_eq!(stats(&m).wraps, 0);
}

#[test]
fn a_wrapped_print_outside_the_native_hud_is_untouched() {
    let mut m = installed(SMALL, 48.0);
    set_text(&mut m, "Open & Grenade");
    put(&mut m, LOG_COUNT, 0);
    m.call(WRAPPED_PRINTF, &[CANVAS, font_at(3), 1, TEXT]).unwrap();
    let got = calls(&m);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].font, font_at(3));
    assert_eq!(stats(&m).wraps, 0);
}

// --- moved blocks ---

/// What a right block's text gains at 1920x1080, in design units.
fn right_shift() -> f32 {
    let v = rules::View { w: WIDE.0, h: WIDE.1, hud_scale: 1.0, max_aspect: 16.0 / 9.0 };
    v.correct_x(0.0, 0.0, rules::Anchor::Right).0 / v.uniform()
}

/// The hooks work the screen out from the HUD's own factors (2.4 by 1.8, as floats), so a moved
/// position agrees with the rule's to a fraction of a unit, not to the bit.
fn near(got: f32, want: f32, what: &str) {
    assert!((got - want).abs() < 0.01, "{what}: {got} against {want}");
}

#[test]
fn a_one_line_text_of_a_right_block_moves_with_its_box() {
    let mut m = installed(WIDE, 156.0);
    let got = hud(&mut m, RIGHT_PRINT, "Open Door", font_at(1), true);
    let shift = right_shift();
    assert!(shift > 200.0, "the right blocks move at 16:9: {shift}");
    assert_eq!(got.len(), 1);
    near(got[0].cur_x, shift, "the pen");
    near(got[0].clip_x, 156.0 + shift, "the clip");
    assert_eq!(get_f(&m, CANVAS + 0x40), 156.0);
    assert_eq!(stats(&m).texts, 1);
}

#[test]
fn every_line_of_a_moved_text_moves() {
    // "Open Door" is 56 units at 14pt and fits 60; "Now" goes to a second line. The engine
    // starts a following line at the box's left edge, which is not the moved one: each line is
    // drawn by its own call, from the moved edge.
    let mut m = installed(WIDE, 60.0);
    let got = hud(&mut m, RIGHT_PRINT, "Open Door Now", font_at(1), true);
    let shift = right_shift();
    let lines: Vec<&str> = got.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(lines, ["Open Door", "Now"]);
    for c in &got {
        near(c.cur_x, shift, "a line's pen");
        near(c.clip_x, 60.0 + shift, "a line's clip");
        assert_eq!(c.font, font_at(1), "{c:?}");
    }
    let s = stats(&m);
    assert_eq!((s.refits, s.forced), (0, 0));
}

#[test]
fn at_4_3_a_two_line_text_is_one_call_as_in_the_game() {
    let mut m = installed(SMALL, 60.0);
    let got = hud(&mut m, RIGHT_PRINT, "Open Door Now", font_at(1), true);
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].cur_x, got[0].clip_x, got[0].text.as_str()), (0.0, 60.0, "Open Door Now"));
}

// --- engine text (the message lists, the kill feed) ---

/// The scale of engine text at 1920x1080: the height's ratio to 480.
const S: f32 = 2.25;

fn worker_saw(m: &Machine) -> ([f32; 6], [i32; 2]) {
    let f: Vec<f32> = (0..6).map(|i| get_f(m, WORKER_SAW + 4 * i)).collect();
    (f.try_into().unwrap(), [get(m, WORKER_SAW + 24) as i32, get(m, WORKER_SAW + 28) as i32])
}

/// A whole canvas of `screen` pixels: the clip is the screen, the origin 0.
fn whole_canvas(m: &mut Machine, screen: (f32, f32)) {
    put_f(m, CANVAS + 0x40, screen.0);
    put_f(m, CANVAS + 0x44, screen.1);
    put_f(m, CANVAS + 0x38, 0.0);
    put_f(m, CANVAS + 0x3c, 0.0);
}

/// One text draw at (`x`, `y`) pixels from the code at `from`; returns the width it got back.
fn draws(m: &mut Machine, from: u32, x: i32, y: i32) -> i32 {
    set_text(m, "Tango down");
    put(m, FONT_ARG, OTHER_FONT);
    put(m, X_ARG, x as u32);
    put(m, Y_ARG, y as u32);
    put(m, WORKER_COUNT, 0);
    m.call(from, &[]).unwrap();
    assert_eq!(get(m, WORKER_COUNT), 1);
    get(m, RESULT) as i32
}

#[test]
fn engine_text_is_drawn_at_the_height_s_scale() {
    let mut m = installed(WIDE, 156.0);
    whole_canvas(&mut m, WIDE);
    let width = draws(&mut m, ENGINE_DRAWS, 4, 100);
    let (canvas, at) = worker_saw(&m);
    // Stretched by the scale; the clip, the position and the origin in the stretched units,
    // the position's remainder in the origin (4 / 2.25 = 1.78, 100 / 2.25 = 44.44).
    near(canvas[0], S, "stretch x");
    near(canvas[1], S, "stretch y");
    near(canvas[2], 1920.0 / S, "clip x");
    near(canvas[3], 1080.0 / S, "clip y");
    assert_eq!(at, [1, 44]);
    near(canvas[4], 4.0 / S - 1.0, "origin x");
    near(canvas[5], 100.0 / S - 44.0, "origin y");
    assert_eq!(width, 112, "the width comes back in pixels (50 * 2.25)");
    // The canvas is the caller's again.
    for (field, want) in [(0x94, 1.0), (0x98, 1.0), (0x40, 1920.0), (0x44, 1080.0), (0x38, 0.0), (0x3c, 0.0)] {
        assert_eq!(get_f(&m, CANVAS + field), want, "canvas +{field:#x} after the draw");
    }
    assert_eq!(stats(&m).engine_texts, 1);
}

#[test]
fn the_same_draw_from_other_code_is_untouched() {
    let mut m = installed(WIDE, 156.0);
    whole_canvas(&mut m, WIDE);
    let width = draws(&mut m, OTHER_DRAWS, 4, 100);
    let (canvas, at) = worker_saw(&m);
    assert_eq!((canvas, at, width), ([1.0, 1.0, 1920.0, 1080.0, 0.0, 0.0], [4, 100], 50));
    assert_eq!(stats(&m).engine_texts, 0);
}

#[test]
fn at_640x480_engine_text_is_untouched() {
    let mut m = installed(SMALL, 156.0);
    whole_canvas(&mut m, SMALL);
    let width = draws(&mut m, ENGINE_DRAWS, 4, 100);
    let (canvas, at) = worker_saw(&m);
    assert_eq!((canvas, at, width), ([1.0, 1.0, 640.0, 480.0, 0.0, 0.0], [4, 100], 50));
}

#[test]
fn an_engine_measurement_comes_back_in_pixels() {
    let mut m = installed(WIDE, 156.0);
    // The message lists' clip is narrower than the screen: a measurement is scaled all the same.
    put_f(&mut m, CANVAS + 0x40, 900.0);
    put_f(&mut m, CANVAS + 0x44, 1080.0);
    set_text(&mut m, " ");
    put(&mut m, FONT_ARG, OTHER_FONT);
    put(&mut m, LOG_COUNT, 0);
    m.call(ENGINE_MEASURES, &[]).unwrap();
    let got = calls(&m);
    assert_eq!(got.len(), 1);
    near(got[0].stretch_x, S, "stretch during the measurement");
    near(got[0].clip_x, 900.0 / S, "clip during the measurement");
    // The stand-in gives 100 by 14 in its own units.
    assert_eq!((get(&m, XL), get(&m, YL)), (225, 31));
    assert_eq!((get_f(&m, CANVAS + 0x94), get_f(&m, CANVAS + 0x40)), (1.0, 900.0));
    // The pen it left (one line down) is in pixels too.
    near(get_f(&m, CANVAS + 0x54), 14.0 * S, "the pen's height after");
}

#[test]
fn an_engine_wrapped_print_scales_on_a_whole_unstretched_canvas_only() {
    let mut m = installed(WIDE, 156.0);
    whole_canvas(&mut m, WIDE);
    set_text(&mut m, "Server message");
    put(&mut m, FONT_ARG, OTHER_FONT);
    put(&mut m, LOG_COUNT, 0);
    m.call(ENGINE_PRINTS, &[]).unwrap();
    let whole = calls(&m);
    near(whole[0].stretch_x, S, "stretch on a whole canvas");
    near(whole[0].clip_x, 1920.0 / S, "clip on a whole canvas");

    // A clipped canvas is some other layout's: left as it is.
    put_f(&mut m, CANVAS + 0x40, 156.0);
    put_f(&mut m, CANVAS + 0x50, 0.0);
    put(&mut m, LOG_COUNT, 0);
    m.call(ENGINE_PRINTS, &[]).unwrap();
    let clipped = calls(&m);
    assert_eq!((clipped[0].stretch_x, clipped[0].clip_x), (1.0, 156.0));
}

/// Runs the message wrap test's site with a line `width` wide; returns the width it tested and
/// whether the line was found too wide.
fn wrap_test(m: &mut Machine, width: u32) -> (u32, bool) {
    put(m, WRAP_OVER, 0);
    m.cpu_mut().gpr[1] = width;
    m.cpu_mut().gpr[5] = FRAME;
    m.call(MESSAGE_WRAP, &[]).unwrap();
    (get(m, WRAP_WIDTH), get(m, WRAP_OVER) == 1)
}

#[test]
fn a_new_message_wraps_at_the_scaled_width() {
    // 900 units of glyphs are 2025 pixels when drawn at 2.25: too wide for 1920.
    let mut m = installed(WIDE, 156.0);
    assert_eq!(wrap_test(&mut m, 900), (2025, true));
    assert_eq!(wrap_test(&mut m, 800), (1800, false));
    // At 640x480 the test is the game's own.
    let mut m = installed(SMALL, 156.0);
    assert_eq!(wrap_test(&mut m, 600), (600, false));
    assert_eq!(wrap_test(&mut m, 700), (700, true));
}

/// Runs the message lists' clip site with `width` about to be pushed; returns what SetClip got.
fn clip_pushed(m: &mut Machine, width: u32) -> u32 {
    let cpu = m.cpu_mut();
    cpu.gpr[0] = width;
    cpu.gpr[3] = VIEWPORT;
    cpu.gpr[6] = VTABLE;
    cpu.gpr[7] = CANVAS;
    m.call(MESSAGE_CLIP, &[]).unwrap();
    get(m, CLIP_PUSHED)
}

#[test]
fn the_message_lists_show_no_more_text_than_at_4_3() {
    // At 1920x1080 the 4:3 screen of that height is 1440 wide: three quarters of the clip, less
    // the part of the 4-pixel left margin the scale does not cover ((4 - 1) * 2.25).
    let mut m = installed(WIDE, 156.0);
    assert_eq!(clip_pushed(&mut m, 1440), 1073);
    // At 640x480 the clip is the game's own.
    let mut m = installed(SMALL, 156.0);
    assert_eq!(clip_pushed(&mut m, 480), 480);
}

// --- sharp text ---

/// One tile the stand-in `FCanvasUtil::DrawTile` got.
#[derive(Debug)]
struct Tile {
    util: u32,
    /// x0, y0, x1, y1 (pixels), u1, v1, u2, v2 (texels), z.
    f: [f32; 9],
    material: u32,
    colour: u32,
}

fn tiles(m: &Machine) -> Vec<Tile> {
    (0..get(m, TILE_COUNT))
        .map(|i| {
            let r = TILE_LOG + i * 48;
            let f: Vec<f32> = (0..9).map(|k| get_f(m, r + 4 + 4 * k)).collect();
            Tile { util: get(m, r), f: f.try_into().unwrap(), material: get(m, r + 40), colour: get(m, r + 44) }
        })
        .collect()
}

/// The canvas as the native HUD has it at 1920x1080: whole, stretched 1.8 both ways.
fn hud_canvas(m: &mut Machine) {
    whole_canvas(m, WIDE);
    put_f(m, CANVAS + 0x94, 1.8);
    put_f(m, CANVAS + 0x98, 1.8);
}

/// One draw of `text` in `font` at (`x`, `y`) from the code at `from`; returns the width it got
/// back, the tiles drawn and how often the game's own worker ran.
fn text_draw(m: &mut Machine, from: u32, text: &str, font: u32, x: i32, y: i32) -> (i32, Vec<Tile>, u32) {
    set_text(m, text);
    put(m, FONT_ARG, font);
    put(m, X_ARG, x as u32);
    put(m, Y_ARG, y as u32);
    for count in [WORKER_COUNT, TILE_COUNT, UTIL_NEWS, UTIL_ENDS] {
        put(m, count, 0);
    }
    m.call(from, &[]).unwrap();
    (get(m, RESULT) as i32, tiles(m), get(m, WORKER_COUNT))
}

/// The 36pt size's glyphs are drawn at this proportion on 14pt cells: the cap height of 14pt
/// (rows 3 to 11) over that of 36pt (rows 7 to 28).
const RATIO: f32 = 8.0 / 21.0;

fn near_all(got: &[f32], want: &[f32], what: &str) {
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        near(*g, *w, &format!("{what} [{i}]"));
    }
}

#[test]
fn enlarged_text_is_drawn_from_a_larger_size_on_its_own_cells() {
    let mut m = installed(WIDE, 156.0);
    hud_canvas(&mut m);
    let (width, got, worker) = text_draw(&mut m, OTHER_DRAWS, "Ab", font_at(1), 10, 20);
    assert_eq!(worker, 0, "the game's worker is not asked");
    assert_eq!(width, 14, "the advances are the 14pt font's (8 + 6)");
    assert_eq!(got.len(), 2);
    // 14pt at 1.8 is 25.2 pixels tall: the smallest size at least that tall is 36pt.
    let big = font_at(5);
    for t in &got {
        assert_eq!((t.material, t.colour, t.util), (material(big, 1), COLOUR, UTILS_AT + 0xca8), "{t:?}");
    }
    // 'A' is 8 wide in 14pt and 20 by 36 in 36pt: centred on its cell, its baseline on the
    // 14pt baseline (a third of a unit down), all times the stretch.
    let (left, top) = (10.0 + (8.0 - 20.0 * RATIO) / 2.0, 20.0 + 1.0 / 3.0);
    near_all(&got[0].f[..4], &[left * 1.8, top * 1.8, (left + 20.0 * RATIO) * 1.8, (top + 36.0 * RATIO) * 1.8], "A");
    // Its texels: slot 1 of page 1, 20 by 36.
    near_all(&got[0].f[4..], &[1.0, 40.0, 21.0, 76.0, 0.0], "A's texels");
    // 'b' is 6 wide in 14pt and 15 in 36pt, one 'A' further on.
    let left = 18.0 + (6.0 - 15.0 * RATIO) / 2.0;
    near_all(&got[1].f[..2], &[left * 1.8, top * 1.8], "b");
    near_all(&got[1].f[4..8], &[34.0, 40.0, 49.0, 76.0], "b's texels");
    // One FCanvasUtil per page of the larger font, the first one flagged, each ended.
    assert_eq!((get(&m, UTIL_NEWS), get(&m, UTIL_ENDS)), (4, 4));
    for i in 0..4 {
        let r = UTIL_LOG + i * 16;
        assert_eq!(
            (get(&m, r), get(&m, r + 4), get(&m, r + 8), get(&m, r + 12)),
            (UTILS_AT + i * 0xca8, VIEWPORT, RENDER_INTERFACE, u32::from(i == 0))
        );
    }
    assert_eq!(stats(&m).sharp_draws, 1);
    assert_eq!(get(&m, ROOT_CALLS), 7, "the six sizes and the small font are rooted once found");
    text_draw(&mut m, OTHER_DRAWS, "Ab", font_at(1), 10, 20);
    assert_eq!(get(&m, ROOT_CALLS), 7);
}

#[test]
fn text_at_its_own_size_is_the_game_s() {
    let mut m = installed(WIDE, 156.0);
    whole_canvas(&mut m, WIDE);
    let (width, got, worker) = text_draw(&mut m, OTHER_DRAWS, "Ab", font_at(1), 10, 20);
    assert_eq!((width, got.len(), worker), (50, 0, 1));
    assert_eq!(get(&m, FIND_CALLS), 0, "nothing is looked up for it");
}

#[test]
fn a_measurement_and_a_hot_key_text_are_the_game_s() {
    let mut m = installed(WIDE, 156.0);
    hud_canvas(&mut m);
    // Style 0 measures only.
    m.mem_mut().write_bytes(CANVAS + 0x5c, &[0]).unwrap();
    let (_, got, worker) = text_draw(&mut m, OTHER_DRAWS, "Ab", font_at(1), 10, 20);
    assert_eq!((got.len(), worker), (0, 1));
    // An ampersand underlines the next glyph when the caller asks for hot keys.
    m.mem_mut().write_bytes(CANVAS + 0x5c, &[1]).unwrap();
    put(&mut m, HOT_KEYS_ARG, 1);
    let (_, got, worker) = text_draw(&mut m, OTHER_DRAWS, "A&b", font_at(1), 10, 20);
    assert_eq!((got.len(), worker), (0, 1));
    // Without hot keys an ampersand is a glyph like any other.
    put(&mut m, HOT_KEYS_ARG, 0);
    let (_, got, worker) = text_draw(&mut m, OTHER_DRAWS, "A&b", font_at(1), 10, 20);
    assert_eq!((got.len(), worker), (3, 0));
}

#[test]
fn a_font_that_is_not_a_rainbow6_size_is_the_game_s() {
    let mut m = installed(WIDE, 156.0);
    hud_canvas(&mut m);
    let (_, got, worker) = text_draw(&mut m, OTHER_DRAWS, "Ab", OTHER_FONT, 10, 20);
    assert_eq!((got.len(), worker), (0, 1));
}

#[test]
fn clipped_sharp_text_is_cropped_with_its_texels() {
    let mut m = installed(WIDE, 156.0);
    hud_canvas(&mut m);
    // The clip ends inside the 'A' (its right edge is at 17.8) and before the 'b'.
    put_f(&mut m, CANVAS + 0x40, 15.0);
    let (width, got, _) = text_draw(&mut m, OTHER_DRAWS, "Ab", font_at(1), 10, 20);
    assert_eq!(got.len(), 1, "the 'b' is outside: {got:?}");
    near(got[0].f[2], 15.0 * 1.8, "A's right edge");
    let cut = 10.0 + (8.0 - 20.0 * RATIO) / 2.0 + 20.0 * RATIO - 15.0;
    near(got[0].f[6], 21.0 - cut / RATIO, "A's right texel");
    assert_eq!(width, 14, "the width is the whole string's");
}

#[test]
fn engine_text_is_scaled_and_sharp() {
    let mut m = installed(WIDE, 156.0);
    whole_canvas(&mut m, WIDE);
    let (width, got, worker) = text_draw(&mut m, ENGINE_DRAWS, "Ab", font_at(1), 4, 100);
    assert_eq!(worker, 0);
    assert_eq!(width, 31, "14 units at 2.25");
    assert_eq!(got.len(), 2);
    // 14pt at 2.25 is 31.5 pixels tall: 36pt again. The position is 4 pixels: one whole unit
    // and the rest in the origin.
    assert_eq!(got[0].material, material(font_at(5), 1));
    let left = 1.0 + (4.0 / S - 1.0) + (8.0 - 20.0 * RATIO) / 2.0;
    near(got[0].f[0], left * S, "A's left edge");
    let s = stats(&m);
    assert_eq!((s.engine_texts, s.sharp_draws), (1, 1));
}

#[test]
fn without_the_engine_s_functions_enlarged_text_is_the_game_s() {
    let mut m = machine(WIDE, 156.0);
    let lookup = hudwide::Fonts { sharp: None, ..LOOKUP };
    assert!(hudwide::install_at(&mut m, ENGINE, R6GAME, CFG, Some(lookup), STUBS).unwrap());
    hud_canvas(&mut m);
    let (_, got, worker) = text_draw(&mut m, OTHER_DRAWS, "Ab", font_at(1), 10, 20);
    assert_eq!((got.len(), worker), (0, 1));
}

#[test]
fn a_size_that_is_not_loaded_is_not_used() {
    let mut m = installed(WIDE, 156.0);
    hud_canvas(&mut m);
    // No 36pt and no 22pt: 17pt is the largest there is, and it is used though it is enlarged.
    put(&mut m, FONT_TABLE + 36 * 4, 0);
    put(&mut m, FONT_TABLE + 22 * 4, 0);
    let (_, got, worker) = text_draw(&mut m, OTHER_DRAWS, "Ab", font_at(1), 10, 20);
    assert_eq!(worker, 0);
    assert_eq!(got[0].material, material(font_at(3), 1));
}

#[test]
fn the_small_font_is_the_14pt_size_where_engine_text_is_enlarged() {
    let mut m = installed(WIDE, 156.0);
    m.call_this(CANVAS_UPDATE, CANVAS, &[]).unwrap();
    assert_eq!((get(&m, CANVAS + 0x2c), get(&m, CANVAS + 0x74)), (font_at(1), font_at(1)));
    // At 640x480 the canvas keeps the font the game gave it.
    let mut m = installed(SMALL, 156.0);
    m.call_this(CANVAS_UPDATE, CANVAS, &[]).unwrap();
    assert_eq!((get(&m, CANVAS + 0x2c), get(&m, CANVAS + 0x74)), (SMALL_FONT, SMALL_FONT));
}

// --- clean edges on enlarged tiles ---

const MATERIAL: u32 = 0x4444_0000;

/// Draws one tile from the code at `from`: screen corners, texel corners, the material and an
/// angle (for a turned tile). Returns the tiles the engine's `DrawTile` got.
fn tile_draw(m: &mut Machine, from: u32, screen: [f32; 4], texels: [f32; 4], material: u32, angle: f32) -> Vec<Tile> {
    for (i, v) in screen.into_iter().chain(texels).chain([0.25]).enumerate() {
        put_f(m, TILE_ARGS + 4 * i as u32, v);
    }
    put(m, TILE_ARGS + 36, material);
    put(m, TILE_ARGS + 40, COLOUR);
    put_f(m, TILE_ARGS + 44, angle);
    // The frame's canvas update tells the hooks the screen's size.
    m.call_this(CANVAS_UPDATE, CANVAS, &[]).unwrap();
    put(m, TILE_COUNT, 0);
    put(m, TURNED_COUNT, 0);
    m.call(from, &[]).unwrap();
    tiles(m)
}

#[test]
fn at_640x480_an_enlarged_tile_is_the_game_s() {
    let mut m = installed(SMALL, 156.0);
    let got = tile_draw(&mut m, TILE_FROM_ANYWHERE, [0.0, 0.0, 64.0, 32.0], [0.0, 0.0, 32.0, 16.0], MATERIAL, 0.0);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].f, [0.0, 0.0, 64.0, 32.0, 0.0, 0.0, 32.0, 16.0, 0.25]);
    assert_eq!(stats(&m).splits, 0);
}

#[test]
fn an_enlarged_tile_is_drawn_as_pieces_with_clamped_edges() {
    let mut m = installed(WIDE, 156.0);
    // 32 by 16 texels drawn twice their size.
    let got = tile_draw(&mut m, TILE_FROM_ANYWHERE, [0.0, 0.0, 64.0, 32.0], [0.0, 0.0, 32.0, 16.0], MATERIAL, 0.0);
    assert_eq!(got.len(), 9, "three by three, and no piece is split again");
    // A one-pixel strip along each edge, sampled at the edge texel's centre; the middle stays
    // half a texel inside.
    assert_eq!(got[0].f, [0.0, 0.0, 1.0, 1.0, 0.5, 0.5, 0.5, 0.5, 0.25]);
    assert_eq!(got[4].f, [1.0, 1.0, 63.0, 31.0, 0.5, 0.5, 31.5, 15.5, 0.25]);
    assert_eq!(got[8].f, [63.0, 31.0, 64.0, 32.0, 31.5, 15.5, 31.5, 15.5, 0.25]);
    for t in &got {
        assert_eq!((t.util, t.material, t.colour), (UTIL, MATERIAL, COLOUR), "{t:?}");
    }
    assert_eq!(stats(&m).splits, 1);
}

#[test]
fn a_tile_at_its_own_size_is_drawn_once_as_it_is() {
    let mut m = installed(WIDE, 156.0);
    let got = tile_draw(&mut m, TILE_FROM_ANYWHERE, [10.0, 20.0, 42.0, 36.0], [0.0, 0.0, 32.0, 16.0], MATERIAL, 0.0);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].f, [10.0, 20.0, 42.0, 36.0, 0.0, 0.0, 32.0, 16.0, 0.25]);
    assert_eq!(stats(&m).splits, 0);
}

#[test]
fn a_one_texel_tile_samples_its_texel_s_centre() {
    // A flat colour stretched over a bar: one piece, the texel's centre on both axes.
    let mut m = installed(WIDE, 156.0);
    let got = tile_draw(&mut m, TILE_FROM_ANYWHERE, [0.0, 0.0, 100.0, 8.0], [5.0, 7.0, 6.0, 8.0], MATERIAL, 0.0);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].f, [0.0, 0.0, 100.0, 8.0, 5.5, 7.5, 5.5, 7.5, 0.25]);
}

#[test]
fn glyphs_and_tiles_without_a_material_keep_their_texels() {
    let mut m = installed(WIDE, 156.0);
    let (screen, texels) = ([0.0, 0.0, 64.0, 32.0], [0.0, 0.0, 32.0, 16.0]);
    let glyph = tile_draw(&mut m, TILE_FROM_GLYPH_SITE, screen, texels, MATERIAL, 0.0);
    assert_eq!(glyph.len(), 1);
    assert_eq!(glyph[0].f[4..8], texels);
    let bare = tile_draw(&mut m, TILE_FROM_ANYWHERE, screen, texels, 0, 0.0);
    assert_eq!(bare.len(), 1);
    assert_eq!(bare[0].f[4..8], texels);
}

#[test]
fn a_turned_tile_is_split_only_when_it_is_not_turned() {
    let mut m = installed(WIDE, 156.0);
    let (screen, texels) = ([0.0, 0.0, 64.0, 32.0], [0.0, 0.0, 32.0, 16.0]);
    tile_draw(&mut m, TURNED_TILE, screen, texels, MATERIAL, 0.0);
    assert_eq!(get(&m, TURNED_COUNT), 9);
    tile_draw(&mut m, TURNED_TILE, screen, texels, MATERIAL, 0.5);
    assert_eq!(get(&m, TURNED_COUNT), 1, "pieces would each turn about their own centre");
}

// --- another build ---

fn bytes(m: &Machine, at: u32) -> [u8; 8] {
    let mut b = [0u8; 8];
    m.mem().read_bytes(at, &mut b).unwrap();
    b
}

const SITES: [u32; 19] = [
    EXEC_USE_VIRTUAL_SIZE,
    USE_VIRTUAL_SIZE,
    EXEC_DRAW_TILE,
    EXEC_STR_LEN,
    EXEC_DRAW_TEXT,
    CANVAS_UPDATE,
    WORKER,
    MESSAGE_CLIP,
    MESSAGE_WRAP,
    DRAW_NATIVE_HUD,
    WAYPOINT_STRETCH,
    WAYPOINT_LABEL,
    SET_STRETCH,
    DRAW_TILE,
    DRAW_TILE_ROTATED,
    DRAW_STRING,
    WRAPPED_PRINT,
    WRAPPED_STRLENF,
    WRAPPED_PRINTF,
];

/// A change made to a test machine before the hooks are installed.
type Change = Box<dyn Fn(&mut Machine)>;

#[test]
fn another_build_or_other_code_at_a_site_is_not_hooked() {
    let mut changes: Vec<(String, Change)> = vec![
        ("R6Game's header".into(), Box::new(|m: &mut Machine| synth412::restamp(m.mem_mut(), R6GAME))),
        ("Engine's header".into(), Box::new(|m: &mut Machine| synth412::restamp(m.mem_mut(), ENGINE))),
    ];
    for site in SITES {
        // A `ret` where the site's first instruction was.
        changes.push((format!("other code at {site:#x}"), Box::new(move |m: &mut Machine| m.mem_mut().write_bytes(site, &[0xC3]).unwrap())));
    }
    for (what, change) in &changes {
        let mut m = machine(SMALL, 156.0);
        change(&mut m);
        let before: Vec<[u8; 8]> = SITES.iter().map(|&s| bytes(&m, s)).collect();
        assert!(!hudwide::install_at(&mut m, ENGINE, R6GAME, CFG, Some(LOOKUP), STUBS).unwrap(), "{what}");
        let after: Vec<[u8; 8]> = SITES.iter().map(|&s| bytes(&m, s)).collect();
        assert_eq!(after, before, "{what}: nothing is patched");
        assert!(hudwide::stats(&m).is_none(), "{what}");
    }
}

#[test]
fn another_font_layout_keeps_the_hud_fix_and_drops_the_label_fit() {
    let mut m = machine(SMALL, 48.0);
    // The glyph-size helper reads the characters per page from another offset.
    let mut other = glyph_size();
    let at = other.windows(2).position(|w| w == [0x4b, 0x2c]).expect("mov ecx, [ebx+0x2c]");
    other[at + 1] = 0x28;
    m.mem_mut().write_bytes(GLYPH_SIZE, &other).unwrap();
    assert!(hudwide::install_at(&mut m, ENGINE, R6GAME, CFG, Some(LOOKUP), STUBS).unwrap());
    let got = hud(&mut m, LEFT_PRINT, "Open & Grenade", font_at(3), true);
    assert_eq!(got[0].font, font_at(3));
    assert_eq!(stats(&m).wraps, 0);
}

#[test]
fn the_status_line_counts_the_fitted_labels() {
    let mut m = installed(SMALL, 48.0);
    hud(&mut m, LEFT_PRINT, "Open & Grenade", font_at(3), true);
    assert!(hudwide::status_line(&m).contains("1 label refitted"), "{}", hudwide::status_line(&m));
}

// --- the stock script pieces and the stock rose ---

/// Runs a script native for `obj` running `func`.
fn native(m: &mut Machine, at: u32, func: u32, obj: u32) {
    put(m, SFRAME + 4, func);
    put(m, SFRAME + 8, obj);
    m.call_this(at, CANVAS, &[SFRAME, 0]).unwrap();
}

/// `UseVirtualSize(bUse, x, y)` from a script native; what the engine function got.
fn virtual_size(m: &mut Machine, func: u32, obj: u32, b_use: bool, x: f32, y: f32) -> (u32, f32, f32) {
    put(m, VS_ARGS, u32::from(b_use));
    put_f(m, VS_ARGS + 4, x);
    put_f(m, VS_ARGS + 8, y);
    native(m, EXEC_USE_VIRTUAL_SIZE, func, obj);
    (get(m, VS_SAW), get_f(m, VS_SAW + 4), get_f(m, VS_SAW + 8))
}

#[test]
fn a_stock_script_s_virtual_space_is_widened_to_the_screen() {
    let mut m = installed(WIDE, 156.0);
    let got = virtual_size(&mut m, FUNC_STOCK, OBJ_STOCK, true, 640.0, 480.0);
    assert_eq!(got.0, 1);
    near(got.1, 480.0 * 1920.0 / 1080.0, "width");
    near(got.2, 480.0, "height");
    // No size given: the canvas's own virtual height.
    let got = virtual_size(&mut m, FUNC_STOCK, OBJ_STOCK, true, 0.0, 0.0);
    near(got.1, 600.0 * 1920.0 / 1080.0, "width");
    near(got.2, 600.0, "height");
    assert_eq!(stats(&m).widened, 2);
}

#[test]
fn a_mod_s_virtual_space_is_its_own() {
    let mut m = installed(WIDE, 156.0);
    // Our page running its own function, and running the stock function it inherits.
    for func in [FUNC_MOD, FUNC_STOCK] {
        assert_eq!(virtual_size(&mut m, func, OBJ_MOD, true, 640.0, 480.0), (1, 640.0, 480.0));
    }
    assert_eq!(stats(&m).widened, 0);
}

#[test]
fn at_4_3_a_virtual_space_keeps_its_size() {
    let mut m = installed(SMALL, 156.0);
    assert_eq!(virtual_size(&mut m, FUNC_STOCK, OBJ_STOCK, true, 640.0, 480.0), (1, 640.0, 480.0));
}

/// The rose's tile [x0, y0, x1, y1] drawn for `obj` (in viewport pixels: no virtual size).
fn rose_tile(m: &mut Machine, obj: u32, screen: [f32; 4]) -> Vec<Tile> {
    virtual_size(m, FUNC_STOCK, obj, false, 0.0, 0.0);
    for (i, v) in screen.into_iter().chain([0.0, 0.0, 32.0, 32.0, 0.25]).enumerate() {
        put_f(m, TILE_ARGS + 4 * i as u32, v);
    }
    put(m, TILE_ARGS + 36, MATERIAL);
    put(m, TILE_ARGS + 40, COLOUR);
    m.call_this(CANVAS_UPDATE, CANVAS, &[]).unwrap();
    put(m, TILE_COUNT, 0);
    native(m, EXEC_DRAW_TILE, FUNC_STOCK, obj);
    tiles(m)
}

#[test]
fn the_stock_rose_s_tiles_are_squeezed_to_the_4_3_middle() {
    let mut m = installed(WIDE, 156.0);
    let got = rose_tile(&mut m, OBJ_STOCK, [960.0, 540.0, 1200.0, 700.0]);
    // 1440 of 1920 wide: x * 0.75 + 240; the clean-edge pieces span the same box.
    let (x0, x1) = (got.iter().map(|t| t.f[0]).fold(f32::MAX, f32::min), got.iter().map(|t| t.f[2]).fold(f32::MIN, f32::max));
    let (y0, y1) = (got.iter().map(|t| t.f[1]).fold(f32::MAX, f32::min), got.iter().map(|t| t.f[3]).fold(f32::MIN, f32::max));
    near(x0, 960.0, "x0");
    near(x1, 1140.0, "x1");
    near(y0, 540.0, "y0");
    near(y1, 700.0, "y1");
    assert!(stats(&m).rose_tiles > 0);
}

#[test]
fn a_page_that_extends_the_rose_is_left_alone() {
    let mut m = installed(WIDE, 156.0);
    let got = rose_tile(&mut m, OBJ_MOD, [960.0, 540.0, 1200.0, 700.0]);
    let x1 = got.iter().map(|t| t.f[2]).fold(f32::MIN, f32::max);
    near(x1, 1200.0, "x1");
    assert_eq!(stats(&m).rose_tiles, 0);
}

#[test]
fn the_rose_s_centre_icon_in_a_virtual_space_is_not_squeezed() {
    let mut m = installed(WIDE, 156.0);
    virtual_size(&mut m, FUNC_STOCK, OBJ_STOCK, true, 0.0, 0.0);
    for (i, v) in [960.0f32, 540.0, 1200.0, 700.0, 0.0, 0.0, 32.0, 32.0, 0.25].into_iter().enumerate() {
        put_f(&mut m, TILE_ARGS + 4 * i as u32, v);
    }
    put(&mut m, TILE_ARGS + 36, MATERIAL);
    put(&mut m, TILE_COUNT, 0);
    native(&mut m, EXEC_DRAW_TILE, FUNC_STOCK, OBJ_STOCK);
    assert_eq!(stats(&m).rose_tiles, 0);
}

/// The rose's label `text` drawn centred in the box at `org` (pixels) `clip` wide.
fn rose_label(m: &mut Machine, obj: u32, text: &str, org: (f32, f32), clip: f32) -> Vec<Call> {
    virtual_size(m, FUNC_STOCK, obj, false, 0.0, 0.0);
    set_text(m, text);
    put(m, FONT_ARG, font_at(1));
    put(m, CENTRE_ARG, 1);
    put(m, LOG_COUNT, 0);
    put_f(m, CANVAS + 0x38, org.0);
    put_f(m, CANVAS + 0x3c, org.1);
    put_f(m, CANVAS + 0x40, clip);
    put_f(m, CANVAS + 0x50, 0.0);
    put_f(m, CANVAS + 0x54, 0.0);
    native(m, EXEC_DRAW_TEXT, FUNC_STOCK, obj);
    calls(m)
}

#[test]
fn a_stock_rose_label_is_drawn_at_the_hud_s_scale_in_its_squeezed_box() {
    let mut m = installed(WIDE, 156.0);
    let got = rose_label(&mut m, OBJ_STOCK, "Team Move To", (900.0, 400.0), 200.0);
    assert_eq!(got.len(), 1);
    let k = 1080.0 / 480.0;
    near(got[0].stretch_x, k, "stretch");
    near(got[0].clip_x, 200.0 * 0.75 / k, "clip");
    near(get_f(&m, LOG + ORG_SEEN), (900.0 * 0.75 + 240.0) / k, "origin");
    // The canvas is the game's again after the draw.
    near(get_f(&m, CANVAS + 0x38), 900.0, "origin after");
    near(get_f(&m, CANVAS + 0x40), 200.0, "clip after");
    assert_eq!(stats(&m).rose_texts, 1);
}

#[test]
fn a_page_label_that_extends_the_rose_is_left_alone() {
    let mut m = installed(WIDE, 156.0);
    let got = rose_label(&mut m, OBJ_MOD, "Team Move To", (900.0, 400.0), 200.0);
    near(got[0].stretch_x, 1.0, "stretch");
    near(got[0].clip_x, 200.0, "clip");
    near(get_f(&m, LOG + ORG_SEEN), 900.0, "origin");
    assert_eq!(stats(&m).rose_texts, 0);
}

#[test]
fn a_stock_rose_label_is_measured_in_the_box_it_is_drawn_in() {
    let mut m = installed(WIDE, 156.0);
    virtual_size(&mut m, FUNC_STOCK, OBJ_STOCK, false, 0.0, 0.0);
    set_text(&mut m, "Team Move To");
    put(&mut m, FONT_ARG, font_at(1));
    put(&mut m, LOG_COUNT, 0);
    put_f(&mut m, CANVAS + 0x40, 200.0);
    native(&mut m, EXEC_STR_LEN, FUNC_STOCK, OBJ_STOCK);
    let got = calls(&m);
    let k = 1080.0 / 480.0;
    near(got[0].clip_x, 200.0 * 0.75 / k, "clip");
    near(got[0].stretch_x, k, "stretch");
    // The stand-in measures 100 x LINE units: handed back in pixels.
    assert_eq!(get(&m, XL), (100.0 * k) as u32);
    near(get_f(&m, CANVAS + 0x40), 200.0, "clip after");
}

#[test]
fn at_640x480_the_rose_is_the_game_s() {
    let mut m = installed(SMALL, 156.0);
    let got = rose_label(&mut m, OBJ_STOCK, "Team Move To", (300.0, 200.0), 90.0);
    near(got[0].stretch_x, 1.0, "stretch");
    near(got[0].clip_x, 90.0, "clip");
    near(get_f(&m, LOG + ORG_SEEN), 300.0, "origin");
    let tile = rose_tile(&mut m, OBJ_STOCK, [300.0, 200.0, 340.0, 240.0]);
    assert_eq!(tile.len(), 1);
    assert_eq!(&tile[0].f[..4], &[300.0, 200.0, 340.0, 240.0]);
}

#[test]
fn a_native_left_to_the_game_runs_with_its_own_registers() {
    for at in [EXEC_DRAW_TILE, EXEC_DRAW_TEXT, EXEC_STR_LEN] {
        // A fresh machine: the page's class is first looked up in the native's own hook.
        let mut m = installed(WIDE, 156.0);
        set_text(&mut m, "Team Move To");
        put(&mut m, NATIVE_THIS, 0);
        // The hooks look the page's class up (a call into the engine) before they let it pass.
        native(&mut m, at, FUNC_MOD, OBJ_MOD);
        assert_eq!(get(&m, NATIVE_THIS), CANVAS, "{at:#x}: this");
    }
}

// --- round overlays ---

const FULL_HD: [f32; 4] = [0.0, 0.0, 1920.0, 1080.0];
const OVERLAY_TEXELS: [f32; 4] = [0.0, 0.0, 511.0, 511.0];
const BLACK: u32 = 0xff00_0000;

#[test]
fn a_scope_mask_is_confined_to_4_3_with_black_strips_beside_it() {
    let mut m = installed(WIDE, 156.0);
    let got = tile_draw(&mut m, SCOPE_MASK_SITE, FULL_HD, OVERLAY_TEXELS, BLEND_INV, 0.0);
    assert_eq!(got.len(), 3, "two strips, then the overlay");
    near_all(&got[0].f[..4], &[0.0, 0.0, 240.0, 1080.0], "left strip");
    near_all(&got[1].f[..4], &[1680.0, 0.0, 1920.0, 1080.0], "right strip");
    for strip in &got[..2] {
        assert_eq!((strip.colour, strip.material), (BLACK, BLEND_INV));
        near_all(&strip.f[4..8], &[0.0; 4], "a strip samples nothing");
    }
    near_all(&got[2].f[..8], &[240.0, 0.0, 1680.0, 1080.0, 0.0, 0.0, 511.0, 511.0], "the overlay");
    assert_eq!(got[2].colour, COLOUR);
    // The game's own call goes on with the registers it came with.
    assert!(got.iter().all(|t| t.util == UTIL), "util");
    assert_eq!(stats(&m).overlays, 1);
}

#[test]
fn a_scope_add_is_confined_and_draws_no_strips() {
    let mut m = installed(WIDE, 156.0);
    let got = tile_draw(&mut m, SCOPE_ADD_SITE, FULL_HD, OVERLAY_TEXELS, BLEND_INV, 0.0);
    assert_eq!(got.len(), 1);
    near_all(&got[0].f[..4], &[240.0, 0.0, 1680.0, 1080.0], "the add");
}

#[test]
fn a_device_mask_is_confined_whatever_its_material() {
    let mut m = installed(WIDE, 156.0);
    let got = tile_draw(&mut m, DEVICE_SITE, FULL_HD, OVERLAY_TEXELS, BLEND_MOD, 0.0);
    assert_eq!(got.len(), 3);
    near_all(&got[2].f[..4], &[240.0, 0.0, 1680.0, 1080.0], "the mask");
}

#[test]
fn a_mod_s_own_overlay_is_left_alone() {
    let mut m = installed(WIDE, 156.0);
    let got = tile_draw(&mut m, SCOPE_MASK_SITE, FULL_HD, OVERLAY_TEXELS, BLEND_MOD, 0.0);
    assert_eq!(got.len(), 1);
    near_all(&got[0].f[..4], &FULL_HD, "the mod's overlay");
    assert_eq!(stats(&m).overlays, 0);
}

#[test]
fn at_4_3_an_overlay_is_the_game_s() {
    let mut m = installed(SMALL, 156.0);
    let got = tile_draw(&mut m, SCOPE_MASK_SITE, [0.0, 0.0, 640.0, 480.0], OVERLAY_TEXELS, BLEND_INV, 0.0);
    assert_eq!(got.len(), 1);
    near_all(&got[0].f[..4], &[0.0, 0.0, 640.0, 480.0], "the overlay");
    assert_eq!(stats(&m).overlays, 0);
}

#[test]
fn the_stock_rose_keeps_its_640x480_proportion_at_any_hud_size() {
    // The HUD at half size: the stock rose (not part of the HUD) keeps its tiles and its labels
    // at the viewport's own factor, so they stay one piece.
    let mut m = machine(WIDE, 156.0);
    let half = hudwide::Config { hud_scale: 0.5, ..CFG };
    assert!(hudwide::install_at(&mut m, ENGINE, R6GAME, half, Some(LOOKUP), STUBS).unwrap());
    let got = rose_label(&mut m, OBJ_STOCK, "Team Move To", (900.0, 400.0), 200.0);
    near(got[0].stretch_x, 1080.0 / 480.0, "stretch");
}

/// The console's typed line (Engine's `Console`, typing state `PostRender`: `StrLen`, then
/// `DrawText` on the whole canvas) is engine text: measured and drawn at the height's scale, so
/// its box (sized from the measurement) grows with it.
fn console_line(m: &mut Machine, at: u32) -> Vec<Call> {
    whole_canvas(m, WIDE);
    set_text(m, ">say hi_");
    put(m, FONT_ARG, font_at(1));
    put(m, CENTRE_ARG, 0);
    put(m, LOG_COUNT, 0);
    put_f(m, CANVAS + 0x50, 0.0);
    put_f(m, CANVAS + 0x54, 1050.0);
    native(m, at, FUNC_CONSOLE, OBJ_CONSOLE);
    calls(m)
}

#[test]
fn the_console_s_typed_line_is_drawn_at_the_height_s_scale() {
    let mut m = installed(WIDE, 156.0);
    let got = console_line(&mut m, EXEC_DRAW_TEXT);
    assert_eq!(got.len(), 1);
    near(got[0].stretch_x, S, "stretch");
    near(got[0].cur_y, 1050.0 / S, "pen y");
    near(get_f(&m, CANVAS + 0x94), 1.0, "stretch after");
    near(get_f(&m, CANVAS + 0x40), 1920.0, "clip after");
    assert_eq!(stats(&m).engine_texts, 1);
}

#[test]
fn the_console_s_typed_line_is_measured_at_the_height_s_scale() {
    let mut m = installed(WIDE, 156.0);
    let got = console_line(&mut m, EXEC_STR_LEN);
    near(got[0].stretch_x, S, "stretch");
    assert_eq!(get(&m, XL), (100.0 * S) as u32);
}

#[test]
fn at_640x480_the_console_is_the_game_s() {
    let mut m = installed(SMALL, 156.0);
    whole_canvas(&mut m, SMALL);
    set_text(&mut m, ">say hi_");
    put(&mut m, FONT_ARG, font_at(1));
    put(&mut m, LOG_COUNT, 0);
    put_f(&mut m, CANVAS + 0x54, 450.0);
    native(&mut m, EXEC_DRAW_TEXT, FUNC_CONSOLE, OBJ_CONSOLE);
    let got = calls(&m);
    near(got[0].stretch_x, 1.0, "stretch");
    near(got[0].cur_y, 450.0, "pen y");
    assert_eq!(stats(&m).engine_texts, 0);
}

/// A wrapped label low in the HUD (the weapon name: `SetClip(0, 557, ...)`, then a wrapped print)
/// moves down with its panel when the HUD does not fill the height: at 1280x1024
/// the HUD's 4:3 is 64 lines short, and a bottom block's tiles go down by all of it.
#[test]
fn a_low_wrapped_label_moves_down_with_its_panel() {
    let mut m = installed((1280.0, 1024.0), 156.0);
    put_f(&mut m, CANVAS + 0x3c, 557.0);
    let got = hud(&mut m, RIGHT_PRINT, "MP5/10A2", font_at(1), false);
    put_f(&mut m, CANVAS + 0x3c, 0.0);
    assert_eq!(got.len(), 1);
    // The uniform factor is 1280 / 800 = 1.6; the slack 1024 - 600 * 1.6 = 64 lines, 40 units.
    near(got[0].cur_y, 40.0, "the pen's height");
    assert_eq!(stats(&m).texts, 1);
}

/// The same label at 16:9 and the HUD's own size: the height is filled, nothing moves down.
#[test]
fn at_16_9_a_low_wrapped_label_keeps_its_height() {
    let mut m = installed(WIDE, 156.0);
    put_f(&mut m, CANVAS + 0x3c, 557.0);
    let got = hud(&mut m, RIGHT_PRINT, "MP5/10A2", font_at(1), false);
    near(got[0].cur_y, 0.0, "the pen's height");
}

/// The stock rose's labels get the smart label fit too (after the final
/// review's I2): a word wider than its sector's box steps the label down a size instead of being
/// split. At 1080 the box of a 120-pixel clip is 120 * 0.75 / 2.25 = 40 units; "Grenade" is 44
/// at 14pt and 36 at 12pt.
#[test]
fn a_stock_rose_label_steps_down_a_size_rather_than_split_a_word() {
    let mut m = installed(WIDE, 156.0);
    let got = rose_label(&mut m, OBJ_STOCK, "Open Grenade", (900.0, 400.0), 120.0);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].font, font_at(0), "the 12pt size: {got:?}");
    assert_eq!(stats(&m).refits, 1);
}

/// A label that fits keeps its font.
#[test]
fn a_stock_rose_label_that_fits_keeps_its_size() {
    let mut m = installed(WIDE, 156.0);
    let got = rose_label(&mut m, OBJ_STOCK, "Open Grenade", (900.0, 400.0), 200.0);
    assert_eq!(got[0].font, font_at(1));
    assert_eq!(stats(&m).refits, 0);
}
