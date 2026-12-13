//! The host triangle sort (`Engine.dll` build 412, the CRT `qsort` instance behind
//! `FSortedIndexBuffer::GetContents`: 16-byte records ordered by the float at +0, far to near,
//! compared through `_ftol` of the difference) against the translated original, on random and
//! awkward inputs, at three x87 precisions and with directed rounding. Two machines get the
//! same records; the records, ESP, the callee-saved registers and the x87 stack depth must match.
//! Game-gated: the code under test is the player's own `Engine.dll`.

use std::path::{Path, PathBuf};

use guest_mem::{GuestMemory, Prot};
use rs3_launch::hle;
use win_api::ProcessConfig;
use x86_jit::Machine;

/// The sort's RVA in build 412's Engine.dll.
const SORT: u32 = 0x11_1570;
/// `_ftol`'s load of the low word of its integer result, at this RVA: the load's displacement
/// byte, build 412's value, and one that loads the high word instead.
const FTOL_LOW_WORD: (u32, u8, u8) = (0x20_557c + 0x1e, 0x10, 0x14);
const DATA: u32 = 0x0100_0000;
const DATA_LEN: u32 = 0x10_0000;
const STACK: u32 = 0x0200_0000;
const STACK_LEN: u32 = 0x1_0000;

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
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
}

struct Rig {
    m: Machine,
    base: u32,
}

fn rig(game: &std::path::Path, host: Option<bool>) -> Rig {
    let bytes = std::fs::read(game.join("system/Engine.dll")).unwrap();
    let mut mem = GuestMemory::new().unwrap();
    let img = pe_loader::load_image(&mut mem, "Engine.dll", &bytes).unwrap();
    mem.map(DATA, DATA_LEN, Prot::RW).unwrap();
    mem.map(STACK, STACK_LEN, Prot::RW).unwrap();
    let base = img.base;
    let mut m = Machine::new(mem).unwrap();
    let dir = root().join(".run/tests/hle-trisort");
    let _ = std::fs::create_dir_all(&dir);
    win_api::install(&mut m, ProcessConfig::new(game, &dir));
    if let Some(check) = host {
        assert!(hle::replace_tri_sort(&mut m, base, check).unwrap(), "build 412's sort");
    }
    Rig { m, base }
}

#[derive(PartialEq, Eq, Debug)]
struct State {
    records: Vec<u8>,
    esp: u32,
    callee: [u32; 4],
    top: u8,
}

/// A record array of `n` records: key words from `keys`, then three index words each.
fn run(r: &mut Rig, keys: &[f32], cw: u16) -> State {
    let m = &mut r.m;
    let n = keys.len() as u32;
    let mut bytes = Vec::new();
    for (i, k) in keys.iter().enumerate() {
        for w in [k.to_bits(), i as u32 * 3, i as u32 * 3 + 1, i as u32 * 3 + 2] {
            bytes.extend(w.to_le_bytes());
        }
    }
    let mem = m.mem_mut();
    mem.write_bytes(DATA, &vec![0xAA; DATA_LEN as usize]).unwrap();
    mem.write_bytes(DATA + 0x100, &bytes).unwrap();
    let c = m.cpu_mut();
    c.gpr = [0x1111, 0x2222, 0x3333, 0xB0B0, STACK + 0x8000, 0xB5B5, 0x5151, 0xD1D1];
    c.flags = 0x202;
    c.fpu.top = 0;
    c.fpu.tag = 0;
    c.fpu.sw = 0;
    c.fpu.cw = cw;
    m.call(r.base + SORT, &[DATA + 0x100, n]).unwrap();
    let c = m.cpu();
    let mut records = vec![0u8; DATA_LEN as usize - 0x100];
    m.mem().read_bytes(DATA + 0x100, &mut records).unwrap();
    State {
        records,
        esp: c.gpr[4],
        callee: [c.gpr[3], c.gpr[5], c.gpr[6], c.gpr[7]],
        top: c.fpu.top,
    }
}

fn first_difference(a: &State, b: &State) -> String {
    if let Some(k) = a.records.iter().zip(&b.records).position(|(x, y)| x != y) {
        let w = |s: &State| u32::from_le_bytes(s.records[k & !3..(k & !3) + 4].try_into().unwrap());
        return format!("records +{:#x}: original {:#x} host {:#x}", k & !3, w(a), w(b));
    }
    format!("esp {:#x}/{:#x} callee {:x?}/{:x?} top {}/{}", a.esp, b.esp, a.callee, b.callee, a.top, b.top)
}

/// 24-bit precision (as Direct3D 8 sets it), 53-bit (as Embassy runs) and 64-bit.
const PRECISIONS: [u16; 3] = [0x007F, 0x027F, 0x037F];

/// Key sets: distinct, many equal, fractional near-ties, runs, the extremes.
fn keys(rng: &mut Rng, n: usize, kind: u32) -> Vec<f32> {
    (0..n)
        .map(|i| match kind {
            0 => (rng.next() % 4_000_000) as f32 * 0.25,
            1 => (rng.below(6) * 1000) as f32,
            2 => 5000.0 + (rng.below(40) as f32) * 0.3,
            3 => i as f32 * 7.0,
            4 => (n - i) as f32 * 7.0,
            5 => 42.0,
            6 => [0.0, -0.0, 1e10, -1e10, 3e9, 4.4e9, 1e30, -1e30, f32::MAX, f32::INFINITY, 0.4, 1.6][rng.below(12) as usize],
            _ => (rng.next() as f32 / 1e3) * if rng.below(2) == 0 { 1.0 } else { -1.0 },
        })
        .collect()
}

#[test]
fn the_host_sort_matches_the_original() {
    let Some(game) = game() else { return };
    let mut original = rig(&game, None);
    let mut host = rig(&game, Some(false));
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut runs = 0;
    for &cw in &PRECISIONS {
        for kind in 0..8 {
            for n in [0usize, 1, 2, 3, 7, 8, 9, 10, 16, 17, 33, 100, 515, 3000] {
                let k = keys(&mut rng, n, kind);
                let want = run(&mut original, &k, cw);
                let got = run(&mut host, &k, cw);
                assert!(
                    want == got,
                    "cw {cw:#x} kind {kind} n {n} keys {:?}: {}",
                    &k[..n.min(4)],
                    first_difference(&want, &got)
                );
                runs += 1;
            }
        }
    }
    let s = hle::tri_sort_stats(&host.m).expect("installed");
    assert_eq!(s.calls, runs);
    assert_eq!(s.original, 0, "round to nearest runs on the host");
}

#[test]
fn directed_rounding_runs_the_original() {
    let Some(game) = game() else { return };
    let mut original = rig(&game, None);
    let mut host = rig(&game, Some(false));
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    for cw in [0x047F, 0x087F, 0x0C7F, 0x067F] {
        let k = keys(&mut rng, 200, 2);
        let want = run(&mut original, &k, cw);
        let got = run(&mut host, &k, cw);
        assert!(want == got, "cw {cw:#x}");
    }
    let s = hle::tri_sort_stats(&host.m).expect("installed");
    assert_eq!((s.calls, s.original), (4, 4));
}

#[test]
fn check_mode_compares_every_call() {
    let Some(game) = game() else { return };
    let mut original = rig(&game, None);
    let mut checked = rig(&game, Some(true));
    let mut rng = Rng(0x0BAD_CAFE_F00D_1234);
    for &cw in &PRECISIONS {
        for kind in [0, 2, 6] {
            let k = keys(&mut rng, 300, kind);
            let want = run(&mut original, &k, cw);
            let got = run(&mut checked, &k, cw);
            assert!(want == got, "cw {cw:#x} kind {kind}");
        }
    }
    let s = hle::tri_sort_stats(&checked.m).expect("installed");
    assert_eq!((s.checked, s.mismatches), (9, 0), "{s:?}");
}

/// What a sort costs translated and on the host, for the sizes a mesh section has. Run it on
/// purpose (`cargo test --release --test hle_trisort -- --ignored --nocapture`); it prints
/// microseconds per sort (the records are rewritten before each, which costs the same for
/// both) and asserts nothing about them.
#[test]
#[ignore]
fn what_a_sort_costs() {
    let Some(game) = game() else { return };
    let mut original = rig(&game, None);
    let mut host = rig(&game, Some(false));
    let mut rng = Rng(0xC0FF_EE00_1234_5678);
    for n in [20usize, 100, 150, 500, 2000] {
        // Sixteen different arrays in turn, so the branch predictor cannot learn one.
        let sets: Vec<Vec<u8>> = (0..16)
            .map(|_| {
                let k = keys(&mut rng, n, 0);
                let mut bytes = Vec::new();
                for (i, k) in k.iter().enumerate() {
                    for w in [k.to_bits(), i as u32 * 3, i as u32 * 3 + 1, i as u32 * 3 + 2] {
                        bytes.extend(w.to_le_bytes());
                    }
                }
                bytes
            })
            .collect();
        let rounds = (2_000_000 / n).max(64);
        let mut us = [0.0f64; 3];
        for (i, r) in [&mut original, &mut host].into_iter().enumerate() {
            let sort = r.base + SORT;
            r.m.cpu_mut().gpr[4] = STACK + 0x8000;
            r.m.cpu_mut().fpu.cw = 0x027F;
            r.m.mem_mut().write_bytes(DATA + 0x100, &sets[0]).unwrap();
            r.m.call(sort, &[DATA + 0x100, n as u32]).unwrap(); // warm: translation
            let t = std::time::Instant::now();
            for k in 0..rounds {
                r.m.mem_mut().write_bytes(DATA + 0x100, &sets[k % 16]).unwrap();
                r.m.call(sort, &[DATA + 0x100, n as u32]).unwrap();
            }
            us[i] = t.elapsed().as_secs_f64() * 1e6 / rounds as f64;
        }
        let t = std::time::Instant::now();
        for _ in 0..rounds {
            original.m.mem_mut().write_bytes(DATA + 0x100, &sets[0]).unwrap();
        }
        us[2] = t.elapsed().as_secs_f64() * 1e6 / rounds as f64;
        eprintln!(
            "{n:5} records: translated {:8.1} us, host {:8.1} us (the rewrite alone: {:.1} us)",
            us[0], us[1], us[2]
        );
    }
}

#[test]
fn switched_off_it_hands_every_call_to_the_original_and_back() {
    let Some(game) = game() else { return };
    let mut original = rig(&game, None);
    let mut host = rig(&game, Some(false));
    let mut rng = Rng(0x5EED_0FF5_1DE5_0001);
    let k = keys(&mut rng, 300, 0);
    hle::set_tri_sort(&mut host.m, false);
    let want = run(&mut original, &k, 0x027F);
    let got = run(&mut host, &k, 0x027F);
    assert!(want == got, "off: {}", first_difference(&want, &got));
    let s = hle::tri_sort_stats(&host.m).expect("installed");
    assert_eq!((s.calls, s.original, s.records), (1, 1, 0));
    hle::set_tri_sort(&mut host.m, true);
    let got = run(&mut host, &k, 0x027F);
    assert!(want == got, "on again: {}", first_difference(&want, &got));
    let s = hle::tri_sort_stats(&host.m).expect("installed");
    assert_eq!((s.calls, s.original, s.records), (2, 1, 300));
}

/// A machine with the host sort installed under a first-use check of `n` calls kept in `store`,
/// after `change` (RVA, build 412's byte, the byte written) is made to Engine's code.
fn verifying(game: &Path, n: u32, store: &Path, change: Option<(u32, u8, u8)>) -> Rig {
    let mut r = rig(game, None);
    if let Some((rva, from, to)) = change {
        assert_eq!(r.m.mem().read_u8(r.base + rva).unwrap(), from, "the byte to change");
        r.m.mem_mut().write_u8(r.base + rva, to).unwrap();
    }
    r.m.set_ext(hle::FirstUse::new(n, Some(store.to_owned())));
    assert!(hle::replace_tri_sort(&mut r.m, r.base, false).unwrap(), "build 412's sort");
    r
}

fn store(name: &str) -> PathBuf {
    let d = root().join(".run/tests/hle-trisort").join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.join("hle-verified.json")
}

/// The host does `_ftol` itself, so `_ftol`'s code is part of what verification checked: with
/// it changed, a sort verified before checks again.
#[test]
fn a_changed_ftol_is_verified_again() {
    let Some(game) = game() else { return };
    let store = store("ftol");
    let mut rng = Rng(0x0F70_1000_0000_0001);
    let k = keys(&mut rng, 300, 0);
    let mut r = verifying(&game, 4, &store, None);
    for _ in 0..4 {
        run(&mut r, &k, 0x027F);
    }
    assert_eq!(hle::first_use_state(&r.m, "tri_sort"), Some(hle::PortState::On));
    let r = verifying(&game, 4, &store, None);
    assert_eq!(hle::first_use_state(&r.m, "tri_sort"), Some(hle::PortState::On), "kept");
    let r = verifying(&game, 4, &store, Some(FTOL_LOW_WORD));
    assert_eq!(
        hle::first_use_state(&r.m, "tri_sort"),
        Some(hle::PortState::Verifying),
        "_ftol changed"
    );
}

/// A call that differs while the sort verifies returns the original's records (not the
/// host's), turns the port off, and the next launch starts off.
#[test]
fn a_mismatch_returns_the_originals_records() {
    let Some(game) = game() else { return };
    let store = store("mismatch");
    let mut rng = Rng(0x0F70_1000_0000_0002);
    let mut original = rig(&game, None);
    let base = original.base;
    original.m.mem_mut().write_u8(base + FTOL_LOW_WORD.0, FTOL_LOW_WORD.2).unwrap();
    let mut host = verifying(&game, 1000, &store, Some(FTOL_LOW_WORD));
    for round in 0..2 {
        let k = keys(&mut rng, 300, 0);
        let want = run(&mut original, &k, 0x027F);
        let got = run(&mut host, &k, 0x027F);
        assert!(want == got, "round {round}: {}", first_difference(&want, &got));
        assert_eq!(hle::first_use_state(&host.m, "tri_sort"), Some(hle::PortState::Off), "round {round}");
    }
    let s = hle::tri_sort_stats(&host.m).expect("installed");
    assert_eq!((s.checked, s.mismatches), (1, 1), "{s:?}");
    let again = verifying(&game, 1000, &store, Some(FTOL_LOW_WORD));
    assert_eq!(hle::first_use_state(&again.m, "tri_sort"), Some(hle::PortState::Off), "kept off");
}
