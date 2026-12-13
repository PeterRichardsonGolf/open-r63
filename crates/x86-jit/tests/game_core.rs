//! Runs the Steam 1.60 Core.dll translated (see CONTRIBUTING.md for env vars).

use std::path::PathBuf;

use guest_mem::GuestMemory;
use x86_jit::{DirSource, Machine, crt};

const GNATIVES: u32 = 0x101C_AA70;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game_dir() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let dir = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace_root().join("game"));
    assert!(
        dir.is_dir(),
        "game files not found: set RS3_GAME_DIR or RS3_SKIP_GAME_TESTS=1"
    );
    Some(dir)
}

fn boot_core(dir: &std::path::Path) -> (Machine, pe_loader::LoadedImage) {
    let mut m = Machine::new(GuestMemory::new().unwrap()).unwrap();
    crt::install_fallback_shims(&mut m);
    let bytes = std::fs::read(dir.join("system/Core.dll")).unwrap();
    let img = crt::load_and_init(&mut m, "Core.dll", &bytes)
        .unwrap_or_else(|e| panic!("Core.dll init failed: {e}"));
    (m, img)
}

#[test]
fn game_core_dllmain_returns_true() {
    let Some(dir) = game_dir() else { return };
    let (m, img) = boot_core(&dir);
    let exec_abs = img.exports["?execAbs@UObject@@QAEXAAUFFrame@@QAX@Z"];
    assert_eq!(
        m.mem().read_u32(GNATIVES + 4 * 186).unwrap(),
        exec_abs,
        "static initializers registered natives"
    );
    eprintln!("blocks translated: {}", m.blocks_translated());
    for (dll, name, n) in m.import_calls() {
        eprintln!("import {dll}!{name} x{n}");
    }
}

/// R2: Core.dll linked against the real, translated msvcr71.dll (no CRT shims).
/// Core.dll loaded through the linker with the real msvcr71.dll and the hosted OS layer.
/// The fallback CRT heap is mapped only as scratch space for test buffers; its shims are never
/// bound because msvcr71.dll is a loaded module.
fn boot_core_translated(dir: &std::path::Path, name: &str) -> (Machine, u32) {
    let mut m = Machine::new(GuestMemory::new().unwrap()).unwrap();
    let overlay = workspace_root().join(".run/tests").join(name);
    std::fs::create_dir_all(&overlay).unwrap();
    win_api::install(&mut m, win_api::ProcessConfig::new(dir, &overlay));
    crt::install_fallback_shims(&mut m);
    m.set_module_source(Box::new(DirSource::new(dir.join("system"))));
    let core = m
        .load_library("Core.dll")
        .unwrap_or_else(|e| panic!("Core.dll link/init failed: {e}"));
    (m, core)
}

#[test]
fn game_core_links_against_translated_msvcr71() {
    let Some(dir) = game_dir() else { return };
    let (m, core) = boot_core_translated(&dir, "game_core_links");
    assert!(m.module_handle(Some("msvcr71.dll")).is_some());
    let exec_abs = m
        .get_proc_address(core, "?execAbs@UObject@@QAEXAAUFFrame@@QAX@Z")
        .unwrap();
    assert_eq!(m.mem().read_u32(GNATIVES + 4 * 186).unwrap(), exec_abs);
    let hosted_crt: Vec<_> = m
        .import_calls()
        .into_iter()
        .filter(|(dll, _, _)| dll == "msvcr71.dll")
        .collect();
    assert!(
        hosted_crt.is_empty(),
        "CRT calls went to host shims: {hosted_crt:?}"
    );
}

const GOLDEN: &str = include_str!("golden/core_r1.txt");

/// The golden file is Wine's output; check it against independent references first.
#[test]
fn golden_md5_matches_rfc1321() {
    let rfc = [
        ("", "d41d8cd98f00b204e9800998ecf8427e"),
        ("a", "0cc175b9c0f1b6a831c399e269772661"),
        ("abc", "900150983cd24fb0d6963f7d28e17f72"),
        ("message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
        (
            "abcdefghijklmnopqrstuvwxyz",
            "c3fcd3d76192e4007dfb496cca67e13b",
        ),
        (
            "12345678901234567890123456789012345678901234567890123456789012345678901234567890",
            "57edf4a22be3c955ac49da2e2107b67a",
        ),
    ];
    let md5_lines: Vec<&str> = GOLDEN
        .lines()
        .filter(|l| l.starts_with("appMD5 "))
        .collect();
    assert_eq!(md5_lines.len(), rfc.len());
    for (line, (input, digest)) in md5_lines.iter().zip(rfc) {
        let hex: String = input.bytes().map(|b| format!("{b:02x}")).collect();
        assert_eq!(*line, format!("appMD5 bytes:{hex} -> md5:{digest}"));
    }

    // appMemCrc with the standard table: crc = ~crc; crc = (crc << 8) ^ T[(crc >> 24) ^ b]; ~crc.
    let table: Vec<u32> = (0..256u32)
        .map(|i| {
            (0..8).fold(i << 24, |c, _| {
                if c & 0x8000_0000 != 0 {
                    (c << 1) ^ 0x04C1_1DB7
                } else {
                    c << 1
                }
            })
        })
        .collect();
    let crc = |data: &[u8], init: u32| {
        !data.iter().fold(!init, |c, &b| {
            (c << 8) ^ table[((c >> 24) ^ u32::from(b)) as usize]
        })
    };
    assert!(GOLDEN.contains(&format!(
        "?appMemCrc@@YAKPBXHK@Z bytes:616263 u32:0x00000000 -> u32:0x{:08x}",
        crc(b"abc", 0)
    )));
    assert!(GOLDEN.contains(&format!(
        "?appMemCrc@@YAKPBXHK@Z bytes:61 u32:0xffffffff -> u32:0x{:08x}",
        crc(b"a", 0xFFFF_FFFF)
    )));
    assert!(GOLDEN.lines().count() >= 120);
    assert!(!GOLDEN.contains("ERROR"));
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn alloc_bytes(m: &mut Machine, b: &[u8]) -> u32 {
    let p = m.heap_alloc(b.len().max(1) as u32).unwrap();
    m.mem_mut().write_bytes(p, b).unwrap();
    p
}

fn alloc_wide(m: &mut Machine, ascii: &[u8]) -> u32 {
    let mut w: Vec<u8> = ascii.iter().flat_map(|&c| [c, 0]).collect();
    w.extend([0, 0]);
    alloc_bytes(m, &w)
}

/// Replays one golden line on the translated Core.dll; returns the result token it produced.
fn replay(m: &mut Machine, img: &pe_loader::LoadedImage, line: &str) -> Result<String, String> {
    let (lhs, want) = line.split_once(" -> ").ok_or("no ->")?;
    let mut toks = lhs.split(' ');
    let name = toks.next().ok_or("no name")?;
    m.cpu_mut().fpu.cw = 0x027F;
    if name == "appMD5" {
        let data = unhex(
            toks.next()
                .ok_or("md5 arg")?
                .strip_prefix("bytes:")
                .ok_or("md5 bytes")?,
        );
        let ctx = m.heap_alloc(256).unwrap();
        let buf = alloc_bytes(m, &data);
        let digest = m.heap_alloc(16).unwrap();
        let e = |n: &str| img.exports[n];
        m.call(e("?appMD5Init@@YAXPAUFMD5Context@@@Z"), &[ctx])
            .map_err(|e| e.to_string())?;
        m.call(
            e("?appMD5Update@@YAXPAUFMD5Context@@PAEH@Z"),
            &[ctx, buf, data.len() as u32],
        )
        .map_err(|e| e.to_string())?;
        m.call(e("?appMD5Final@@YAXPAEPAUFMD5Context@@@Z"), &[digest, ctx])
            .map_err(|e| e.to_string())?;
        let mut d = [0u8; 16];
        m.mem().read_bytes(digest, &mut d).unwrap();
        return Ok(format!(
            "md5:{}",
            d.iter().map(|b| format!("{b:02x}")).collect::<String>()
        ));
    }
    let mut args = Vec::new();
    for t in toks {
        let (kind, v) = t.split_once(':').ok_or("bad arg")?;
        match kind {
            "u32" | "f32" => args.push(
                u32::from_str_radix(v.trim_start_matches("0x"), 16).map_err(|e| e.to_string())?,
            ),
            "f64" => {
                let bits = u64::from_str_radix(v.trim_start_matches("0x"), 16)
                    .map_err(|e| e.to_string())?;
                args.push(bits as u32);
                args.push((bits >> 32) as u32);
            }
            "wstr" => {
                let p = alloc_wide(m, &unhex(v));
                args.push(p);
            }
            "bytes" => {
                let b = unhex(v);
                let p = alloc_bytes(m, &b);
                args.push(p);
                args.push(b.len() as u32);
            }
            other => return Err(format!("unknown arg kind {other}")),
        }
    }
    let addr = *img
        .exports
        .get(name)
        .ok_or_else(|| format!("no export {name}"))?;
    let eax = m.call(addr, &args).map_err(|e| e.to_string())?;
    let kind = want.split(':').next().unwrap();
    Ok(match kind {
        "u32" => format!("u32:0x{eax:08x}"),
        "i32" => {
            let v = eax as i32;
            // Comparison functions are normalised to -1/0/1, as in the harness.
            let v = if name.contains("cmp") { v.signum() } else { v };
            format!("i32:{v}")
        }
        "f32" => {
            let v = m.st0();
            m.fpu_pop();
            format!("f32:0x{:08x}", (v as f32).to_bits())
        }
        "f64" => {
            let v = m.st0();
            m.fpu_pop();
            format!("f64:0x{:016x}", v.to_bits())
        }
        other => return Err(format!("unknown result kind {other}")),
    })
}

#[test]
fn game_core_r1_matches_wine() {
    let Some(dir) = game_dir() else { return };
    let (mut m, img) = boot_core(&dir);
    check_golden(&mut m, &img);
}

#[test]
fn game_core_r1_matches_wine_with_translated_msvcr71() {
    let Some(dir) = game_dir() else { return };
    let (mut m, core) = boot_core_translated(&dir, "game_core_r1_translated");
    let img = m.module(core).unwrap().clone();
    check_golden(&mut m, &img);
}

fn check_golden(m: &mut Machine, img: &pe_loader::LoadedImage) {
    // What appInit (and the harness) does: fill GCRCTable with the standard table.
    let table = img.exports["?GCRCTable@@3PAKA"];
    for i in 0..256u32 {
        let c = (0..8).fold(i << 24, |c, _| {
            if c & 0x8000_0000 != 0 {
                (c << 1) ^ 0x04C1_1DB7
            } else {
                c << 1
            }
        });
        m.mem_mut().write_u32(table + 4 * i, c).unwrap();
    }
    let mut mismatches = Vec::new();
    let mut n = 0;
    for line in GOLDEN.lines().filter(|l| !l.is_empty()) {
        n += 1;
        let want = line.split_once(" -> ").unwrap().1;
        match replay(m, img, line) {
            Ok(got) if got == want => {}
            Ok(got) => mismatches.push(format!(
                "{}  → expected {want}, got {got}",
                &line[..line.len().min(120)]
            )),
            Err(e) => mismatches.push(format!("{}  → error: {e}", &line[..line.len().min(120)])),
        }
    }
    eprintln!(
        "replayed {n} golden lines; blocks translated: {}",
        m.blocks_translated()
    );
    for (dll, name, calls) in m.import_calls() {
        eprintln!("import {dll}!{name} x{calls}");
    }
    assert!(
        mismatches.is_empty(),
        "{} of {n} mismatched:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

/// A hand-assembled MSVC-style function: `try { throw 42; } catch (int e) { r = e + 1000; }
/// return r;`. Its EH tables are built by hand; throwing and catching go through the real
/// msvcr71 `_CxxThrowException` and `__CxxFrameHandler` (RaiseException, RtlUnwind, the catch
/// funclet, `_JumpToContinuation`).
#[test]
fn cxx_throw_catch_resumes() {
    use iced_x86::BlockEncoderOptions;
    use iced_x86::code_asm::*;

    let Some(dir) = game_dir() else { return };
    let (mut m, _) = boot_core_translated(&dir, "cxx_throw_catch");
    let crt = m.module_handle(Some("msvcr71.dll")).unwrap();
    let export = |m: &Machine, n: &str| m.get_proc_address(crt, n).unwrap();
    let throw = export(&m, "_CxxThrowException");
    let frame_handler = export(&m, "__CxxFrameHandler");
    // msvcr71 7.1 does not export type_info's vftable; type matching uses the descriptor
    // pointer and name only.
    let type_info_vft = 0;

    const R: u32 = 0x0060_0000;
    m.mem_mut().map(R, 0x1_0000, guest_mem::Prot::RWX).unwrap();
    let (td, ct, cta, ti, ht, tbm, um, fi) = (
        R + 0x8000,
        R + 0x8010,
        R + 0x8030,
        R + 0x8040,
        R + 0x8050,
        R + 0x8060,
        R + 0x8080,
        R + 0x8090,
    );

    // Assembled twice: the first pass finds the label addresses that the second embeds as
    // immediates (32-bit `lea [label]` would be RIP-relative in iced). Placeholders are R so
    // both passes encode the same sizes.
    let assemble = |stub_ip: u32, cont_ip: u32| {
        let mut a = CodeAssembler::new(32).unwrap();
        let mut stub = a.create_label();
        let mut cont = a.create_label();
        let mut catch = a.create_label();
        let mut build = |a: &mut CodeAssembler| -> Result<(), IcedError> {
            // The function.
            a.push(ebp)?;
            a.mov(ebp, esp)?;
            a.push(-1)?; // [ebp-4] state
            a.push(stub_ip)?; // [ebp-8] handler
            a.push(dword_ptr(0).fs())?; // [ebp-0xC] next
            a.mov(dword_ptr(0).fs(), esp)?;
            a.sub(esp, 0x10)?; // [ebp-0x10] saved esp, locals down to [ebp-0x20]
            a.push(ebx)?;
            a.push(esi)?;
            a.push(edi)?;
            a.mov(dword_ptr(ebp - 0x10), esp)?;
            a.mov(dword_ptr(ebp - 0x14), 0)?; // r = 0
            a.mov(dword_ptr(ebp - 4), 0)?; // enter try
            a.mov(dword_ptr(ebp - 0x18), 42)?;
            a.lea(eax, dword_ptr(ebp - 0x18))?;
            a.push(ti)?;
            a.push(eax)?;
            a.mov(eax, throw)?;
            a.call(eax)?;
            a.set_label(&mut cont)?;
            a.mov(dword_ptr(ebp - 4), -1)?;
            a.mov(eax, dword_ptr(ebp - 0x14))?;
            a.mov(ecx, dword_ptr(ebp - 0xC))?;
            a.mov(dword_ptr(0).fs(), ecx)?;
            a.pop(edi)?;
            a.pop(esi)?;
            a.pop(ebx)?;
            a.mov(esp, ebp)?;
            a.pop(ebp)?;
            a.ret()?;
            // catch (int e): e was copied to [ebp-0x1C]; returns the continuation.
            a.set_label(&mut catch)?;
            a.mov(eax, dword_ptr(ebp - 0x1C))?;
            a.add(eax, 1000)?;
            a.mov(dword_ptr(ebp - 0x14), eax)?;
            a.mov(eax, cont_ip)?;
            a.ret()?;
            // The frame's SEH handler: EAX = FuncInfo, then __CxxFrameHandler.
            a.set_label(&mut stub)?;
            a.mov(eax, fi)?;
            a.mov(ecx, frame_handler)?;
            a.jmp(ecx)
        };
        build(&mut a).unwrap();
        let r = a
            .assemble_options(
                u64::from(R),
                BlockEncoderOptions::RETURN_NEW_INSTRUCTION_OFFSETS,
            )
            .unwrap();
        let ip = |l: &CodeLabel| r.label_ip(l).unwrap() as u32;
        (
            r.inner.code_buffer.clone(),
            ip(&stub),
            ip(&cont),
            ip(&catch),
        )
    };
    let (_, stub_ip, cont_ip, _) = assemble(R, R);
    let (code, s2, c2, catch_ip) = assemble(stub_ip, cont_ip);
    assert_eq!((s2, c2), (stub_ip, cont_ip), "stable layout");
    m.mem_mut().write_bytes(R, &code).unwrap();

    let words = |m: &mut Machine, at: u32, v: &[u32]| {
        for (i, &x) in v.iter().enumerate() {
            m.mem_mut().write_u32(at + 4 * i as u32, x).unwrap();
        }
    };
    words(&mut m, td, &[type_info_vft, 0]);
    m.mem_mut().write_bytes(td + 8, b".H\0\0").unwrap();
    // CatchableType: simple type, int, PMD {0, -1, 0}, size 4, no copy ctor.
    words(&mut m, ct, &[1, td, 0, u32::MAX, 0, 4, 0]);
    words(&mut m, cta, &[1, ct]);
    words(&mut m, ti, &[0, 0, 0, cta]);
    // HandlerType: catch (int) into [ebp-0x1C].
    words(&mut m, ht, &[0, td, (-0x1Ci32) as u32, catch_ip]);
    // TryBlockMapEntry: try state 0..0, catch state 1, one handler.
    words(&mut m, tbm, &[0, 0, 1, 1, ht]);
    words(&mut m, um, &[u32::MAX, 0, u32::MAX, 0]);
    words(&mut m, fi, &[0x1993_0520, 2, um, 1, tbm, 0, 0]);

    let head = m.mem().read_u32(m.cpu().fs_base).unwrap();
    for round in 1..=3 {
        assert_eq!(m.call(R, &[]), Ok(1042), "round {round}");
        assert_eq!(
            m.mem().read_u32(m.cpu().fs_base).unwrap(),
            head,
            "chain restored"
        );
        assert_eq!(m.seh_pending(), 0);
    }
    let calls = m.import_calls();
    let called = |n: &str| calls.iter().any(|(_, name, k)| name == n && *k > 0);
    assert!(called("RaiseException") && called("RtlUnwind"), "{calls:?}");
}
