//! The zero-extent octree walk (`FOctreeNode::ActorZeroExtentLineCheck`, `Engine.dll` build 412)
//! on the host against the translated original. Two machines load the player's own `Core.dll`
//! and `Engine.dll` and build the same synthetic octree: actors with the real
//! `AActor::ShouldTrace` and `AStaticMeshActor::ShouldTrace` or a stub class, stub primitives
//! whose `LineCheck` hits by a field of the actor, and a memory stack for the hits. One machine
//! has the host walk installed. After each line check the data (octree, tags, hit list, memory
//! stack), the callee-saved registers and the x87 stack must be the same. Game-gated.

use std::path::{Path, PathBuf};

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use pe_loader::ImportSymbol;
use rs3_launch::hle;
use win_api::ProcessConfig;
use x86_jit::Machine;

const DATA: u32 = 0x0100_0000;
const DATA_LEN: u32 = 0x4_0000;
const CODE: u32 = 0x0300_0000;
const STACK: u32 = 0x0200_0000;
const STACK_LEN: u32 = 0x1_0000;
const FRAME: u32 = STACK + 0x8000;

const OCT: u32 = DATA;
const MEMSTACK: u32 = DATA + 0x200;
const VT_ACTOR: u32 = DATA + 0x300;
const VT_MESH: u32 = DATA + 0x400;
const VT_OTHER: u32 = DATA + 0x500;
const VT_PRIM: u32 = DATA + 0x600;
const PRIM: u32 = DATA + 0x700;
const VT_SRC: u32 = DATA + 0x800;
// R6Engine's `ShouldTrace` classes and Engine's `APawn`.
const VT_IO: u32 = DATA + 0xa00;
const VT_DOOR: u32 = DATA + 0xb00;
const VT_CLIMB: u32 = DATA + 0xc00;
const VT_HEART: u32 = DATA + 0xd00;
const VT_PAWN: u32 = DATA + 0xe00;
// A class whose `ShouldTrace` is a module's import thunk (`jmp [slot]`) to `APawn::ShouldTrace`,
// as R6Engine's `AR6Pawn`; the slot sits in its vtable's spare room.
const VT_THUNK: u32 = DATA + 0xf00;
const THUNK_SLOT: u32 = VT_THUNK + 0xf0;
const THUNK: u32 = CODE + 0xc0;
const BOUNDS: u32 = DATA + 0x900;
const NODES: u32 = DATA + 0x1000;
const ARRAYS: u32 = DATA + 0x2000;
const ACTORS: u32 = DATA + 0x4000;
const ACTOR_SIZE: u32 = 0x500;
const MAX_ACTORS: u32 = 40;
const SRC: u32 = ACTORS + MAX_ACTORS * ACTOR_SIZE;
const STACK_BUF: u32 = DATA + 0x2_0000;
const STACK_BUF_LEN: u32 = 0x1_0000;

// Fields of the stub classes' own (beyond what the engine reads).
const HIT: u32 = 0x3f0;
const HIT_TIME: u32 = 0x3f4;
const TRACE: u32 = 0x3f8;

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
    fn float(&mut self, r: f32) -> f32 {
        (self.next() as f32 / u32::MAX as f32 * 2.0 - 1.0) * r
    }
}

struct Rig {
    m: Machine,
    engine: u32,
    r6: u32,
}

/// The stub code: (other class's ShouldTrace, GetPrimitive, the primitive's LineCheck, the
/// source's two virtuals).
fn stubs() -> Vec<u8> {
    let mut a = CodeAssembler::new(32).unwrap();
    // +0x00 other ShouldTrace(src, flags): the actor's TRACE word.
    a.mov(eax, dword_ptr(ecx + TRACE)).unwrap();
    a.ret_1(8).unwrap();
    while a.instructions().len() < 4 {
        a.nop().unwrap();
    }
    let mut code = a.assemble(u64::from(CODE)).unwrap();
    code.resize(0x20, 0xCC);
    // +0x20 GetPrimitive(): PRIM.
    let mut a = CodeAssembler::new(32).unwrap();
    a.mov(eax, PRIM).unwrap();
    a.ret().unwrap();
    code.extend(a.assemble(u64::from(CODE + 0x20)).unwrap());
    code.resize(0x40, 0xCC);
    // +0x40 LineCheck(result, actor, end, start, extent, extra, flags): a hit when the actor's
    // HIT word is set, at its HIT_TIME, with the actor named in the result.
    let mut a = CodeAssembler::new(32).unwrap();
    let mut miss = a.create_label();
    a.mov(edx, dword_ptr(esp + 8)).unwrap();
    a.mov(eax, dword_ptr(edx + HIT)).unwrap();
    a.test(eax, eax).unwrap();
    a.jz(miss).unwrap();
    a.mov(ecx, dword_ptr(esp + 4)).unwrap();
    a.mov(eax, dword_ptr(edx + HIT_TIME)).unwrap();
    a.mov(dword_ptr(ecx + 0x24), eax).unwrap();
    a.mov(dword_ptr(ecx + 4), edx).unwrap();
    a.xor(eax, eax).unwrap();
    a.ret_1(0x34).unwrap();
    a.set_label(&mut miss).unwrap();
    a.mov(eax, 1).unwrap();
    a.ret_1(0x34).unwrap();
    code.extend(a.assemble(u64::from(CODE + 0x40)).unwrap());
    code.resize(0x80, 0xCC);
    // +0x80 source +0x68(): its TRACE word. +0xa0 source +0x70(actor): its TRACE+4 word.
    let mut a = CodeAssembler::new(32).unwrap();
    a.mov(eax, dword_ptr(ecx + TRACE)).unwrap();
    a.ret().unwrap();
    code.extend(a.assemble(u64::from(CODE + 0x80)).unwrap());
    code.resize(0xa0, 0xCC);
    let mut a = CodeAssembler::new(32).unwrap();
    a.mov(eax, dword_ptr(ecx + TRACE + 4)).unwrap();
    a.ret_1(4).unwrap();
    code.extend(a.assemble(u64::from(CODE + 0xa0)).unwrap());
    code.resize((THUNK - CODE) as usize, 0xCC);
    code.extend([0xFF, 0x25]);
    code.extend(THUNK_SLOT.to_le_bytes());
    code
}

fn rig(game: &Path, host: bool, check: bool) -> Rig {
    let mut mem = GuestMemory::new().unwrap();
    let core = pe_loader::load_image(
        &mut mem,
        "Core.dll",
        &std::fs::read(game.join("system/Core.dll")).unwrap(),
    )
    .unwrap();
    let engine = pe_loader::load_image(
        &mut mem,
        "Engine.dll",
        &std::fs::read(game.join("system/Engine.dll")).unwrap(),
    )
    .unwrap();
    let r6 = pe_loader::load_image(
        &mut mem,
        "R6Engine.dll",
        &std::fs::read(game.join("system/R6Engine.dll")).unwrap(),
    )
    .unwrap();
    for img in [&engine, &r6] {
        pe_loader::bind_imports(&mut mem, img, &mut |i| match (&i.dll[..], &i.symbol) {
            ("core.dll", ImportSymbol::Name(n)) => core.exports.get(n).copied().unwrap_or(0),
            ("engine.dll", ImportSymbol::Name(n)) => engine.exports.get(n).copied().unwrap_or(0),
            _ => 0,
        })
        .unwrap();
    }
    mem.map(DATA, DATA_LEN, Prot::RW).unwrap();
    mem.map(CODE, 0x1000, Prot::RWX).unwrap();
    mem.map(STACK, STACK_LEN, Prot::RW).unwrap();
    mem.write_bytes(CODE, &stubs()).unwrap();
    let mut m = Machine::new(mem).unwrap();
    let dir = root().join(".run/tests/hle-octree");
    let _ = std::fs::create_dir_all(&dir);
    win_api::install(&mut m, ProcessConfig::new(game, &dir));
    if host {
        assert_eq!(
            hle::replace_octree_walk(&mut m, engine.base, check).unwrap(),
            hle::OctreeInstall::Host
        );
        assert!(hle::octree_set_r6engine(&mut m, r6.base).unwrap(), "R6Engine's ShouldTrace variants");
    }
    Rig {
        m,
        engine: engine.base,
        r6: r6.base,
    }
}

fn w32(d: &mut [u8], at: u32, v: u32) {
    let k = (at - DATA) as usize;
    d[k..k + 4].copy_from_slice(&v.to_le_bytes());
}

fn wf(d: &mut [u8], at: u32, v: &[f32]) {
    for (i, x) in v.iter().enumerate() {
        w32(d, at + 4 * i as u32, x.to_bits());
    }
}

/// One line check: the world's bytes and the walk's arguments.
struct Case {
    data: Vec<u8>,
    t: [f32; 6],
}

/// A world of up to three levels, actors spread over its nodes, and a ray through it.
fn case(rng: &mut Rng, engine: u32, r6: u32) -> Case {
    let mut d = vec![0u8; DATA_LEN as usize];
    // The trace flags: the particles' and the bits the R6 and pawn variants test.
    let flags = [
        0x84, 0x84, 0x284, 0x484, 0x2084, 0x20084, 0x8084, 0x1f, 0x80_0084, 0x40_0084, 0x20_0084,
        0x4_0084, 0x8_0084, 0x86, 0x2004,
    ][rng.below(15) as usize];
    // Vtables.
    for (vt, st) in [
        (VT_ACTOR, engine + 0x7_12d0),
        (VT_MESH, engine + 0x7_18b0),
        (VT_OTHER, CODE),
        (VT_IO, r6 + 0x1_bf60),
        (VT_DOOR, r6 + 0x1_d0c0),
        (VT_CLIMB, r6 + 0x1_61b0),
        (VT_HEART, r6 + 0x1_bb70),
        (VT_PAWN, engine + 0xe_5630),
        (VT_THUNK, THUNK),
    ] {
        w32(&mut d, vt + 0xbc, st);
        w32(&mut d, vt + 0xc0, CODE + 0x20);
    }
    // The pawn's own +0x68 virtual: its TRACE word.
    w32(&mut d, VT_PAWN + 0x68, CODE + 0x80);
    w32(&mut d, VT_THUNK + 0x68, CODE + 0x80);
    w32(&mut d, THUNK_SLOT, engine + 0xe_5630);
    w32(&mut d, VT_PRIM + 0x68, CODE + 0x40);
    w32(&mut d, PRIM, VT_PRIM);
    w32(&mut d, VT_SRC + 0x68, CODE + 0x80);
    w32(&mut d, VT_SRC + 0x70, CODE + 0xa0);
    // The source actor (now and then none).
    w32(&mut d, SRC, VT_SRC);
    w32(&mut d, SRC + TRACE, rng.below(2));
    w32(&mut d, SRC + TRACE + 4, rng.below(2));
    w32(
        &mut d,
        SRC + 0xa3 - 3,
        if rng.below(8) == 0 { 0x0200_0000 } else { 0 },
    );
    // The memory stack: room for every hit.
    w32(&mut d, MEMSTACK, STACK_BUF + rng.below(8));
    w32(&mut d, MEMSTACK + 4, STACK_BUF + STACK_BUF_LEN);
    // The root covers [-1024, 1024] in each axis.
    let half = 1024.0f32;
    wf(&mut d, BOUNDS, &[0.0, 0.0, 0.0, half]);
    // Nodes: the root, eight children, and some grandchildren.
    let mut nodes = vec![NODES];
    let mut next_node = NODES + 16;
    let deep = rng.below(3);
    if deep > 0 {
        w32(&mut d, NODES + 12, next_node);
        let kids: Vec<u32> = (0..8).map(|k| next_node + 16 * k).collect();
        next_node += 16 * 8;
        nodes.extend(&kids);
        if deep > 1 {
            for &k in &kids {
                if rng.below(3) == 0 {
                    w32(&mut d, k + 12, next_node);
                    nodes.extend((0..8).map(|j| next_node + 16 * j));
                    next_node += 16 * 8;
                }
            }
        }
    }
    // A ray from start to end, mirrored to positive directions as the octree does.
    let r = if rng.below(4) == 0 { 1500.0 } else { 1000.0 };
    let s = [rng.float(r), rng.float(r), rng.float(r)];
    let mut e = [rng.float(r), rng.float(r), rng.float(r)];
    for (k, x) in e.iter_mut().enumerate() {
        if rng.below(8) == 0 {
            *x = s[k];
        }
    }
    // Actors, each in one or two nodes.
    let n_actors = 1 + rng.below(MAX_ACTORS);
    let mut lists: Vec<Vec<u32>> = vec![Vec::new(); nodes.len()];
    let tag = rng.next() | 1;
    for i in 0..n_actors {
        let a = ACTORS + i * ACTOR_SIZE;
        // `APawn::ShouldTrace` asks the mod manager under 0x80000; this rig has none.
        let kinds = if flags & 0x8_0000 != 0 { 7 } else { 9 };
        let vt = [VT_ACTOR, VT_MESH, VT_OTHER, VT_IO, VT_DOOR, VT_CLIMB, VT_HEART, VT_PAWN, VT_THUNK]
            [rng.below(kinds) as usize];
        w32(&mut d, a, vt);
        // Mostly not yet tested in this check.
        w32(
            &mut d,
            a + 0x60,
            if rng.below(8) == 0 { tag } else { rng.next() },
        );
        // Now and then owned by... the source owns it, or it owns the source.
        // Actor 0 may own the source instead, so no owner chain is a cycle.
        w32(
            &mut d,
            a + 0x140,
            if i > 0 && rng.below(10) == 0 { SRC } else { 0 },
        );
        // Mostly on the ray, so the box test passes.
        let c = if rng.below(3) != 0 {
            let k = rng.float(1.0).abs();
            [
                s[0] + (e[0] - s[0]) * k + rng.float(100.0),
                s[1] + (e[1] - s[1]) * k + rng.float(100.0),
                s[2] + (e[2] - s[2]) * k + rng.float(100.0),
            ]
        } else {
            [rng.float(900.0), rng.float(900.0), rng.float(900.0)]
        };
        let e = [
            rng.float(400.0).abs(),
            rng.float(400.0).abs(),
            rng.float(400.0).abs(),
        ];
        wf(&mut d, a + 0x36c, &c);
        wf(&mut d, a + 0x378, &e);
        // The flag words ShouldTrace reads.
        for off in [0x2c, 0x3c, 0xa0, 0xa4, 0xa8, 0x170, 0x398, 0x3ac, 0x478] {
            w32(
                &mut d,
                a + off,
                if rng.below(3) == 0 { rng.next() } else { 0 },
            );
        }
        // Mostly an actor that blocks traces (`ShouldTrace` true for the particles' flags).
        if rng.below(4) != 0 {
            let w = u32::from_le_bytes(d[(a + 0xa0 - DATA) as usize..][..4].try_into().unwrap());
            w32(&mut d, a + 0xa0, (w | 0x10_0000) & !0x2);
        }
        w32(&mut d, a + TRACE, rng.below(4).min(1));
        w32(&mut d, a + HIT, u32::from(rng.below(2) == 0));
        wf(&mut d, a + HIT_TIME, &[rng.float(1.0).abs()]);
        let k = rng.below(nodes.len() as u32) as usize;
        lists[k].push(a);
        if rng.below(4) == 0 {
            lists[rng.below(nodes.len() as u32) as usize].push(a);
        }
    }
    let mut arr = ARRAYS;
    for (k, &node) in nodes.iter().enumerate() {
        w32(&mut d, node, arr);
        w32(&mut d, node + 4, lists[k].len() as u32);
        w32(&mut d, node + 8, lists[k].len() as u32);
        for &a in &lists[k] {
            w32(&mut d, arr, a);
            arr += 4;
        }
    }
    if rng.below(12) == 0 {
        // The source owned by an actor in the tree.
        w32(&mut d, SRC + 0x140, ACTORS);
    }
    let mut dir = [e[0] - s[0], e[1] - s[1], e[2] - s[2]];
    let inv = dir.map(|x| 1.0 / x);
    let mut mirror = 0;
    let mut zero = 0;
    let mut o = s;
    for k in 0..3 {
        let bit = 4 >> k;
        if dir[k] == 0.0 {
            zero |= bit;
        } else if dir[k] < 0.0 {
            mirror |= bit;
            o[k] = -s[k];
            dir[k] = -dir[k];
        }
    }
    wf(&mut d, OCT + 0x14, &e);
    wf(&mut d, OCT + 0x20, &s);
    wf(&mut d, OCT + 0x38, &[e[0] - s[0], e[1] - s[1], e[2] - s[2]]);
    wf(&mut d, OCT + 0x44, &inv);
    wf(&mut d, OCT + 0x50, &[0.0, 0.0, 0.0]);
    w32(&mut d, OCT + 0x04, NODES);
    w32(&mut d, OCT + 0x08, tag);
    w32(&mut d, OCT + 0x10, MEMSTACK);
    w32(&mut d, OCT + 0x5c, flags);
    w32(&mut d, OCT + 0x60, rng.next());
    w32(&mut d, OCT + 0x64, if rng.below(8) == 0 { 0 } else { SRC });
    wf(&mut d, OCT + 0x90, &o);
    w32(&mut d, OCT + 0x9c, zero);
    w32(&mut d, OCT + 0xa0, mirror);
    let t = |k: usize, lo: bool| {
        let edge = if lo { -half } else { half };
        let i = 1.0 / dir[k];
        (edge - o[k]) * i
    };
    let mut tt = [
        t(0, true),
        t(1, true),
        t(2, true),
        t(0, false),
        t(1, false),
        t(2, false),
    ];
    for k in 0..3 {
        if zero & (4 >> k) != 0 {
            tt[k] = f32::MIN;
            tt[k + 3] = f32::MAX;
        }
    }
    Case { data: d, t: tt }
}

#[derive(PartialEq, Eq, Debug)]
struct State {
    gpr: [u32; 8],
    top: u8,
    tag: u8,
    data: Vec<u8>,
}

fn run(r: &mut Rig, x: &Case, cw: u16) -> State {
    let m = &mut r.m;
    m.mem_mut().write_bytes(DATA, &x.data).unwrap();
    let c = m.cpu_mut();
    c.gpr = [0x11, 0x22, 0x33, 0x44, FRAME, 0x66, 0x77, 0x88];
    c.flags = 0x202;
    c.fpu.top = 0;
    c.fpu.tag = 0xFF;
    c.fpu.cw = cw;
    let mut args = vec![OCT];
    args.extend(x.t.map(f32::to_bits));
    args.push(BOUNDS);
    if let Err(e) = m.call_this(r.engine + hle::OCTREE_WALK_RVA, NODES, &args) {
        let words: Vec<String> = (0..24)
            .map(|k| {
                format!(
                    "{:x}",
                    m.mem().read_u32(FRAME - 0x40 + 4 * k).unwrap_or(0xdead)
                )
            })
            .collect();
        panic!(
            "{e:?} at eip {:#x} esp {:#x} ebp {:#x}; last fault {:x?}; stack from FRAME-0x40: {}",
            m.cpu().eip,
            m.cpu().gpr[4],
            m.cpu().gpr[5],
            m.last_fault(),
            words.join(" ")
        );
    }
    let c = m.cpu();
    let mut data = vec![0u8; DATA_LEN as usize];
    m.mem().read_bytes(DATA, &mut data).unwrap();
    // Caller-saved registers are dead after the call.
    let mut gpr = c.gpr;
    gpr[0] = 0;
    gpr[1] = 0;
    gpr[2] = 0;
    State {
        gpr,
        top: c.fpu.top,
        tag: c.fpu.tag,
        data,
    }
}

fn first_difference(a: &State, b: &State) -> String {
    if let Some(k) = a.data.iter().zip(&b.data).position(|(x, y)| x != y) {
        let at = k & !3;
        let w = |d: &[u8]| u32::from_le_bytes(d[at..at + 4].try_into().unwrap());
        return format!(
            "data {:#x}: original {:#010x} host {:#010x}",
            DATA + at as u32,
            w(&a.data),
            w(&b.data)
        );
    }
    format!(
        "registers: original {:x?} top {} tag {:x}; host {:x?} top {} tag {:x}",
        a.gpr, a.top, a.tag, b.gpr, b.top, b.tag
    )
}

#[test]
fn the_octree_walk_matches_the_original() {
    let Some(game) = game() else { return };
    let mut original = rig(&game, false, false);
    let mut host = rig(&game, true, false);
    let mut rng = Rng(0x5851_F42D_4C95_7F2D);
    let (mut hits, mut runs) = (0, 0u64);
    for &cw in &[0x007Fu16, 0x027F] {
        for round in 0..1500 {
            let x = case(&mut rng, original.engine, original.r6);
            let want = run(&mut original, &x, cw);
            let got = run(&mut host, &x, cw);
            assert!(
                want == got,
                "cw {cw:#x} round {round}: {}",
                first_difference(&want, &got)
            );
            hits += u32::from(want.data[(OCT + 0x0c - DATA) as usize..][..4] != [0; 4]);
            runs += 1;
        }
    }
    assert!(
        hits as u64 > runs / 5,
        "{hits} line checks with a hit of {runs}"
    );
    let s = hle::octree_stats(&host.m).expect("installed");
    assert_eq!(s.calls, runs, "{s:?}");
    assert_eq!(s.original, 0, "{s:?}");
    // Every class but the rig's unknown one (one in about nine) runs on the host, the thunked one
    // too.
    assert!(s.should_trace_host * 5 > s.should_trace * 4, "{s:?}");
    // The guest ones are named by their function, with their calls.
    let guest = hle::octree_guest_should_trace(&host.m);
    assert_eq!(guest.len(), 1, "{guest:x?}");
    assert_eq!(guest[0].0, CODE);
    assert_eq!(guest[0].1, s.should_trace - s.should_trace_host);
}

/// Check mode runs the original and the host on each line check and finds them the same; the
/// caller sees the original's hits and the true tag on every actor the walk tested.
#[test]
fn check_mode_compares_each_line_check_with_the_original() {
    let Some(game) = game() else { return };
    let mut original = rig(&game, false, false);
    let mut checked = rig(&game, true, true);
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    for round in 0..600 {
        let x = case(&mut rng, original.engine, original.r6);
        let want = run(&mut original, &x, 0x027F);
        let got = run(&mut checked, &x, 0x027F);
        let tag = &want.data[(OCT + 8 - DATA) as usize..][..4];
        for i in 0..MAX_ACTORS {
            let k = (ACTORS + i * ACTOR_SIZE + 0x60 - DATA) as usize;
            assert_eq!(
                want.data[k..k + 4] == *tag,
                got.data[k..k + 4] == *tag,
                "round {round}: actor {i}'s tag"
            );
        }
        let hits = |s: &State| {
            let w = |at: u32| {
                u32::from_le_bytes(s.data[(at - DATA) as usize..][..4].try_into().unwrap())
            };
            let mut v = Vec::new();
            let mut h = w(OCT + 0x0c);
            while h != 0 {
                v.push((w(h + 4), w(h + 0x24), h == w(OCT + 0x8c)));
                h = w(h);
            }
            v
        };
        assert_eq!(hits(&want), hits(&got), "round {round}");
        assert_eq!((want.gpr, want.top), (got.gpr, got.top), "round {round}");
    }
    let s = hle::octree_stats(&checked.m).expect("installed");
    assert_eq!((s.checked, s.mismatches), (600, 0), "{s:?}");
}

/// The octree is opt-in and stays out of first-use verification: a verifying walk would run the
/// original first, whose memory-stack records move the host's. Its gate is Engine's identity
/// and the structural facts of the walk and of every callee it does on the host.
#[test]
fn the_octree_walk_is_not_first_use_verified() {
    let Some(game) = game() else { return };
    let host = rig(&game, true, false);
    assert_eq!(hle::first_use_state(&host.m, "octree"), None);
    assert_eq!(hle::first_use_state(&host.m, "octree_r6"), None);
}

/// A callee the host does itself (`IsOwnedBy`, the ray-box test, the child order and bounds)
/// without build 412's structural facts keeps the original walk.
#[test]
fn a_changed_callee_keeps_the_original_walk() {
    let Some(game) = game() else { return };
    let callees = [
        ("IsOwnedBy", 0x1_4f10),
        ("RayBox", 0xd_90f0),
        ("FirstChild", 0xd_9000),
        ("NextChild", 0xd_90b0),
        ("ChildBounds", 0xd_8c80),
    ];
    for (name, rva) in callees {
        let mut r = rig(&game, false, false);
        // `int3` over its first instruction: a trap, which no port's callee has.
        r.m.mem_mut().write_u8(r.engine + rva, 0xCC).unwrap();
        let got = hle::replace_octree_walk(&mut r.m, r.engine, false).unwrap();
        assert!(matches!(got, hle::OctreeInstall::Kept(_)), "{name}: {got:?}");
    }
}
