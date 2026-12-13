//! The host skinning loop (`Engine.dll` build 412, the vertex stream loop of the CPU skinning
//! function) against the translated original, on synthetic meshes: every vertex kind, both x87
//! precisions, and the directed-rounding fallback. Two machines get the same inputs, one with
//! the host loop installed; every register, the x87 state and all memory must come out the
//! same. Game-gated: the code under test is the player's own `Engine.dll`.

use std::path::PathBuf;

use guest_mem::{GuestMemory, Prot};
use rs3_launch::hle;
use win_api::ProcessConfig;
use x86_jit::Machine;

/// The loop's first instruction and the one after it, as RVAs.
const LOOP: u32 = 0x13_9058;
const END: u32 = 0x13_9cb9;

const DATA: u32 = 0x0100_0000;
const DATA_LEN: u32 = 0x40_0000;
const STACK: u32 = 0x0200_0000;
const STACK_LEN: u32 = 0x1_0000;
/// The frame (ESP) the loop runs in.
const FRAME: u32 = STACK + 0x8000;
const CODE: u32 = 0x0300_0000;

const LOD: u32 = DATA;
const BONES: u32 = DATA + 0x1000;
const NBONES: u32 = 600;
const POINTS: u32 = DATA + 0x10_0000;
const STREAM: u32 = DATA + 0x18_0000;
const AUX: u32 = DATA + 0x20_0000;
const OUT: u32 = DATA + 0x30_0000;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Exact flags after returns (so they can be compared) and host functions rather than guest
/// stubs, for every machine in this binary.
fn set_env() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: every test calls this first, before it reads the environment or makes a
    // machine, so a test thread either sets the values here or waits until they are set; no
    // other thread reads the environment meanwhile (libtest reads it before starting tests).
    ONCE.call_once(|| unsafe {
        std::env::set_var("RS3_FLAGS_ABI", "0");
        std::env::set_var("RS3_GUEST_STUBS", "0");
    });
}

fn game() -> Option<PathBuf> {
    set_env();
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let g = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"));
    g.join("system/Engine.dll").is_file().then_some(g)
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
    /// A float in about [-r, r], now and then an edge value.
    fn float(&mut self, r: f32, specials: bool) -> f32 {
        if specials && self.below(40) == 0 {
            let s = [
                0.0,
                -0.0,
                f32::MIN_POSITIVE,
                1.0e-41,
                -3.0e-42,
                f32::MAX,
                -f32::MAX,
                f32::INFINITY,
                1.0e30,
            ];
            return s[self.below(s.len() as u32) as usize];
        }
        (self.next() as f32 / u32::MAX as f32 * 2.0 - 1.0) * r
    }
}

/// One loop run's inputs: the stream, points, bones and the buffers it writes.
struct Mesh {
    stream: Vec<u32>,
    points: Vec<u8>,
    bones: Vec<u8>,
    /// Starting bytes of the cache and output buffers, and the frame.
    aux: Vec<u8>,
    out: Vec<u8>,
    frame: Vec<u8>,
    lod: Vec<u8>,
    gpr: [u32; 8],
    fpu_st: [f64; 8],
    top: u8,
    tag: u8,
    sw: u16,
}

/// A stream of `n` vertices of every kind: rigid (0), rigid kept in the cache (8), two bones
/// (1, 9 cached), three to eight bones (2-7, 10-14 cached), and copies of cached vertices (15).
fn mesh(rng: &mut Rng, n: usize, specials: bool) -> Mesh {
    let mut stream = Vec::new();
    let mut points = Vec::new();
    let mut cached = 0u32;
    let mut used_points = 0u32;
    let bone = |rng: &mut Rng| rng.below(NBONES) * 6;
    let weight = |rng: &mut Rng| (rng.next() & 0xFFFF) << 12;
    for _ in 0..n {
        let mut kind = rng.below(16);
        if kind == 15 && cached == 0 {
            kind = 0;
        }
        match kind {
            15 => {
                let at = rng.below(cached) * 6;
                stream.push(0xF000_0000 | at);
            }
            0 | 8 => stream.push(kind << 28 | weight(rng) | bone(rng)),
            1 | 9 => {
                stream.push(kind << 28 | weight(rng) | bone(rng));
                // The second word's top bits are not looked at.
                stream.push(rng.next() & 0xF000_0000 | weight(rng) | bone(rng));
            }
            _ => {
                stream.push(kind << 28 | weight(rng) | bone(rng));
                let count = (kind & 7) + 1;
                for _ in 1..count {
                    stream.push(rng.next() & 0xF000_0000 | weight(rng) | bone(rng));
                }
            }
        }
        if kind != 15 {
            used_points += 1;
        }
        if kind >= 8 && kind != 15 {
            cached += 1;
        }
        stream.push(rng.next()); // u
        stream.push(rng.next()); // v
    }
    stream.push(0xFFFF_FFFF);
    for _ in 0..used_points {
        for _ in 0..3 {
            points.extend(rng.float(200.0, specials).to_le_bytes());
        }
        points.extend(rng.next().to_le_bytes()); // packed normal
    }
    let mut bones = Vec::new();
    for k in 0..NBONES * 12 {
        let r = if k % 12 < 3 { 300.0 } else { 1.0 };
        bones.extend(rng.float(r, specials).to_le_bytes());
    }
    let bytes = |rng: &mut Rng, len: usize| (0..len).map(|_| rng.next() as u8).collect::<Vec<_>>();
    let aux = bytes(rng, 24 * cached as usize + 64);
    let out = bytes(rng, 32 * n + 64);
    let mut frame = bytes(rng, 0x200);
    frame[0xb0..0xb4].copy_from_slice(&AUX.to_le_bytes());
    frame[0xbc..0xc0].copy_from_slice(&BONES.to_le_bytes());
    frame[0x120..0x124].copy_from_slice(&OUT.to_le_bytes());
    let mut lod = bytes(rng, 0x40);
    lod[0..4].copy_from_slice(&STREAM.to_le_bytes());
    lod[0xc..0x10].copy_from_slice(&POINTS.to_le_bytes());
    let mut gpr = [0u32; 8];
    for g in &mut gpr {
        *g = rng.next();
    }
    gpr[3] = LOD;
    gpr[4] = FRAME;
    let mut fpu_st = [0f64; 8];
    for s in &mut fpu_st {
        *s = f64::from(rng.float(10.0, false));
    }
    Mesh {
        stream,
        points,
        bones,
        aux,
        out,
        frame,
        lod,
        gpr,
        fpu_st,
        top: rng.below(8) as u8,
        tag: rng.next() as u8,
        sw: rng.next() as u16 & 0xC7FF,
    }
}

/// A machine with Engine.dll mapped at its preferred base, a trivial `FVector` constructor
/// behind its import, and a way in and out of the loop: `CODE` pops the return address into
/// a cell and jumps to the loop; the instruction after the loop is patched to return to it.
struct Rig {
    m: Machine,
    base: u32,
    /// The function's bytes at the loop's exit, before the patch.
    exit: Vec<u8>,
}

fn rig(game: &std::path::Path, host: Option<bool>) -> Rig {
    let bytes = std::fs::read(game.join("system/Engine.dll")).unwrap();
    let mut mem = GuestMemory::new().unwrap();
    let img = pe_loader::load_image(&mut mem, "Engine.dll", &bytes).unwrap();
    mem.map(DATA, DATA_LEN, Prot::RW).unwrap();
    mem.map(STACK, STACK_LEN, Prot::RW).unwrap();
    mem.map(CODE, 0x1000, Prot::RWX).unwrap();
    // `FVector::FVector()`: returns `this`.
    let ctor = CODE + 0x100;
    mem.write_bytes(ctor, &[0x8B, 0xC1, 0xC3]).unwrap();
    let mut bound = 0;
    for i in &img.imports {
        if i.dll == "core.dll"
            && i.symbol == pe_loader::ImportSymbol::Name("??0FVector@@QAE@XZ".into())
        {
            mem.write_u32(i.iat, ctor).unwrap();
            bound += 1;
        }
    }
    assert_eq!(
        bound, 1,
        "Engine imports FVector's default constructor once"
    );
    let cell = CODE + 0x200;
    let base = img.base;
    let mut enter = vec![0x8F, 0x05];
    enter.extend(cell.to_le_bytes());
    let jmp_at = CODE + enter.len() as u32;
    enter.push(0xE9);
    enter.extend((base + LOOP).wrapping_sub(jmp_at + 5).to_le_bytes());
    mem.write_bytes(CODE, &enter).unwrap();
    let mut leave = vec![0xFF, 0x35];
    leave.extend(cell.to_le_bytes());
    leave.push(0xC3);
    let mut m = Machine::new(mem).unwrap();
    let dir = root().join(".run/tests/hle-skin");
    let _ = std::fs::create_dir_all(&dir);
    win_api::install(&mut m, ProcessConfig::new(game, &dir));
    if let Some(check) = host {
        assert!(
            hle::replace_skinning(&mut m, base, check).unwrap(),
            "build 412's loop"
        );
    }
    // After the install: the guard covers the code the loop exits to.
    let mut exit = vec![0u8; leave.len()];
    m.mem().read_bytes(base + END, &mut exit).unwrap();
    m.mem_mut().write_bytes(base + END, &leave).unwrap();
    Rig { m, base, exit }
}

/// Everything the loop could leave: registers, flags, the x87 state, the data and the frame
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

/// Puts `x` in memory and the registers, at x87 control word `cw`.
fn put(m: &mut Machine, x: &Mesh, cw: u16) {
    let mem = m.mem_mut();
    mem.write_bytes(DATA, &vec![0u8; DATA_LEN as usize])
        .unwrap();
    mem.write_bytes(LOD, &x.lod).unwrap();
    mem.write_bytes(BONES, &x.bones).unwrap();
    mem.write_bytes(POINTS, &x.points).unwrap();
    let s: Vec<u8> = x.stream.iter().flat_map(|w| w.to_le_bytes()).collect();
    mem.write_bytes(STREAM, &s).unwrap();
    mem.write_bytes(AUX, &x.aux).unwrap();
    mem.write_bytes(OUT, &x.out).unwrap();
    mem.write_bytes(FRAME, &x.frame).unwrap();
    let c = m.cpu_mut();
    c.gpr = x.gpr;
    c.flags = 0x202;
    c.fpu.st = x.fpu_st;
    c.fpu.top = x.top;
    c.fpu.tag = x.tag;
    c.fpu.sw = x.sw;
    c.fpu.cw = cw;
}

fn run(r: &mut Rig, x: &Mesh, cw: u16) -> State {
    let m = &mut r.m;
    put(m, x, cw);
    m.call(CODE, &[]).unwrap();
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

#[test]
fn the_host_loop_matches_the_original_on_every_vertex_kind() {
    let Some(game) = game() else { return };
    let mut original = rig(&game, None);
    let mut host = rig(&game, Some(false));
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut runs = 0;
    for &cw in &PRECISIONS {
        for round in 0..24 {
            let n = [0, 1, 2, 3, 40, 300, 1500][round % 7];
            let x = mesh(&mut rng, n, round % 3 == 2);
            let want = run(&mut original, &x, cw);
            let got = run(&mut host, &x, cw);
            assert!(
                want == got,
                "cw {cw:#x} round {round} ({n} vertices): {}",
                first_difference(&want, &got)
            );
            runs += 1;
        }
    }
    let s = hle::skin_stats(&host.m).expect("installed");
    assert_eq!(s.calls, runs);
    assert_eq!(s.original, 0, "round to nearest runs on the host");
    assert!(s.verts > 5000, "{s:?}");
}

#[test]
fn directed_rounding_runs_the_original() {
    let Some(game) = game() else { return };
    let mut original = rig(&game, None);
    let mut host = rig(&game, Some(false));
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    for cw in [0x047F, 0x087F, 0x0C7F, 0x067F, 0x0E7F] {
        let x = mesh(&mut rng, 200, false);
        let want = run(&mut original, &x, cw);
        let got = run(&mut host, &x, cw);
        assert!(want == got, "cw {cw:#x}: {}", first_difference(&want, &got));
    }
    let s = hle::skin_stats(&host.m).expect("installed");
    assert_eq!((s.calls, s.original), (5, 5));
}

#[test]
fn check_mode_compares_every_call_and_reports_a_difference() {
    let Some(game) = game() else { return };
    let mut original = rig(&game, None);
    let mut checked = rig(&game, Some(true));
    let mut rng = Rng(0x0BAD_CAFE_F00D_1234);
    for &cw in &PRECISIONS {
        for n in [0, 5, 400] {
            let x = mesh(&mut rng, n, false);
            let want = run(&mut original, &x, cw);
            let got = run(&mut checked, &x, cw);
            assert!(want == got, "cw {cw:#x}: {}", first_difference(&want, &got));
        }
    }
    let s = hle::skin_stats(&checked.m).expect("installed");
    let runs = 3 * PRECISIONS.len() as u64;
    assert_eq!((s.checked, s.mismatches), (runs, 0), "{s:?}");
    // Output written over the points it is read from: the original reads back what it has
    // just stored, the host does not, and the check says so.
    let mut x = mesh(&mut rng, 50, false);
    x.frame[0x120..0x124].copy_from_slice(&POINTS.to_le_bytes());
    run(&mut checked, &x, 0x007F);
    let s = hle::skin_stats(&checked.m).expect("installed");
    assert_eq!((s.checked, s.mismatches), (runs + 1, 1), "{s:?}");
}

#[test]
fn another_build_is_left_alone() {
    let Some(game) = game() else { return };
    let mut r = rig(&game, None);
    let (base, exit) = (r.base, r.exit.clone());
    r.m.mem_mut().write_bytes(base + END, &exit).unwrap();
    // Another build's header: refused before anything else.
    let stamp_at = base + r.m.mem().read_u32(base + 0x3c).unwrap() + 8;
    let stamp = r.m.mem().read_u32(stamp_at).unwrap();
    r.m.mem_mut().write_u32(stamp_at, stamp + 1).unwrap();
    assert!(!hle::replace_skinning(&mut r.m, base, false).unwrap(), "changed header");
    assert!(hle::skin_stats(&r.m).is_none());
    r.m.mem_mut().write_u32(stamp_at, stamp).unwrap();
    // A byte in the loop, then one in the code it exits to (the cycle stat): refused by the
    // structural facts, or installed but never on before its first calls matched.
    for at in [base + LOOP + 0x100, base + END + 0x10] {
        let b = r.m.mem().read_u8(at).unwrap();
        r.m.mem_mut().write_u8(at, b ^ 1).unwrap();
        if hle::replace_skinning(&mut r.m, base, false).unwrap() {
            assert_eq!(hle::first_use_state(&r.m, "skin"), Some(hle::PortState::Verifying), "{at:#x}");
            r = rig(&game, None);
            r.m.mem_mut().write_bytes(base + END, &exit).unwrap();
        } else {
            assert!(hle::skin_stats(&r.m).is_none());
            r.m.mem_mut().write_u8(at, b).unwrap();
        }
    }
    assert!(
        hle::replace_skinning(&mut r.m, base, false).unwrap(),
        "build 412's bytes"
    );
}

/// A call that differs while the loop verifies returns the original's vertices and state (not
/// the host's) and turns the port off. Output written over the points it reads makes the
/// original read back what it has just stored, which the host does not.
#[test]
fn a_mismatch_returns_the_originals_result() {
    let Some(game) = game() else { return };
    let mut original = rig(&game, None);
    let mut host = rig(&game, Some(false));
    let mut rng = Rng(0x0BAD_CAFE_F00D_9ABC);
    let mut x = mesh(&mut rng, 50, false);
    x.frame[0x120..0x124].copy_from_slice(&POINTS.to_le_bytes());
    let want = run(&mut original, &x, 0x007F);
    let got = run(&mut host, &x, 0x007F);
    assert!(want == got, "{}", first_difference(&want, &got));
    assert_eq!(hle::first_use_state(&host.m, "skin"), Some(hle::PortState::Off));
    let s = hle::skin_stats(&host.m).expect("installed");
    assert_eq!((s.checked, s.mismatches), (1, 1), "{s:?}");
}

/// While the loop verifies, a call that cannot be checked (its stream cannot be walked in
/// advance) runs the original, never the host unchecked. Here the stream runs off the end of
/// memory after one vertex, and the original faults reading past it.
#[test]
fn an_unchecked_call_runs_the_original() {
    let Some(game) = game() else { return };
    let mut original = rig(&game, None);
    let mut host = rig(&game, Some(false));
    let mut rng = Rng(0x0BAD_CAFE_F00D_DEF0);
    let mut x = mesh(&mut rng, 0, false);
    // One rigid vertex (a zero word and two of texture coordinates), then unmapped memory.
    x.lod[0..4].copy_from_slice(&(DATA + DATA_LEN - 12).to_le_bytes());
    let fault = |r: &mut Rig, entry: u32| {
        put(&mut r.m, &x, 0x027F);
        match r.m.call(CODE, &[]) {
            Err(x86_jit::ExecError::PageFault { eip, addr, write }) => (eip.wrapping_sub(entry), addr, write),
            other => panic!("expected a page fault, got {other:?}"),
        }
    };
    let base = original.base;
    let want = fault(&mut original, base + LOOP);
    assert_eq!(want.1, DATA + DATA_LEN, "the read past the stream's end");
    let fallback = hle::skin_fallback(&host.m).expect("installed");
    let got = fault(&mut host, fallback);
    assert_eq!(want, got, "(offset in the loop, address, write) of the fault");
    assert_eq!(hle::first_use_state(&host.m, "skin"), Some(hle::PortState::Verifying));
    let s = hle::skin_stats(&host.m).expect("installed");
    assert_eq!((s.calls, s.original, s.verts, s.checked), (1, 1, 0, 0), "{s:?}");
}
