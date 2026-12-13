//! Host replacements for hot guest utility functions (high-level emulation). Each replaces a
//! function in a 1.60 build-412 module, by writing a jump to a host function at its entry,
//! only when the module's header is build 412's, the function has that build's structural
//! facts, and its first calls on this machine matched the original (see `identity.rs`).

use x86_jit::{ExecError, HostRet, Machine};

pub use identity::{FirstUse, State as PortState, VERIFY_CALLS, first_use_report, first_use_state};

pub mod detour;
pub mod identity;
mod math;
mod octree;
pub mod script_calls;
mod shadowprobe;
mod skin;
mod trisort;
mod x87;
pub use octree::{
    OCTREE_WALK_RVA, OctreeInstall, OctreeStats, octree_guest_should_trace, octree_set_r6engine, octree_stats,
    replace_octree_walk,
};
pub use math::{MathFn, MathStats, math_original, math_stats, replace_math};
pub use shadowprobe::{Piece as ShadowPiece, ablate as ablate_shadow, parse as parse_shadow_ablate};
pub use skin::{SkinStats, replace_skinning, skin_fallback, skin_stats};
pub use trisort::{TriSortStats, replace_tri_sort, set_tri_sort, tri_sort_stats};

/// Whether replacements run as guest code where one exists (`RS3_GUEST_STUBS=0`: host
/// functions), so translated code calls them without leaving for the dispatcher. Check mode
/// (`RS3_HLE_CHECK=1`) uses the host functions, which compare themselves with the originals.
fn guest_stubs() -> bool {
    std::env::var("RS3_GUEST_STUBS").as_deref() != Ok("0")
        && std::env::var("RS3_HLE_CHECK").as_deref() != Ok("1")
}

/// The registers and x87 state a port's host function may change, saved at its entry (after
/// the check's run of the original put them back).
#[derive(Clone, Copy)]
struct Entry {
    gpr: [u32; 8],
    flags: u32,
    fpu: x86_jit::X87State,
}

impl Entry {
    fn save(m: &Machine) -> Entry {
        let c = m.cpu();
        Entry {
            gpr: c.gpr,
            flags: c.flags,
            fpu: c.fpu,
        }
    }

    /// Puts them back and goes on in the original's copy at `original`, so a call that differed
    /// while its port verified gets the original's result. (Memory the host wrote is the
    /// port's to put back first.)
    fn rerun(self, m: &mut Machine, original: u32) -> HostRet {
        let c = m.cpu_mut();
        c.gpr = self.gpr;
        c.flags = self.flags;
        c.fpu = self.fpu;
        c.eip = original;
        HostRet::Jump
    }
}

/// `jmp rel32` at `from` to `to`.
fn jmp_bytes(from: u32, to: u32) -> [u8; 5] {
    let rel = to.wrapping_sub(from.wrapping_add(5)).to_le_bytes();
    [0xE9, rel[0], rel[1], rel[2], rel[3]]
}

/// Writes `jmp` at `entry` to guest code `stub` (copied to the guest heap).
fn jump_to_stub(m: &mut Machine, entry: u32, stub: &[u8]) -> Result<u32, ExecError> {
    let at = win_api::alloc_guest(m, stub)?;
    m.mem_mut().write_bytes(entry, &jmp_bytes(entry, at))?;
    m.forget_translations();
    Ok(at)
}

/// The block copy as guest code: `rep movsd` then `rep movsb` (bulk copies in the
/// translator), or `rep movsb` throughout when the destination overlaps the source from
/// above (the original copies forward, so bytes already written are read again); then `emms`.
/// Keeps ESI, EDI, EBX and EBP; clobbers ECX and flags, as the original.
pub const BLOCK_COPY_STUB: [u8; 43] = [
    0x56, // push esi
    0x57, // push edi
    0x8B, 0x7C, 0x24, 0x0C, // mov edi, [esp+0xc] (dst)
    0x8B, 0x74, 0x24, 0x10, // mov esi, [esp+0x10] (src)
    0x8B, 0xCF, // mov ecx, edi
    0x2B, 0xCE, // sub ecx, esi
    0x3B, 0x4C, 0x24, 0x14, // cmp ecx, [esp+0x14]: dst - src < n: overlapping from above
    0x8B, 0x4C, 0x24, 0x14, // mov ecx, [esp+0x14] (n)
    0x72, 0x0C, // jb bytes
    0xC1, 0xE9, 0x02, // shr ecx, 2
    0xF3, 0xA5, // rep movsd
    0x8B, 0x4C, 0x24, 0x14, // mov ecx, [esp+0x14]
    0x83, 0xE1, 0x03, // and ecx, 3
    // bytes:
    0xF3, 0xA4, // rep movsb
    0x0F, 0x77, // emms
    0x5F, // pop edi
    0x5E, // pop esi
    0xC3, // ret
];

/// The array constructor as guest code at `at`: with the trivial constructor
/// (it only returns `this`) it returns what the loop would leave in EAX and ECX; otherwise it
/// jumps to the original's copy at `original`. stdcall (`ret 0x10`).
pub fn vector_ctor_stub(at: u32, original: u32) -> Vec<u8> {
    let mut c = vec![
        0x8B, 0x44, 0x24, 0x10, // mov eax, [esp+0x10] (ctor)
        0x66, 0x81, 0x38, 0x8B, 0xC1, // cmp word [eax], 0xc18b
        0x75, 0x21, // jne original
        0x80, 0x78, 0x02, 0xC3, // cmp byte [eax+2], 0xc3
        0x75, 0x1B, // jne original
        0x8B, 0x44, 0x24, 0x0C, // mov eax, [esp+0xc] (count)
        0x85, 0xC0, // test eax, eax
        0x7E, 0x0F, // jle none: the loop's count-down leaves count - 1
        0x48, // dec eax
        0x0F, 0xAF, 0x44, 0x24, 0x08, // imul eax, [esp+8] (size)
        0x03, 0x44, 0x24, 0x04, // add eax, [esp+4] (ptr): the last element
        0x8B, 0xC8, // mov ecx, eax
        0xC2, 0x10, 0x00, // ret 0x10
        // none:
        0x48, // dec eax
        0xC2, 0x10, 0x00, // ret 0x10
    ];
    let here = at + c.len() as u32;
    c.extend(jmp_bytes(here, original));
    c
}

/// Writes `jmp` to a new host thunk for `host` at `entry`.
fn jump_to_host(
    m: &mut Machine,
    entry: u32,
    name: &str,
    host: x86_jit::HostFn,
) -> Result<(), ExecError> {
    let thunk = m.register_host("rs3", name, host);
    let rel = thunk.wrapping_sub(entry.wrapping_add(5));
    let mut jmp = vec![0xE9];
    jmp.extend(rel.to_le_bytes());
    m.mem_mut().write_bytes(entry, &jmp)?;
    m.forget_translations();
    Ok(())
}

/// `D3DDrv.dll`'s MMX block copy: RVA and length in build 412, and the `GIsSSE` cell it reads
/// (it chooses its loop by it, and jumps into the loop's tail through ECX twice).
const BLOCK_COPY: u32 = 0x1020;
const BLOCK_COPY_LEN: usize = 0x200;
const GIS_SSE: u32 = 0x2_c0b0;

/// `D3DDrv.dll`'s MMX block copy (+0x1020): `void (void* dst, const void* src, int n)`,
/// cdecl, copying forward and ending with `emms`. About 5% of an in-mission frame when
/// translated. Replaced when the module is build 412's and the copy has its facts.
pub fn replace_d3ddrv_copy(m: &mut Machine, base: u32) -> Result<bool, ExecError> {
    let facts = identity::Facts {
        data: &[GIS_SSE],
        reg_jumps: true,
        ..identity::Facts::NONE
    };
    if !identity::image_is_412(m, base, "D3DDrv.dll")
        || !identity::facts(m, base, BLOCK_COPY, BLOCK_COPY_LEN, &facts)?
    {
        return Ok(false);
    }
    let entry = base + BLOCK_COPY;
    if guest_stubs() {
        jump_to_stub(m, entry, &BLOCK_COPY_STUB)?;
    } else {
        jump_to_host(m, entry, "D3DDrvBlockCopy", block_copy)?;
    }
    Ok(true)
}

fn block_copy(m: &mut Machine) -> Result<HostRet, ExecError> {
    let sp = m.cpu().gpr[4];
    let (dst, src, n) = (
        m.mem().read_u32(sp + 4)?,
        m.mem().read_u32(sp + 8)?,
        m.mem().read_u32(sp + 12)?,
    );
    if n > 0 {
        if dst > src && dst < src.wrapping_add(n) {
            // Overlapping onto a higher address: copy forward a byte at a time, as the guest
            // routine's tail would (bytes already written are read again).
            for k in 0..n {
                let b = m.mem().read_u8(src + k)?;
                m.mem_mut().write_u8(dst + k, b)?;
            }
        } else {
            m.mem_mut().copy_within(src, dst, n as usize)?;
        }
    }
    // The routine ends with `emms` (and clobbers ECX, which callers don't keep).
    m.cpu_mut().fpu.tag = 0xFF;
    Ok(HostRet::Ret)
}

/// `D3DDrv.dll`'s hit testing (`PushHit` +0x11bd0, `PopHit` +0x11e90) locks the whole back
/// buffer (`LockRect(NULL, 0)` through the render target's vtable) but reads and writes only the
/// viewport's hit box (`UViewport` +0x174..+0x180: x, y, width, height, at most 8x8). Both keep
/// the viewport in a stack local across that call.
struct HitLock {
    /// The function: RVA, length (to its last `ret 8`) and its facts' import slots.
    rva: u32,
    len: usize,
    imports: &'static [u32],
    /// Where it stores the viewport in its local.
    store: u32,
    /// The lock's return address (after its call through the vtable).
    back: u32,
}

const HIT_LOCKS: [HitLock; 2] = [
    HitLock {
        rva: 0x1_1bd0,
        len: 0x28f,
        imports: &[0x2_c0d8, 0x2_c084, 0x2_c16c, 0x2_c178, 0x2_c264, 0x2_c268],
        store: 0x1_1c10,
        back: 0x1_1c9d,
    },
    HitLock {
        rva: 0x1_1e90,
        len: 0x3b6,
        imports: &[0x2_c184, 0x2_c0d8, 0x2_c2dc, 0x2_c084, 0x2_c16c, 0x2_c178, 0x2_c268, 0x2_c260],
        store: 0x1_1eca,
        back: 0x1_1f52,
    },
];
/// What both hit-test functions call (directly, and through the render target's vtable) and
/// read.
const HIT_CALLS: [u32; 2] = [0x1_08c0, BLOCK_COPY];
const HIT_VTABLE: [u32; 4] = [0x80, 0x24, 0x28, 0x8];
const HIT_DATA: u32 = 0x2_c230;

impl HitLock {
    /// Whether the function at `base` has build 412's facts, stores the viewport at
    /// `[ebp-0x18]` and makes the lock call where build 412 does.
    fn found(&self, m: &Machine, base: u32) -> Result<bool, ExecError> {
        use iced_x86::{Code, Register};
        let facts = identity::Facts {
            calls: &HIT_CALLS,
            imports: self.imports,
            vt_offsets: &HIT_VTABLE,
            data: &[HIT_DATA],
            ..identity::Facts::NONE
        };
        if !identity::facts(m, base, self.rva, self.len, &facts)? {
            return Ok(false);
        }
        let at = |rva| identity::instruction_in(m, base, self.rva, self.len, rva);
        let store = at(self.store)?.is_some_and(|i| {
            i.code() == Code::Mov_rm32_r32
                && i.memory_base() == Register::EBP
                && i.memory_index() == Register::None
                && i.memory_displacement32() == 0x18u32.wrapping_neg()
        });
        let call = at(self.back - 3)?.is_some_and(|i| {
            i.code() == Code::Call_rm32
                && i.len() == 3
                && i.memory_base() == Register::ECX
                && i.memory_index() == Register::None
                && i.memory_displacement32() == 0x24
        });
        Ok(store && call)
    }
}

/// The hit box a back buffer lock from D3DDrv's `PushHit` or `PopHit` touches (see
/// [`HIT_LOCKS`]), read at the lock's entry: the return address at `[esp]`, the viewport at
/// `[ebp-0x18]`. None for any other caller.
pub fn hit_test_lock_box(m: &Machine, base: u32) -> Option<d3d8::Rect> {
    let (esp, ebp) = (m.cpu().gpr[4], m.cpu().gpr[5]);
    let back = m.mem().read_u32(esp).ok()?;
    HIT_LOCKS.iter().find(|h| base + h.back == back)?;
    let vp = m.mem().read_u32(ebp.wrapping_sub(0x18)).ok()?;
    let f = |o: u32| m.mem().read_u32(vp + o).ok();
    let (x, y, w, h) = (f(0x174)?, f(0x178)?, f(0x17c)?, f(0x180)?);
    // D3DDrv asserts at most 8x8.
    (w <= 8 && h <= 8).then_some(d3d8::Rect { x, y, w, h })
}

/// Tells d3d8 which part of the back buffer D3DDrv's hit-test locks touch (see
/// [`hit_test_lock_box`]), so each one costs the hit box instead of the whole surface: a
/// planning click makes about 670 of them. False (nothing set) unless the module is build 412's
/// and both functions have their facts.
pub fn hint_hit_test_locks(m: &mut Machine, base: u32) -> Result<bool, ExecError> {
    if !identity::image_is_412(m, base, "D3DDrv.dll") {
        return Ok(false);
    }
    for h in &HIT_LOCKS {
        if !h.found(m, base)? {
            return Ok(false);
        }
    }
    d3d8::set_back_lock_hint(m, Some(Box::new(move |m| hit_test_lock_box(m, base))));
    Ok(true)
}

/// `Engine.dll`'s `FConvexVolume::BoxCheck(FVector Origin, FVector Extent)` (+0x1169d0,
/// `ret 0x18`) and `FConvexVolume::SphereCheck(FSphere)` (+0x113f20, `ret 0x10`), thiscall: the
/// frustum tests of a box or a sphere against up to 32 planes. Translated, each plane cost a
/// cross-DLL call to `FPlane::PlaneDot` and x87 state spilled at block edges: together about 9%
/// of an in-mission frame.
///
/// Per plane `P` (16 bytes each from `this`, the count at `this + 0x200`), with
/// `d = ((C.z*P.z + C.y*P.y) + C.x*P.x) - P.w` for the box's origin or the sphere's centre `C`,
/// and `r = |E.x*P.x| + (|E.z*P.z| + |E.y*P.y|)` for the box's extent `E` or the sphere's
/// radius `W`: a plane with `d <= -r` (or unordered) is skipped; otherwise bit 1 of the result
/// is set, and `d > r` returns at once with bit 0 cleared. The result starts at 1.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Shape {
    Box,
    Sphere,
}

/// Engine's `FPlane::PlaneDot` import slot and the 0.0 the box compares its products with.
const IMP_PLANE_DOT: u32 = 0x22_93a8;
const ZERO_F32: u32 = 0x22_9f6c;
/// `FPlane::PlaneDot` in build 412's `Core.dll`, which the host does itself: RVA and length
/// (it calls nothing and reads nothing absolute).
const PLANE_DOT: u32 = 0x3b00;
const PLANE_DOT_LEN: usize = 0x1e;
/// The host code version of the box and sphere checks (see `identity::Verified::host`).
const PLANE_TEST_HOST: u32 = 1;
/// The host code version of the array constructor.
const VECTOR_CTOR_HOST: u32 = 1;

impl Shape {
    /// RVA and length in build 412, and the offsets of the absolute addresses in it (the
    /// `PlaneDot` import slot first; then, for the box, the address of the 0.0, three times).
    fn build_412(self) -> (u32, usize, &'static [usize]) {
        match self {
            Shape::Box => (0x11_69d0, 0xb4, &[0x1f, 0x2b, 0x41, 0x57]),
            Shape::Sphere => (0x11_3f20, 0x67, &[0x1f]),
        }
    }

    /// Its structural facts: one import slot, and for the box the 0.0.
    fn facts(self) -> identity::Facts<'static> {
        match self {
            Shape::Box => identity::Facts {
                imports: &[IMP_PLANE_DOT],
                data: &[ZERO_F32],
                ..identity::Facts::NONE
            },
            Shape::Sphere => identity::Facts {
                imports: &[IMP_PLANE_DOT],
                ..identity::Facts::NONE
            },
        }
    }

    /// The first-use verification's name.
    fn port(self) -> &'static str {
        match self {
            Shape::Box => "box_check",
            Shape::Sphere => "sphere_check",
        }
    }

    /// Argument bytes (`ret n`).
    fn arg_bytes(self) -> u32 {
        match self {
            Shape::Box => 0x18,
            Shape::Sphere => 0x10,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Shape::Box => "FConvexVolume::BoxCheck",
            Shape::Sphere => "FConvexVolume::SphereCheck",
        }
    }
}

/// A host convex-volume test's state: where a copy of the original runs (directed rounding,
/// and the check mode), and counters for telemetry. One per shape (`S` is `Shape as u8`).
struct PlaneTest<const S: u8> {
    original: u32,
    /// `RS3_HLE_CHECK=1`: every call also runs the original and compares.
    check: bool,
    /// First-use verification: Verifying compares every call too; Off runs the original
    /// (unless `check`, which keeps comparing).
    gate: identity::State,
    stats: PlaneTestStats,
}

/// Convex-volume test telemetry.
#[derive(Clone, Copy, Debug, Default)]
pub struct PlaneTestStats {
    pub calls: u64,
    /// Calls handed to the original (rounding other than to nearest, or over 64 planes).
    pub original: u64,
    pub checked: u64,
    pub mismatches: u64,
}

const BOX: u8 = 0;
const SPHERE: u8 = 1;

/// `BoxCheck` and `SphereCheck` telemetry.
pub fn plane_test_stats(m: &Machine) -> (Option<PlaneTestStats>, Option<PlaneTestStats>) {
    (
        m.ext::<PlaneTest<BOX>>().map(|b| b.stats),
        m.ext::<PlaneTest<SPHERE>>().map(|b| b.stats),
    )
}

/// Replaces `BoxCheck` and `SphereCheck` in `Engine.dll` (module at `base`), each when the
/// module is build 412's and the function has its facts. Returns which were replaced.
pub fn replace_plane_tests(m: &mut Machine, base: u32) -> Result<(bool, bool), ExecError> {
    Ok((
        replace_plane_test::<BOX>(m, base, Shape::Box, plane_test::<BOX>)?,
        replace_plane_test::<SPHERE>(m, base, Shape::Sphere, plane_test::<SPHERE>)?,
    ))
}

fn shape_of<const S: u8>() -> Shape {
    if S == BOX { Shape::Box } else { Shape::Sphere }
}

fn replace_plane_test<const S: u8>(
    m: &mut Machine,
    base: u32,
    shape: Shape,
    host: x86_jit::HostFn,
) -> Result<bool, ExecError> {
    let (rva, len, abs) = shape.build_412();
    if !identity::image_is_412(m, base, "Engine.dll")
        || !identity::facts(m, base, rva, len, &shape.facts())?
    {
        return Ok(false);
    }
    // The host does `PlaneDot` itself: Engine's import must lead to it in build 412's Core.
    let plane_dot = m.mem().read_u32(base + IMP_PLANE_DOT)?;
    let core = plane_dot.wrapping_sub(PLANE_DOT);
    if !identity::image_is_412(m, core, "Core.dll")
        || !identity::facts(m, core, PLANE_DOT, PLANE_DOT_LEN, &identity::Facts::NONE)?
    {
        return Ok(false);
    }
    let entry = base + rva;
    let code = identity::code_at(m, entry, len)?;
    // The box's compared constant must be 0.0 (the host copy assumes it).
    for at in &abs[1..] {
        let addr = u32::from_le_bytes(code[*at..*at + 4].try_into().expect("four bytes"));
        if m.mem().read_u32(addr)? != 0 {
            return Ok(false);
        }
    }
    // Every branch in it is internal and relative and every other reference absolute (the
    // facts), so a copy runs anywhere.
    let original = win_api::alloc_guest(m, &code)?;
    // Verified against the function and `PlaneDot`.
    let mut checked = code.clone();
    checked.extend(identity::code_at(m, plane_dot, PLANE_DOT_LEN)?);
    let gate = identity::begin(m, shape.port(), PLANE_TEST_HOST, "Engine.dll", rva, &checked);
    m.set_ext(PlaneTest::<S> {
        original,
        check: std::env::var("RS3_HLE_CHECK").as_deref() == Ok("1"),
        gate,
        stats: PlaneTestStats::default(),
    });
    jump_to_host(m, entry, shape.name(), host)?;
    Ok(true)
}

/// What a convex-volume test leaves behind that callers could see.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TestOut {
    eax: u32,
    ecx: u32,
    /// Arithmetic flags but AF.
    flags: u32,
    /// The x87 condition bits (C0, C2, C3), top and tags.
    cc: u16,
    top: u8,
    tag: u8,
}

const TEST_FLAGS: u32 = 0x8C5;
const CC: u16 = 0x4500;

fn plane_test<const S: u8>(m: &mut Machine) -> Result<HostRet, ExecError> {
    let shape = shape_of::<S>();
    let (original, check, gate) = {
        let b = m.ext_mut::<PlaneTest<S>>().expect("installed with the hook");
        b.stats.calls += 1;
        (b.original, b.check, b.gate)
    };
    let verify = gate == identity::State::Verifying;
    // Rounding other than to nearest, more planes than the host copy reads (a volume holds
    // 32), or a port that failed its verification: the original, from its entry state.
    let planes = m.mem().read_u32(m.cpu().gpr[1] + 0x200)? as i32;
    let off = gate == identity::State::Off && !check;
    if off || (m.cpu().fpu.cw >> 10) & 3 != 0 || planes > 64 {
        m.ext_mut::<PlaneTest<S>>().expect("installed").stats.original += 1;
        m.cpu_mut().eip = original;
        return Ok(HostRet::Jump);
    }
    let want = if check || verify {
        match run_original(m, original, shape.arg_bytes() / 4) {
            Ok(w) => Some(w),
            Err(e) if check => return Err(e),
        // The original faults (or cannot be read) here: while verifying, the call goes to it
        // from the entry state, as an unchecked call would; check mode reports the error.
            Err(_) => {
                m.ext_mut::<PlaneTest<S>>().expect("installed").stats.original += 1;
                m.cpu_mut().eip = original;
                return Ok(HostRet::Jump);
            }
        }
    } else {
        None
    };
    let entry = Entry::save(m);
    let got = plane_test_host(m, shape)?;
    if let Some(want) = want {
        let b = m.ext_mut::<PlaneTest<S>>().expect("installed");
        b.stats.checked += 1;
        // EAX's high half after an early return is a stack address, and the original ran
        // with its arguments pushed again lower down: compare the low half. Flags after a
        // return are undefined unless RS3_FLAGS_ABI=0 (see `exit_live` in x86-jit).
        let flags = exact_flags();
        let low = |o: TestOut| TestOut {
            eax: o.eax & 0xFFFF,
            flags: if flags { o.flags } else { 0 },
            ..o
        };
        let same = low(want) == low(got);
        if !same {
            b.stats.mismatches += 1;
            if b.stats.mismatches <= 10 {
                eprintln!("[hle] {} differs: original {want:x?}, host {got:x?}", shape.name());
            }
        }
        if verify {
            let g = identity::record(m, shape.port(), same, || {
                format!("original {want:x?}, host {got:x?}")
            });
            let b = m.ext_mut::<PlaneTest<S>>().expect("installed");
            b.gate = g;
            if !same {
                // This call too gets the original's result.
                b.stats.original += 1;
                return Ok(entry.rerun(m, original));
            }
        }
    }
    Ok(HostRet::RetN(shape.arg_bytes()))
}

/// Runs the original copy on the current arguments and returns what it leaves, with the
/// machine state put back as it was.
fn run_original(m: &mut Machine, original: u32, nargs: u32) -> Result<TestOut, ExecError> {
    let c = m.cpu();
    let (gpr, flags, fpu) = (c.gpr, c.flags, c.fpu);
    let sp = gpr[4];
    let mut args = Vec::with_capacity(nargs as usize);
    for k in 0..nargs {
        args.push(m.mem().read_u32(sp + 4 + 4 * k)?);
    }
    // `call`, not `call_this`: the latter puts ECX back, and ECX is part of what is compared.
    let r = m.call(original, &args);
    if r.is_err() {
        let c = m.cpu_mut();
        c.gpr = gpr;
        c.flags = flags;
        c.fpu = fpu;
    }
    r?;
    let c = m.cpu();
    let out = TestOut {
        eax: c.gpr[0],
        ecx: c.gpr[1],
        flags: c.flags & TEST_FLAGS,
        cc: c.fpu.sw & CC,
        top: c.fpu.top,
        tag: c.fpu.tag,
    };
    let c = m.cpu_mut();
    c.gpr = gpr;
    c.flags = flags;
    c.fpu = fpu;
    Ok(out)
}

/// The arithmetic flags `and`/`test` leave for an 8- or 32-bit result.
fn logic_flags(r: u32, bits: u32) -> u32 {
    let r = if bits == 8 { r & 0xFF } else { r };
    let mut f = 0;
    if (r as u8).count_ones().is_multiple_of(2) {
        f |= 0x4;
    }
    if r == 0 {
        f |= 0x40;
    }
    if r >> (bits - 1) & 1 != 0 {
        f |= 0x80;
    }
    f
}

/// Whether translated code leaves exact flags after a return (`RS3_FLAGS_ABI=0`); by default
/// they are undefined there, as the calling conventions allow, so checks skip them.
fn exact_flags() -> bool {
    std::env::var("RS3_FLAGS_ABI").as_deref() == Ok("0")
}

fn flags_mask() -> u32 {
    if exact_flags() { u32::MAX } else { 0 }
}

/// `x87`'s compare condition bits for `a` against `b`.
fn cc_of(a: f64, b: f64) -> u16 {
    if a.is_nan() || b.is_nan() {
        0x4500
    } else if a < b {
        0x100
    } else if a == b {
        0x4000
    } else {
        0
    }
}

/// A convex-volume test on the host: the result, registers, flags and x87 status the
/// translated original leaves (round to nearest; 24-bit precision rounds every step through
/// f32, the other precisions are plain f64, as the translator computes them).
fn plane_test_host(m: &mut Machine, shape: Shape) -> Result<TestOut, ExecError> {
    let c = m.cpu();
    let (this, sp, cw, sw0, top0) = (c.gpr[1], c.gpr[4], c.fpu.cw, c.fpu.sw, c.fpu.top);
    let mem = m.mem();
    // One read each for the arguments and the planes (up to 64 of 16 bytes).
    let f32_at = |b: &[u8], k: usize| f32::from_le_bytes(b[4 * k..4 * k + 4].try_into().unwrap());
    let mut a = [0u8; 24];
    let na = shape.arg_bytes() as usize;
    mem.read_bytes(sp + 4, &mut a[..na])?;
    let o = [f32_at(&a, 0), f32_at(&a, 1), f32_at(&a, 2)];
    // The box's extent, or the sphere's radius (in `e[0]`).
    let e = [f32_at(&a, 3), f32_at(&a, 4), f32_at(&a, 5)];
    let count = mem.read_u32(this + 0x200)?;
    let mut planes = [0u8; 16 * 64];
    let n = (count as i32).clamp(0, 64) as usize;
    mem.read_bytes(this, &mut planes[..16 * n])?;
    let pc24 = (cw >> 8) & 3 == 0;
    let mut bl: u8 = 1;
    let mut ecx = this;
    let mut cc = None;
    let mut early = false;
    for k in 0..n as u32 {
        let p = this + 16 * k;
        ecx = p;
        let q = &planes[16 * k as usize..];
        let pl = [f32_at(q, 0), f32_at(q, 1), f32_at(q, 2), f32_at(q, 3)];
        // x87 `fcom 0.0` then `fchs` on C0: negative and unordered values are negated.
        let (d, r) = if pc24 {
            let d = ((o[2] * pl[2] + o[1] * pl[1]) + o[0] * pl[0]) - pl[3];
            let a = |v: f32| if v < 0.0 || v.is_nan() { -v } else { v };
            let r = match shape {
                Shape::Box => a(e[0] * pl[0]) + (a(e[2] * pl[2]) + a(e[1] * pl[1])),
                Shape::Sphere => e[0],
            };
            (f64::from(d), f64::from(r))
        } else {
            let (o, e, pl) = (o.map(f64::from), e.map(f64::from), pl.map(f64::from));
            let d = ((o[2] * pl[2] + o[1] * pl[1]) + o[0] * pl[0]) - pl[3];
            let a = |v: f64| if v < 0.0 || v.is_nan() { -v } else { v };
            let r = match shape {
                Shape::Box => a(e[0] * pl[0]) + (a(e[2] * pl[2]) + a(e[1] * pl[1])),
                Shape::Sphere => e[0],
            };
            (d, r)
        };
        let c1 = cc_of(d, -r);
        cc = Some(c1);
        if c1 != 0 {
            continue;
        }
        bl |= 2;
        let c2 = cc_of(d, r);
        cc = Some(c2);
        if c2 != 0 {
            continue;
        }
        bl &= 0xFE;
        early = true;
        break;
    }
    let sw = match cc {
        Some(v) => (sw0 & !CC) | v,
        None => sw0,
    };
    let (eax, flags) = if early {
        // EAX: the address of the first argument (high half), the `fnstsw` after the last
        // compare (the box keeps one value on the x87 stack there, the sphere none), then
        // the result.
        let depth = if shape == Shape::Box { 1 } else { 0 };
        let st = (u32::from(sw) & !0x3800) | (u32::from(top0.wrapping_sub(depth) & 7) << 11);
        let eax = ((sp + 4) & 0xFFFF_0000) | (st & 0xFF00) | u32::from(bl);
        (eax, logic_flags(u32::from(bl), 8))
    } else if (count as i32) <= 0 {
        ((count & !0xFF) | u32::from(bl), logic_flags(count, 32))
    } else {
        // The loop's last `cmp` of two equal counts.
        ((count & !0xFF) | u32::from(bl), 0x44)
    };
    let c = m.cpu_mut();
    c.gpr[0] = eax;
    c.gpr[1] = ecx;
    c.flags = (c.flags & !TEST_FLAGS & !0x10) | flags;
    c.fpu.sw = sw;
    Ok(TestOut {
        eax,
        ecx,
        flags,
        cc: sw & CC,
        top: c.fpu.top,
        tag: c.fpu.tag,
    })
}

/// `D3DDrv.dll`'s array constructor iterator (+0x1240, the compiler's
/// `void __stdcall (void* ptr, unsigned size, int count, void (__thiscall* ctor)(void*))`):
/// `ctor` on each of `count` elements. The render interface runs it 16 times a frame with a
/// constructor that only returns `this`, 128 dispatches into it and 128
/// back. With that constructor the host computes what the loop leaves; with any other it jumps
/// to a relocated copy of the original.
const VECTOR_CTOR: u32 = 0x1240;
const VECTOR_CTOR_LEN: usize = 0x30;
/// Returns `this`. Allowed as bytes (byte-run grep): a 3-byte shape check of what a called
/// constructor does (return `this`), compiler-generic code, not a locator of game code.
const TRIVIAL_CTOR: [u8; 3] = [0x8B, 0xC1, 0xC3];

struct VectorCtor {
    original: u32,
    /// `RS3_HLE_CHECK=1`: trivial calls also run the original and compare.
    check: bool,
    /// First-use verification (see [`PlaneTest`]).
    gate: identity::State,
    stats: VectorCtorStats,
}

/// Array-constructor telemetry: calls, and those with the trivial constructor done on the host.
#[derive(Clone, Copy, Debug, Default)]
pub struct VectorCtorStats {
    pub calls: u64,
    pub trivial: u64,
    pub checked: u64,
    pub mismatches: u64,
}

pub fn vector_ctor_stats(m: &Machine) -> Option<VectorCtorStats> {
    m.ext::<VectorCtor>().map(|v| v.stats)
}

/// Replaces the iterator in `D3DDrv.dll` (module at `base`) when the module is build 412's and
/// the iterator has its facts (no calls but through a register, nothing absolute). Until its
/// first-use verification is done, the host function runs (and compares); verified, the guest
/// stub replaces it.
pub fn replace_vector_ctor(m: &mut Machine, base: u32) -> Result<bool, ExecError> {
    let facts = identity::Facts {
        reg_calls: true,
        ..identity::Facts::NONE
    };
    if !identity::image_is_412(m, base, "D3DDrv.dll")
        || !identity::facts(m, base, VECTOR_CTOR, VECTOR_CTOR_LEN, &facts)?
    {
        return Ok(false);
    }
    let entry = base + VECTOR_CTOR;
    let code = identity::code_at(m, entry, VECTOR_CTOR_LEN)?;
    let original = win_api::alloc_guest(m, &code)?;
    let gate = identity::begin(m, "vector_ctor", VECTOR_CTOR_HOST, "D3DDrv.dll", VECTOR_CTOR, &code);
    m.set_ext(VectorCtor {
        original,
        check: std::env::var("RS3_HLE_CHECK").as_deref() == Ok("1"),
        gate,
        stats: VectorCtorStats::default(),
    });
    if guest_stubs() && gate == identity::State::On {
        // The stub's jump to the original depends on where it lands: place a sized copy first.
        let at = win_api::alloc_guest(m, &vector_ctor_stub(0, 0))?;
        m.mem_mut().write_bytes(at, &vector_ctor_stub(at, original))?;
        m.mem_mut().write_bytes(entry, &jmp_bytes(entry, at))?;
        m.forget_translations();
        return Ok(true);
    }
    jump_to_host(m, entry, "D3DDrvVectorCtor", vector_ctor)?;
    Ok(true)
}

/// The arithmetic flags of `dec` from `a` (CF kept by the caller).
fn dec_flags(a: u32) -> u32 {
    let r = a.wrapping_sub(1);
    let mut f = logic_flags(r, 32);
    if (a ^ 1 ^ r) & 0x10 != 0 {
        f |= 0x10;
    }
    if a == 0x8000_0000 {
        f |= 0x800;
    }
    f
}

fn vector_ctor(m: &mut Machine) -> Result<HostRet, ExecError> {
    let sp = m.cpu().gpr[4];
    let mut a = [0u8; 16];
    m.mem().read_bytes(sp + 4, &mut a)?;
    let arg = |k: usize| u32::from_le_bytes(a[4 * k..4 * k + 4].try_into().unwrap());
    let (ptr, size, count, ctor) = (arg(0), arg(1), arg(2), arg(3));
    let mut head = [0u8; 3];
    let trivial = m.mem().read_bytes(ctor, &mut head).is_ok() && head == TRIVIAL_CTOR;
    let v = m.ext_mut::<VectorCtor>().expect("installed with the hook");
    v.stats.calls += 1;
    let verify = v.gate == identity::State::Verifying;
    if !trivial || (v.gate == identity::State::Off && !v.check) {
        let original = v.original;
        m.cpu_mut().eip = original;
        return Ok(HostRet::Jump);
    }
    v.stats.trivial += 1;
    let (check, original) = (v.check, v.original);
    let want = if check || verify {
        let c = m.cpu();
        let (gpr, flags) = (c.gpr, c.flags);
        if let Err(e) = m.call(original, &[ptr, size, count, ctor]) {
            let c = m.cpu_mut();
            c.gpr = gpr;
            c.flags = flags;
            if check {
                return Err(e);
            }
            // The original faults (or cannot be read) here: while verifying, the call goes to it
            // from the entry state, as an unchecked call would; check mode reports the error.
            m.cpu_mut().eip = original;
            return Ok(HostRet::Jump);
        }
        let c = m.cpu();
        let w = (c.gpr[0], c.gpr[1], c.flags & 0x8D5 & flags_mask());
        let c = m.cpu_mut();
        c.gpr = gpr;
        c.flags = flags;
        Some(w)
    } else {
        None
    };
    let entry = Entry::save(m);
    let c = m.cpu_mut();
    // The loop counts down, and leaves at once when the count is 0 or less. Per element it calls
    // the constructor on the pointer (EAX = ECX after it) and steps the pointer by the size.
    if (count as i32) <= 0 {
        c.gpr[0] = count.wrapping_sub(1);
        c.flags = (c.flags & !0x8D4) | dec_flags(count);
    } else {
        let last = ptr.wrapping_add(size.wrapping_mul(count - 1));
        c.gpr[0] = last;
        c.gpr[1] = last;
        let carry = u32::from(last.checked_add(size).is_none());
        c.flags = (c.flags & !0x8D5) | dec_flags(1) | carry;
    }
    if let Some(want) = want {
        let c = m.cpu();
        let got = (c.gpr[0], c.gpr[1], c.flags & 0x8D5 & flags_mask());
        let v = m.ext_mut::<VectorCtor>().expect("installed");
        v.stats.checked += 1;
        let same = want == got;
        if !same {
            v.stats.mismatches += 1;
            if v.stats.mismatches <= 10 {
                eprintln!("[hle] array constructor differs: original {want:x?}, host {got:x?}");
            }
        }
        if verify {
            let g = identity::record(m, "vector_ctor", same, || {
                format!("original {want:x?}, host {got:x?}")
            });
            m.ext_mut::<VectorCtor>().expect("installed").gate = g;
            if !same {
                // This call too gets the original's result.
                return Ok(entry.rerun(m, original));
            }
        }
    }
    Ok(HostRet::RetN(0x10))
}
