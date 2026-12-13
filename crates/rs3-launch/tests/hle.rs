//! Host replacements for hot guest utility functions, on synthetic D3DDrv code with build
//! 412's header numbers and structural facts; and, game-gated, the player's own D3DDrv.dll.

use std::path::PathBuf;

use guest_mem::{GuestMemory, Prot};
use rs3_launch::hle;
use x86_jit::Machine;

const BASE: u32 = 0x1000_0000;
const DATA: u32 = 0x2000_0000;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// D3DDrv's row of `data/pe-identity-1.60.csv`: TimeDateStamp, SizeOfImage, CheckSum (0 where
/// the table leaves the cell empty, as it is then not compared).
fn identity_row() -> (u32, u32, u32) {
    let id =
        x86_jit::pe_id::build_412("D3DDrv.dll").expect("D3DDrv.dll is not in the identity table");
    (id.time_date_stamp, id.size_of_image, id.checksum.unwrap_or(0))
}

/// A PE32 header at `base` with `stamp` and D3DDrv's other numbers.
fn header(m: &mut Machine, base: u32, stamp: u32) {
    let (_, size, sum) = identity_row();
    let mem = m.mem_mut();
    mem.write_u16(base, 0x5A4D).unwrap();
    mem.write_u32(base + 0x3c, 0x80).unwrap();
    mem.write_u32(base + 0x80, 0x4550).unwrap();
    mem.write_u32(base + 0x88, stamp).unwrap();
    mem.write_u16(base + 0x98, 0x10b).unwrap();
    mem.write_u32(base + 0x98 + 56, size).unwrap();
    mem.write_u32(base + 0x98 + 64, sum).unwrap();
}

/// Where build 412's D3DDrv keeps the `GIsSSE` import cell (its preferred base, no relocation).
const GIS_SSE_CELL: u32 = 0x1002_C0B0;

/// Our stand-in for the D3DDrv block copy (0x200 bytes, as build 412's), built with the
/// assembler: its prologue and the read of the cell at `cell` (`GIsSSE`'s, for the real thing),
/// then a plain forward byte copy (`rep movsb`) so the unpatched function also works; `int3` to
/// the end.
fn d3ddrv_copy_reading(cell: u32) -> Vec<u8> {
    use iced_x86::code_asm::*;
    let at = u64::from(BASE + 0x1020);
    let mut a = CodeAssembler::new(32).unwrap();
    a.push(ebp).unwrap();
    a.mov(ebp, esp).unwrap();
    a.push(ebx).unwrap();
    a.push(esi).unwrap();
    a.push(edi).unwrap();
    a.mov(eax, dword_ptr(cell)).unwrap();
    a.cmp(dword_ptr(eax), 0).unwrap();
    a.je(at + 0x1e4).unwrap(); // inside: the int3 padding, never taken in the tests
    a.mov(ecx, dword_ptr(ebp + 0x10)).unwrap();
    a.mov(edi, dword_ptr(ebp + 8)).unwrap();
    a.mov(esi, dword_ptr(ebp + 0xc)).unwrap();
    a.cld().unwrap();
    a.rep().movsb().unwrap();
    a.pop(edi).unwrap();
    a.pop(esi).unwrap();
    a.pop(ebx).unwrap();
    a.pop(ebp).unwrap();
    a.ret().unwrap();
    let mut c = a.assemble(at).unwrap();
    c.resize(0x200, 0xCC);
    c
}

fn d3ddrv_copy() -> Vec<u8> {
    d3ddrv_copy_reading(GIS_SSE_CELL)
}

fn machine(code: &[u8]) -> Machine {
    // These cover the host versions (the guest stubs need win-api's heap; hle_stubs.rs
    // checks those).
    // SAFETY: every test in this binary sets the same value.
    unsafe { std::env::set_var("RS3_GUEST_STUBS", "0") };
    let mut mem = GuestMemory::new().unwrap();
    mem.map(BASE, 0x3_0000, Prot::RWX).unwrap();
    mem.map(DATA, 0x2_0000, Prot::RW).unwrap();
    mem.write_u32(GIS_SSE_CELL, DATA + 0x1_F000).unwrap(); // GIsSSE's import cell
    mem.write_bytes(BASE + 0x1020, code).unwrap();
    let mut m = Machine::new(mem).unwrap();
    header(&mut m, BASE, identity_row().0);
    m
}

#[test]
fn the_d3ddrv_copy_runs_on_the_host_and_keeps_the_callers_registers() {
    let mut m = machine(&d3ddrv_copy());
    assert!(hle::replace_d3ddrv_copy(&mut m, BASE).unwrap());
    let src: Vec<u8> = (0..70_000u32).map(|i| (i * 31 + 7) as u8).collect();
    m.mem_mut().write_bytes(DATA, &src[..0x1_0000]).unwrap();
    m.cpu_mut().gpr[3] = 0x1111; // ebx
    m.cpu_mut().gpr[6] = 0x2222; // esi
    m.cpu_mut().gpr[7] = 0x3333; // edi
    m.cpu_mut().fpu.tag = 0;
    m.call(BASE + 0x1020, &[DATA + 0x1_0000, DATA, 0x1_0000]).unwrap();
    let mut out = vec![0; 0x1_0000];
    m.mem().read_bytes(DATA + 0x1_0000, &mut out).unwrap();
    assert_eq!(out, &src[..0x1_0000]);
    let g = m.cpu().gpr;
    assert_eq!((g[3], g[6], g[7]), (0x1111, 0x2222, 0x3333));
    assert_eq!(m.cpu().fpu.tag, 0xFF, "emms: all x87 tags empty");
}

#[test]
fn a_different_function_is_left_alone() {
    // Another module's header.
    let mut m = machine(&d3ddrv_copy());
    header(&mut m, BASE, identity_row().0 ^ 1);
    assert!(!hle::replace_d3ddrv_copy(&mut m, BASE).unwrap(), "another header");
    // Other facts: it reads another cell than `GIsSSE`'s.
    let code = d3ddrv_copy_reading(GIS_SSE_CELL + 4);
    let mut m = machine(&code);
    assert!(!hle::replace_d3ddrv_copy(&mut m, BASE).unwrap(), "another absolute read");
    let mut kept = vec![0u8; code.len()];
    m.mem().read_bytes(BASE + 0x1020, &mut kept).unwrap();
    assert_eq!(kept, code, "left as it was");
}

/// Stand-ins for D3DDrv's `PushHit` and `PopHit` (RVA, length, the viewport store's RVA and
/// its register's ModRM byte, the `LockRect` call's RVA): `nop`s with build 412's lengths, the
/// viewport stored in a local and the virtual call where build 412 has them, `ret 8` at the end.
const HIT_FNS: [(u32, usize, u32, u8, u32); 2] = [
    (0x11bd0, 0x28f, 0x11c10, 0x5D, 0x11c9a),
    (0x11e90, 0x3b6, 0x11eca, 0x75, 0x11f4f),
];

fn hit_fns(m: &mut Machine) {
    for (rva, len, store, reg, call) in HIT_FNS {
        let mut c = vec![0x90u8; len];
        c[len - 3..].copy_from_slice(&[0xC2, 0x08, 0x00]); // ret 8
        let s = (store - rva) as usize;
        c[s..s + 3].copy_from_slice(&[0x89, reg, 0xE8]); // the viewport into its local
        let k = (call - rva) as usize;
        c[k..k + 3].copy_from_slice(&[0xFF, 0x51, 0x24]); // the lock, through the vtable
        m.mem_mut().write_bytes(BASE + rva, &c).unwrap();
    }
}

/// A machine with the hit-test functions, a viewport whose hit box is 5x5 at (318, 238), and
/// a stack whose `[esp]` is `back` (as at `LockRect`'s entry) and whose frame holds the viewport.
fn hit_lock_machine(back: u32) -> Machine {
    let mut m = machine(&d3ddrv_copy());
    hit_fns(&mut m);
    let vp = DATA + 0x1000;
    for (o, v) in [(0x174, 318), (0x178, 238), (0x17c, 5), (0x180, 5)] {
        m.mem_mut().write_u32(vp + o, v).unwrap();
    }
    let (esp, ebp) = (DATA + 0x8000, DATA + 0x8100);
    m.mem_mut().write_u32(esp, back).unwrap();
    m.mem_mut().write_u32(ebp - 0x18, vp).unwrap();
    m.cpu_mut().gpr[4] = esp;
    m.cpu_mut().gpr[5] = ebp;
    m
}

#[test]
fn a_hit_test_lock_names_the_viewports_hit_box() {
    let hit = d3d8::Rect {
        x: 318,
        y: 238,
        w: 5,
        h: 5,
    };
    for back in [BASE + 0x11c9d, BASE + 0x11f52] {
        let m = hit_lock_machine(back);
        assert_eq!(hle::hit_test_lock_box(&m, BASE), Some(hit), "{back:#x}");
    }
    // Any other caller (DisplayVideo, ReadPixels) gets no hint.
    let m = hit_lock_machine(BASE + 0x2000);
    assert_eq!(hle::hit_test_lock_box(&m, BASE), None);
}

#[test]
fn the_hit_test_hint_needs_build_412s_header_and_facts() {
    let hint = |change: &dyn Fn(&mut Machine)| {
        let mut m = hit_lock_machine(BASE + 0x11c9d);
        d3d8::install(&mut m, Box::new(d3d8::NullRenderer::new().0), None);
        change(&mut m);
        hle::hint_hit_test_locks(&mut m, BASE).unwrap()
    };
    assert!(hint(&|_| {}));
    assert!(!hint(&|m| header(m, BASE, identity_row().0 ^ 1)), "another header");
    // A call of the next vtable slot where the lock is.
    assert!(!hint(&|m| m.mem_mut().write_u8(BASE + 0x11f4f + 2, 0x28).unwrap()), "another call");
    // The viewport stored elsewhere (the next local).
    assert!(!hint(&|m| m.mem_mut().write_u8(BASE + 0x11c10 + 2, 0xEC).unwrap()), "another store");
    // A trap in PushHit.
    assert!(!hint(&|m| m.mem_mut().write_u8(BASE + 0x11bd0 + 0x100, 0xCC).unwrap()), "other facts");
}

fn game() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let g = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"));
    g.join("system/D3DDrv.dll").is_file().then_some(g)
}

/// The player's own D3DDrv.dll has build 412's header and facts: the block copy and the
/// hit-test hint both go in.
#[test]
fn the_players_d3ddrv_takes_the_block_copy_and_the_hit_hint() {
    let Some(game) = game() else { return };
    // SAFETY: every test in this binary sets the same value (see `machine`).
    unsafe { std::env::set_var("RS3_GUEST_STUBS", "0") };
    let bytes = std::fs::read(game.join("system/D3DDrv.dll")).unwrap();
    let mut mem = GuestMemory::new().unwrap();
    let img = pe_loader::load_image(&mut mem, "D3DDrv.dll", &bytes).unwrap();
    let mut m = Machine::new(mem).unwrap();
    d3d8::install(&mut m, Box::new(d3d8::NullRenderer::new().0), None);
    assert!(hle::hint_hit_test_locks(&mut m, img.base).unwrap(), "hit-test hint");
    assert!(hle::replace_d3ddrv_copy(&mut m, img.base).unwrap(), "block copy");
}

/// The script profiler's call-outs go in on the player's own Core.dll: its header is build
/// 412's and its instructions are where the call-outs expect them.
#[test]
fn the_players_core_takes_the_script_call_outs() {
    let Some(game) = game() else { return };
    let bytes = std::fs::read(game.join("system/Core.dll")).unwrap();
    let mut mem = GuestMemory::new().unwrap();
    let img = pe_loader::load_image(&mut mem, "Core.dll", &bytes).unwrap();
    let mut m = Machine::new(mem).unwrap();
    let dir = root().join(".run/tests/hle");
    let _ = std::fs::create_dir_all(&dir);
    win_api::install(&mut m, win_api::ProcessConfig::new(&game, &dir));
    assert!(hle::script_calls::install(&mut m, img.base).unwrap());
    hle::script_calls::uninstall(&mut m).unwrap();
    // Another Core: left alone.
    let mut mem = GuestMemory::new().unwrap();
    let img = pe_loader::load_image(&mut mem, "Core.dll", &bytes).unwrap();
    let mut m = Machine::new(mem).unwrap();
    win_api::install(&mut m, win_api::ProcessConfig::new(&game, &dir));
    let stamp_at = img.base + m.mem().read_u32(img.base + 0x3c).unwrap() + 8;
    let stamp = m.mem().read_u32(stamp_at).unwrap();
    m.mem_mut().write_u32(stamp_at, stamp ^ 1).unwrap();
    assert!(!hle::script_calls::install(&mut m, img.base).unwrap());
}
