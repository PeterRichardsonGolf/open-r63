//! The host math natives (`Core.dll` build 412: `FMatrix::operator*`, `TransformFPlane`,
//! `Determinant`, the vector-by-coords transforms and both `FBox::operator+=`) against the
//! translated originals, on synthetic inputs at every x87 precision. Two machines get the same
//! inputs, one with the host functions installed; every register, the x87 state, the data and
//! the stack from ESP up must come out the same. Game-gated: the code under test is the
//! player's own `Core.dll`.

use std::path::PathBuf;

use guest_mem::{GuestMemory, Prot};
use rs3_launch::hle::{self, MathFn};
use win_api::ProcessConfig;
use x86_jit::Machine;

const DATA: u32 = 0x0100_0000;
const DATA_LEN: u32 = 0x1_0000;
const STACK: u32 = 0x0200_0000;
const STACK_LEN: u32 = 0x1_0000;
/// ESP at the call.
const FRAME: u32 = STACK + 0x8000;

/// Where inputs and outputs go in `DATA`.
const THIS: u32 = DATA + 0x100;
const ARG: u32 = DATA + 0x200;
const OUT: u32 = DATA + 0x300;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Exact flags after returns, so they can be compared, for every machine in this binary.
fn set_env() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: every test calls this first, before it reads the environment or makes a
    // machine, so a test thread either sets the value here or waits until it is set; no
    // other thread reads the environment meanwhile (libtest reads it before starting tests).
    ONCE.call_once(|| unsafe { std::env::set_var("RS3_FLAGS_ABI", "0") });
}

fn game() -> Option<PathBuf> {
    set_env();
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let g = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"));
    g.join("system/Core.dll").is_file().then_some(g)
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
    /// A float in about [-r, r]; with `specials`, now and then an edge value (zeros,
    /// denormals, huge values, infinities; their products and sums make NaNs too).
    fn float(&mut self, r: f32, specials: bool) -> f32 {
        if specials && self.below(12) == 0 {
            let s = [
                0.0,
                -0.0,
                f32::MIN_POSITIVE,
                1.0e-41,
                -3.0e-42,
                f32::MAX,
                -f32::MAX,
                f32::INFINITY,
                f32::NEG_INFINITY,
                1.0e30,
                -1.0e-30,
            ];
            return s[self.below(s.len() as u32) as usize];
        }
        (self.next() as f32 / u32::MAX as f32 * 2.0 - 1.0) * r
    }
    fn floats(&mut self, n: usize, r: f32, specials: bool) -> Vec<u8> {
        (0..n)
            .flat_map(|_| self.float(r, specials).to_le_bytes())
            .collect()
    }
}

/// A machine with Core.dll mapped at its preferred base, its data and stack, and the host
/// functions installed when `host` is set (`Some(check)`).
struct Rig {
    m: Machine,
    base: u32,
}

fn rig(game: &std::path::Path, host: Option<bool>) -> Rig {
    let bytes = std::fs::read(game.join("system/Core.dll")).unwrap();
    let mut mem = GuestMemory::new().unwrap();
    let img = pe_loader::load_image(&mut mem, "Core.dll", &bytes).unwrap();
    mem.map(DATA, DATA_LEN, Prot::RW).unwrap();
    mem.map(STACK, STACK_LEN, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    let dir = root().join(".run/tests/hle-math");
    let _ = std::fs::create_dir_all(&dir);
    win_api::install(&mut m, ProcessConfig::new(game, &dir));
    let base = img.base;
    if let Some(check) = host {
        let got = hle::replace_math(&mut m, base, &MathFn::ALL, check).unwrap();
        assert_eq!(got, MathFn::ALL.to_vec(), "build 412's functions");
    }
    Rig { m, base }
}

/// One call's inputs.
struct Case {
    data: Vec<u8>,
    gpr: [u32; 8],
    args: Vec<u32>,
    st: [f64; 8],
    top: u8,
    tag: u8,
    sw: u16,
}

/// Which input the output (or, for the boxes, the argument) overlaps.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Alias {
    None,
    /// The pointer argument (MatMul: `this`; the boxes: part of the box).
    Arg,
    /// `this` (MatMul: its by-value argument on the stack; the boxes: the box itself).
    This,
}

/// Inputs for `f`: random registers and x87 state; `this` (a matrix, coords or a box) at
/// `THIS`, a pointer argument's data at `ARG`, output at `OUT`, unless `alias` puts the output
/// (or the boxes' argument) over an input.
fn case(rng: &mut Rng, f: MathFn, specials: bool, alias: Alias) -> Case {
    let mut data: Vec<u8> = (0..DATA_LEN).map(|_| rng.next() as u8).collect();
    let mut put = |at: u32, b: &[u8]| {
        let k = (at - DATA) as usize;
        data[k..k + b.len()].copy_from_slice(b);
    };
    let mut gpr = [0u32; 8];
    for g in &mut gpr {
        *g = rng.next();
    }
    gpr[4] = FRAME;
    gpr[1] = THIS;
    let mut args = Vec::new();
    match f {
        MathFn::MatMul => {
            put(THIS, &rng.floats(16, 100.0, specials));
            // `Alias::This`: the result over `Other`, the 16 words `Machine::call` pushes
            // just below ESP after the result pointer.
            args.push(match alias {
                Alias::None => OUT,
                Alias::Arg => THIS,
                Alias::This => FRAME - 0x40,
            });
            for _ in 0..16 {
                args.push(rng.float(100.0, specials).to_bits());
            }
        }
        MathFn::TransformPlane => {
            put(THIS, &rng.floats(16, 100.0, specials));
            put(ARG, &rng.floats(4, 1000.0, specials));
            let ret = match alias {
                Alias::None => OUT,
                Alias::Arg => ARG,
                Alias::This => THIS,
            };
            args.extend([ret, ARG]);
        }
        MathFn::Determinant => {
            put(THIS, &rng.floats(16, 10.0, specials));
        }
        MathFn::TransformVector | MathFn::TransformPoint => {
            put(THIS, &rng.floats(12, 100.0, specials));
            put(ARG, &rng.floats(3, 1000.0, specials));
            let out = match alias {
                Alias::None => OUT,
                Alias::Arg => ARG,
                Alias::This => THIS,
            };
            args.extend([THIS, ARG, out]);
        }
        MathFn::BoxAddPoint | MathFn::BoxAddBox => {
            let mut b = rng.floats(6, 1000.0, specials);
            // The valid flag: zero, one, or another non-zero byte; then padding.
            b.push([0, 1, 0x80, 0][rng.below(4) as usize]);
            b.extend([rng.next() as u8, rng.next() as u8, rng.next() as u8]);
            put(THIS, &b);
            if f == MathFn::BoxAddPoint {
                put(ARG, &rng.floats(3, 1000.0, specials));
            } else {
                let mut o = rng.floats(6, 1000.0, specials);
                o.push([0, 1, 0x80, 7][rng.below(4) as usize]);
                o.extend([rng.next() as u8, rng.next() as u8, rng.next() as u8]);
                put(ARG, &o);
                // Now and then the same box, or one with equal corners.
                if rng.below(8) == 0 {
                    put(ARG, &b);
                }
            }
            args.push(match alias {
                Alias::None => ARG,
                Alias::Arg => THIS + 8,
                Alias::This => THIS,
            });
        }
    }
    let mut st = [0f64; 8];
    for s in &mut st {
        *s = f64::from(rng.float(10.0, false));
    }
    Case {
        data,
        gpr,
        args,
        st,
        top: rng.below(8) as u8,
        tag: rng.next() as u8,
        sw: rng.next() as u16 & 0xC7FF,
    }
}

/// Everything a call could leave: registers, flags, the x87 state, the data and the stack
/// from ESP up.
#[derive(PartialEq, Eq, Debug)]
struct State {
    gpr: [u32; 8],
    flags: u32,
    st: [u64; 8],
    top: u8,
    tag: u8,
    sw: u16,
    cw: u16,
    data: Vec<u8>,
    frame: Vec<u8>,
}

fn run(r: &mut Rig, f: MathFn, x: &Case, cw: u16) -> State {
    let m = &mut r.m;
    m.mem_mut().write_bytes(DATA, &x.data).unwrap();
    m.mem_mut()
        .write_bytes(STACK, &vec![0x5A; STACK_LEN as usize])
        .unwrap();
    let c = m.cpu_mut();
    c.gpr = x.gpr;
    c.flags = 0x202;
    c.fpu.st = x.st;
    c.fpu.top = x.top;
    c.fpu.tag = x.tag;
    c.fpu.sw = x.sw;
    c.fpu.cw = cw;
    m.call(r.base + f.rva(), &x.args).unwrap();
    let c = m.cpu();
    let mut data = vec![0u8; DATA_LEN as usize];
    m.mem().read_bytes(DATA, &mut data).unwrap();
    let mut frame = vec![0u8; 0x200];
    m.mem().read_bytes(FRAME, &mut frame).unwrap();
    State {
        gpr: c.gpr,
        flags: c.flags & 0x8D5,
        st: c.fpu.st.map(f64::to_bits),
        top: c.fpu.top,
        tag: c.fpu.tag,
        sw: c.fpu.sw,
        cw: c.fpu.cw,
        data,
        frame,
    }
}

fn first_difference(a: &State, b: &State) -> String {
    if a.data != b.data {
        let k = a
            .data
            .iter()
            .zip(&b.data)
            .position(|(x, y)| x != y)
            .unwrap();
        let at = k & !3;
        let w = |d: &[u8]| u32::from_le_bytes(d[at..at + 4].try_into().unwrap());
        return format!(
            "data +{at:#x}: original {:#010x} host {:#010x}",
            w(&a.data),
            w(&b.data)
        );
    }
    if a.frame != b.frame {
        let k = a
            .frame
            .iter()
            .zip(&b.frame)
            .position(|(x, y)| x != y)
            .unwrap();
        return format!("frame +{:#x}", k & !3);
    }
    format!(
        "registers: original {:x?} {:x} {:x?} top {} tag {:x} sw {:x}; host {:x?} {:x} {:x?} top {} tag {:x} sw {:x}",
        a.gpr, a.flags, a.st, a.top, a.tag, a.sw, b.gpr, b.flags, b.st, b.top, b.tag, b.sw
    )
}

/// 24-bit precision (as Direct3D 8 sets it), 53-bit (as Embassy runs) and 64-bit, round to
/// nearest.
const PRECISIONS: [u16; 3] = [0x007F, 0x027F, 0x037F];

fn stats(m: &Machine, f: MathFn) -> hle::MathStats {
    hle::math_stats(m)
        .into_iter()
        .find(|(g, _)| *g == f)
        .expect("installed")
        .1
}

#[test]
fn every_function_matches_the_original_at_every_precision() {
    let Some(game) = game() else { return };
    let mut original = rig(&game, None);
    let mut host = rig(&game, Some(false));
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for f in MathFn::ALL {
        let mut runs = 0;
        for &cw in &PRECISIONS {
            for round in 0..300 {
                let alias = match round % 17 {
                    5 => Alias::Arg,
                    11 => Alias::This,
                    _ => Alias::None,
                };
                let x = case(&mut rng, f, round % 3 == 2, alias);
                let want = run(&mut original, f, &x, cw);
                let got = run(&mut host, f, &x, cw);
                assert!(
                    want == got,
                    "{f:?} cw {cw:#x} round {round}: {}",
                    first_difference(&want, &got)
                );
                runs += 1;
            }
        }
        let s = stats(&host.m, f);
        assert_eq!(s.calls, runs, "{f:?}");
        assert_eq!(s.pc24, runs / 3, "{f:?}: one precision in three is 24-bit");
        // Overlapping boxes go to the original; everything else runs on the host.
        let max_original = if matches!(f, MathFn::BoxAddPoint | MathFn::BoxAddBox) {
            2 * (runs / 17 + 3)
        } else {
            0
        };
        assert!(s.original <= max_original, "{f:?} {s:?}");
    }
}

#[test]
fn directed_rounding_runs_the_original() {
    let Some(game) = game() else { return };
    let mut original = rig(&game, None);
    let mut host = rig(&game, Some(false));
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    let arith = [
        MathFn::MatMul,
        MathFn::TransformPlane,
        MathFn::Determinant,
        MathFn::TransformVector,
        MathFn::TransformPoint,
    ];
    for f in arith {
        for cw in [0x047F, 0x087F, 0x0C7F, 0x067F, 0x0E7F] {
            let x = case(&mut rng, f, false, Alias::None);
            let want = run(&mut original, f, &x, cw);
            let got = run(&mut host, f, &x, cw);
            assert!(
                want == got,
                "{f:?} cw {cw:#x}: {}",
                first_difference(&want, &got)
            );
        }
        let s = stats(&host.m, f);
        assert_eq!((s.calls, s.original), (5, 5), "{f:?}");
    }
    // The boxes only compare and copy f32 values: rounding does not change them.
    for f in [MathFn::BoxAddPoint, MathFn::BoxAddBox] {
        for cw in [0x047F, 0x0C7F] {
            let x = case(&mut rng, f, true, Alias::None);
            let want = run(&mut original, f, &x, cw);
            let got = run(&mut host, f, &x, cw);
            assert!(
                want == got,
                "{f:?} cw {cw:#x}: {}",
                first_difference(&want, &got)
            );
        }
        assert_eq!(stats(&host.m, f).original, 0, "{f:?}");
    }
}

#[test]
fn check_mode_compares_every_call_and_reports_a_difference() {
    let Some(game) = game() else { return };
    let mut original = rig(&game, None);
    let mut checked = rig(&game, Some(true));
    let mut rng = Rng(0x0BAD_CAFE_F00D_1234);
    for f in MathFn::ALL {
        let mut runs = 0;
        for &cw in &PRECISIONS {
            for round in 0..20 {
                let x = case(&mut rng, f, round % 2 == 1, Alias::None);
                let want = run(&mut original, f, &x, cw);
                let got = run(&mut checked, f, &x, cw);
                assert!(
                    want == got,
                    "{f:?} cw {cw:#x}: {}",
                    first_difference(&want, &got)
                );
                runs += 1;
            }
        }
        let s = stats(&checked.m, f);
        assert_eq!((s.checked, s.mismatches), (runs, 0), "{f:?} {s:?}");
        // A copy of the original that computes something else (one operand changed): the
        // check must say so.
        let at = hle::math_original(&checked.m, f).expect("installed");
        let (off, from, to) = match f {
            // Reads another element of the argument.
            MathFn::MatMul => (6, 0x58, 0x5C),
            // The return pointer instead of the plane.
            MathFn::TransformPlane => (12, 0x24, 0x20),
            // Multiplies by another element.
            MathFn::Determinant => (6, 0x3C, 0x38),
            // The vector instead of the coords.
            MathFn::TransformVector | MathFn::TransformPoint => (9, 0x0C, 0x10),
            // The first compare's flag mask drops one of its two bits.
            MathFn::BoxAddPoint => (0x1d, 0x41, 0x40),
            MathFn::BoxAddBox => (0x2b, 0x41, 0x40),
        };
        let b = checked.m.mem().read_u8(at + off).unwrap();
        assert_eq!(b, from, "{f:?}: the byte to change");
        checked.m.mem_mut().write_u8(at + off, to).unwrap();
        checked.m.forget_translations();
        let before = stats(&checked.m, f).mismatches;
        let mut seen = false;
        for _ in 0..20 {
            let x = case(&mut rng, f, false, Alias::None);
            run(&mut checked, f, &x, 0x027F);
            seen |= stats(&checked.m, f).mismatches > before;
        }
        assert!(seen, "{f:?}: a changed original is reported");
        checked.m.mem_mut().write_u8(at + off, from).unwrap();
        checked.m.forget_translations();
    }
}

#[test]
fn another_build_is_left_alone() {
    let Some(game) = game() else { return };
    let mut r = rig(&game, None);
    let base = r.base;
    // Another build's header: none goes in.
    let stamp_at = base + r.m.mem().read_u32(base + 0x3c).unwrap() + 8;
    let stamp = r.m.mem().read_u32(stamp_at).unwrap();
    r.m.mem_mut().write_u32(stamp_at, stamp ^ 1).unwrap();
    assert!(hle::replace_math(&mut r.m, base, &MathFn::ALL, false).unwrap().is_empty());
    r = rig(&game, None);
    // A changed byte: refused by the structural facts, or installed but checked against the
    // original before it is ever on; the others go in either way.
    for f in MathFn::ALL {
        let at = base + f.rva() + 0x10;
        let b = r.m.mem().read_u8(at).unwrap();
        r.m.mem_mut().write_u8(at, b ^ 1).unwrap();
        let got = hle::replace_math(&mut r.m, base, &MathFn::ALL, false).unwrap();
        if got.contains(&f) {
            let port = format!("math.{}", f.key());
            assert_eq!(hle::first_use_state(&r.m, &port), Some(hle::PortState::Verifying), "{f:?}");
        }
        assert!(got.len() >= MathFn::ALL.len() - 1, "{f:?}: the others go in");
        // Undo it for the next round: a fresh machine.
        r = rig(&game, None);
    }
}

/// Unmapped: an output or `this` here faults.
const UNMAPPED: u32 = 0x0700_0000;

#[test]
fn a_fault_runs_the_original_which_faults_the_same_way() {
    let Some(game) = game() else { return };
    let mut original = rig(&game, None);
    let mut host = rig(&game, Some(false));
    let mut rng = Rng(0x5EED_F00D_0000_0001);
    for f in MathFn::ALL {
        let mut x = case(&mut rng, f, false, Alias::None);
        // The output on an unmapped page; `Determinant` writes none and the boxes write into
        // `this`, so for them `this` is unmapped (their first read faults).
        match f {
            MathFn::MatMul | MathFn::TransformPlane => x.args[0] = UNMAPPED,
            MathFn::TransformVector | MathFn::TransformPoint => x.args[2] = UNMAPPED,
            MathFn::Determinant | MathFn::BoxAddPoint | MathFn::BoxAddBox => x.gpr[1] = UNMAPPED,
        }
        let fault = |r: &mut Rig, entry: u32| {
            let m = &mut r.m;
            m.mem_mut().write_bytes(DATA, &x.data).unwrap();
            let c = m.cpu_mut();
            c.gpr = x.gpr;
            c.fpu.cw = 0x027F;
            match m.call(r.base + f.rva(), &x.args) {
                Err(x86_jit::ExecError::PageFault { eip, addr, write }) => {
                    (eip.wrapping_sub(entry), addr, write)
                }
                other => panic!("{f:?}: expected a page fault, got {other:?}"),
            }
        };
        let base = original.base;
        let want = fault(&mut original, base + f.rva());
        let copy = hle::math_original(&host.m, f).expect("installed");
        let got = fault(&mut host, copy);
        assert_eq!(
            want, got,
            "{f:?}: (offset in the function, address, write) of the fault"
        );
        assert_eq!(want.1 & !0xFFF, UNMAPPED, "{f:?}");
        let s = stats(&host.m, f);
        assert_eq!((s.calls, s.original), (1, 1), "{f:?}");
    }
}

/// A call that differs while a function verifies returns the original's result (not the
/// host's) and turns the port off. The original here has one operand changed (as in the check
/// mode test), in the module, so the copy that runs once off is the changed one too.
#[test]
fn a_mismatch_returns_the_originals_result() {
    let Some(game) = game() else { return };
    let mut rng = Rng(0x0BAD_CAFE_F00D_5678);
    for f in MathFn::ALL {
        let (off, from, to) = match f {
            MathFn::MatMul => (6, 0x58, 0x5C),
            MathFn::TransformPlane => (12, 0x24, 0x20),
            MathFn::Determinant => (6, 0x3C, 0x38),
            MathFn::TransformVector | MathFn::TransformPoint => (9, 0x0C, 0x10),
            MathFn::BoxAddPoint => (0x1d, 0x41, 0x40),
            MathFn::BoxAddBox => (0x2b, 0x41, 0x40),
        };
        let mut original = rig(&game, None);
        let mut host = rig(&game, None);
        for r in [&mut original, &mut host] {
            let at = r.base + f.rva() + off;
            assert_eq!(r.m.mem().read_u8(at).unwrap(), from, "{f:?}: the byte to change");
            r.m.mem_mut().write_u8(at, to).unwrap();
        }
        let base = host.base;
        assert!(hle::replace_math(&mut host.m, base, &[f], false).unwrap() == [f], "{f:?}");
        let port = format!("math.{}", f.key());
        let mut off_at = None;
        for round in 0..40 {
            let x = case(&mut rng, f, false, Alias::None);
            let want = run(&mut original, f, &x, 0x027F);
            let got = run(&mut host, f, &x, 0x027F);
            assert!(want == got, "{f:?} round {round}: {}", first_difference(&want, &got));
            if off_at.is_none() && hle::first_use_state(&host.m, &port) == Some(hle::PortState::Off) {
                off_at = Some(round);
            }
        }
        assert!(off_at.is_some(), "{f:?}: the changed original turns it off");
        assert_eq!(stats(&host.m, f).mismatches, 1, "{f:?}");
    }
}
