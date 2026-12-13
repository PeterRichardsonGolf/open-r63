//! The host convex-volume tests (`Engine.dll` build 412's `FConvexVolume::BoxCheck` and
//! `SphereCheck`) against the translated originals, on the player's own `Core.dll` and
//! `Engine.dll`. The host does Core's `FPlane::PlaneDot` itself, so Core's identity and
//! `PlaneDot`'s code are part of the port's gate. Game-gated.

use std::path::{Path, PathBuf};

use guest_mem::{GuestMemory, Prot};
use pe_loader::ImportSymbol;
use rs3_launch::hle::{self, FirstUse, PortState};
use win_api::ProcessConfig;
use x86_jit::Machine;

const BOX: u32 = 0x11_69d0;
const SPHERE: u32 = 0x11_3f20;
/// Core's `FPlane::PlaneDot`, and the ModRM byte (at this RVA) of its subtraction of W: build
/// 412's value, and the one that makes it an addition.
const PLANE_DOT_SUB: (u32, u8, u8) = (0x3b00 + 0x19, 0x61, 0x41);

const DATA: u32 = 0x0100_0000;
const DATA_LEN: u32 = 0x1_0000;
const STACK: u32 = 0x0200_0000;
const STACK_LEN: u32 = 0x1_0000;
/// The volume: 16-byte planes, the count at +0x200.
const VOLUME: u32 = DATA;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn set_env() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: every test calls this first, before it reads the environment or makes a machine
    // (see hle_skin.rs).
    ONCE.call_once(|| unsafe {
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
    /// A float in about [-r, r].
    fn float(&mut self, r: f32) -> f32 {
        (self.next() as f32 / u32::MAX as f32 * 2.0 - 1.0) * r
    }
}

struct Rig {
    m: Machine,
    core: u32,
    engine: u32,
}

/// Core and Engine loaded, Engine's Core imports bound; nothing replaced.
fn load(game: &Path) -> Rig {
    let mut mem = GuestMemory::new().unwrap();
    let read = |n: &str| std::fs::read(game.join("system").join(n)).unwrap();
    let core = pe_loader::load_image(&mut mem, "Core.dll", &read("Core.dll")).unwrap();
    let engine = pe_loader::load_image(&mut mem, "Engine.dll", &read("Engine.dll")).unwrap();
    pe_loader::bind_imports(&mut mem, &engine, &mut |i| match (&i.dll[..], &i.symbol) {
        ("core.dll", ImportSymbol::Name(n)) => core.exports.get(n).copied().unwrap_or(0),
        _ => 0,
    })
    .unwrap();
    mem.map(DATA, DATA_LEN, Prot::RW).unwrap();
    mem.map(STACK, STACK_LEN, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    let dir = root().join(".run/tests/hle-planes");
    let _ = std::fs::create_dir_all(&dir);
    win_api::install(&mut m, ProcessConfig::new(game, &dir));
    Rig {
        m,
        core: core.base,
        engine: engine.base,
    }
}

/// Writes `to` over `from` at `rva` in the module at `base`.
fn change(m: &mut Machine, base: u32, (rva, from, to): (u32, u8, u8)) {
    assert_eq!(m.mem().read_u8(base + rva).unwrap(), from, "the byte to change");
    m.mem_mut().write_u8(base + rva, to).unwrap();
}

/// Installs both tests, with a first-use check of `n` calls kept in `store` (None: the
/// default check, this run only).
fn install(r: &mut Rig, verify: Option<(u32, &Path)>) -> (bool, bool) {
    if let Some((n, store)) = verify {
        r.m.set_ext(FirstUse::new(n, Some(store.to_owned())));
    }
    hle::replace_plane_tests(&mut r.m, r.engine).unwrap()
}

fn store(name: &str) -> PathBuf {
    let d = root().join(".run/tests/hle-planes").join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.join("hle-verified.json")
}

/// One call's inputs: the volume's planes and the box (origin, extent) or sphere (centre,
/// radius).
struct Case {
    planes: Vec<f32>,
    args: Vec<f32>,
}

fn case(rng: &mut Rng, sphere: bool) -> Case {
    let n = 1 + rng.next() % 32;
    let mut planes = Vec::new();
    for _ in 0..n {
        planes.extend([rng.float(1.0), rng.float(1.0), rng.float(1.0), rng.float(300.0)]);
    }
    let mut args = vec![rng.float(200.0), rng.float(200.0), rng.float(200.0)];
    if sphere {
        args.push(rng.float(80.0).abs());
    } else {
        args.extend([rng.float(60.0).abs(), rng.float(60.0).abs(), rng.float(60.0).abs()]);
    }
    Case { planes, args }
}

/// What a call leaves that the port keeps: EAX's low half (the result, and the x87 status after
/// an early return), ECX, the x87 condition bits, TOP and tags.
#[derive(PartialEq, Eq, Debug)]
struct Out {
    ax: u32,
    ecx: u32,
    cc: u16,
    top: u8,
    tag: u8,
}

fn call(r: &mut Rig, rva: u32, x: &Case) -> Out {
    let m = &mut r.m;
    let mut v = vec![0u8; 0x204];
    for (k, p) in x.planes.iter().enumerate() {
        v[4 * k..4 * k + 4].copy_from_slice(&p.to_le_bytes());
    }
    v[0x200..].copy_from_slice(&(x.planes.len() as u32 / 4).to_le_bytes());
    m.mem_mut().write_bytes(VOLUME, &v).unwrap();
    let c = m.cpu_mut();
    c.gpr = [0x1111, VOLUME, 0x3333, 0xB0B0, STACK + 0x8000, 0xB5B5, 0x5151, 0xD1D1];
    c.flags = 0x202;
    c.fpu.top = 0;
    // An empty x87 stack, as at any call (bit set: empty).
    c.fpu.tag = 0xFF;
    c.fpu.sw = 0;
    c.fpu.cw = 0x027F;
    let args: Vec<u32> = x.args.iter().map(|a| a.to_bits()).collect();
    m.call(r.engine + rva, &args).unwrap();
    let c = m.cpu();
    Out {
        ax: c.gpr[0] & 0xFFFF,
        ecx: c.gpr[1],
        cc: c.fpu.sw & 0x4500,
        top: c.fpu.top,
        tag: c.fpu.tag,
    }
}

#[test]
fn box_and_sphere_match_the_original() {
    let Some(game) = game() else { return };
    let mut original = load(&game);
    let mut host = load(&game);
    assert_eq!(install(&mut host, None), (true, true), "build 412's tests");
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for round in 0..400 {
        for (rva, sphere) in [(BOX, false), (SPHERE, true)] {
            let x = case(&mut rng, sphere);
            let want = call(&mut original, rva, &x);
            let got = call(&mut host, rva, &x);
            assert_eq!(want, got, "{rva:#x} round {round}");
        }
    }
    let (b, s) = hle::plane_test_stats(&host.m);
    let (b, s) = (b.unwrap(), s.unwrap());
    assert_eq!((b.calls, b.checked, b.mismatches), (400, 400, 0), "{b:?}");
    assert_eq!((s.calls, s.checked, s.mismatches), (400, 400, 0), "{s:?}");
}

/// The host does Core's `PlaneDot`: another Core keeps both originals.
#[test]
fn another_core_keeps_box_and_sphere() {
    let Some(game) = game() else { return };
    let mut r = load(&game);
    let stamp_at = r.core + r.m.mem().read_u32(r.core + 0x3c).unwrap() + 8;
    let stamp = r.m.mem().read_u32(stamp_at).unwrap();
    r.m.mem_mut().write_u32(stamp_at, stamp ^ 1).unwrap();
    assert_eq!(install(&mut r, None), (false, false));
}

/// `PlaneDot`'s code is part of what verification checked: with it changed, tests verified
/// before check again.
#[test]
fn a_changed_plane_dot_is_verified_again() {
    let Some(game) = game() else { return };
    let store = store("plane-dot");
    let n = 8;
    let mut rng = Rng(0x5EED_D07D_0000_0001);
    let mut r = load(&game);
    assert_eq!(install(&mut r, Some((n, &store))), (true, true));
    for _ in 0..n {
        for (rva, sphere) in [(BOX, false), (SPHERE, true)] {
            let x = case(&mut rng, sphere);
            call(&mut r, rva, &x);
        }
    }
    for port in ["box_check", "sphere_check"] {
        assert_eq!(hle::first_use_state(&r.m, port), Some(PortState::On), "{port}");
    }
    let mut r = load(&game);
    assert_eq!(install(&mut r, Some((n, &store))), (true, true));
    assert_eq!(hle::first_use_state(&r.m, "box_check"), Some(PortState::On), "kept");
    let mut r = load(&game);
    let core = r.core;
    change(&mut r.m, core, PLANE_DOT_SUB);
    assert_eq!(install(&mut r, Some((n, &store))), (true, true));
    for port in ["box_check", "sphere_check"] {
        assert_eq!(
            hle::first_use_state(&r.m, port),
            Some(PortState::Verifying),
            "{port}: PlaneDot changed"
        );
    }
}

/// A call that differs while a test verifies returns the original's result (not the host's),
/// turns the port off, and the next launch starts off.
#[test]
fn a_mismatch_returns_the_originals_result() {
    let Some(game) = game() else { return };
    let store = store("mismatch");
    let mut rng = Rng(0x5EED_D07D_0000_0002);
    let mut original = load(&game);
    let core = original.core;
    change(&mut original.m, core, PLANE_DOT_SUB);
    let mut host = load(&game);
    let core = host.core;
    change(&mut host.m, core, PLANE_DOT_SUB);
    assert_eq!(install(&mut host, Some((1000, &store))), (true, true));
    for (rva, sphere, port) in [(BOX, false, "box_check"), (SPHERE, true, "sphere_check")] {
        let mut differed = 0;
        for round in 0..50 {
            let x = case(&mut rng, sphere);
            let want = call(&mut original, rva, &x);
            let got = call(&mut host, rva, &x);
            assert_eq!(want, got, "{port} round {round}");
            if hle::first_use_state(&host.m, port) == Some(PortState::Off) {
                differed += 1;
            }
        }
        assert!(differed > 0, "{port}: a changed PlaneDot turns it off");
    }
    let mut again = load(&game);
    let core = again.core;
    change(&mut again.m, core, PLANE_DOT_SUB);
    install(&mut again, Some((1000, &store)));
    for port in ["box_check", "sphere_check"] {
        assert_eq!(hle::first_use_state(&again.m, port), Some(PortState::Off), "{port}: kept off");
    }
}
