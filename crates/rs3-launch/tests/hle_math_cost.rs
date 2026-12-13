//! What one call of each host math function costs against its translated original, and what
//! entering any host function costs: a guest loop calls each one many times, timed. Run it on
//! purpose (`cargo test --release --test hle_math_cost -- --ignored --nocapture`); it prints
//! nanoseconds per call and asserts nothing about them. Game-gated (the player's `Core.dll`).
//!
//! Per function, five loops with the same caller code:
//! - `ret`: a guest stub that only returns (the call and return themselves);
//! - `empty`: a host function that only returns, reached through a `jmp` at the entry, as a
//!   replacement is (the cost of entering the host);
//! - `original`: the translated original;
//! - `host`: the replacement, through the `jmp` at the function's entry;
//! - `direct`: the replacement's thunk called straight (no `jmp` hop).

use std::path::PathBuf;
use std::time::Instant;

use guest_mem::{GuestMemory, Prot};
use rs3_launch::hle::{self, MathFn};
use win_api::ProcessConfig;
use x86_jit::{ExecError, HostRet, Machine};

const DATA: u32 = 0x0100_0000;
const STACK: u32 = 0x0200_0000;
const CODE: u32 = 0x0300_0000;
const THIS: u32 = DATA + 0x100;
const ARG: u32 = DATA + 0x200;
const OUT: u32 = DATA + 0x300;
const CALLS: u32 = 200_000;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let g = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"));
    g.join("system/Core.dll").is_file().then_some(g)
}

fn machine(game: &std::path::Path, host: bool) -> (Machine, u32) {
    let bytes = std::fs::read(game.join("system/Core.dll")).unwrap();
    let mut mem = GuestMemory::new().unwrap();
    let img = pe_loader::load_image(&mut mem, "Core.dll", &bytes).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    mem.map(STACK, 0x1_0000, Prot::RW).unwrap();
    mem.map(CODE, 0x1_0000, Prot::RWX).unwrap();
    // Plain values: a near-identity matrix and coords, a valid box, a point inside it.
    let mut d = Vec::new();
    for k in 0..16 {
        d.extend((if k % 5 == 0 { 1.0f32 } else { 0.01 * k as f32 }).to_le_bytes());
    }
    d.extend([0u8; 0x40]);
    mem.write_bytes(THIS, &d).unwrap();
    let mut b = Vec::new();
    for x in [-1.0f32, -2.0, -3.0, 1.0, 2.0, 3.0] {
        b.extend(x.to_le_bytes());
    }
    b.extend([1, 0, 0, 0]);
    mem.write_bytes(THIS + 0x80, &b).unwrap();
    let mut a = Vec::new();
    for x in [0.5f32, -0.25, 0.125, 1.0] {
        a.extend(x.to_le_bytes());
    }
    a.extend(&b);
    mem.write_bytes(ARG, &a).unwrap();
    let mut m = Machine::new(mem).unwrap();
    let dir = root().join(".run/tests/hle-math-cost");
    let _ = std::fs::create_dir_all(&dir);
    win_api::install(&mut m, ProcessConfig::new(game, &dir));
    m.set_budget(u64::MAX);
    if host {
        assert_eq!(
            hle::replace_math(&mut m, img.base, &MathFn::ALL, false).unwrap(),
            MathFn::ALL.to_vec()
        );
    }
    (m, img.base)
}

/// `this` and the stack arguments each function is called with.
fn inputs(f: MathFn) -> (u32, Vec<u32>) {
    match f {
        MathFn::MatMul => {
            let mut a = vec![OUT];
            for k in 0..16u32 {
                a.push((if k % 5 == 0 { 1.0f32 } else { 0.02 * k as f32 }).to_bits());
            }
            (THIS, a)
        }
        MathFn::TransformPlane => (THIS, vec![OUT, ARG]),
        MathFn::Determinant => (THIS, vec![]),
        MathFn::TransformVector | MathFn::TransformPoint => (0, vec![THIS, ARG, OUT]),
        MathFn::BoxAddPoint => (THIS + 0x80, vec![ARG]),
        MathFn::BoxAddBox => (THIS + 0x80, vec![ARG + 0x10]),
    }
}

/// Stack bytes the callee pops (`ret n`), or `None` for cdecl.
fn callee_pops(f: MathFn) -> Option<u16> {
    match f {
        MathFn::MatMul => Some(0x44),
        MathFn::TransformPlane => Some(8),
        MathFn::Determinant => Some(0),
        MathFn::TransformVector | MathFn::TransformPoint => None,
        MathFn::BoxAddPoint | MathFn::BoxAddBox => Some(4),
    }
}

/// A loop at `at` calling `target` `CALLS` times with `this` and `args`.
fn caller(at: u32, target: u32, this: u32, args: &[u32], cdecl: bool) -> Vec<u8> {
    let mut c = vec![0x53, 0xBB]; // push ebx; mov ebx, CALLS
    c.extend(CALLS.to_le_bytes());
    let top = c.len();
    for &a in args.iter().rev() {
        c.push(0x68); // push imm32
        c.extend(a.to_le_bytes());
    }
    c.push(0xB9); // mov ecx, this
    c.extend(this.to_le_bytes());
    c.push(0xE8); // call target
    let next = at + c.len() as u32 + 4;
    c.extend(target.wrapping_sub(next).to_le_bytes());
    if cdecl && !args.is_empty() {
        c.extend([0x83, 0xC4, 4 * args.len() as u8]); // add esp, n
    }
    c.push(0x4B); // dec ebx
    c.extend([0x0F, 0x85]); // jnz top
    let next = at + c.len() as u32 + 4;
    c.extend((at + top as u32).wrapping_sub(next).to_le_bytes());
    c.extend([0x5B, 0xC3]); // pop ebx; ret
    c
}

fn empty_ret(m: &mut Machine) -> Result<HostRet, ExecError> {
    let _ = m;
    Ok(HostRet::Ret)
}
fn empty_ret_n<const N: u32>(m: &mut Machine) -> Result<HostRet, ExecError> {
    let _ = m;
    Ok(HostRet::RetN(N))
}

/// Nanoseconds per call of `target` (best of five runs, after a warm-up).
fn time(m: &mut Machine, target: u32, f: MathFn) -> f64 {
    let (this, args) = inputs(f);
    let at = CODE + 0x8000;
    let code = caller(at, target, this, &args, callee_pops(f).is_none());
    m.mem_mut().write_bytes(at, &code).unwrap();
    m.forget_translations();
    m.cpu_mut().gpr[4] = STACK + 0x8000;
    m.cpu_mut().fpu.cw = 0x027F;
    m.call(at, &[]).unwrap();
    let mut best = f64::MAX;
    for _ in 0..5 {
        let t = Instant::now();
        m.call(at, &[]).unwrap();
        best = best.min(t.elapsed().as_nanos() as f64 / f64::from(CALLS));
    }
    best
}

/// `jmp rel32` at `from` to `to`.
fn jmp(from: u32, to: u32) -> Vec<u8> {
    let mut j = vec![0xE9];
    j.extend(to.wrapping_sub(from + 5).to_le_bytes());
    j
}

#[test]
#[ignore = "a measurement: run on purpose with --ignored --nocapture"]
fn per_call_cost() {
    let Some(game) = game() else { return };
    let (mut orig, base) = machine(&game, false);
    let (mut host, _) = machine(&game, true);
    println!("ns per call (53-bit precision, {CALLS} calls, best of 5)");
    println!(
        "{:18} {:>7} {:>7} {:>9} {:>7} {:>7}",
        "function", "ret", "empty", "original", "host", "direct"
    );
    for f in MathFn::ALL {
        let pops = callee_pops(f);
        // A returning stub, and an empty host function behind a `jmp`.
        let stub = CODE + 0x100 * (1 + f as u32);
        let r = match pops {
            Some(n) if n > 0 => vec![0xC2, n as u8, (n >> 8) as u8],
            _ => vec![0xC3],
        };
        orig.mem_mut().write_bytes(stub, &r).unwrap();
        let empty: x86_jit::HostFn = match pops.unwrap_or(0) {
            0 => empty_ret,
            4 => empty_ret_n::<4>,
            8 => empty_ret_n::<8>,
            _ => empty_ret_n::<0x44>,
        };
        let thunk = orig.register_host("test", &format!("empty {f:?}"), empty);
        let via = stub + 0x80;
        orig.mem_mut().write_bytes(via, &jmp(via, thunk)).unwrap();
        let entry = base + f.rva();
        let ret = time(&mut orig, stub, f);
        let empty = time(&mut orig, via, f);
        let original = time(&mut orig, entry, f);
        let h = time(&mut host, entry, f);
        let rel = host.mem().read_u32(entry + 1).unwrap();
        let direct = time(&mut host, entry.wrapping_add(5).wrapping_add(rel), f);
        println!(
            "{:18} {ret:7.1} {empty:7.1} {original:9.1} {h:7.1} {direct:7.1}",
            format!("{f:?}")
        );
    }
    let calls: u64 = hle::math_stats(&host).iter().map(|(_, s)| s.calls).sum();
    let original: u64 = hle::math_stats(&host).iter().map(|(_, s)| s.original).sum();
    assert!(
        calls > 0 && original == 0,
        "{calls} calls, {original} to the original"
    );
}
