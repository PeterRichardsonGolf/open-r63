//! Mutation fuzzing of the package parsers on synthetic bytes, with no external fuzzer needed.
//!
//! Every input is built here (the test-only `PackageBuilder` plus random payloads) and then
//! mutated by a fixed-seed generator, so a run is the same every time. The parsers must return
//! `Ok` or `Err` for any bytes: no panic, no overflow, no runaway time. Each input is pushed
//! through everything the crate offers (`Package::from_bytes`, the table accessors, every
//! export's data and leading property block). Inputs that once broke a parser live in
//! `tests/fuzz_seeds/*.bin` (synthetic bytes) and are replayed first.

use std::path::PathBuf;
use std::time::Instant;

use ue_package::testing::PackageBuilder;
use ue_package::{ObjRef, Package, PackageSummary, RF_HAS_STACK, Reader, read_leading_block};

/// xorshift64*: a small fixed-seed generator, so runs repeat.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
    /// Up to `max - 1` random bytes.
    fn some(&mut self, max: usize) -> Vec<u8> {
        let n = self.below(max);
        self.bytes(n)
    }
}

/// Touches everything a loaded package offers; must not panic.
fn exercise(data: &[u8]) -> bool {
    let _ = PackageSummary::parse(data);
    let mut r = Reader::new(data);
    let _ = r.index();
    let _ = r.fstring();
    let Ok(pkg) = Package::from_bytes(data.to_vec()) else {
        return false;
    };
    let refs: Vec<ObjRef> =
        (0..pkg.imports.len()).map(ObjRef::Import).chain((0..pkg.exports.len()).map(ObjRef::Export)).collect();
    for r in refs {
        let _ = pkg.object_path(r);
        let _ = pkg.class_name(r);
        let _ = pkg.object_name(r);
    }
    for i in 0..pkg.exports.len() {
        let _ = pkg.export_data(i);
        let _ = read_leading_block(&pkg, i);
    }
    let _ = pkg.find_export("Actor");
    true
}

/// A valid package with a few exports whose payloads are random or tag-list shaped.
fn seed(rng: &mut Rng) -> Vec<u8> {
    let licensee = [4u16, 13, 14][rng.below(3)];
    let mut b = PackageBuilder::new(licensee).name("None", 0);
    b = b.import("Core", "Class", -2, "Actor").import("Core", "Package", 0, "Engine");
    for k in 0..(1 + rng.below(5)) {
        let mut payload = Vec::new();
        if rng.below(3) == 0 {
            // frame: two refs, mask, latent action, offset
            payload.extend(rng.some(20));
        }
        // a tag list shaped start: name index, info byte, then junk
        for _ in 0..rng.below(4) {
            payload.push(rng.below(3) as u8);
            payload.push(rng.next() as u8);
            payload.extend(rng.some(12));
        }
        payload.extend(rng.some(24));
        let flags = if rng.below(2) == 0 { RF_HAS_STACK | 0x0007_0004 } else { 0x0007_0004 };
        let class = [0, -1, 1, -2][rng.below(4)];
        b = b.export(class, 0, [0, 1, 2][rng.below(3)], &format!("E{k}"), flags, &payload);
    }
    b.build()
}

fn mutate(rng: &mut Rng, mut d: Vec<u8>) -> Vec<u8> {
    for _ in 0..(1 + rng.below(6)) {
        match rng.below(6) {
            0 if !d.is_empty() => {
                let i = rng.below(d.len());
                d[i] ^= 1 << rng.below(8);
            }
            1 if !d.is_empty() => {
                let i = rng.below(d.len());
                d[i] = rng.next() as u8;
            }
            2 => {
                // overwrite a header field with an extreme value
                let at = rng.below(80.min(d.len().max(4)) - 3);
                let v = [0u32, 1, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff, 0xffff_fff0][rng.below(6)];
                if at + 4 <= d.len() {
                    d[at..at + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
            3 => d.truncate(rng.below(d.len() + 1)),
            4 if !d.is_empty() => {
                let (a, n) = (rng.below(d.len()), rng.below(32));
                let end = (a + n).min(d.len());
                let chunk = d[a..end].to_vec();
                let at = rng.below(d.len());
                d.splice(at..at, chunk);
            }
            _ => {
                d.extend(rng.some(16));
            }
        }
    }
    d
}

fn seeds_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fuzz_seeds")
}

#[test]
fn regression_inputs_do_not_panic() {
    let mut n = 0;
    if let Ok(dir) = std::fs::read_dir(seeds_dir()) {
        for e in dir.flatten() {
            if e.path().extension().is_some_and(|x| x == "bin") {
                let _ = exercise(&std::fs::read(e.path()).unwrap());
                n += 1;
            }
        }
    }
    eprintln!("replayed {n} regression inputs");
}

#[test]
fn mutated_packages_never_panic_or_hang() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let iterations: usize = std::env::var("RS3_FUZZ_ITERS").ok().and_then(|v| v.parse().ok()).unwrap_or(100_000);
    let started = Instant::now();
    let mut loaded = 0;
    for i in 0..iterations {
        let base = seed(&mut rng);
        let input = if rng.below(8) == 0 { rng.some(200) } else { mutate(&mut rng, base) };
        let t = Instant::now();
        let hit = std::panic::catch_unwind(|| exercise(&input));
        if let Ok(true) = hit {
            loaded += 1;
        }
        if hit.is_err() {
            let dir = std::env::temp_dir().join("ue-package-fuzz-fail");
            let _ = std::fs::create_dir_all(&dir);
            let path = dir.join(format!("crash-{i}.bin"));
            std::fs::write(&path, &input).unwrap();
            panic!("input {i} panicked; saved to {} ({} bytes)", path.display(), input.len());
        }
        assert!(t.elapsed().as_secs() < 2, "input {i} took {:?} ({} bytes)", t.elapsed(), input.len());
    }
    eprintln!("{iterations} inputs ({loaded} still loaded) in {:?}", started.elapsed());
    assert!(loaded > iterations / 50, "the mutations are too destructive to reach the deeper parsers");
}

/// Writes the checked-in seeds (run once with `--ignored` to refresh them): synthetic packages
/// with the shapes that stress the parsers: a cyclic outer chain, a serial range past the end, a
/// frame-flagged export with a short payload, and a tag list whose array count is a lie.
#[test]
#[ignore]
fn write_regression_seeds() {
    let dir = seeds_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let cyclic = PackageBuilder::new(14).name("None", 0).export(0, 0, 2, "A", 0, &[]).export(0, 0, 1, "B", 0, &[]).build();
    let past_end = PackageBuilder::new(14).name("None", 0).export(0, 0, 0, "X", 0, &[1, 2]).serial_override(0, 2, 1_000_000).build();
    let short_frame = PackageBuilder::new(14)
        .name("None", 0)
        .import("Core", "Class", 0, "Actor")
        .export(-1, 0, 0, "F", RF_HAS_STACK | 0x0007_0004, &[1, 2, 3])
        .build();
    let lying_array = PackageBuilder::new(13)
        .name("None", 0)
        .name("Arr", 0)
        .import("Core", "Class", 0, "Actor")
        .export(-1, 0, 0, "T", 0x0007_0004, &[1, 0x72, 0xff, 0xff, 0xff, 0x7f, 0, 0, 0, 0])
        .build();
    for (name, bytes) in [("cyclic", cyclic), ("past_end", past_end), ("short_frame", short_frame), ("lying_array", lying_array)] {
        std::fs::write(dir.join(format!("{name}.bin")), bytes).unwrap();
    }
}
