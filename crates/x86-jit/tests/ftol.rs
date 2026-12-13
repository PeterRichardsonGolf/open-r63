//! Calls to the CRT's `_ftol` are replaced by an inline truncation. The replacement must leave
//! what the function leaves, for every value and every control word: EDX:EAX, the x87 stack
//! (TOP, tags, the values under the popped one) and the control word. (ECX, EFLAGS and the stack
//! below ESP are scratch.)
//!
//! A copy is found without keeping its code (`x86_jit::ftol`): build 412's module by its header
//! numbers, the copy's RVA, and the function's shape. Here the function is either our own
//! stand-in with that shape (built with the assembler) or, game-gated, the player's own copy.
#![cfg(target_arch = "x86_64")]
#![allow(clippy::excessive_precision)] // the boundary values are written out in full on purpose

use std::path::PathBuf;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use iced_x86::{Code, Decoder, DecoderOptions};
use x86_jit::Machine;
use x86_jit::ftol::{FTOL_LEN, FTOL_RVAS, find_ftol, has_ftol_facts};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;
/// Our stand-in, in the code region.
const OURS_AT: u32 = CODE + 0x800;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let g = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    g.join("system/Core.dll").is_file().then_some(g)
}

/// Our truncation with `_ftol`'s shape, [`FTOL_LEN`] bytes at `at`: an aligned frame, the
/// control word set to chop for one `fistp m64`, the integer loaded back and dropped, the
/// control word put back, EDX:EAX from the frame, `leave; ret`.
fn ours(at: u32) -> Vec<u8> {
    let mut a = CodeAssembler::new(32).unwrap();
    a.push(ebp).unwrap();
    a.mov(ebp, esp).unwrap();
    a.sub(esp, 0x20).unwrap();
    a.and(esp, -16i32).unwrap();
    a.fnstcw(word_ptr(esp + 0x10)).unwrap();
    a.mov(ax, word_ptr(esp + 0x10)).unwrap();
    a.or(ax, 0x0C00).unwrap();
    a.mov(word_ptr(esp + 0x12), ax).unwrap();
    a.fldcw(word_ptr(esp + 0x12)).unwrap();
    a.fistp(qword_ptr(esp)).unwrap();
    a.fild(qword_ptr(esp)).unwrap();
    a.fstp(st0).unwrap();
    a.fldcw(word_ptr(esp + 0x10)).unwrap();
    a.mov(eax, dword_ptr(esp)).unwrap();
    a.mov(edx, dword_ptr(esp + 4)).unwrap();
    let body = a.assemble(u64::from(at)).unwrap().len();
    for _ in body..FTOL_LEN as usize - 2 {
        a.nop().unwrap();
    }
    a.leave().unwrap();
    a.ret().unwrap();
    let code = a.assemble(u64::from(at)).unwrap();
    assert_eq!(code.len(), FTOL_LEN as usize);
    code
}

/// A machine with the code and data regions; `ftol` is the function the drivers call, named as
/// `_ftol` when `inline`.
fn machine(inline: bool, ftol: Option<u32>) -> (Machine, u32) {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    let at = match ftol {
        Some(at) => at,
        None => {
            m.mem_mut().write_bytes(OURS_AT, &ours(OURS_AT)).unwrap();
            OURS_AT
        }
    };
    if inline {
        m.add_ftol(at);
    }
    (m, at)
}

/// The player's Core.dll mapped into a machine like [`machine`]'s, its `_ftol` found.
fn machine_with_core(game: &std::path::Path, inline: bool) -> (Machine, u32) {
    let bytes = std::fs::read(game.join("system/Core.dll")).unwrap();
    let mut mem = GuestMemory::new().unwrap();
    let img = pe_loader::load_image(&mut mem, "Core.dll", &bytes).unwrap();
    let at = find_ftol(&mem, img.base, "Core.dll").expect("build 412's Core.dll has _ftol");
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    if inline {
        m.add_ftol(at);
    }
    (m, at)
}

/// DATA: +0 cw, +8 value (f64), +16 sentinel (f64), +32 eax, +36 edx.
/// Pushes the sentinel, then the value; calls `_ftol`; stores EDX:EAX; leaves the sentinel.
fn driver(m: &mut Machine, ftol: u32) {
    let mut a = CodeAssembler::new(32).unwrap();
    a.fldcw(word_ptr(DATA)).unwrap();
    a.fld(qword_ptr(DATA + 16)).unwrap();
    a.fld(qword_ptr(DATA + 8)).unwrap();
    a.mov(ecx, 0x1234_5678u32).unwrap();
    a.call(u64::from(ftol)).unwrap();
    a.mov(dword_ptr(DATA + 32), eax).unwrap();
    a.mov(dword_ptr(DATA + 36), edx).unwrap();
    a.ret().unwrap();
    let bytes = a.assemble(u64::from(CODE)).unwrap();
    assert!(bytes.len() < 0x800);
    m.mem_mut().write_bytes(CODE, &bytes).unwrap();
}

/// (EDX:EAX, TOP, tag, ST0, cw) after one call.
fn run(m: &mut Machine, cw: u16, x: f64) -> (u64, u8, u8, f64, u16) {
    m.mem_mut().write_u16(DATA, cw).unwrap();
    m.mem_mut().write_bytes(DATA + 8, &x.to_le_bytes()).unwrap();
    m.mem_mut().write_bytes(DATA + 16, &7.5f64.to_le_bytes()).unwrap();
    m.cpu_mut().fpu.top = 0;
    m.cpu_mut().fpu.tag = 0xFF;
    m.call(CODE, &[]).unwrap();
    let lo = u64::from(m.mem().read_u32(DATA + 32).unwrap());
    let hi = u64::from(m.mem().read_u32(DATA + 36).unwrap());
    let f = &m.cpu().fpu;
    ((hi << 32) | lo, f.top, f.tag, f.st[f.top as usize & 7], f.cw)
}

/// Truncation toward zero; the integer indefinite for NaN and out of range.
fn want(x: f64) -> u64 {
    if x.is_nan() || x >= 9.223372036854775807e18 || x < -9.223372036854775808e18 {
        0x8000_0000_0000_0000
    } else {
        (x as i64) as u64
    }
}

fn values() -> Vec<f64> {
    let mut v = vec![
        0.0, -0.0, 0.5, -0.5, 0.49999999999999994, 1.0, -1.0, 1.5, -1.5, 2.5, -2.5, 2.4999, -2.4999,
        0.9999999, -0.9999999, 123456.789, -123456.789, 2147483647.5, -2147483648.5, 2147483648.0,
        4294967295.9, 4294967296.0, -4294967297.5, 1e15 + 0.5, -(1e15 + 0.5), 4503599627370495.5,
        4503599627370496.0, 9007199254740992.0, 9.223372036854774e18, 9.223372036854775808e18,
        -9.223372036854775808e18, -9.223372036854777e18, 1e300, -1e300, 1e-300, -1e-300, 1e-45, -1e-45,
        f64::INFINITY, f64::NEG_INFINITY, f64::NAN, f32::MAX as f64, -(f32::MAX as f64), 16777216.5,
        -16777217.5, 3.999999, -3.999999, 255.99999, 65535.5,
    ];
    // A spread of ordinary magnitudes with fractions.
    let mut s = 0x9E37_79B9_7F4A_7C15u64;
    for _ in 0..300 {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        let mant = (s >> 11) as f64 / (1u64 << 53) as f64;
        let e = ((s % 70) as i32) - 20;
        let sign = if s & 1 == 0 { 1.0 } else { -1.0 };
        v.push(sign * mant * 2f64.powi(e) * 1.0e3);
    }
    v
}

/// The game's control word (24-bit precision, nearest), the Windows default, and every rounding mode.
const CWS: [u16; 9] = [0x007F, 0x027F, 0x037F, 0x047F, 0x087F, 0x0C7F, 0x0C7F | 0x300, 0x0A7F, 0x067F];

/// The inline form against the function at the same address, over every value and control word.
fn compare(mut on: (Machine, u32), mut off: (Machine, u32)) {
    driver(&mut on.0, on.1);
    driver(&mut off.0, off.1);
    for &cw in &CWS {
        for &x in &values() {
            let a = run(&mut on.0, cw, x);
            let b = run(&mut off.0, cw, x);
            assert_eq!(a.0, b.0, "EDX:EAX for {x:e} at cw {cw:#x}: inline vs function");
            assert_eq!((a.1, a.2), (b.1, b.2), "TOP/tag for {x:e} at cw {cw:#x}");
            assert_eq!(a.3.to_bits(), b.3.to_bits(), "the value under it, {x:e} at cw {cw:#x}");
            assert_eq!(a.4, b.4, "control word, {x:e} at cw {cw:#x}");
            assert_eq!(a.0, want(x), "truncation of {x:e} at cw {cw:#x}");
            assert_eq!(a.3, 7.5);
        }
    }
}

#[test]
fn the_inline_form_leaves_what_our_stand_in_leaves() {
    assert!(has_ftol_facts(machine(false, None).0.mem(), OURS_AT), "our stand-in has the shape");
    compare(machine(true, None), machine(false, None));
}

/// Game-gated: the player's own `_ftol` (Core.dll's copy) against the inline form.
#[test]
fn the_inline_form_leaves_what_the_games_ftol_leaves() {
    let Some(g) = game() else { return };
    compare(machine_with_core(&g, true), machine_with_core(&g, false));
}

/// Blocks run summing `(int)x` over a table, the call inside the loop.
fn loop_blocks(inline: bool) -> (u32, u64) {
    let xs: Vec<f64> = (0..200).map(|i| (i as f64 - 100.0) * 1.37).collect();
    let (mut m, ftol) = machine(inline, None);
    for (i, x) in xs.iter().enumerate() {
        m.mem_mut().write_bytes(DATA + 0x100 + 8 * i as u32, &x.to_le_bytes()).unwrap();
    }
    m.mem_mut().write_u16(DATA, 0x007F).unwrap();
    let mut a = CodeAssembler::new(32).unwrap();
    let mut top = a.create_label();
    a.fldcw(word_ptr(DATA)).unwrap();
    a.xor(ebx, ebx).unwrap();
    a.mov(esi, DATA + 0x100).unwrap();
    a.mov(edi, xs.len() as u32).unwrap();
    a.set_label(&mut top).unwrap();
    a.fld(qword_ptr(esi)).unwrap();
    a.call(u64::from(ftol)).unwrap();
    a.add(ebx, eax).unwrap();
    a.add(esi, 8).unwrap();
    a.dec(edi).unwrap();
    a.jnz(top).unwrap();
    a.mov(eax, ebx).unwrap();
    a.ret().unwrap();
    let bytes = a.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &bytes).unwrap();
    let sum = m.call(CODE, &[]).unwrap();
    let expect = xs.iter().fold(0u32, |s, &x| s.wrapping_add(x as i64 as u32));
    assert_eq!(sum, expect, "inline {inline}");
    (sum, m.blocks_run)
}

#[test]
fn a_loop_of_calls_runs_in_one_region() {
    let (_, inline) = loop_blocks(true);
    let (_, called) = loop_blocks(false);
    assert!(inline * 3 < called, "inline {inline} blocks, function {called}");
}

#[test]
fn a_function_not_named_as_ftol_is_called_not_replaced() {
    let (m, _) = machine(false, None);
    assert!(m.ftol_sites().is_empty());
    let (m, at) = machine(true, None);
    assert_eq!(m.ftol_sites(), vec![at]);
}

/// A minimal PE32 DLL named `module`: build 412's header numbers for it (or `stamp` instead of
/// its TimeDateStamp), one `.text` section from RVA 0x1000 holding `code` at `rva` (int3
/// elsewhere), no imports, no entry point.
fn pe(module: &str, stamp: Option<u32>, rva: u32, code: &[u8]) -> Vec<u8> {
    let id = x86_jit::pe_id::build_412(module).expect("in the identity table");
    let end = rva as usize + code.len();
    let raw = (end - 0x1000).div_ceil(0x200) * 0x200;
    let mut f = vec![0u8; 0x400 + raw];
    let put16 = |f: &mut Vec<u8>, at: usize, v: u16| f[at..at + 2].copy_from_slice(&v.to_le_bytes());
    let put32 = |f: &mut Vec<u8>, at: usize, v: u32| f[at..at + 4].copy_from_slice(&v.to_le_bytes());
    f[0..2].copy_from_slice(b"MZ");
    put32(&mut f, 0x3c, 0x80);
    f[0x80..0x84].copy_from_slice(b"PE\0\0");
    put16(&mut f, 0x84, 0x14c); // i386
    put16(&mut f, 0x86, 1); // one section
    put32(&mut f, 0x88, stamp.unwrap_or(id.time_date_stamp));
    put16(&mut f, 0x94, 0xE0); // optional header size
    put16(&mut f, 0x96, 0x2102); // DLL, 32-bit, executable
    let opt = 0x98;
    put16(&mut f, opt, 0x10b);
    put32(&mut f, opt + 28, 0x1000_0000); // ImageBase
    put32(&mut f, opt + 32, 0x1000); // SectionAlignment
    put32(&mut f, opt + 36, 0x200); // FileAlignment
    put16(&mut f, opt + 40, 4); // OS version
    put16(&mut f, opt + 48, 4); // subsystem version
    put32(&mut f, opt + 56, id.size_of_image);
    put32(&mut f, opt + 60, 0x400); // SizeOfHeaders
    put32(&mut f, opt + 64, id.checksum.unwrap_or(0));
    put16(&mut f, opt + 68, 2); // GUI
    put32(&mut f, opt + 92, 16); // data directories
    let sec = opt + 0xE0;
    f[sec..sec + 5].copy_from_slice(b".text");
    put32(&mut f, sec + 8, raw as u32);
    put32(&mut f, sec + 12, 0x1000);
    put32(&mut f, sec + 16, raw as u32);
    put32(&mut f, sec + 20, 0x400);
    put32(&mut f, sec + 36, 0x6000_0020);
    f[0x400..].fill(0xCC);
    let at = 0x400 + (rva as usize - 0x1000);
    f[at..at + code.len()].copy_from_slice(code);
    f
}

fn rva_of(module: &str) -> u32 {
    FTOL_RVAS.iter().find(|(m, _)| *m == module).unwrap().1
}

/// Loading a module names its copy of `_ftol` when the module is build 412's, the copy is at
/// the module's RVA and it has the function's shape; any one of them off names nothing.
#[test]
fn loading_build_412_names_its_ftol_and_nothing_else() {
    let rva = rva_of("core.dll");
    let load = |file: &[u8]| {
        let mut m = Machine::new(GuestMemory::new().unwrap()).unwrap();
        let base = m.load_module("Core.dll", file).unwrap();
        (m.ftol_sites(), base)
    };
    let shaped = ours(0x1000_0000 + rva);
    let (sites, base) = load(&pe("Core.dll", None, rva, &shaped));
    assert_eq!(sites, vec![base + rva], "build 412's header, the RVA and the shape");
    let stamp = x86_jit::pe_id::build_412("Core.dll").unwrap().time_date_stamp;
    assert!(load(&pe("Core.dll", Some(stamp + 1), rva, &shaped)).0.is_empty(), "another header");
    assert!(load(&pe("Core.dll", None, rva + 0x10, &shaped)).0.is_empty(), "another RVA");
    // `fistp m64` turned into `fstp m64` (the same length): no longer the shape.
    let mut changed = shaped.clone();
    let mut d = Decoder::with_ip(32, &shaped, 0, DecoderOptions::NONE);
    let fistp = d.iter().find(|i| i.code() == Code::Fistp_m64int).unwrap();
    let mut a = CodeAssembler::new(32).unwrap();
    a.fstp(qword_ptr(esp)).unwrap();
    let fstp = a.assemble(0).unwrap();
    assert_eq!(fstp.len(), fistp.len());
    changed[fistp.ip() as usize..][..fstp.len()].copy_from_slice(&fstp);
    assert!(load(&pe("Core.dll", None, rva, &changed)).0.is_empty(), "another shape");
}

/// Game-gated: every copy in the player's modules is found at its RVA, and a changed header or
/// a changed instruction in Core's is refused.
#[test]
fn every_build_412_copy_is_found_and_a_changed_one_is_not() {
    let Some(g) = game() else { return };
    let mut found = 0;
    for &(module, rva) in &FTOL_RVAS {
        let file = std::fs::read_dir(g.join("system"))
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(module));
        let Some(file) = file else {
            eprintln!("SKIPPED: {module}: not in the game's system folder");
            continue;
        };
        let bytes = std::fs::read(file.path()).unwrap();
        let mut mem = GuestMemory::new().unwrap();
        let img = pe_loader::load_image(&mut mem, module, &bytes).unwrap();
        assert_eq!(find_ftol(&mem, img.base, module), Some(img.base + rva), "{module}");
        found += 1;
    }
    assert!(found >= 13, "{found} modules");

    let bytes = std::fs::read(g.join("system/Core.dll")).unwrap();
    let mut mem = GuestMemory::new().unwrap();
    let img = pe_loader::load_image(&mut mem, "Core.dll", &bytes).unwrap();
    let at = img.base + rva_of("core.dll");
    // Another TimeDateStamp.
    let pe_at = img.base + mem.read_u32(img.base + 0x3c).unwrap();
    let stamp = mem.read_u32(pe_at + 8).unwrap();
    mem.write_u32(pe_at + 8, stamp ^ 1).unwrap();
    assert_eq!(find_ftol(&mem, img.base, "Core.dll"), None, "another header");
    mem.write_u32(pe_at + 8, stamp).unwrap();
    assert_eq!(find_ftol(&mem, img.base, "Core.dll"), Some(at));
    // Its `fistp m64` turned into `fstp m64`.
    let mut code = vec![0u8; FTOL_LEN as usize];
    mem.read_bytes(at, &mut code).unwrap();
    let mut d = Decoder::with_ip(32, &code, u64::from(at), DecoderOptions::NONE);
    let fistp = d.iter().find(|i| i.code() == Code::Fistp_m64int).unwrap();
    let mut a = CodeAssembler::new(32).unwrap();
    a.fstp(qword_ptr(esp + fistp.memory_displacement32() as i32)).unwrap();
    let fstp = a.assemble(fistp.ip()).unwrap();
    assert_eq!(fstp.len(), fistp.len());
    mem.write_bytes(fistp.ip32(), &fstp).unwrap();
    assert_eq!(find_ftol(&mem, img.base, "Core.dll"), None, "another instruction");
}

#[test]
fn fisttp_stores_the_truncation_in_every_rounding_mode() {
    // fisttp m16/m32/m64 against the same range rules as fist.
    for &cw in &[0x007Fu16, 0x047F, 0x087F, 0x0C7F] {
        for &x in &[0.0, 1.9, -1.9, 2.5, -2.5, 32767.9, 32768.0, -32768.9, -32769.0, 2147483647.9, 2147483648.0, f64::NAN] {
            let (mut m, _) = machine(true, None);
            m.mem_mut().write_u16(DATA, cw).unwrap();
            m.mem_mut().write_bytes(DATA + 8, &x.to_le_bytes()).unwrap();
            let mut a = CodeAssembler::new(32).unwrap();
            a.fldcw(word_ptr(DATA)).unwrap();
            for (k, size) in [16u32, 32, 64].into_iter().enumerate() {
                a.fld(qword_ptr(DATA + 8)).unwrap();
                let at = DATA + 0x40 + 8 * k as u32;
                match size {
                    16 => a.fisttp(word_ptr(at)),
                    32 => a.fisttp(dword_ptr(at)),
                    _ => a.fisttp(qword_ptr(at)),
                }
                .unwrap();
            }
            a.ret().unwrap();
            let bytes = a.assemble(u64::from(CODE)).unwrap();
            m.mem_mut().write_bytes(CODE, &bytes).unwrap();
            m.call(CODE, &[]).unwrap();
            let t = x.trunc();
            let i16_ = if t.is_nan() || !(-32768.0..=32767.0).contains(&t) { 0x8000u16 } else { t as i16 as u16 };
            let i32_ = if t.is_nan() || !(-2147483648.0..=2147483647.0).contains(&t) { 0x8000_0000u32 } else { t as i32 as u32 };
            assert_eq!(m.mem().read_u16(DATA + 0x40).unwrap(), i16_, "m16 {x} cw {cw:#x}");
            assert_eq!(m.mem().read_u32(DATA + 0x48).unwrap(), i32_, "m32 {x} cw {cw:#x}");
            assert_eq!(
                u64::from(m.mem().read_u32(DATA + 0x50).unwrap())
                    | u64::from(m.mem().read_u32(DATA + 0x54).unwrap()) << 32,
                want(x),
                "m64 {x} cw {cw:#x}"
            );
            assert_eq!(m.cpu().fpu.tag, 0xFF, "popped");
        }
    }
}
