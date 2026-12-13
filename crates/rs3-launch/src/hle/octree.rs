//! `Engine.dll`'s zero-extent octree line check (`FOctreeNode::ActorZeroExtentLineCheck`, build
//! 412) on the host: one host call per line check walks the whole tree. Colliding particles make
//! one such check each per tick, and in the bench's firefight the walk, its node helpers, the
//! per-actor ray-box test and `ShouldTrace` were about 15% of the game thread translated. See
//!
//! The host keeps the original's order: actors of a node first (tag, source and owner tests,
//! `ShouldTrace`, the ray-box test, then the primitive's `LineCheck`), then the children in the
//! parametric order. `ShouldTrace` of `AActor` and `AStaticMeshActor` run on the host (bit tests;
//! the source's virtuals they call on some branches stay guest calls); other classes, the
//! primitive and the memory stack are guest calls. Floats follow `x87.rs` (24-bit precision
//! rounds each step through f32). What the caller can see: the octree's list, best hit and the
//! actors' tags, the memory stack, the callee-saved registers and the x87 TOP and tags. The
//! values the original leaves in empty x87 slots are not reproduced. Directed rounding, or a
//! walk entered from inside a walk, runs a copy of the original.
//!
//! The gate (`identity.rs`): Engine's header (and R6Engine's, for its variants) is build 412's,
//! and the walk, the `ShouldTrace` it does on the host and every callee it does on the host
//! (`IsOwnedBy`, the ray-box test, the first and next child and the child bounds) have their
//! structural facts (length, direct call targets, import slots and vtable offsets, the constants
//! they read). The port is opt-in (`RS3_HLE_OCTREE=1`) and takes no first-use verification: a
//! verifying walk would run the original first, whose memory-stack records move the host's.
//! `RS3_HLE_CHECK=1` still compares every line check with the original.

use x86_jit::{ExecError, HostRet, Machine};

use super::identity::{self, Facts};
use super::x87::{P24, P53, Prec};
use super::{cc_of, jump_to_host};

/// `FOctreeNode::ActorZeroExtentLineCheck` in build 412's `Engine.dll`.
pub const OCTREE_WALK_RVA: u32 = 0xd_9490;
/// Its length, to its last `ret 0x20` (the switch table follows).
const WALK_LEN: usize = 0x59e;
const IS_OWNED_BY: u32 = 0x1_4f10;
const RAY_BOX: u32 = 0xd_90f0;
const RESULT_CTOR: u32 = 0x5_a3d0;
const FIRST_CHILD: u32 = 0xd_9000;
const NEXT_CHILD: u32 = 0xd_90b0;
const CHILD_BOUNDS: u32 = 0xd_8c80;
/// The lengths of the callees the host does itself, each to its last return.
const IS_OWNED_BY_LEN: usize = 0x23;
const RAY_BOX_LEN: usize = 0x1cd;
const FIRST_CHILD_LEN: usize = 0xaa;
const NEXT_CHILD_LEN: usize = 0x39;
const CHILD_BOUNDS_LEN: usize = 0x55;
const ACTOR_SHOULD_TRACE: u32 = 0x7_12d0;
const ACTOR_SHOULD_TRACE_LEN: usize = 0x25e;
const MESH_SHOULD_TRACE: u32 = 0x7_18b0;
const MESH_SHOULD_TRACE_LEN: usize = 0x20;
/// `APawn::ShouldTrace`; under flag 0x80000 it asks the mod manager (`GModMgr`, the
/// `IsMissionPack` name, `FindFunctionChecked`), which stays a guest call.
const PAWN_SHOULD_TRACE: u32 = 0xe_5630;
const PAWN_SHOULD_TRACE_LEN: usize = 0xcc;
const GMODMGR: u32 = 0x36_bcd0;
const NAME_IS_MISSION_PACK: u32 = 0x36_cf20;
const IMP_FIND_FUNCTION: u32 = 0x22_9164;
/// `R6Engine.dll` (build 412): the `ShouldTrace` of `AR6InteractiveObject`, `AR6IORotatingDoor`,
/// `AR6ClimbableObject` and `AR6FalseHeartBeat`, with their lengths.
const R6_IO: (u32, usize) = (0x1_bf60, 0x113);
const R6_DOOR: (u32, usize) = (0x1_d0c0, 0xc4);
const R6_CLIMB: (u32, usize) = (0x1_61b0, 0x99);
const R6_HEART: (u32, usize) = (0x1_bb70, 0x6f);
/// R6Engine's unguard helper, and its import slots for `appUnwindf` and `AActor::ShouldTrace`.
const R6_CXX_THROW: u32 = 0x4_27a2;
const R6_IMP_UNWINDF: u32 = 0x4_9004;
const R6_IMP_ACTOR_SHOULD_TRACE: u32 = 0x4_92fc;
/// Import slots: `FArray::Num`, `FMemStack::PushBytes`, `FPlane::FPlane()`.
const IMP_NUM: u32 = 0x22_9038;
const IMP_PUSH_BYTES: u32 = 0x22_9350;
const IMP_PLANE: u32 = 0x22_91d0;
/// The f32 constants: 0.0, 1.0, 0.5.
const ZERO: u32 = 0x22_9f6c;
const ONE: u32 = 0x22_a560;
const HALF: u32 = 0x22_c608;
const SWITCH_TABLE: u32 = 0xd_9a30;
/// Its unguard block: `_CxxThrowException` and the `appUnwindf` import slot.
const CXX_THROW: u32 = 0x20_56fa;
const IMP_UNWINDF: u32 = 0x22_9118;

/// How installing went.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OctreeInstall {
    Host,
    Kept(&'static str),
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct OctreeStats {
    /// Walks entered (line checks; with `check`, also each level of the original's recursion).
    pub calls: u64,
    /// Handed to the original (directed rounding, a walk inside a walk).
    pub original: u64,
    /// Actors given to `ShouldTrace`, and how many of those ran on the host.
    pub should_trace: u64,
    pub should_trace_host: u64,
    /// Primitive line checks made, and hits.
    pub prim_checks: u64,
    pub hits: u64,
    /// `RS3_HLE_CHECK=1`: line checks also run by the original, and how many found other hits.
    pub checked: u64,
    pub mismatches: u64,
}

/// The R6Engine `ShouldTrace` variants run on the host (absolute addresses).
#[derive(Clone, Copy)]
struct R6Fns {
    io: u32,
    door: u32,
    climb: u32,
    heart: u32,
}

struct Octree {
    base: u32,
    /// `APawn::ShouldTrace` had build 412's facts.
    pawn: bool,
    r6: Option<R6Fns>,
    guest: std::collections::HashMap<u32, u64>,
    original: u32,
    /// 48 bytes for the result being built (the original's is on its stack).
    scratch: u32,
    active: bool,
    check: bool,
    stats: OctreeStats,
}

/// What one line check's walk needs, read once from [`Octree`]; its stats are added back at
/// the end (an `ext` lookup per actor cost more than the test it counted).
struct Ctx {
    base: u32,
    scratch: u32,
    pawn: bool,
    r6: Option<R6Fns>,
    stats: OctreeStats,
    /// `ShouldTrace` functions left as guest calls, and their calls (0: more than fit).
    guest: [(u32, u64); 8],
}

impl Ctx {
    fn note_guest(&mut self, fun: u32) {
        for slot in &mut self.guest {
            if slot.0 == fun {
                slot.1 += 1;
                return;
            }
            if slot.0 == 0 {
                *slot = (fun, 1);
                return;
            }
        }
    }
}

impl OctreeStats {
    fn add(&mut self, o: &OctreeStats) {
        self.calls += o.calls;
        self.original += o.original;
        self.should_trace += o.should_trace;
        self.should_trace_host += o.should_trace_host;
        self.prim_checks += o.prim_checks;
        self.hits += o.hits;
        self.checked += o.checked;
        self.mismatches += o.mismatches;
    }
}

pub fn octree_stats(m: &Machine) -> Option<OctreeStats> {
    m.ext::<Octree>().map(|o| o.stats)
}

/// The `ShouldTrace` functions the walk left as guest calls, with their calls, most first
/// (calls past the first eight classes of one line check are not counted).
pub fn octree_guest_should_trace(m: &Machine) -> Vec<(u32, u64)> {
    let mut v: Vec<(u32, u64)> = m
        .ext::<Octree>()
        .map(|o| o.guest.iter().map(|(&k, &n)| (k, n)).collect())
        .unwrap_or_default();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v
}

/// Whether the code at `base + rva` (`len` bytes) has the facts `ok`.
fn facts(m: &Machine, base: u32, rva: u32, len: usize, ok: &Facts) -> Result<bool, ExecError> {
    identity::facts(m, base, rva, len, ok)
}

/// Replaces the zero-extent octree walk in `Engine.dll` (module at `base`) when it and the two
/// `ShouldTrace` it copies have build 412's facts. With `check`, each line check also runs the
/// original and the two hit lists are compared.
pub fn replace_octree_walk(
    m: &mut Machine,
    base: u32,
    check: bool,
) -> Result<OctreeInstall, ExecError> {
    if !identity::image_is_412(m, base, "Engine.dll") {
        return Ok(OctreeInstall::Kept("Engine.dll is not build 412"));
    }
    let walk_ok = facts(
        m,
        base,
        OCTREE_WALK_RVA,
        WALK_LEN,
        &Facts {
            calls: &[
                OCTREE_WALK_RVA,
                IS_OWNED_BY,
                RAY_BOX,
                RESULT_CTOR,
                FIRST_CHILD,
                NEXT_CHILD,
                CHILD_BOUNDS,
                CXX_THROW,
            ],
            imports: &[IMP_NUM, IMP_PUSH_BYTES, IMP_PLANE, IMP_UNWINDF],
            vt_offsets: &[0xbc, 0xc0, 0x68],
            data: &[ZERO, ONE, HALF],
            tables: &[SWITCH_TABLE],
            ..Facts::NONE
        },
    )?;
    if !walk_ok {
        return Ok(OctreeInstall::Kept("the walk differs from build 412"));
    }
    // The callees the host does itself: none calls anything; the ray-box test reads 0.0 and
    // 1.0, the child bounds 0.5.
    let callees: [(u32, usize, &[u32]); 5] = [
        (IS_OWNED_BY, IS_OWNED_BY_LEN, &[]),
        (RAY_BOX, RAY_BOX_LEN, &[ZERO, ONE]),
        (FIRST_CHILD, FIRST_CHILD_LEN, &[]),
        (NEXT_CHILD, NEXT_CHILD_LEN, &[]),
        (CHILD_BOUNDS, CHILD_BOUNDS_LEN, &[HALF]),
    ];
    for (rva, len, data) in callees {
        if !facts(m, base, rva, len, &Facts { data, ..Facts::NONE })? {
            return Ok(OctreeInstall::Kept("a callee differs from build 412"));
        }
    }
    let st_ok = facts(
        m,
        base,
        ACTOR_SHOULD_TRACE,
        ACTOR_SHOULD_TRACE_LEN,
        &Facts {
            calls: &[CXX_THROW],
            imports: &[IMP_UNWINDF],
            vt_offsets: &[0x68, 0x70],
            ..Facts::NONE
        },
    )? && facts(
        m,
        base,
        MESH_SHOULD_TRACE,
        MESH_SHOULD_TRACE_LEN,
        // `AStaticMeshActor::ShouldTrace` ends in a jump to `AActor::ShouldTrace`.
        &Facts {
            exits: &[ACTOR_SHOULD_TRACE],
            ret: false,
            ..Facts::NONE
        },
    )?;
    if !st_ok {
        return Ok(OctreeInstall::Kept("ShouldTrace differs from build 412"));
    }
    let k = |m: &Machine, r: u32| m.mem().read_u32(base + r);
    if k(m, ZERO)? != 0 || k(m, ONE)? != 1.0f32.to_bits() || k(m, HALF)? != 0.5f32.to_bits() {
        return Ok(OctreeInstall::Kept("its constants differ"));
    }
    // A copy of the original whose recursive calls come back to the host is still the
    // original at each level: it is only entered for one level at a time.
    let original = relocated_copy(m, base)?;
    let scratch = win_api::alloc_guest(m, &[0u8; 48])?;
    let pawn = facts(
        m,
        base,
        PAWN_SHOULD_TRACE,
        PAWN_SHOULD_TRACE_LEN,
        &Facts {
            imports: &[IMP_FIND_FUNCTION],
            vt_offsets: &[0x10, 0x68],
            data: &[GMODMGR, NAME_IS_MISSION_PACK],
            ..Facts::NONE
        },
    )?;
    m.set_ext(Octree {
        base,
        pawn,
        r6: None,
        guest: Default::default(),
        original,
        scratch,
        active: false,
        check,
        stats: OctreeStats::default(),
    });
    jump_to_host(
        m,
        base + OCTREE_WALK_RVA,
        "OctreeZeroExtentWalk",
        walk_entry,
    )?;
    Ok(OctreeInstall::Host)
}

/// Lets the walk run R6Engine's `ShouldTrace` variants (module at `r6`) on the host, when each has
/// build 412's facts and R6Engine calls Engine's `AActor::ShouldTrace`. False (and they stay guest
/// calls) otherwise, or when the walk is not on the host.
pub fn octree_set_r6engine(m: &mut Machine, r6: u32) -> Result<bool, ExecError> {
    let Some(engine) = m.ext::<Octree>().map(|o| o.base) else {
        return Ok(false);
    };
    if !identity::image_is_412(m, r6, "R6Engine.dll")
        || m.mem().read_u32(r6 + R6_IMP_ACTOR_SHOULD_TRACE)? != engine + ACTOR_SHOULD_TRACE
    {
        return Ok(false);
    }
    let unguard = Facts {
        calls: &[R6_CXX_THROW],
        imports: &[R6_IMP_UNWINDF, R6_IMP_ACTOR_SHOULD_TRACE],
        ..Facts::NONE
    };
    let to_io = Facts {
        calls: &[R6_CXX_THROW, R6_IO.0],
        imports: &[R6_IMP_UNWINDF],
        ..unguard
    };
    let ok = facts(m, r6, R6_IO.0, R6_IO.1, &unguard)?
        && facts(m, r6, R6_DOOR.0, R6_DOOR.1, &to_io)?
        && facts(m, r6, R6_CLIMB.0, R6_CLIMB.1, &unguard)?
        && facts(m, r6, R6_HEART.0, R6_HEART.1, &to_io)?;
    if ok {
        let o = m.ext_mut::<Octree>().expect("checked above");
        o.r6 = Some(R6Fns {
            io: r6 + R6_IO.0,
            door: r6 + R6_DOOR.0,
            climb: r6 + R6_CLIMB.0,
            heart: r6 + R6_HEART.0,
        });
    }
    Ok(ok)
}

/// The walk's code with its first five bytes (overwritten by the jump to the host) runnable:
/// a stub that does what they did and jumps back after them.
fn relocated_copy(m: &mut Machine, base: u32) -> Result<u32, ExecError> {
    // The first five bytes set up the frame and start the exception record.
    let entry = base + OCTREE_WALK_RVA;
    let mut head = [0u8; 5];
    m.mem().read_bytes(entry, &mut head)?;
    let stub = win_api::alloc_guest(m, &[0u8; 10])?;
    let mut code = head.to_vec();
    let rel = (entry + 5).wrapping_sub(stub + 10);
    code.push(0xE9);
    code.extend(rel.to_le_bytes());
    m.mem_mut().write_bytes(stub, &code)?;
    Ok(stub)
}

fn walk_entry(m: &mut Machine) -> Result<HostRet, ExecError> {
    let cw = m.cpu().fpu.cw;
    let (original, active, check, mut cx) = {
        let o = m.ext_mut::<Octree>().expect("installed with the hook");
        o.stats.calls += 1;
        let cx = Ctx {
            base: o.base,
            scratch: o.scratch,
            pawn: o.pawn,
            r6: o.r6,
            stats: OctreeStats::default(),
            guest: [(0, 0); 8],
        };
        (o.original, o.active, o.check, cx)
    };
    if (cw >> 10) & 3 != 0 || active {
        m.ext_mut::<Octree>().expect("installed").stats.original += 1;
        m.cpu_mut().eip = original;
        return Ok(HostRet::Jump);
    }
    let (node, sp) = (m.cpu().gpr[1], m.cpu().gpr[4]);
    let a = |k: u32| m.mem().read_u32(sp + 4 + 4 * k);
    let oct = a(0)?;
    let t: [f32; 6] = [
        f32::from_bits(a(1)?),
        f32::from_bits(a(2)?),
        f32::from_bits(a(3)?),
        f32::from_bits(a(4)?),
        f32::from_bits(a(5)?),
        f32::from_bits(a(6)?),
    ];
    let bp = a(7)?;
    let b = [f(m, bp)?, f(m, bp + 4)?, f(m, bp + 8)?, f(m, bp + 12)?];
    m.ext_mut::<Octree>().expect("installed").active = true;
    let saved = (
        m.cpu().gpr[3],
        m.cpu().gpr[5],
        m.cpu().gpr[6],
        m.cpu().gpr[7],
    );
    let r = if check {
        let args: Vec<u32> = (0..8)
            .map(|k| m.mem().read_u32(sp + 4 + 4 * k))
            .collect::<Result<_, _>>()?;
        checked_walk(m, &mut cx, original, oct, node, &args, t, b, cw)
    } else if (cw >> 8) & 3 == 0 {
        walk::<P24>(m, &mut cx, oct, node, t, b)
    } else {
        walk::<P53>(m, &mut cx, oct, node, t, b)
    };
    {
        let o = m.ext_mut::<Octree>().expect("installed");
        o.active = false;
        o.stats.add(&cx.stats);
        for &(fun, n) in cx.guest.iter().filter(|s| s.1 != 0) {
            *o.guest.entry(fun).or_default() += n;
        }
    }
    let c = m.cpu_mut();
    (c.gpr[3], c.gpr[5], c.gpr[6], c.gpr[7]) = saved;
    r?;
    Ok(HostRet::RetN(0x20))
}

/// The hits added to the list since `old_head`, newest first: each record without its link,
/// and whether it is the best.
fn new_hits(m: &Machine, oct: u32, old_head: u32) -> Result<Vec<([u8; 44], bool)>, ExecError> {
    let best = u(m, oct + 0x8c)?;
    let mut v = Vec::new();
    let mut h = u(m, oct + 0x0c)?;
    while h != old_head && h != 0 && v.len() < 100_000 {
        let mut r = [0u8; 44];
        m.mem().read_bytes(h + 4, &mut r)?;
        v.push((r, h == best));
        h = u(m, h)?;
    }
    Ok(v)
}

/// The actors in `node` and below, each once, with their tags.
fn subtree_tags(m: &Machine, node: u32, out: &mut Vec<(u32, u32)>) -> Result<(), ExecError> {
    let (list, n) = (u(m, node)?, u(m, node + 4)? as i32);
    for i in 0..n.max(0) as u32 {
        let a = u(m, list + 4 * i)?;
        if !out.iter().any(|&(x, _)| x == a) {
            out.push((a, u(m, a + 0x60)?));
        }
    }
    let children = u(m, node + 0x0c)?;
    if children != 0 {
        for k in 0..8 {
            subtree_tags(m, children + 16 * k, out)?;
        }
    }
    Ok(())
}

/// Check mode: the original walks first, then its list, best hit and the actors' tags are put
/// back and the host walks. The hits and the tags after both must be the same; the caller sees
/// the host's. The memory-stack records the original pushed stay unused until the line check
/// ends.
#[allow(clippy::too_many_arguments)]
fn checked_walk(
    m: &mut Machine,
    cx: &mut Ctx,
    original: u32,
    oct: u32,
    node: u32,
    args: &[u32],
    t: [f32; 6],
    b: [f32; 4],
    cw: u16,
) -> Result<(), ExecError> {
    let (head, best) = (u(m, oct + 0x0c)?, u(m, oct + 0x8c)?);
    let mut tags = Vec::new();
    subtree_tags(m, node, &mut tags)?;
    m.call_this(original, node, args)?;
    let want = new_hits(m, oct, head)?;
    let want_tags: Vec<u32> = tags
        .iter()
        .map(|&(a, _)| u(m, a + 0x60))
        .collect::<Result<_, _>>()?;
    m.mem_mut().write_u32(oct + 0x0c, head)?;
    m.mem_mut().write_u32(oct + 0x8c, best)?;
    for &(a, tag) in &tags {
        m.mem_mut().write_u32(a + 0x60, tag)?;
    }
    if (cw >> 8) & 3 == 0 {
        walk::<P24>(m, cx, oct, node, t, b)?
    } else {
        walk::<P53>(m, cx, oct, node, t, b)?
    };
    let got_tags: Vec<u32> = tags
        .iter()
        .map(|&(a, _)| u(m, a + 0x60))
        .collect::<Result<_, _>>()?;
    let got = new_hits(m, oct, head)?;
    let s = &mut cx.stats;
    s.checked += 1;
    if got != want || got_tags != want_tags {
        s.mismatches += 1;
        if s.mismatches <= 10 {
            let actors = |v: &[([u8; 44], bool)]| {
                v.iter()
                    .map(|(r, b)| (u32::from_le_bytes(r[..4].try_into().unwrap()), *b))
                    .collect::<Vec<_>>()
            };
            eprintln!(
                "[hle] octree walk differs: original {:x?}, host {:x?}",
                actors(&want),
                actors(&got)
            );
        }
    }
    Ok(())
}

fn u(m: &Machine, at: u32) -> Result<u32, ExecError> {
    Ok(m.mem().read_u32(at)?)
}

fn f(m: &Machine, at: u32) -> Result<f32, ExecError> {
    Ok(f32::from_bits(m.mem().read_u32(at)?))
}

fn b8(m: &Machine, at: u32) -> Result<u8, ExecError> {
    Ok(m.mem().read_u8(at)?)
}

const LT: u16 = 0x100;

fn lt(a: f32, b: f32) -> bool {
    cc_of(f64::from(a), f64::from(b)) == LT
}

/// Greater: not less, equal or unordered.
fn gt(a: f32, b: f32) -> bool {
    cc_of(f64::from(a), f64::from(b)) == 0
}

/// `f32((a + b) * 0.5)`
fn mid<P: Prec>(a: f32, b: f32) -> f32 {
    P::f32(P::mul(P::add(P::v(a), P::v(b)), P::v(0.5)))
}

/// `sub_d9000`: the first child the ray enters.
fn first_child(t0: [f32; 3], tm: [f32; 3]) -> u32 {
    let mut c = 0;
    if gt(t0[0], t0[1]) && gt(t0[0], t0[2]) {
        // Enters through the X plane.
        if lt(tm[1], t0[0]) {
            c = 2;
        }
        if lt(tm[2], t0[0]) {
            c |= 1;
        }
    } else if !gt(t0[0], t0[1]) && gt(t0[1], t0[2]) {
        if lt(tm[0], t0[1]) {
            c = 4;
        }
        if lt(tm[2], t0[1]) {
            c |= 1;
        }
    } else {
        if lt(tm[0], t0[2]) {
            c = 4;
        }
        if lt(tm[1], t0[2]) {
            c |= 2;
        }
    }
    c
}

/// `sub_d90b0(a, ia, b, ib, c, ic)`: the child after this one.
fn next_child(a: f32, ia: u32, b: f32, ib: u32, c: f32, ic: u32) -> u32 {
    if lt(a, b) {
        if lt(a, c) { ia } else { ic }
    } else if lt(b, c) {
        ib
    } else {
        ic
    }
}

/// `sub_d8c80`: child `k`'s bounds (centre, half size) from its parent's.
fn child_bounds<P: Prec>(p: [f32; 4], k: u32) -> [f32; 4] {
    let h = P::mul(P::v(p[3]), P::v(0.5));
    let w = P::f32(h);
    let s = |bit: u32| if k & bit != 0 { 1.0f32 } else { -1.0 };
    let x = P::f32(P::add(P::mul(P::v(s(4)), h), P::v(p[0])));
    let y = P::f32(P::add(P::mul(P::v(s(2)), P::v(w)), P::v(p[1])));
    let z = P::f32(P::add(P::mul(P::v(s(1)), P::v(w)), P::v(p[2])));
    [x, y, z, w]
}

/// `sub_d90f0`: whether the segment (`t` in 0..1) meets the box.
fn ray_box<P: Prec>(s: [f32; 3], d: [f32; 3], iv: [f32; 3], c: [f32; 3], e: [f32; 3]) -> bool {
    const EQ: u16 = 0x4000;
    let gt_or_un = |cc: u16| cc == 0 || cc == 0x4500;
    let v = P::v;
    let dx = P::sub(v(s[0]), v(c[0]));
    let dy = P::f32(P::sub(v(s[1]), v(c[1])));
    let dz = P::f32(P::sub(v(s[2]), v(c[2])));
    let (mut tmin, mut tmax) = (0.0f32, 1.0f32);
    let zero = |x: f32| cc_of(f64::from(x), 0.0) == EQ;
    // Y and Z with a direction: (t0 unrounded, t1 stored).
    let times = |dd: f32, i: f32, ee: f32| {
        let t0 = P::sub(P::neg(P::mul(v(dd), v(i))), P::mul(P::abs(v(i)), v(ee)));
        let t1 = P::f32(P::sub(P::mul(P::abs(v(i)), v(ee)), P::mul(v(dd), v(i))));
        (t0, t1)
    };
    // X
    if zero(d[0]) {
        if gt_or_un(cc_of(P::f64(P::abs(dx)), f64::from(e[0]))) {
            return false;
        }
    } else {
        let p = P::mul(dx, v(iv[0]));
        let ie = P::mul(P::abs(v(iv[0])), v(e[0]));
        let t0 = P::f32(P::sub(P::neg(p), ie));
        let t1 = P::sub(ie, p);
        if cc_of(f64::from(t0), 0.0) & 0x4100 == 0 {
            tmin = t0;
        }
        if cc_of(P::f64(t1), 1.0) == LT {
            tmax = P::f32(t1);
        }
        if lt(tmax, tmin) {
            return false;
        }
    }
    // Y
    if zero(d[1]) {
        let a = if cc_of(f64::from(dy), 0.0) & LT != 0 {
            -dy
        } else {
            dy
        };
        if gt_or_un(cc_of(f64::from(a), f64::from(e[1]))) {
            return false;
        }
    } else {
        let (t0, t1) = times(dy, iv[1], e[1]);
        if cc_of(P::f64(t0), f64::from(tmin)) & 0x4100 == 0 {
            tmin = P::f32(t0);
        }
        if lt(t1, tmax) {
            tmax = t1;
        }
        if lt(tmax, tmin) {
            return false;
        }
    }
    // Z
    if zero(d[2]) {
        !gt_or_un(cc_of(f64::from(dz.abs()), f64::from(e[2])))
    } else {
        let (t0, t1) = times(dz, iv[2], e[2]);
        if cc_of(P::f64(t0), f64::from(tmin)) & 0x4100 == 0 {
            tmin = P::f32(t0);
        }
        if lt(t1, tmax) {
            tmax = t1;
        }
        !lt(tmax, tmin)
    }
}

fn v3(m: &Machine, at: u32) -> Result<[f32; 3], ExecError> {
    Ok([f(m, at)?, f(m, at + 4)?, f(m, at + 8)?])
}

/// `AActor::ShouldTrace(src, flags)` on the host, but for the source's virtuals.
fn actor_should_trace(m: &mut Machine, a: u32, src: u32, flags: u32) -> Result<u32, ExecError> {
    let (f2000, f20000, f40000) = (flags & 0x2000, flags & 0x20000, flags & 0x40000);
    if f2000 != 0 && (b8(m, a + 0xa0)? & 2 != 0 || b8(m, a + 0x3e)? == 0) {
        return Ok(0);
    }
    if f20000 != 0 && b8(m, a + 0xaa)? & 1 != 0 {
        return Ok(0);
    }
    if f40000 != 0 && u(m, a + 0xa8)? & 0x40000 != 0 {
        return Ok(0);
    }
    if flags & 0x20_0000 != 0 && u(m, a + 0xa8)? & 0x20000 != 0 {
        return Ok(0);
    }
    if src != 0 && (u(m, src + 0x180)? == a || b8(m, src + 0xa3)? & 2 != 0) {
        return Ok(0);
    }
    let vcall = |m: &mut Machine, off: u32, args: &[u32]| -> Result<u32, ExecError> {
        let vt = u(m, src)?;
        let fun = u(m, vt + off)?;
        m.call_this(fun, src, args)
    };
    if b8(m, a + 0xa3)? & 2 != 0 && src != 0 && vcall(m, 0x68, &[])? == 0 {
        return Ok(0);
    }
    if flags & 0x8000 != 0 {
        return Ok((u(m, a + 0xa0)? >> 0x15) & 1);
    }
    if f2000 != 0 && u(m, a + 0x170)? != 0 && b8(m, a + 0x2f)? == 8 {
        return Ok(1);
    }
    if flags & 0x100 != 0 {
        return Ok((u(m, a + 0xa4)? >> 0x1e) & 1);
    }
    if f20000 == 0
        && f40000 == 0
        && src != 0
        && u(m, a + 0xa8)? & 0x20000 != 0
        && vcall(m, 0x68, &[])? != 0
    {
        return vcall(m, 0x70, &[a]);
    }
    if u(m, a + 0xa0)? & 0x10_0000 != 0 {
        return Ok(flags & 0x80);
    }
    if flags & 0x10 == 0 {
        return Ok(0);
    }
    if flags & 0x20 != 0 {
        let w = u(m, a + 0xa8)?;
        return Ok(u32::from(
            w & 0x8000 != 0 || (w & 0x2000 != 0 && w & 0x4000 != 0),
        ));
    }
    if flags & 0x40 == 0 {
        return Ok(1);
    }
    if src == 0 {
        return Ok(0);
    }
    Ok(u32::from(vcall(m, 0x70, &[a])? != 0))
}

/// `AR6InteractiveObject::ShouldTrace`.
fn io_should_trace(m: &mut Machine, a: u32, src: u32, flags: u32) -> Result<u32, ExecError> {
    if flags & 0x80_0000 != 0 {
        return Ok(1);
    }
    if flags & 0x40_0000 != 0 && u(m, a + 0xa8)? & 0x8_0000 != 0 {
        return Ok(0);
    }
    if flags & 0x2000 != 0 {
        return Ok((u(m, a + 0x3ac)? >> 9) & 1);
    }
    if flags & 0x2_0000 != 0 && b8(m, a + 0xaa)? & 1 != 0 {
        return Ok(0);
    }
    if flags & 0x4_0000 != 0 && u(m, a + 0xa8)? & 0x4_0000 != 0 {
        return Ok(0);
    }
    if flags & 0x20_0000 != 0 && u(m, a + 0xa8)? & 0x2_0000 != 0 {
        return Ok(0);
    }
    if flags & 2 != 0 {
        return Ok(1);
    }
    Ok(u32::from(actor_should_trace(m, a, src, flags)? != 0))
}

/// `AR6IORotatingDoor::ShouldTrace`.
fn door_should_trace(m: &mut Machine, a: u32, src: u32, flags: u32) -> Result<u32, ExecError> {
    if flags & 0x8_0000 != 0 {
        return Ok(1);
    }
    if flags & 0x2_0000 != 0 && b8(m, a + 0xaa)? & 1 != 0 {
        return Ok(0);
    }
    if flags & 0x4_0000 != 0 && u(m, a + 0xa8)? & 0x4_0000 != 0 {
        return Ok(0);
    }
    if flags & 2 != 0 {
        return Ok(1);
    }
    Ok(u32::from(io_should_trace(m, a, src, flags)? != 0))
}

/// `APawn::ShouldTrace`, but for flag 0x80000 (the caller makes that a guest call).
fn pawn_should_trace(m: &mut Machine, a: u32, src: u32, flags: u32) -> Result<u32, ExecError> {
    if u(m, a + 0xa0)? & 0x200_0000 != 0 && src != 0 {
        let fun = u(m, u(m, a)? + 0x68)?;
        if m.call_this(fun, a, &[])? == 0 {
            return Ok(0);
        }
    }
    if flags & 0x8000 != 0 {
        return Ok((u(m, a + 0xa0)? >> 0x15) & 1);
    }
    if flags & 0x2000 != 0 && u(m, a + 0x170)? != 0 && b8(m, a + 0x2f)? == 8 {
        return Ok(1);
    }
    Ok(flags & 1)
}

/// `actor->ShouldTrace(src, flags)`: on the host for the classes it knows.
fn should_trace(m: &mut Machine, cx: &mut Ctx, a: u32, src: u32, flags: u32) -> Result<bool, ExecError> {
    let mut fun = u(m, u(m, a)? + 0xbc)?;
    // Another module's vtable points at its own import thunk, `jmp [slot]` (R6Engine's `AR6Pawn`
    // reaches `APawn::ShouldTrace` so): the function is the slot's.
    if m.mem().read_u16(fun)? == 0x25ff {
        fun = u(m, u(m, fun + 2)?)?;
    }
    let (base, pawn, r6) = (cx.base, cx.pawn, cx.r6);
    let r: Option<u32> = if fun == base + MESH_SHOULD_TRACE {
        Some(if flags & 0x2000 != 0 {
            (u(m, a + 0x398)? >> 1) & 1
        } else {
            actor_should_trace(m, a, src, flags)?
        })
    } else if fun == base + ACTOR_SHOULD_TRACE {
        Some(actor_should_trace(m, a, src, flags)?)
    } else if pawn && fun == base + PAWN_SHOULD_TRACE && flags & 0x8_0000 == 0 {
        Some(pawn_should_trace(m, a, src, flags)?)
    } else if let Some(r6) = r6 {
        if fun == r6.io {
            Some(io_should_trace(m, a, src, flags)?)
        } else if fun == r6.door {
            Some(door_should_trace(m, a, src, flags)?)
        } else if fun == r6.climb {
            Some(if flags & 0x80 != 0 {
                1
            } else {
                actor_should_trace(m, a, src, flags)?
            })
        } else if fun == r6.heart {
            Some(if src != 0 && u(m, src + 0x140)? == u(m, a + 0x478)? {
                0
            } else {
                io_should_trace(m, a, src, flags)?
            })
        } else {
            None
        }
    } else {
        None
    };
    cx.stats.should_trace += 1;
    cx.stats.should_trace_host += u64::from(r.is_some());
    let r = match r {
        Some(r) => r,
        None => {
            cx.note_guest(fun);
            m.call_this(fun, a, &[src, flags])?
        }
    };
    Ok(r != 0)
}

/// One node: its actors, then its children (recursively), as the original.
fn walk<P: Prec>(
    m: &mut Machine,
    cx: &mut Ctx,
    oct: u32,
    node: u32,
    t: [f32; 6],
    b: [f32; 4],
) -> Result<(), ExecError> {
    if lt(t[3], 0.0) || lt(t[4], 0.0) || lt(t[5], 0.0) {
        return Ok(());
    }
    let best = u(m, oct + 0x8c)?;
    let limit = if u(m, oct + 0x5c)? & 0x400 != 0 && best != 0 {
        f(m, best + 0x24)?
    } else {
        1.0
    };
    if gt(t[0], limit) || gt(t[1], limit) || gt(t[2], limit) {
        return Ok(());
    }
    let (base, scratch) = (cx.base, cx.scratch);
    let mut i = 0i32;
    while i < u(m, node + 4)? as i32 {
        let a = u(m, u(m, node)? + 4 * i as u32)?;
        i += 1;
        let tag = u(m, oct + 0x08)?;
        if u(m, a + 0x60)? == tag {
            continue;
        }
        m.mem_mut().write_u32(a + 0x60, tag)?;
        let src = u(m, oct + 0x64)?;
        if a == src {
            continue;
        }
        // `src->IsOwnedBy(a)`
        let mut o = src;
        let mut owned = false;
        while o != 0 {
            if o == a {
                owned = true;
                break;
            }
            o = u(m, o + 0x140)?;
        }
        if owned {
            continue;
        }
        let flags = u(m, oct + 0x5c)?;
        if !should_trace(m, cx, a, src, flags)? {
            continue;
        }
        let hit_box = ray_box::<P>(
            v3(m, oct + 0x20)?,
            v3(m, oct + 0x38)?,
            v3(m, oct + 0x44)?,
            v3(m, a + 0x36c)?,
            v3(m, a + 0x378)?,
        );
        if !hit_box {
            continue;
        }
        // The result: next 0, time 0, item -1.
        let mut r = [0u8; 48];
        r[0x28..0x2c].copy_from_slice(&u32::MAX.to_le_bytes());
        m.mem_mut().write_bytes(scratch, &r)?;
        let prim = {
            let fun = u(m, u(m, a)? + 0xc0)?;
            m.call_this(fun, a, &[])?
        };
        let mut args = vec![scratch, a];
        // The octree's fields +0x14..+0x28, then +0x50, +0x54, +0x58, +0x60, +0x5c.
        for at in (0x14..=0x28).step_by(4).chain([0x50, 0x54, 0x58, 0x60, 0x5c]) {
            args.push(u(m, oct + at)?);
        }
        cx.stats.prim_checks += 1;
        let fun = u(m, u(m, prim)? + 0x68)?;
        if m.call_this(fun, prim, &args)? != 0 {
            continue;
        }
        cx.stats.hits += 1;
        let stack = u(m, oct + 0x10)?;
        let push = u(m, base + IMP_PUSH_BYTES)?;
        let mem = m.call_this(push, stack, &[0x30, 8])?;
        if mem != 0 {
            let mut copy = [0u8; 48];
            m.mem().read_bytes(scratch, &mut copy)?;
            m.mem_mut().write_bytes(mem, &copy)?;
        }
        let head = u(m, oct + 0x0c)?;
        m.mem_mut().write_u32(mem, head)?;
        m.mem_mut().write_u32(oct + 0x0c, mem)?;
        let best = u(m, oct + 0x8c)?;
        if best == 0 || lt(f(m, mem + 0x24)?, f(m, best + 0x24)?) {
            m.mem_mut().write_u32(oct + 0x8c, mem)?;
        }
        if u(m, oct + 0x5c)? & 0x200 != 0 {
            return Ok(());
        }
    }
    let children = u(m, node + 0x0c)?;
    if children == 0 {
        return Ok(());
    }
    let mut tm = [
        mid::<P>(t[0], t[3]),
        mid::<P>(t[1], t[4]),
        mid::<P>(t[2], t[5]),
    ];
    let zero = u(m, oct + 0x9c)?;
    for (k, bit) in [4u32, 2, 1].into_iter().enumerate() {
        if zero & bit != 0 {
            let o = f(m, oct + 0x90 + 4 * k as u32)?;
            tm[k] = if lt(o, b[k]) { f32::MAX } else { f32::MIN };
        }
    }
    let [tx0, ty0, tz0, tx1, ty1, tz1] = t;
    let [txm, tym, tzm] = tm;
    let mut cur = first_child([tx0, ty0, tz0], tm);
    while cur < 8 {
        let k = u(m, oct + 0xa0)? ^ cur;
        let child = children.wrapping_add(k << 4);
        let cb = child_bounds::<P>(b, k);
        let (times, next) = match cur {
            0 => (
                [tx0, ty0, tz0, txm, tym, tzm],
                next_child(txm, 4, tym, 2, tzm, 1),
            ),
            1 => (
                [tx0, ty0, tzm, txm, tym, tz1],
                next_child(txm, 5, tym, 3, tz1, 8),
            ),
            2 => (
                [tx0, tym, tz0, txm, ty1, tzm],
                next_child(txm, 6, ty1, 8, tzm, 3),
            ),
            3 => (
                [tx0, tym, tzm, txm, ty1, tz1],
                next_child(txm, 7, ty1, 8, tz1, 8),
            ),
            4 => (
                [txm, ty0, tz0, tx1, tym, tzm],
                next_child(tx1, 8, tym, 6, tzm, 5),
            ),
            5 => (
                [txm, ty0, tzm, tx1, tym, tz1],
                next_child(tx1, 8, tym, 7, tz1, 8),
            ),
            6 => (
                [txm, tym, tz0, tx1, ty1, tzm],
                next_child(tx1, 8, ty1, 8, tzm, 7),
            ),
            _ => ([txm, tym, tzm, tx1, ty1, tz1], 8),
        };
        walk::<P>(m, cx, oct, child, times, cb)?;
        cur = next;
    }
    Ok(())
}
