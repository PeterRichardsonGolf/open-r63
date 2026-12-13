//! Native execution step 2: each HLE port still installed natively, timed against the original
//! running natively (the faster one is installed in native mode). Run it on purpose, on a quiet machine:
//! `cargo test --release --test hle_native_bench -- --ignored --nocapture`. It prints nanoseconds
//! (or microseconds) per call and asserts nothing about them. Game-gated (the player's
//! `Engine.dll` and `D3DDrv.dll`); needs native execution (skipped where the probe refuses).
//!
//! Ports and variants (each variant gets a fresh native machine, one at a time):
//! - `tri_sort` (Engine): the original, and the host sort reached through a crossing;
//! - `d3ddrv_copy` (D3DDrv's MMX block copy): the original, the guest stub (native code, no
//!   crossing; the default) and the host copy (`RS3_GUEST_STUBS=0`, a crossing);
//! - `vector_ctor` (D3DDrv's array constructor, trivial element constructor): the original, the
//!   guest stub (after verification; the default) and the host function (a crossing).

use std::path::{Path, PathBuf};
use std::time::Instant;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use rs3_launch::hle;
use win_api::ProcessConfig;
use x86_jit::Machine;

const DATA: u32 = 0x0100_0000;
const DATA_LEN: u32 = 0x10_0000;
const STACK: u32 = 0x0200_0000;
const CODE: u32 = 0x0300_0000;
/// Engine's triangle sort and D3DDrv's block copy, vector constructor and `GIsSSE` import slot
/// (build 412 RVAs, as in `hle.rs`).
const SORT: u32 = 0x11_1570;
const BLOCK_COPY: u32 = 0x1020;
const VECTOR_CTOR: u32 = 0x1240;
const GIS_SSE_SLOT: u32 = 0x2_c0b0;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let g = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    g.join("system/Engine.dll").is_file().then_some(g)
}

/// A native machine with `dll` loaded and data, stack and code pages; returns it and the base.
fn machine(game: &Path, dll: &str, verify_calls: u32) -> (Machine, u32) {
    let bytes = std::fs::read(game.join("system").join(dll)).unwrap();
    let mut mem = GuestMemory::new_identity().unwrap();
    let img = pe_loader::load_image(&mut mem, dll, &bytes).unwrap();
    mem.map(DATA, DATA_LEN, Prot::RW).unwrap();
    mem.map(STACK, 0x1_0000, Prot::RW).unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    let mut m = Machine::new_native(mem).unwrap();
    let dir = root().join(".run/tests/hle-native-bench");
    let _ = std::fs::create_dir_all(&dir);
    win_api::install(&mut m, ProcessConfig::new(game, &dir));
    // 0: ports start verified (their first-use check is not what is timed).
    m.set_ext(hle::FirstUse::new(verify_calls, None));
    m.cpu_mut().gpr[4] = STACK + 0xF000;
    (m, img.base)
}

/// Guest code at CODE: `n` calls of `target` with `args` pushed (right to left) each time,
/// cdecl (`pop` the arguments) or stdcall.
fn call_loop(m: &mut Machine, target: u32, args: &[u32], cdecl: bool, n: u32) {
    let mut a = CodeAssembler::new(32).unwrap();
    let mut top = a.create_label();
    a.push(esi).unwrap();
    a.mov(esi, n).unwrap();
    a.set_label(&mut top).unwrap();
    for &v in args.iter().rev() {
        a.push(v).unwrap();
    }
    a.mov(eax, target).unwrap();
    a.call(eax).unwrap();
    if cdecl {
        a.add(esp, 4 * args.len() as i32).unwrap();
    }
    a.dec(esi).unwrap();
    a.jnz(top).unwrap();
    a.pop(esi).unwrap();
    a.ret().unwrap();
    m.mem_mut().write_bytes(CODE, &a.assemble(u64::from(CODE)).unwrap()).unwrap();
}

/// Nanoseconds per call of the loop at CODE (`n` calls), after one warm run.
fn time_loop(m: &mut Machine, n: u32) -> f64 {
    m.call(CODE, &[]).unwrap();
    let t = Instant::now();
    m.call(CODE, &[]).unwrap();
    t.elapsed().as_secs_f64() * 1e9 / f64::from(n)
}

fn set_stubs(on: bool) {
    // SAFETY: the only test in this binary, single-threaded; set before each machine is made.
    unsafe { std::env::set_var("RS3_GUEST_STUBS", if on { "1" } else { "0" }) };
}

#[test]
#[ignore]
fn native_ports_against_their_originals() {
    let Some(game) = game() else { return };
    if let Err(why) = x86_jit::native::probe() {
        eprintln!("SKIPPED: native execution unavailable here ({why})");
        return;
    }
    // tri_sort: per sort, records rewritten before each (the same 16 arrays for both).
    let mut seed = 0x1234_5678_9ABC_DEF0u64;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for n in [20usize, 150, 500, 2000] {
        let sets: Vec<Vec<u8>> = (0..16)
            .map(|_| {
                let mut b = Vec::new();
                for i in 0..n as u32 {
                    let k = (rnd() % 100_000) as f32 / 7.0;
                    for w in [k.to_bits(), i * 3, i * 3 + 1, i * 3 + 2] {
                        b.extend(w.to_le_bytes());
                    }
                }
                b
            })
            .collect();
        let rounds = (400_000 / n).max(64);
        let mut us = [0.0; 2];
        for (v, host) in [false, true].into_iter().enumerate() {
            let (mut m, base) = machine(&game, "Engine.dll", 0);
            if host {
                assert!(hle::replace_tri_sort(&mut m, base, false).unwrap(), "build 412's sort");
            }
            m.cpu_mut().fpu.cw = 0x027F;
            m.mem_mut().write_bytes(DATA, &sets[0]).unwrap();
            m.call(base + SORT, &[DATA, n as u32]).unwrap();
            let t = Instant::now();
            for k in 0..rounds {
                m.mem_mut().write_bytes(DATA, &sets[k % 16]).unwrap();
                m.call(base + SORT, &[DATA, n as u32]).unwrap();
            }
            us[v] = t.elapsed().as_secs_f64() * 1e6 / rounds as f64;
        }
        eprintln!("tri_sort {n:5} records: native original {:8.2} us, host + crossing {:8.2} us", us[0], us[1]);
    }

    // d3ddrv_copy: dst, src, bytes (cdecl).
    for len in [64u32, 1024, 16384] {
        let calls = (20_000_000 / len).clamp(2_000, 200_000);
        let mut ns = [0.0; 3];
        for (v, (port, stubs)) in [(false, true), (true, true), (true, false)].into_iter().enumerate() {
            set_stubs(stubs);
            let (mut m, base) = machine(&game, "D3DDrv.dll", 0);
            // GIsSSE (Core's, imported): set, as on any SSE machine.
            m.mem_mut().write_u32(DATA + 0x8_0000, 1).unwrap();
            m.mem_mut().write_u32(base + GIS_SSE_SLOT, DATA + 0x8_0000).unwrap();
            if port {
                assert!(hle::replace_d3ddrv_copy(&mut m, base).unwrap(), "build 412's copy");
            }
            call_loop(&mut m, base + BLOCK_COPY, &[DATA + 0x4_0000, DATA, len], true, calls);
            ns[v] = time_loop(&mut m, calls);
        }
        eprintln!(
            "d3ddrv_copy {len:6} bytes: native original {:8.1} ns, guest stub {:8.1} ns, host + crossing {:8.1} ns",
            ns[0], ns[1], ns[2]
        );
    }

    // vector_ctor: ptr, size, count, ctor (stdcall), with the trivial constructor.
    for count in [1u32, 16, 256] {
        let calls = (4_000_000 / count).clamp(5_000, 500_000);
        let mut ns = [0.0; 3];
        for (v, (port, stubs)) in [(false, true), (true, true), (true, false)].into_iter().enumerate() {
            set_stubs(stubs);
            let (mut m, base) = machine(&game, "D3DDrv.dll", 0);
            let ctor = DATA + 0x9_0000;
            m.mem_mut().write_bytes(ctor, &[0x8B, 0xC1, 0xC3]).unwrap();
            if port {
                assert!(hle::replace_vector_ctor(&mut m, base).unwrap(), "build 412's iterator");
            }
            call_loop(&mut m, base + VECTOR_CTOR, &[DATA, 12, count, ctor], false, calls);
            ns[v] = time_loop(&mut m, calls);
        }
        eprintln!(
            "vector_ctor {count:4} elements: native original {:8.1} ns, guest stub {:8.1} ns, host + crossing {:8.1} ns",
            ns[0], ns[1], ns[2]
        );
    }
}
