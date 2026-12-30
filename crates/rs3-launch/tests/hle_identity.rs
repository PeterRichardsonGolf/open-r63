//! The HLE gates without byte hashes: a module is build 412's by its PE header numbers
//! (`data/pe-identity-1.60.csv`), a function by its structural facts, and a port turns on only
//! after its first calls on this machine matched the translated original (the fingerprint of
//! the code it checked is kept in the player's local cache, never in git).
//!
//! Everything here is synthetic: PE headers and guest code are built in the test. The port
//! under test is D3DDrv's array constructor iterator, whose stand-in here is our own loop with
//! the same calling convention and results.

use std::path::{Path, PathBuf};

use rs3_launch::hle::{self, identity};
use rs3_launch::hle::identity::{Facts, FirstUse, State};
use win_api::ProcessConfig;
use x86_jit::Machine;

const DATA: u32 = 0x2000_0000;
const CTOR_RVA: u32 = 0x1240;
const CTOR_LEN: usize = 0x30;
/// A constructor that only returns `this`, at this RVA.
const TRIVIAL_RVA: u32 = 0x1300;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A row of `data/pe-identity-1.60.csv`: TimeDateStamp, SizeOfImage, CheckSum (0 where the
/// table leaves the cell empty, as it is then not compared).
fn identity_row(module: &str) -> (u32, u32, u32) {
    let id = x86_jit::pe_id::build_412(module)
        .unwrap_or_else(|| panic!("{module} is not in the identity table"));
    (id.time_date_stamp, id.size_of_image, id.checksum.unwrap_or(0))
}

/// A minimal PE32 DLL: headers, one `.text` section at RVA 0x1000 holding `code` pieces at
/// their RVAs (int3 elsewhere), no imports, no entry point.
fn pe(stamp: u32, size_of_image: u32, checksum: u32, code: &[(u32, &[u8])]) -> Vec<u8> {
    let end = code.iter().map(|(r, c)| *r as usize + c.len()).max().unwrap_or(0x1000);
    let raw = (end - 0x1000).div_ceil(0x200) * 0x200;
    let mut f = vec![0u8; 0x400 + raw];
    let put16 = |f: &mut Vec<u8>, at: usize, v: u16| f[at..at + 2].copy_from_slice(&v.to_le_bytes());
    let put32 = |f: &mut Vec<u8>, at: usize, v: u32| f[at..at + 4].copy_from_slice(&v.to_le_bytes());
    f[0..2].copy_from_slice(b"MZ");
    put32(&mut f, 0x3c, 0x80);
    f[0x80..0x84].copy_from_slice(b"PE\0\0");
    put16(&mut f, 0x84, 0x14c); // i386
    put16(&mut f, 0x86, 1); // one section
    put32(&mut f, 0x88, stamp);
    put16(&mut f, 0x94, 0xE0); // optional header size
    put16(&mut f, 0x96, 0x2102); // DLL, 32-bit, executable
    let opt = 0x98;
    put16(&mut f, opt, 0x10b);
    put32(&mut f, opt + 28, 0x1000_0000); // ImageBase
    put32(&mut f, opt + 32, 0x1000); // SectionAlignment
    put32(&mut f, opt + 36, 0x200); // FileAlignment
    put16(&mut f, opt + 40, 4); // OS version
    put16(&mut f, opt + 48, 4); // subsystem version
    put32(&mut f, opt + 56, size_of_image);
    put32(&mut f, opt + 60, 0x400); // SizeOfHeaders
    put32(&mut f, opt + 64, checksum);
    put16(&mut f, opt + 68, 2); // GUI
    put32(&mut f, opt + 92, 16); // data directories
    let sec = opt + 0xE0;
    f[sec..sec + 5].copy_from_slice(b".text");
    put32(&mut f, sec + 8, raw as u32);
    put32(&mut f, sec + 12, 0x1000);
    put32(&mut f, sec + 16, raw as u32);
    put32(&mut f, sec + 20, 0x400);
    put32(&mut f, sec + 36, 0x6000_0020);
    f[0x400..].fill(0xCC);
    for (rva, c) in code {
        let at = 0x400 + (*rva as usize - 0x1000);
        f[at..at + c.len()].copy_from_slice(c);
    }
    f
}

fn machine(dir: &Path) -> Machine {
    let mut m = Machine::new(guest_mem::GuestMemory::new().unwrap()).unwrap();
    win_api::install(&mut m, ProcessConfig::new(dir, dir));
    m.mem_mut().map(DATA, 0x1_0000, guest_mem::Prot::RW).unwrap();
    m
}

fn scratch(name: &str) -> PathBuf {
    let d = root().join(".run/tests/hle-identity").join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Our stand-in for the compiler's array constructor iterator, stdcall
/// `(ptr, size, count, ctor)`: `ctor` on each element; it leaves EAX `count - 1` when `count`
/// is 0 or less, else EAX and ECX the last element. 48 bytes, as build 412's. Built with the
/// assembler; the rejection tests change one op: the step's `add` to `sub` (`sub_step`), the
/// count's decrement (`dec`), the loop's `jg` to `jge`.
fn vector_ctor_with(sub_step: bool, dec: i32, jge: bool) -> Vec<u8> {
    use iced_x86::code_asm::*;
    let mut a = CodeAssembler::new(32).unwrap();
    let mut next = a.create_label();
    let mut out = a.create_label();
    a.push(ebx).unwrap();
    a.push(esi).unwrap();
    a.push(edi).unwrap();
    a.mov(esi, dword_ptr(esp + 0x10)).unwrap(); // ptr
    a.mov(edi, dword_ptr(esp + 0x18)).unwrap(); // count
    a.mov(ebx, dword_ptr(esp + 0x1c)).unwrap(); // ctor
    a.mov(eax, edi).unwrap();
    a.dec(eax).unwrap();
    a.js(out).unwrap();
    a.set_label(&mut next).unwrap();
    a.mov(ecx, esi).unwrap();
    a.call(ebx).unwrap();
    if sub_step {
        a.sub(esi, dword_ptr(esp + 0x14)).unwrap();
    } else {
        a.add(esi, dword_ptr(esp + 0x14)).unwrap(); // size
    }
    a.sub(edi, dec).unwrap();
    if jge {
        a.jge(next).unwrap();
    } else {
        a.jg(next).unwrap();
    }
    a.set_label(&mut out).unwrap();
    a.pop(edi).unwrap();
    a.pop(esi).unwrap();
    a.pop(ebx).unwrap();
    a.ret_1(0x10).unwrap();
    let mut c = a.assemble(0x1000_0000 + u64::from(CTOR_RVA)).unwrap();
    c.resize(CTOR_LEN, 0xCC);
    c
}

fn vector_ctor() -> Vec<u8> {
    vector_ctor_with(false, 1, false)
}

/// Loads a synthetic D3DDrv.dll with build 412's header numbers and `code` as its array
/// constructor; returns its base.
fn d3ddrv(m: &mut Machine, code: &[u8]) -> u32 {
    let (stamp, size, sum) = identity_row("D3DDrv.dll");
    let file = pe(stamp, size, sum, &[(CTOR_RVA, code), (TRIVIAL_RVA, &[0x8B, 0xC1, 0xC3])]);
    m.load_module("D3DDrv.dll", &file).unwrap()
}

/// What the stand-in leaves in EAX for these arguments.
fn want_eax(ptr: u32, size: u32, count: i32) -> u32 {
    if count <= 0 {
        (count as u32).wrapping_sub(1)
    } else {
        ptr.wrapping_add(size.wrapping_mul(count as u32 - 1))
    }
}

/// Call `k`'s arguments: varied sizes, counts from 0 to 6 (2 or more from the first call).
fn args(k: u32) -> (u32, u32, i32) {
    let size = [4, 12, 16, 0x30, 1, 0x1C][k as usize % 6];
    let count = [3, 2, 5, 0, 6, 1, 4][k as usize % 7];
    (DATA + 0x10 * (k % 64), size, count)
}

fn call(m: &mut Machine, base: u32, k: u32) -> u32 {
    let (ptr, size, count) = args(k);
    m.call(base + CTOR_RVA, &[ptr, size, count as u32, base + TRIVIAL_RVA]).unwrap()
}

fn store(dir: &Path) -> PathBuf {
    dir.join("cache/hle-verified.json")
}

fn stored(dir: &Path) -> serde_json::Value {
    std::fs::read(store(dir))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(serde_json::Value::Null)
}

#[test]
fn module_identity_matches_412_header() {
    let dir = scratch("match");
    let mut m = machine(&dir);
    let (stamp, size, sum) = identity_row("Engine.dll");
    let base = m.load_module("Engine.dll", &pe(stamp, size, sum, &[(0x1000, &[0xC3])])).unwrap();
    assert!(identity::module_is_412(&m, "Engine.dll"));
    assert!(identity::module_is_412(&m, "engine.dll"), "names compare without case");
    assert!(identity::image_is_412(&m, base, "Engine.dll"));
    assert!(!identity::image_is_412(&m, base, "Core.dll"), "another module's numbers");
    assert!(!identity::module_is_412(&m, "Core.dll"), "not loaded");
}

#[test]
fn module_identity_rejects_changed_timestamp() {
    let dir = scratch("stamp");
    let (stamp, size, sum) = identity_row("Engine.dll");
    for (s, z, c) in [(stamp + 1, size, sum), (stamp, size + 0x1000, sum), (stamp, size, sum ^ 1)] {
        let mut m = machine(&dir);
        let base = m.load_module("Engine.dll", &pe(s, z, c, &[(0x1000, &[0xC3])])).unwrap();
        assert!(!identity::module_is_412(&m, "Engine.dll"), "{s} {z} {c}");
        assert!(!identity::image_is_412(&m, base, "Engine.dll"));
    }
    // A changed header refuses the port before anything is checked.
    let mut m = machine(&dir);
    let (_, size, sum) = identity_row("D3DDrv.dll");
    let base = m
        .load_module("D3DDrv.dll", &pe(1, size, sum, &[(CTOR_RVA, &vector_ctor()), (TRIVIAL_RVA, &[0x8B, 0xC1, 0xC3])]))
        .unwrap();
    assert!(!hle::replace_vector_ctor(&mut m, base).unwrap());
    assert_eq!(identity::first_use_state(&m, "vector_ctor"), None);
}

#[test]
fn facts_reject_a_changed_call_target() {
    let dir = scratch("facts");
    let mut m = machine(&dir);
    // call +0x100 (to RVA 0x1105); ret
    let code = |target: u32| {
        let rel = target.wrapping_sub(0x1005).to_le_bytes();
        vec![0xE8, rel[0], rel[1], rel[2], rel[3], 0xC3]
    };
    let allowed = Facts { calls: &[0x1105], ..Facts::NONE };
    let base = m.load_module("A.dll", &pe(1, 0x3000, 0, &[(0x1000, &code(0x1105))])).unwrap();
    assert!(identity::facts(&m, base, 0x1000, 6, &allowed).unwrap());
    let mut m = machine(&dir);
    let base = m.load_module("A.dll", &pe(1, 0x3000, 0, &[(0x1000, &code(0x1109))])).unwrap();
    assert!(!identity::facts(&m, base, 0x1000, 6, &allowed).unwrap(), "changed call target");
}

#[test]
fn first_use_check_turns_on_after_all_calls_match() {
    let dir = scratch("on");
    let n = 16;
    let mut m = machine(&dir);
    m.set_ext(FirstUse::new(n, Some(store(&dir))));
    let base = d3ddrv(&mut m, &vector_ctor());
    assert!(hle::replace_vector_ctor(&mut m, base).unwrap());
    for k in 0..n {
        assert_eq!(identity::first_use_state(&m, "vector_ctor"), Some(State::Verifying), "call {k}");
        let (ptr, size, count) = args(k);
        assert_eq!(call(&mut m, base, k), want_eax(ptr, size, count), "call {k}");
    }
    assert_eq!(identity::first_use_state(&m, "vector_ctor"), Some(State::On));
    let s = hle::vector_ctor_stats(&m).unwrap();
    assert_eq!((s.checked, s.mismatches), (u64::from(n), 0), "{s:?}");
    let v = &stored(&dir)["vector_ctor"];
    assert_eq!(v["module"], "D3DDrv.dll", "{v}");
    assert_eq!(v["rva"], CTOR_RVA, "{v}");
    assert_eq!(v["len"], CTOR_LEN, "{v}");
    assert!(v["fingerprint"].as_str().is_some_and(|f| !f.is_empty()), "{v}");
    // On: no more comparisons.
    for k in n..n + 8 {
        let (ptr, size, count) = args(k);
        assert_eq!(call(&mut m, base, k), want_eax(ptr, size, count), "call {k}");
    }
    assert_eq!(hle::vector_ctor_stats(&m).unwrap().checked, u64::from(n));
    // The next launch finds it verified: on from the start.
    let mut m = machine(&dir);
    m.set_ext(FirstUse::new(n, Some(store(&dir))));
    let base = d3ddrv(&mut m, &vector_ctor());
    assert!(hle::replace_vector_ctor(&mut m, base).unwrap());
    assert_eq!(identity::first_use_state(&m, "vector_ctor"), Some(State::On));
    let (ptr, size, count) = args(1);
    assert_eq!(call(&mut m, base, 1), want_eax(ptr, size, count));
}

/// The stand-in with one op changed: same length, header and call targets.
fn rejects(name: &str, change: impl Fn(&mut Vec<u8>)) {
    let dir = scratch(name);
    let n = 16;
    let mut m = machine(&dir);
    m.set_ext(FirstUse::new(n, Some(store(&dir))));
    let mut code = vector_ctor();
    change(&mut code);
    assert_eq!(code.len(), CTOR_LEN);
    let base = d3ddrv(&mut m, &code);
    assert!(hle::replace_vector_ctor(&mut m, base).unwrap(), "same header and facts: installed");
    assert_eq!(identity::first_use_state(&m, "vector_ctor"), Some(State::Verifying));
    // What the original (here, the changed code) returns for each call.
    let fresh = {
        let mut o = machine(&dir);
        let b = d3ddrv(&mut o, &code);
        (0..n + 8).map(|k| call(&mut o, b, k)).collect::<Vec<_>>()
    };
    let mut failed = None;
    for k in 0..n {
        let got = call(&mut m, base, k);
        // Every call returns the original's result, the one that differed too.
        assert_eq!(got, fresh[k as usize], "{name}: call {k}");
        if identity::first_use_state(&m, "vector_ctor") == Some(State::Off) {
            failed = Some(k);
            break;
        }
    }
    assert!(failed.is_some(), "{name}: turned off");
    assert_eq!(identity::first_use_state(&m, "vector_ctor"), Some(State::Off), "{name}");
    assert_eq!(hle::vector_ctor_stats(&m).unwrap().mismatches, 1);
    // Off: every later call runs the original.
    let later: Vec<u32> = (n..n + 8).map(|k| call(&mut m, base, k)).collect();
    assert_eq!(later, fresh[n as usize..], "{name}: the original runs once off");
    assert_eq!(hle::vector_ctor_stats(&m).unwrap().mismatches, 1, "no more comparisons");
    // Off is kept under the same key as On: the next launch starts off, without the bad call.
    assert_eq!(stored(&dir)["vector_ctor"]["state"], "off", "{}", stored(&dir));
    let mut m = machine(&dir);
    m.set_ext(FirstUse::new(n, Some(store(&dir))));
    let base = d3ddrv(&mut m, &code);
    assert!(hle::replace_vector_ctor(&mut m, base).unwrap());
    assert_eq!(identity::first_use_state(&m, "vector_ctor"), Some(State::Off), "{name}: kept off");
    assert_eq!(call(&mut m, base, 0), fresh[0]);
    assert_eq!(hle::vector_ctor_stats(&m).unwrap().checked, 0, "{name}: not compared again");
    // Build 412's code under that port verifies afresh.
    let mut m = machine(&dir);
    m.set_ext(FirstUse::new(n, Some(store(&dir))));
    let base = d3ddrv(&mut m, &vector_ctor());
    assert!(hle::replace_vector_ctor(&mut m, base).unwrap());
    assert_eq!(identity::first_use_state(&m, "vector_ctor"), Some(State::Verifying));
}

#[test]
fn first_use_check_rejects_changed_arithmetic() {
    // The pointer steps down by the element size, not up.
    rejects("arith", |c| *c = vector_ctor_with(true, 1, false));
}

#[test]
fn first_use_check_rejects_changed_constant() {
    // The count goes down by 2, not 1.
    rejects("const", |c| *c = vector_ctor_with(false, 2, false));
}

#[test]
fn first_use_check_rejects_changed_branch() {
    // jg next -> jge next
    rejects("branch", |c| *c = vector_ctor_with(false, 1, true));
}

#[test]
fn stored_fingerprint_mismatch_reverifies() {
    let dir = scratch("reverify");
    let n = 8;
    // A verified entry for this port, but of other code.
    std::fs::create_dir_all(store(&dir).parent().unwrap()).unwrap();
    let other = serde_json::json!({
        "vector_ctor": {"module": "D3DDrv.dll", "rva": CTOR_RVA, "len": CTOR_LEN, "host": 1, "fingerprint": "0"}
    });
    std::fs::write(store(&dir), other.to_string()).unwrap();
    let mut m = machine(&dir);
    m.set_ext(FirstUse::new(n, Some(store(&dir))));
    let base = d3ddrv(&mut m, &vector_ctor());
    assert!(hle::replace_vector_ctor(&mut m, base).unwrap());
    assert_eq!(identity::first_use_state(&m, "vector_ctor"), Some(State::Verifying));
    for k in 0..n {
        call(&mut m, base, k);
    }
    assert_eq!(identity::first_use_state(&m, "vector_ctor"), Some(State::On));
    let f = stored(&dir)["vector_ctor"]["fingerprint"].clone();
    assert!(f.as_str().is_some_and(|f| f != "0"), "the new fingerprint replaced the old: {f}");

    // The same at the FirstUse level: other code under a stored port verifies again.
    let mut fu = FirstUse::new(n, Some(store(&dir)));
    assert_eq!(fu.verified("vector_ctor", 1, "D3DDrv.dll", CTOR_RVA, &vector_ctor()), State::On);
    let changed = vector_ctor_with(false, 2, false);
    let mut fu = FirstUse::new(n, Some(store(&dir)));
    assert_eq!(fu.verified("vector_ctor", 1, "D3DDrv.dll", CTOR_RVA, &changed), State::Verifying);
    let mut fu = FirstUse::new(n, Some(store(&dir)));
    assert_eq!(fu.verified("vector_ctor", 1, "D3DDrv.dll", CTOR_RVA + 0x10, &vector_ctor()), State::Verifying, "another RVA");
    let mut fu = FirstUse::new(n, Some(store(&dir)));
    assert_eq!(fu.verified("vector_ctor", 2, "D3DDrv.dll", CTOR_RVA, &vector_ctor()), State::Verifying, "another host version");
}

/// The cache key holds the port's host code version: an entry verified with another version of
/// our host code (or one from before versions were kept) checks again.
#[test]
fn another_host_version_reverifies() {
    let dir = scratch("host-version");
    let n = 8;
    let mut m = machine(&dir);
    m.set_ext(FirstUse::new(n, Some(store(&dir))));
    let base = d3ddrv(&mut m, &vector_ctor());
    assert!(hle::replace_vector_ctor(&mut m, base).unwrap());
    for k in 0..n {
        call(&mut m, base, k);
    }
    assert_eq!(identity::first_use_state(&m, "vector_ctor"), Some(State::On));
    let mut v = stored(&dir);
    let host = v["vector_ctor"]["host"].as_u64().unwrap_or(0);
    v["vector_ctor"]["host"] = (host + 1).into();
    std::fs::write(store(&dir), v.to_string()).unwrap();
    let mut m = machine(&dir);
    m.set_ext(FirstUse::new(n, Some(store(&dir))));
    let base = d3ddrv(&mut m, &vector_ctor());
    assert!(hle::replace_vector_ctor(&mut m, base).unwrap());
    assert_eq!(
        identity::first_use_state(&m, "vector_ctor"),
        Some(State::Verifying),
        "another host version: {v}"
    );
}

/// Runs `vector_ctor` to On with a store in `dir` and returns the store's JSON.
fn verify_to_on(dir: &Path, n: u32) -> serde_json::Value {
    let mut m = machine(dir);
    m.set_ext(FirstUse::new(n, Some(store(dir))));
    let base = d3ddrv(&mut m, &vector_ctor());
    assert!(hle::replace_vector_ctor(&mut m, base).unwrap());
    for k in 0..n {
        call(&mut m, base, k);
    }
    assert_eq!(identity::first_use_state(&m, "vector_ctor"), Some(State::On));
    stored(dir)
}

/// The state `vector_ctor` starts in with the store in `dir`.
fn starts(dir: &Path, n: u32) -> Option<State> {
    let mut m = machine(dir);
    m.set_ext(FirstUse::new(n, Some(store(dir))));
    let base = d3ddrv(&mut m, &vector_ctor());
    assert!(hle::replace_vector_ctor(&mut m, base).unwrap());
    identity::first_use_state(&m, "vector_ctor")
}

/// A store that cannot be read is empty: every port checks again, and the store is written
/// afresh once one verifies.
#[test]
fn a_corrupted_store_reverifies_and_is_rewritten() {
    let dir = scratch("corrupt");
    let n = 8;
    std::fs::create_dir_all(store(&dir).parent().unwrap()).unwrap();
    std::fs::write(store(&dir), b"{\"vector_ctor\": {\"module\": ").unwrap();
    assert_eq!(starts(&dir, n), Some(State::Verifying));
    let v = verify_to_on(&dir, n);
    assert_eq!(v["vector_ctor"]["state"], "on", "{v}");
    assert_eq!(starts(&dir, n), Some(State::On));
    // No temporary files left behind.
    let left: Vec<_> = std::fs::read_dir(store(&dir).parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, ["hle-verified.json"], "{left:?}");
}

/// The key's module matters: the same code at the same RVA stored for another module checks
/// again.
#[test]
fn another_module_in_the_key_reverifies() {
    let dir = scratch("module-key");
    let n = 8;
    let mut v = verify_to_on(&dir, n);
    assert_eq!(starts(&dir, n), Some(State::On));
    v["vector_ctor"]["module"] = "Engine.dll".into();
    std::fs::write(store(&dir), v.to_string()).unwrap();
    assert_eq!(starts(&dir, n), Some(State::Verifying), "{v}");
}

/// Is `s` (underscores taken out) a hex literal of 16 or more digits?
fn long_hex(s: &str) -> bool {
    let t: String = s.chars().filter(|&c| c != '_').collect();
    let Some(d) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) else {
        return false;
    };
    let digits = d.trim_end_matches("u64");
    digits.len() >= 16 && digits.chars().all(|c| c.is_ascii_hexdigit())
}

#[test]
fn no_game_hash_constants_in_source() {
    // Algorithm constants that are not hashes of anything (a multiplicative hasher's golden
    // ratio in `script_calls.rs`).
    const ALLOWED: [&str; 1] = ["0x9E3779B97F4A7C15"];
    let src = root().join("crates/rs3-launch/src");
    let mut files = vec![src.join("hle.rs")];
    for e in std::fs::read_dir(src.join("hle")).unwrap() {
        files.push(e.unwrap().path());
    }
    let mut found = Vec::new();
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        for (i, line) in text.lines().enumerate() {
            // A byte-hash gate: the hash function, or a hash constant.
            let low = line.to_ascii_lowercase();
            if low.contains("fnv1a") || (line.contains("HASH") && line.contains("u64")) {
                found.push(format!("{}:{}: {line}", f.display(), i + 1));
            }
            // Any 64-bit literal, near a hash or not: stricter than "next to HASH or fnv".
            for w in line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
                let allowed = ALLOWED.iter().any(|a| a.eq_ignore_ascii_case(&w.replace('_', "")));
                if long_hex(w) && !allowed {
                    found.push(format!("{}:{}: {line}", f.display(), i + 1));
                }
            }
        }
    }
    assert!(found.is_empty(), "hash-like constants in the HLE sources:\n{}", found.join("\n"));
    // The identity table holds numbers only, and no real checksum (a CheckSum is 0 or empty).
    let csv = std::fs::read_to_string(root().join("data/pe-identity-1.60.csv")).unwrap();
    let mut rows = csv.lines();
    assert_eq!(rows.next(), Some("module,TimeDateStamp,SizeOfImage,CheckSum"));
    for r in rows {
        let f: Vec<&str> = r.split(',').collect();
        assert_eq!(f.len(), 4, "{r}");
        assert!(f[1..3].iter().all(|x| x.parse::<u32>().is_ok()), "{r}");
        assert!(f[3].is_empty() || f[3] == "0", "{r}");
    }
}

/// Byte literals (`0xNN`, `0xNNu8`, `0xNN_u8`) in `text` that come in runs of 8 or more, split
/// only by commas and blanks: (line, run length). Comments are taken out first.
fn byte_runs(text: &str) -> Vec<(usize, usize)> {
    byte_run_values(text).into_iter().map(|(line, run)| (line, run.len())).collect()
}

/// [`byte_runs`] with the bytes: (line, run).
fn byte_run_values(text: &str) -> Vec<(usize, Vec<u8>)> {
    let mut kept = String::new();
    let mut lines = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        for _ in 0..code.len() + 1 {
            lines.push(i + 1);
        }
        kept.push_str(code);
        kept.push('\n');
    }
    let b = kept.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let mut tokens = Vec::new();
    let mut k = 0;
    while k + 4 <= b.len() {
        let starts = (k == 0 || !word(b[k - 1])) && b[k] == b'0' && (b[k + 1] | 0x20) == b'x';
        if starts && b[k + 2].is_ascii_hexdigit() && b[k + 3].is_ascii_hexdigit() {
            let mut end = k + 4;
            if b[end..].starts_with(b"_u8") {
                end += 3;
            } else if b[end..].starts_with(b"u8") {
                end += 2;
            }
            if end == b.len() || !word(b[end]) {
                tokens.push((k, end));
                k = end;
                continue;
            }
        }
        k += 1;
    }
    let values = |run: &[(usize, usize)]| {
        run.iter().map(|&(at, _)| u8::from_str_radix(&kept[at + 2..at + 4], 16).unwrap()).collect()
    };
    let mut runs = Vec::new();
    let mut run: Vec<(usize, usize)> = Vec::new();
    for t in tokens {
        let joined = run.last().is_some_and(|&(_, e)| {
            b[e..t.0].iter().all(|&c| c == b',' || c.is_ascii_whitespace())
        });
        if !joined {
            if run.len() >= 8 {
                runs.push((lines[run[0].0], values(&run)));
            }
            run.clear();
        }
        run.push(t);
    }
    if run.len() >= 8 {
        runs.push((lines[run[0].0], values(&run)));
    }
    runs
}

/// String literals of 16 or more hex digits (8 or more bytes written as hex text): (line,
/// digits).
fn hex_strings(text: &str) -> Vec<(usize, usize)> {
    hex_string_values(text).into_iter().map(|(line, s)| (line, s.len())).collect()
}

/// [`hex_strings`] with the digits: (line, string).
fn hex_string_values(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        for (k, part) in code.split('"').enumerate() {
            // Odd parts are inside quotes.
            if k % 2 == 1 && part.len() >= 16 && part.chars().all(|c| c.is_ascii_hexdigit()) {
                out.push((i + 1, part));
            }
        }
    }
    out
}

/// Byte-array constants split to stay under the run length: the byte literals of every
/// `const`/`static` byte array or slice whose value has fewer than 8 of them, added up
/// over the file. Some((line of the first, total)) when the total is 8 or more.
fn split_consts(text: &str) -> Option<(usize, usize)> {
    let code: String = text.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n");
    let mut total = 0;
    let mut first = None;
    let b = code.as_bytes();
    for k in 0..b.len() {
        let word_start = k == 0 || !(b[k - 1].is_ascii_alphanumeric() || b[k - 1] == b'_');
        let Some(w) = ["const ", "static "].iter().find(|w| word_start && b[k..].starts_with(w.as_bytes())) else {
            continue;
        };
        let item = &code[k + w.len()..];
        if item.starts_with("fn ") {
            continue;
        }
        if let (Some(colon), Some(eq)) = (item.find(':'), item.find('='))
            && let Some(len) = item[eq..].find(';')
            && colon < eq
            && (item[colon..eq].contains("[u8") || item[colon..eq].contains("[Option<u8>"))
        {
            let n = byte_runs_tokens(&item[eq..eq + len]);
            if (1..8).contains(&n) {
                total += n;
                first.get_or_insert(code[..k].matches('\n').count() + 1);
            }
        }
    }
    (total >= 8).then(|| (first.unwrap_or(1), total))
}

/// The number of byte literals (as [`byte_runs`] reads them) in `text`.
fn byte_runs_tokens(text: &str) -> usize {
    // A run of any length: join all tokens by making every separator a comma.
    let b = text.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let mut n = 0;
    let mut k = 0;
    while k + 4 <= b.len() {
        let starts = (k == 0 || !word(b[k - 1])) && b[k] == b'0' && (b[k + 1] | 0x20) == b'x';
        if starts && b[k + 2].is_ascii_hexdigit() && b[k + 3].is_ascii_hexdigit() {
            let mut end = k + 4;
            if b[end..].starts_with(b"_u8") {
                end += 3;
            } else if b[end..].starts_with(b"u8") {
                end += 2;
            }
            if end == b.len() || !word(b[end]) {
                n += 1;
                k = end;
                continue;
            }
        }
        k += 1;
    }
    n
}

/// `n` byte literals in a row, `0x01, 0x02, ...`.
fn literals(n: u8) -> String {
    (1..=n).map(|i| format!("0x{i:02x}")).collect::<Vec<_>>().join(", ")
}

#[test]
fn byte_runs_finds_eight_or_more() {
    assert_eq!(byte_runs(&format!("let a = [{}];", literals(7))), vec![]);
    assert_eq!(byte_runs(&format!("let a = [{}];", literals(8))), vec![(1, 8)]);
    let (four, eight) = (literals(4), literals(8));
    let split = format!("x\nlet a = [{four}, // a comment\n {}u8];", &eight[four.len() + 2..]);
    assert_eq!(byte_runs(&split), vec![(2, 8)]);
    assert_eq!(byte_runs(&format!("f({four}); g({four});")), vec![]);
    assert_eq!(byte_runs("[0x12_3456, 0x01, 0x0102, 0x03]"), vec![]);
    let suffixed = (1..=8).map(|i| format!("0x{i:02x}_u8")).collect::<Vec<_>>().join(", ");
    assert_eq!(byte_runs(&format!("let a = [{suffixed}];")), vec![(1, 8)], "0xNN_u8");
    // Constants split to stay under 8 each, as the old `GetEntry` signature was.
    let (six, two) = (literals(6), literals(2));
    let split = format!("const A: [u8; 6] = [{six}];\nconst B: &[u8] = &[{four}];\n");
    assert_eq!(split_consts(&split), Some((1, 10)));
    assert_eq!(split_consts(&format!("const A: [u8; 6] = [{six}];\nconst B: [u8; 2] = [{two}];")), Some((1, 8)));
    assert_eq!(split_consts(&format!("const A: [u8; 6] = [{six}];\nconst B: u32 = 0x1234;")), None);
    assert_eq!(split_consts(&format!("const A: [u8; 8] = [{eight}];")), None, "a run of 8 is byte_runs'");
    // Test modules count too.
    let test_mod = format!("#[cfg(test)]\nmod t {{\n    const A: [u8; 8] = [{eight}];\n}}\n");
    assert_eq!(byte_runs(&test_mod), vec![(3, 8)]);
    let digits: String = (0..16).map(|i| char::from_digit(i % 16, 16).unwrap()).collect();
    assert_eq!(hex_strings(&format!("let s = \"{digits}\";")), vec![(1, 16)]);
    assert_eq!(hex_strings(&format!("let s = \"{}\";", &digits[..15])), vec![]);
    assert_eq!(hex_strings(&format!("// \"{digits}\"")), vec![]);
}

/// Every Rust source of every crate (`crates/*/{src,tests,examples}` recursively, and
/// `crates/*/build.rs`).
fn sources() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs" || x == "inc") {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    for c in std::fs::read_dir(root().join("crates")).unwrap().flatten() {
        for sub in ["src", "tests", "examples"] {
            walk(&c.path().join(sub), &mut out);
        }
        let build = c.path().join("build.rs");
        if build.is_file() {
            out.push(build);
        }
    }
    out.sort();
    out
}

/// The byte runs and hex strings that are ours or public data, not game code: (file, how many,
/// why). Anything else of 8 bytes or more written out in a source fails the test below.
const ALLOWED_RUNS: [(&str, usize, &str); 18] = [
    ("crates/d3d8/src/drawlog.rs", 1, "the hex digit alphabet, for printing"),
    ("crates/d3d8/src/gpu/texture.rs", 1, "a made-up DXT1 block in a decoder test"),
    ("crates/rs3-launch/src/hle.rs", 2, "our own guest stubs: BLOCK_COPY_STUB and vector_ctor_stub"),
    ("crates/rs3-launch/src/media.rs", 2, "our own sum for the read rate of a video, and the test's frame round it"),
    ("crates/rs3-launch/src/script.rs", 1, "PC/AT set-1 scancodes of the letters"),
    ("crates/win-api/src/dinput8.rs", 1, "the DirectInput system-device GUID tail (public API)"),
    ("crates/win-api/src/kernel32/time.rs", 1, "our own guest stub for GetTickCount"),
    ("crates/win-api/src/lib.rs", 2, "our own guest stubs for SetLastError and TlsGetValue"),
    ("crates/win-api/src/user32/mod.rs", 1, "our own GUID template for made-up device GUIDs"),
    ("crates/win-api/tests/dinput.rs", 1, "the DirectInput system-device GUID tail (public API)"),
    ("crates/win-api/tests/threads.rs", 4, "our own test code, hand-assembled with its mnemonics"),
    ("crates/x86-jit/src/lift.rs", 3, "our own `_ftol` replacement, and two unit tests' own code"),
    ("crates/x86-jit/tests/game_core.rs", 7, "the RFC 1321 MD5 test vectors"),
    ("crates/x86-jit/tests/mmx_lowering.rs", 1, "lane-edge byte values (test inputs)"),
    ("crates/x86-jit/tests/review_fixes.rs", 1, "our own test code, hand-assembled with its mnemonics"),
    ("crates/x86-jit/tests/sse_lowering.rs", 1, "shuffle immediates (test inputs)"),
    ("crates/x86-jit/tests/wrap_fault.rs", 1, "our own test code, hand-assembled with its mnemonics"),
    ("crates/rs3-launch/tests/hle_identity.rs", 0, "only the lists below are written out; this test's other inputs are built"),
];

/// Byte runs that are public wherever they are written, by their exact value: a run that is one
/// byte longer, shorter or different is still found.
const PUBLIC_BYTES: [(&[u8], &str); 3] = [
    // The Windows header `dsound.h` (Wine's and MinGW-w64's too): IID_IDirectSound3DListener
    // {279AFA84-4981-11CE-A521-0020AF0BE560} and IID_IDirectSound3DBuffer {279AFA86-...}.
    (&[0xA5, 0x21, 0x00, 0x20, 0xAF, 0x0B, 0xE5, 0x60], "the last 8 bytes of DirectSound's 3D interface GUIDs"),
    // `dsound.h` again: IID_IKsPropertySet {31EFAC30-515C-11D0-A9AA-00AA0061BE93}.
    (&[0xA9, 0xAA, 0x00, 0xAA, 0x00, 0x61, 0xBE, 0x93], "the last 8 bytes of IKsPropertySet's GUID"),
    // Creative's EAX 3 interface, in the open-source DSOAL's `src/eax.h`:
    // DSPROPSETID_EAX30_ListenerProperties {A8FA6882-B476-11D3-BDB9-00C0F02DDF87} and
    // DSPROPSETID_EAX30_BufferProperties {A8FA6881-...}.
    (&[0xBD, 0xB9, 0x00, 0xC0, 0xF0, 0x2D, 0xDF, 0x87], "the last 8 bytes of the EAX 3 property-set GUIDs"),
];

/// This file, which has the lists.
const THIS_FILE: &str = "crates/rs3-launch/tests/hle_identity.rs";

/// Our own test code, hand-assembled with its mnemonics: (file, exact value, function). It is let
/// through in that file (and in this list) only.
const OWN_CODE: [(&str, &[u8], &str); 4] = [
    // mov eax, [eax+ecx*4]; mov ecx, [eax+4]; inc [eax]; mov eax, [eax]; add eax, ecx; ret (opcode)
    ("crates/win-api/tests/imports.rs", &[0x8B, 0x04, 0x88, 0x8B, 0x48, 0x04, 0xFF, 0x00, 0x8B, 0x00, 0x01, 0xC8, 0xC2], "bump_tls"),
    // call eax; mov eax, [esp+8]; inc [eax]
    ("crates/win-api/tests/srw.rs", &[0xFF, 0xD0, 0x8B, 0x44, 0x24, 0x08, 0xFF, 0x00], "once_routine"),
    // mov eax, [esp+0Ch]; mov [eax], 1230h (its first bytes)
    ("crates/win-api/tests/srw.rs", &[0x8B, 0x44, 0x24, 0x0C, 0xC7, 0x00, 0x30, 0x12], "once_routine"),
    // mov ecx, 20000000; top: dec ecx; jnz top; ret
    (
        "crates/rs3-launch/src/devenv/sampler.rs",
        &[0xB9, 0x00, 0x2D, 0x31, 0x01, 0x49, 0x75, 0xFD, 0xC3],
        "a_native_guest_is_sampled_in_its_own_code",
    ),
];

/// Digit strings that are public wherever they are written, by their exact value.
const PUBLIC_DIGITS: [(&str, &str); 5] = [
    // `limits.h`: LLONG_MAX is 2^63 - 1, so this is the least number `strtoll` cannot return.
    ("9223372036854775808", "2^63 in decimal"),
    // `limits.h`: ULLONG_MAX, the greatest number `strtoull` can return.
    ("18446744073709551615", "2^64 - 1 in decimal"),
    // FIPS 180-2, appendix B.1 and B.2: the SHA-256 example messages of one block ("abc") and of
    // two ("abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"). `sha256sum` agrees.
    ("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", "the FIPS 180-2 digest of `abc`"),
    ("248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1", "the FIPS 180-2 digest of its two-block message"),
    // RFC 4291, section 2.5.3: the loopback address ::1, all 16 bytes of it.
    ("00000000000000000000000000000001", "the IPv6 loopback address"),
];

/// What a source has written out that no exact value above explains, a line of text for each.
fn unexplained(rel: &str, text: &str) -> Vec<String> {
    let own = |run: &Vec<u8>| OWN_CODE.iter().any(|(p, b, _)| b == run && (rel.ends_with(p) || rel.ends_with(THIS_FILE)));
    let known = |run: &Vec<u8>| PUBLIC_BYTES.iter().any(|(b, _)| b == run) || own(run);
    let runs = byte_run_values(text).into_iter().filter(|(_, run)| !known(run));
    let digits = hex_string_values(text).into_iter().filter(|(_, s)| !PUBLIC_DIGITS.iter().any(|(d, _)| d == s));
    runs.map(|(line, run)| format!("{rel}:{line}: {} bytes", run.len()))
        .chain(digits.map(|(line, s)| format!("{rel}:{line}: {} hex digits", s.len())))
        .chain(split_consts(text).map(|(line, n)| format!("{rel}:{line}: {n} bytes in byte constants")))
        .collect()
}

#[test]
fn only_the_exact_listed_values_are_let_through() {
    let list = |run: &[u8]| run.iter().map(|b| format!("0x{b:02X}")).collect::<Vec<_>>().join(", ");
    let public = PUBLIC_BYTES.into_iter().map(|(bytes, why)| ("f", bytes, why));
    for (f, bytes, why) in public.chain(OWN_CODE) {
        let n = bytes.len();
        assert_eq!(unexplained(f, &format!("[{}]", list(bytes))), Vec::<String>::new(), "{why}");
        let mut other = bytes.to_vec();
        other[7] ^= 1;
        assert_eq!(unexplained(f, &format!("[{}]", list(&other))), [format!("{f}:1: {n} bytes")], "{why}");
        let longer = [bytes, &[0x90]].concat();
        assert_eq!(unexplained(f, &format!("[{}]", list(&longer))), [format!("{f}:1: {} bytes", n + 1)], "{why}");
    }
    for (_, bytes, why) in OWN_CODE {
        let elsewhere = "crates/win-api/src/lib.rs";
        assert_eq!(unexplained(elsewhere, &format!("[{}]", list(bytes))), [format!("{elsewhere}:1: {} bytes", bytes.len())], "{why}");
    }
    for (digits, why) in PUBLIC_DIGITS {
        assert_eq!(unexplained("f", &format!("\"{digits}\"")), Vec::<String>::new(), "{why}");
        let n = digits.len() + 1;
        assert_eq!(unexplained("f", &format!("\"{digits}0\"")), [format!("f:1: {n} hex digits")], "{why}");
    }
}

/// No literal game code in any source: a hook's or a port's gate is the module's identity,
/// structural facts and decoded instructions, never a run of the original's bytes; test code is
/// built with the assembler. Only [`ALLOWED_RUNS`] (our own stubs and public data), [`PUBLIC_BYTES`],
/// [`OWN_CODE`] and [`PUBLIC_DIGITS`] are written out.
#[test]
fn no_game_byte_runs_in_any_source() {
    let mut found = Vec::new();
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    for f in sources() {
        let rel = f.strip_prefix(root()).unwrap_or(&f).to_string_lossy().replace('\\', "/");
        let rel = rel.trim_start_matches("./").to_string();
        let text = std::fs::read_to_string(&f).unwrap();
        let hits = unexplained(&rel, &text);
        if hits.is_empty() {
            continue;
        }
        counts.insert(rel.clone(), hits.len());
        if !ALLOWED_RUNS.iter().any(|(p, n, _)| rel.ends_with(p) && *n == hits.len()) {
            found.extend(hits);
        }
    }
    assert!(found.is_empty(), "byte runs of 8+ in sources (allowed: {ALLOWED_RUNS:?}):\n{}", found.join("\n"));
    // No stale entries: each allowed file still has exactly that many.
    for (p, n, why) in ALLOWED_RUNS {
        let have = counts.iter().find(|(k, _)| k.ends_with(p)).map_or(0, |(_, &v)| v);
        assert_eq!(have, n, "{p} ({why})");
    }
    for (p, bytes, why) in OWN_CODE {
        let text = std::fs::read_to_string(root().join(p)).unwrap_or_default();
        assert!(byte_run_values(&text).iter().any(|(_, run)| run == bytes), "{p} ({why}) no longer has {bytes:02x?}");
    }
}
