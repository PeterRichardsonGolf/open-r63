//! The CenterOptics hooks on synthetic code laid out like 1.60 build 412 (headers with build
//! 412's numbers; code built with the assembler, `nop`s between):
//! - Engine.dll: four callers of `FCanvasUtil::DrawTile` (+0x115c20, thiscall, `ret 0x2c`) at
//!   +0xa6090, +0xa6115, +0xa6ec1 and +0xa6f4e, each pushing the 512x512 overlay's source rect
//!   (UL = VL = 511.0) and a material that is a `FinalBlend` wrapping a texture;
//! - D3DDrv.dll: the four 6-byte device field loads of `HandleFullScreenEffects` at
//!   +0xa1bb, +0xa264, +0xa4af and +0xa632, each followed by the load of the object's vtable.
//!
//! The fakes record what the natives would receive: `DrawTile`'s eleven words, and the device's
//! `SetTransform` and `GetViewport` (host stand-ins reached through a fake vtable). Package and
//! class names come from a fake `FName::GetEntry`.

mod synth412;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use rs3_launch::center_optics;
use synth412::{header, nops, put};
use x86_jit::{HostRet, Machine};

const ENGINE: u32 = 0x1000_0000;
const D3D: u32 = 0x1200_0000;
const DATA: u32 = 0x2000_0000;

const DRAW_TILE: u32 = ENGINE + 0x115c20;
/// The functions that hold the sites: Engine's `PostRenderFullScreenEffects`, D3DDrv's
/// `HandleFullScreenEffects`.
const POST_RENDER: u32 = ENGINE + 0xa5c00;
const HANDLE_EFFECTS: u32 = D3D + 0x9b00;
const GET_ENTRY: u32 = ENGINE + 0x1000;
/// The four callers' `call` offsets in Engine.dll.
const TILE_CALLS: [u32; 4] = [0xa6090, 0xa6115, 0xa6ec1, 0xa6f4e];
/// The four cone sites in D3DDrv.dll.
const CONE_SITES: [u32; 4] = [0xa1bb, 0xa264, 0xa4af, 0xa632];

const NAMES: u32 = DATA + 0x4000;
/// What the callers push: the blend (read from `CUR_BLEND` at call time).
const CUR_BLEND: u32 = DATA;
/// DrawTile's record: 11 argument words, then ECX, then a call count.
const REC: u32 = DATA + 0x40;
const REC_ECX: u32 = REC + 0x30;
const REC_COUNT: u32 = REC + 0x34;
const UTIL: u32 = DATA + 0x80;

const BLEND_INV: u32 = DATA + 0x100;
const TEX_INV: u32 = DATA + 0x200;
const GROUP_INV: u32 = DATA + 0x300;
const PKG_INV: u32 = DATA + 0x400;
const BLEND_OTHER: u32 = DATA + 0x500;
const TEX_OTHER: u32 = DATA + 0x600;
const PKG_OTHER: u32 = DATA + 0x700;
const BLEND_NO_TEX: u32 = DATA + 0x800;

const UD3D: u32 = DATA + 0x1000;
const DEV: u32 = DATA + 0x1200;
const DEV_VT: u32 = DATA + 0x1300;
const OBJ1: u32 = DATA + 0x1400;
const OBJ1_VT: u32 = DATA + 0x1500;
const OBJ2: u32 = DATA + 0x1600;
const OBJ2_VT: u32 = DATA + 0x1700;
/// The viewport the fake `GetViewport` reports.
const VP_W: u32 = DATA + 0x1800;
const VP_H: u32 = DATA + 0x1804;
/// The fake `SetTransform` log: a count, then per call (type, device, 16 floats).
const TLOG: u32 = DATA + 0x2000;
/// `Clear` calls: the count at CLOG, then per call: rect count, flags, colour, up to two rects.
const CLOG: u32 = DATA + 0x3000;
/// What the `SetTexture` and `SetRenderState` stubs saw as `this`.
const MARK_TEX: u32 = DATA + 0x1900;
const MARK_RS: u32 = DATA + 0x1904;

/// Names by index: the package names the overlay test compares.
const NAME_TABLE: [&str; 4] = ["None", "Inventory_t", "R6Weapons", "Scope"];

fn f(x: f32) -> u32 {
    x.to_bits()
}

/// The fake `FName::GetEntry(index)` (cdecl): `NAMES + index * 0x100`.
fn fake_get_entry(a: &mut CodeAssembler) {
    a.mov(eax, dword_ptr(esp + 4)).unwrap();
    a.shl(eax, 8).unwrap();
    a.add(eax, NAMES).unwrap();
    a.ret().unwrap();
}

/// The fake `FCanvasUtil::DrawTile`: records its eleven words and ECX, counts, `ret 0x2c`.
fn fake_draw_tile(a: &mut CodeAssembler) {
    for i in 0..11u32 {
        a.mov(eax, dword_ptr(esp + (4 + 4 * i) as i32)).unwrap();
        a.mov(dword_ptr(REC + 4 * i), eax).unwrap();
    }
    a.mov(dword_ptr(REC_ECX), ecx).unwrap();
    a.inc(dword_ptr(REC_COUNT)).unwrap();
    a.ret_1(0x2c).unwrap();
}

/// The source rect's pushes, as build 412 has them: z = 1.0, VL = UL = 511.0, V = U = 0.
const PUSHES: [f32; 5] = [1.0, 511.0, 511.0, 0.0, 0.0];

/// A caller as build 412 has it, at `at`: colour, material (from `CUR_BLEND`), the source-rect
/// pushes at `call - 46`, 27 bytes that finish the arguments and set ECX, the `call` to
/// `target`, `ret`. `ul` is the UL pushed.
fn caller_to(at: u32, target: u32, ul: f32) -> Vec<u8> {
    synth412::asm(at, |a| {
        a.push(0xff11_2233u32).unwrap(); // colour
        a.push(dword_ptr(CUR_BLEND)).unwrap();
        for (k, v) in PUSHES.into_iter().enumerate() {
            let v = if k == 2 { ul } else { v };
            if v == 0.0 {
                a.push(0).unwrap();
            } else {
                a.push(v.to_bits()).unwrap();
            }
        }
        a.sub(esp, 8).unwrap();
        a.mov(dword_ptr(esp), f(1920.0)).unwrap(); // x2
        a.mov(dword_ptr(esp + 4), f(1080.0)).unwrap(); // y2
        a.push(0).unwrap(); // y1
        a.push(0).unwrap(); // x1
        a.mov(ecx, UTIL).unwrap();
        a.call(u64::from(target)).unwrap();
        a.ret().unwrap();
    })
}

fn caller(at: u32) -> Vec<u8> {
    caller_to(at, DRAW_TILE, 511.0)
}

/// Offset of the call from the caller's start: colour and material (11 bytes), the pushes (19),
/// the rest (27).
const CALLER_PRE: u32 = 11 + 19 + 27;

fn caller_start(call: u32) -> u32 {
    ENGINE + call - CALLER_PRE
}

/// Each cone site: its destination and displacement; the instruction before it (jumped over by
/// the tests); and what follows it: the vtable load, then a virtual call the fakes stand in for.
fn cone_site(a: &mut CodeAssembler, i: usize) -> Result<(), iced_x86::IcedError> {
    let mut site = a.create_label();
    a.jmp(site)?;
    match i {
        0 => a.call(dword_ptr(ecx + 0xfc))?,
        1 => a.call(dword_ptr(edx + 0x118))?,
        2 => {
            a.mov(edx, dword_ptr(ebp - 0x50))?;
            a.mov(edx, dword_ptr(edx + 0x2c))?;
        }
        _ => a.call(dword_ptr(0x1002_c0c0u32))?, // an import
    }
    a.set_label(&mut site)?;
    match i {
        0 => {
            a.mov(ecx, dword_ptr(esi + 0xa4))?;
            a.mov(edx, dword_ptr(ecx))?;
            a.call(dword_ptr(edx + 0x90))?;
        }
        1 => {
            a.mov(ecx, dword_ptr(esi + 0xac))?;
            a.mov(eax, dword_ptr(ecx))?;
            a.call(dword_ptr(eax + 0x90))?;
        }
        2 => {
            a.mov(eax, dword_ptr(esi + 0x468c))?;
            a.mov(ecx, dword_ptr(eax))?;
            a.push(edx)?;
            a.push(0)?;
            a.push(eax)?;
            a.call(dword_ptr(ecx + 0xf4))?;
        }
        _ => {
            a.mov(eax, dword_ptr(esi + 0x468c))?;
            a.mov(edx, dword_ptr(eax))?;
            a.push(1)?;
            a.push(7)?;
            a.push(eax)?;
            a.call(dword_ptr(edx + 0xc8))?;
        }
    }
    a.ret()
}

/// A test function around cone site `i`: ESI the device object, markers in EBX and EDI, a
/// short jump over the instruction before the site, then the site and the code after it.
fn cone_fn_start(i: usize) -> u32 {
    D3D + CONE_SITES[i] - 6 - 17
}

fn cone_fn(i: usize) -> Vec<u8> {
    synth412::asm(cone_fn_start(i), |a| {
        a.mov(esi, UD3D).unwrap();
        a.mov(ebx, 0xB0B0_0003u32).unwrap();
        a.mov(edi, 0xE0E0_0004u32).unwrap();
        cone_site(a, i).unwrap();
    })
}

/// Host: `SetTransform(this, type, matrix)`, logged.
fn set_transform(m: &mut Machine) -> Result<HostRet, x86_jit::ExecError> {
    let (this, kind, p) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let n = m.mem().read_u32(TLOG)?;
    let at = TLOG + 0x40 + n * 0x50;
    m.mem_mut().write_u32(at, kind)?;
    m.mem_mut().write_u32(at + 4, this)?;
    for k in 0..16 {
        let v = m.mem().read_u32(p + 4 * k)?;
        m.mem_mut().write_u32(at + 8 + 4 * k, v)?;
    }
    m.mem_mut().write_u32(TLOG, n + 1)?;
    Ok(HostRet::RetN(12))
}

/// Host: `Clear(this, count, rects, flags, colour, z, stencil)`, logged.
fn clear(m: &mut Machine) -> Result<HostRet, x86_jit::ExecError> {
    let (count, rects, flags, colour) = (m.arg(1)?, m.arg(2)?, m.arg(3)?, m.arg(4)?);
    let n = m.mem().read_u32(CLOG)?;
    let at = CLOG + 0x10 + n * 0x40;
    for (i, v) in [count, flags, colour].into_iter().enumerate() {
        m.mem_mut().write_u32(at + 4 * i as u32, v)?;
    }
    for k in 0..(count.min(2) * 4) {
        let v = m.mem().read_u32(rects + 4 * k)?;
        m.mem_mut().write_u32(at + 0x10 + 4 * k, v)?;
    }
    m.mem_mut().write_u32(CLOG, n + 1)?;
    Ok(HostRet::RetN(28))
}

/// The logged `Clear` calls: (count, flags, colour, rects).
fn clears(m: &Machine) -> Vec<(u32, u32, u32, Vec<[i32; 4]>)> {
    let n = m.mem().read_u32(CLOG).unwrap();
    (0..n)
        .map(|i| {
            let at = CLOG + 0x10 + i * 0x40;
            let r = |k: u32| m.mem().read_u32(at + k).unwrap();
            let rects = (0..r(0).min(2))
                .map(|j| [0, 1, 2, 3].map(|q| r(0x10 + 16 * j + 4 * q) as i32))
                .collect();
            (r(0), r(4), r(8), rects)
        })
        .collect()
}

/// Host: `GetViewport(this, D3DVIEWPORT8*)`: x, y, width, height, minZ, maxZ.
fn get_viewport(m: &mut Machine) -> Result<HostRet, x86_jit::ExecError> {
    let p = m.arg(1)?;
    let (w, h) = (m.mem().read_u32(VP_W)?, m.mem().read_u32(VP_H)?);
    for (i, v) in [0, 0, w, h, f(0.0), f(1.0)].into_iter().enumerate() {
        m.mem_mut().write_u32(p + 4 * i as u32, v)?;
    }
    Ok(HostRet::RetN(8))
}

fn machine() -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(ENGINE, 0x12_0000, Prot::RWX).unwrap();
    mem.map(D3D, 0xc_0000, Prot::RWX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    header(&mut mem, ENGINE, "Engine.dll");
    header(&mut mem, D3D, "D3DDrv.dll");
    nops(&mut mem, POST_RENDER, ENGINE + TILE_CALLS[3] + 8);
    nops(&mut mem, HANDLE_EFFECTS, D3D + CONE_SITES[3] + 0x20);
    put(&mut mem, GET_ENTRY, fake_get_entry);
    put(&mut mem, DRAW_TILE, fake_draw_tile);
    for &call in &TILE_CALLS {
        let at = caller_start(call);
        let c = caller(at);
        assert_eq!(c.len() as u32, CALLER_PRE + 6, "the caller's layout");
        mem.write_bytes(at, &c).unwrap();
    }
    for i in 0..4 {
        let c = cone_fn(i);
        mem.write_bytes(cone_fn_start(i), &c).unwrap();
    }
    for (i, name) in NAME_TABLE.iter().enumerate() {
        let wide: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        mem.write_bytes(NAMES + i as u32 * 0x100 + 0xc, &wide).unwrap();
    }
    // Objects: Outer +0x18, Name +0x20; FinalBlend.Material +0x58.
    mem.write_u32(BLEND_INV + 0x58, TEX_INV).unwrap();
    mem.write_u32(TEX_INV + 0x18, GROUP_INV).unwrap();
    mem.write_u32(TEX_INV + 0x20, 3).unwrap();
    mem.write_u32(GROUP_INV + 0x18, PKG_INV).unwrap();
    mem.write_u32(GROUP_INV + 0x20, 3).unwrap();
    mem.write_u32(PKG_INV + 0x20, 1).unwrap();
    mem.write_u32(BLEND_OTHER + 0x58, TEX_OTHER).unwrap();
    mem.write_u32(TEX_OTHER + 0x18, PKG_OTHER).unwrap();
    mem.write_u32(PKG_OTHER + 0x20, 2).unwrap();
    mem.write_u32(BLEND_NO_TEX + 0x58, 0).unwrap();
    // The device and the objects the cone sites' following code reads.
    mem.write_u32(UD3D + 0x468c, DEV).unwrap();
    mem.write_u32(UD3D + 0xa4, OBJ1).unwrap();
    mem.write_u32(UD3D + 0xac, OBJ2).unwrap();
    mem.write_u32(DEV, DEV_VT).unwrap();
    mem.write_u32(OBJ1, OBJ1_VT).unwrap();
    mem.write_u32(OBJ2, OBJ2_VT).unwrap();
    mem.write_u32(VP_W, 1920).unwrap();
    mem.write_u32(VP_H, 1080).unwrap();
    // Stubs in the Engine image's spare space.
    let (ret_stub, tex_stub, rs_stub) = (ENGINE + 0x2000, ENGINE + 0x2010, ENGINE + 0x2030);
    put(&mut mem, ret_stub, |a| a.ret().unwrap());
    for (stub, mark) in [(tex_stub, MARK_TEX), (rs_stub, MARK_RS)] {
        put(&mut mem, stub, |a| {
            a.mov(eax, dword_ptr(esp + 4)).unwrap();
            a.mov(dword_ptr(mark), eax).unwrap();
            a.ret_1(0xc).unwrap();
        });
    }
    mem.write_u32(OBJ1_VT + 0x90, ret_stub).unwrap();
    mem.write_u32(OBJ2_VT + 0x90, ret_stub).unwrap();
    mem.write_u32(DEV_VT + 0xf4, tex_stub).unwrap();
    mem.write_u32(DEV_VT + 0xc8, rs_stub).unwrap();
    let mut m = Machine::new(mem).unwrap();
    let st = m.register_host("test", "SetTransform", set_transform);
    let gv = m.register_host("test", "GetViewport", get_viewport);
    let clear_host = m.register_host("test", "Clear", clear);
    m.mem_mut().write_u32(DEV_VT + 0x90, clear_host).unwrap();
    m.mem_mut().write_u32(DEV_VT + 0x94, st).unwrap();
    m.mem_mut().write_u32(DEV_VT + 0xa4, gv).unwrap();
    m
}

fn installed() -> Machine {
    let mut m = machine();
    assert!(center_optics::install(&mut m, ENGINE, D3D, GET_ENTRY, center_optics::CENTER).unwrap());
    m
}

fn f32_at(m: &Machine, a: u32) -> f32 {
    f32::from_bits(m.mem().read_u32(a).unwrap())
}

/// One DrawTile caller run with `blend` as its material; the recorded UL and VL.
fn draw(m: &mut Machine, site: usize, blend: u32) -> (f32, f32) {
    m.mem_mut().write_u32(CUR_BLEND, blend).unwrap();
    m.call(caller_start(TILE_CALLS[site]), &[]).unwrap();
    (f32_at(m, REC + 24), f32_at(m, REC + 28))
}

fn transforms(m: &Machine) -> Vec<(u32, u32, [f32; 16])> {
    let n = m.mem().read_u32(TLOG).unwrap();
    (0..n)
        .map(|i| {
            let at = TLOG + 0x40 + i * 0x50;
            let mut mat = [0f32; 16];
            for (k, v) in mat.iter_mut().enumerate() {
                *v = f32_at(m, at + 8 + 4 * k as u32);
            }
            (m.mem().read_u32(at).unwrap(), m.mem().read_u32(at + 4).unwrap(), mat)
        })
        .collect()
}

fn run_site(m: &mut Machine, i: usize) {
    m.call(cone_fn_start(i), &[]).unwrap();
}

const IDENTITY: [f32; 16] =
    [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];

#[test]
fn an_inventory_overlay_tile_has_its_source_rect_grown_by_a_texel_at_all_four_sites() {
    let mut m = installed();
    for site in 0..4 {
        assert_eq!(draw(&mut m, site, BLEND_INV), (512.0, 512.0), "site {site}");
        // Everything else about the tile is as the caller pushed it.
        let words: Vec<u32> = (0..11).map(|i| m.mem().read_u32(REC + 4 * i).unwrap()).collect();
        assert_eq!(
            (f32::from_bits(words[0]), f32::from_bits(words[2]), f32::from_bits(words[3])),
            (0.0, 1920.0, 1080.0)
        );
        assert_eq!((words[4], words[5], words[8]), (0, 0, f(1.0)));
        assert_eq!((words[9], words[10]), (BLEND_INV, 0xff11_2233));
        assert_eq!(m.mem().read_u32(REC_ECX).unwrap(), UTIL);
    }
    assert_eq!(m.mem().read_u32(REC_COUNT).unwrap(), 4, "each tile is drawn once");
    assert_eq!(center_optics::stats(&m).unwrap().tiles, 4);
}

#[test]
fn a_tile_from_another_package_or_without_a_texture_keeps_its_source_rect() {
    let mut m = installed();
    for blend in [BLEND_OTHER, BLEND_NO_TEX, 0] {
        assert_eq!(draw(&mut m, 0, blend), (511.0, 511.0), "blend {blend:#x}");
    }
    assert_eq!(center_optics::stats(&m).unwrap().tiles, 0);
    assert_eq!(m.mem().read_u32(REC_COUNT).unwrap(), 3, "the tiles are still drawn");
}

#[test]
fn a_draw_tile_from_any_other_caller_is_untouched() {
    let mut m = installed();
    // The same caller code, a call site that is not one of the four.
    let at = ENGINE + 0xa7000;
    m.mem_mut().write_bytes(at, &caller(at)).unwrap();
    m.mem_mut().write_u32(CUR_BLEND, BLEND_INV).unwrap();
    m.call(at, &[]).unwrap();
    assert_eq!((f32_at(&m, REC + 24), f32_at(&m, REC + 28)), (511.0, 511.0));
}

#[test]
fn a_mission_frame_shifts_the_cone_by_half_a_pixel_and_resets_the_world() {
    let mut m = installed();
    for i in 0..4 {
        run_site(&mut m, i);
    }
    let t = transforms(&m);
    assert_eq!(t.len(), 4, "{t:?}");
    let mut shifted = IDENTITY;
    shifted[12] = -1.0 / 1920.0;
    shifted[13] = 1.0 / 1080.0;
    let want = [shifted, IDENTITY, shifted, IDENTITY];
    for (k, (kind, this, mat)) in t.iter().enumerate() {
        assert_eq!((*kind, *this), (256, DEV), "call {k}: the world matrix of the device");
        for (a, b) in mat.iter().zip(want[k]) {
            assert!((a - b).abs() < 1e-9, "call {k}: {mat:?}");
        }
    }
    assert_eq!(center_optics::stats(&m).unwrap().cones, 1);
    // The code after each site saw what the mov would have loaded.
    assert_eq!(m.mem().read_u32(MARK_TEX).unwrap(), DEV);
    assert_eq!(m.mem().read_u32(MARK_RS).unwrap(), DEV);
}

#[test]
fn the_cone_sites_leave_the_guest_registers_as_the_instruction_would() {
    let mut m = installed();
    for i in 0..4 {
        run_site(&mut m, i);
        // EBX and EDI are not the instruction's destination, and the fakes do not touch them.
        assert_eq!(m.cpu().gpr[3], 0xB0B0_0003, "site {i}: EBX");
        assert_eq!(m.cpu().gpr[7], 0xE0E0_0004, "site {i}: EDI");
        assert_eq!(m.cpu().gpr[6], UD3D, "site {i}: ESI");
    }
}

#[test]
fn the_join_without_a_cone_does_nothing() {
    let mut m = installed();
    // The jz that skips the cone lands on the join with no mask pass before it.
    run_site(&mut m, 3);
    assert!(transforms(&m).is_empty());
    assert_eq!(center_optics::stats(&m).unwrap().cones, 0);
}

#[test]
fn a_viewport_without_size_starts_no_cone() {
    let mut m = installed();
    m.mem_mut().write_u32(VP_W, 0).unwrap();
    for i in 0..4 {
        run_site(&mut m, i);
    }
    assert!(transforms(&m).is_empty(), "{:?}", transforms(&m));
}

/// The sites' code as installed: each tile call's 5 bytes and each cone site's 6.
fn site_code(m: &Machine) -> Vec<Vec<u8>> {
    let read = |at: u32, n: usize| {
        let mut b = vec![0u8; n];
        m.mem().read_bytes(at, &mut b).unwrap();
        b
    };
    let mut v: Vec<Vec<u8>> = TILE_CALLS.iter().map(|&c| read(ENGINE + c, 5)).collect();
    v.extend(CONE_SITES.iter().map(|&s| read(D3D + s, 6)));
    v
}

/// A change made to a test machine before the hook is installed.
type Change = Box<dyn Fn(&mut Machine)>;

#[test]
fn other_code_at_any_site_or_another_build_installs_nothing() {
    let mut changes: Vec<(String, Change)> = Vec::new();
    changes.push(("Engine's header".into(), Box::new(|m: &mut Machine| synth412::restamp(m.mem_mut(), ENGINE))));
    changes.push(("D3DDrv's header".into(), Box::new(|m: &mut Machine| synth412::restamp(m.mem_mut(), D3D))));
    for (k, &call) in TILE_CALLS.iter().enumerate() {
        changes.push((
            format!("caller {k} pushes UL 512"),
            Box::new(move |m: &mut Machine| {
                let at = caller_start(call);
                m.mem_mut().write_bytes(at, &caller_to(at, DRAW_TILE, 512.0)).unwrap();
            }),
        ));
        changes.push((
            format!("caller {k} calls elsewhere"),
            Box::new(move |m: &mut Machine| {
                let at = caller_start(call);
                m.mem_mut().write_bytes(at, &caller_to(at, DRAW_TILE + 0x10, 511.0)).unwrap();
            }),
        ));
    }
    for (k, &s) in CONE_SITES.iter().enumerate() {
        changes.push((
            format!("cone site {k} loads another field"),
            Box::new(move |m: &mut Machine| {
                put(m.mem_mut(), D3D + s, |a| a.mov(ecx, dword_ptr(esi + 0x470)).unwrap());
            }),
        ));
        changes.push((
            format!("cone site {k} is not followed by a vtable load"),
            Box::new(move |m: &mut Machine| {
                put(m.mem_mut(), D3D + s + 6, |a| a.mov(edx, dword_ptr(ebx)).unwrap());
            }),
        ));
    }
    let clean = site_code(&machine());
    for (what, change) in &changes {
        let mut m = machine();
        change(&mut m);
        let before = site_code(&m);
        assert!(!center_optics::install(&mut m, ENGINE, D3D, GET_ENTRY, center_optics::CENTER).unwrap(), "{what}");
        assert!(center_optics::stats(&m).is_none(), "{what}");
        assert_eq!(site_code(&m), before, "{what}: nothing patched");
    }
    // And unchanged, it installs.
    let mut m = machine();
    assert!(center_optics::install(&mut m, ENGINE, D3D, GET_ENTRY, center_optics::CENTER).unwrap());
    assert_ne!(site_code(&m), clean);
}

#[test]
fn the_join_import_address_may_differ() {
    // `call dword [import]` before the join is a relocated address.
    let mut m = machine();
    m.mem_mut().write_u32(D3D + CONE_SITES[3] - 4, 0x2004_3000).unwrap();
    assert!(center_optics::install(&mut m, ENGINE, D3D, GET_ENTRY, center_optics::CENTER).unwrap());
}

const CONFINE: center_optics::Mode = center_optics::Mode { center: false, confine: true };

#[test]
fn a_confined_cone_is_squeezed_to_4_3_and_its_strips_are_cleared_black() {
    let mut m = machine();
    assert!(center_optics::install(&mut m, ENGINE, D3D, GET_ENTRY, CONFINE).unwrap());
    for i in 0..4 {
        run_site(&mut m, i);
    }
    let t = transforms(&m);
    assert_eq!(t.len(), 4, "{t:?}");
    let mut squeezed = IDENTITY;
    squeezed[0] = 1442.0 / 1920.0;
    squeezed[5] = 1082.0 / 1080.0;
    for (k, want) in [squeezed, IDENTITY, squeezed, IDENTITY].iter().enumerate() {
        for (a, b) in t[k].2.iter().zip(want) {
            assert!((a - b).abs() < 1e-6, "call {k}: {:?}", t[k].2);
        }
    }
    assert_eq!(clears(&m), vec![(2, 1, 0xff00_0000, vec![[0, 0, 240, 1080], [1680, 0, 1920, 1080]])]);
    let s = center_optics::stats(&m).unwrap();
    assert_eq!((s.cones, s.strips), (1, 1));
    // The code after each site saw what the mov would have loaded.
    assert_eq!(m.mem().read_u32(MARK_TEX).unwrap(), DEV);
}

#[test]
fn at_4_3_a_confined_cone_is_the_game_s() {
    let mut m = machine();
    m.mem_mut().write_u32(VP_W, 640).unwrap();
    m.mem_mut().write_u32(VP_H, 480).unwrap();
    assert!(center_optics::install(&mut m, ENGINE, D3D, GET_ENTRY, CONFINE).unwrap());
    for i in 0..4 {
        run_site(&mut m, i);
    }
    assert!(transforms(&m).is_empty());
    assert!(clears(&m).is_empty());
}

#[test]
fn without_center_optics_the_overlay_callers_keep_their_calls() {
    let mut m = machine();
    let before = site_code(&m);
    assert!(center_optics::install(&mut m, ENGINE, D3D, GET_ENTRY, CONFINE).unwrap());
    let after = site_code(&m);
    // The four tile callers first, then the four cone sites.
    assert_eq!(after[..4], before[..4], "the overlay callers");
    assert_ne!(after[4..], before[4..], "the cone sites");
}

#[test]
fn with_neither_part_nothing_is_installed() {
    let mut m = machine();
    let none = center_optics::Mode { center: false, confine: false };
    assert!(!center_optics::install(&mut m, ENGINE, D3D, GET_ENTRY, none).unwrap());
}
