//! The Universal CRT apisets, winmm waveOut and the module/memory calls that the community DLL
//! mods (MinGW-built, `api-ms-win-crt-*` imports) need.

mod common;

use std::collections::HashMap;

use win_api::testing::{cdecl, guest_str, guest_wstr, scratch, stdcall};
use win_api::{last_error, stderr, stdout};
use x86_jit::Machine;

const RT: &str = "api-ms-win-crt-runtime-l1-1-0.dll";
const STDIO: &str = "api-ms-win-crt-stdio-l1-1-0.dll";
const PRIV: &str = "api-ms-win-crt-private-l1-1-0.dll";

fn c(m: &mut Machine, dll: &str, name: &str, args: &[u32]) -> u32 {
    cdecl(m, dll, name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn k32(m: &mut Machine, name: &str, args: &[u32]) -> u32 {
    stdcall(m, "kernel32.dll", name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn winmm(m: &mut Machine, name: &str, args: &[u32]) -> u32 {
    stdcall(m, "winmm.dll", name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// A guest function `inc [counter]; mov eax, ret; ret`.
fn counting_fn(m: &mut Machine, counter: u32, ret: u32) -> u32 {
    let mut code = vec![0xFF, 0x05];
    code.extend(counter.to_le_bytes());
    code.push(0xB8);
    code.extend(ret.to_le_bytes());
    code.push(0xC3);
    scratch(m, &code)
}

fn words(m: &mut Machine, w: &[u32]) -> u32 {
    let b: Vec<u8> = w.iter().flat_map(|x| x.to_le_bytes()).collect();
    scratch(m, &b)
}

#[test]
fn memcpy_copies_and_returns_the_destination() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let src = scratch(&mut m, b"abcdefgh");
    let dst = scratch(&mut m, &[0u8; 8]);
    assert_eq!(c(&mut m, PRIV, "memcpy", &[dst, src, 8]), dst);
    let mut got = [0u8; 8];
    m.mem().read_bytes(dst, &mut got).unwrap();
    assert_eq!(&got, b"abcdefgh");
    // Overlapping ranges copy as if through a temporary.
    c(&mut m, PRIV, "memcpy", &[src + 2, src, 4]);
    m.mem().read_bytes(src, &mut got).unwrap();
    assert_eq!(&got, b"ababcdgh");
}

#[test]
fn initterm_runs_every_entry_and_initterm_e_stops_on_error() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let counter = scratch(&mut m, &[0u8; 4]);
    let ok = counting_fn(&mut m, counter, 0);
    let bad = counting_fn(&mut m, counter, 7);
    // Null entries are skipped.
    let t = words(&mut m, &[ok, 0, ok, ok]);
    c(&mut m, RT, "_initterm", &[t, t + 16]);
    assert_eq!(m.mem().read_u32(counter).unwrap(), 3);

    m.mem_mut().write_u32(counter, 0).unwrap();
    let t = words(&mut m, &[ok, bad, ok]);
    assert_eq!(c(&mut m, RT, "_initterm_e", &[t, t + 12]), 7);
    assert_eq!(
        m.mem().read_u32(counter).unwrap(),
        2,
        "stopped at the failure"
    );
    let t = words(&mut m, &[ok, ok]);
    m.mem_mut().write_u32(counter, 0).unwrap();
    assert_eq!(c(&mut m, RT, "_initterm_e", &[t, t + 8]), 0);
    assert_eq!(m.mem().read_u32(counter).unwrap(), 2);
}

#[test]
fn abort_names_itself() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let e = cdecl(&mut m, RT, "abort", &[]).unwrap_err();
    assert!(e.to_string().contains("abort"), "{e}");
}

#[test]
fn iob_func_gives_one_stable_stream_each() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let f: Vec<u32> = (0..3)
        .map(|i| c(&mut m, STDIO, "__acrt_iob_func", &[i]))
        .collect();
    assert!(f.iter().all(|&p| p != 0));
    assert!(f[0] != f[1] && f[1] != f[2] && f[0] != f[2]);
    assert_eq!(c(&mut m, STDIO, "__acrt_iob_func", &[2]), f[2]);
}

#[test]
fn vfprintf_formats_the_va_list_into_the_stream() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let out = c(&mut m, STDIO, "__acrt_iob_func", &[1]);
    let err = c(&mut m, STDIO, "__acrt_iob_func", &[2]);
    let fmt = guest_str(&mut m, "%s=%d %5.2f|%-4c|%04x %u%% %lld\n");
    let name = guest_str(&mut m, "vol");
    let bits = 3.25f64.to_bits();
    let va = words(
        &mut m,
        &[
            name,
            (-42i32) as u32,
            bits as u32,
            (bits >> 32) as u32,
            u32::from(b'z'),
            0xbe,
            4_000_000_000,
            (-5i64) as u32,
            ((-5i64) >> 32) as u32,
        ],
    );
    // (options lo, options hi, stream, format, locale, va_list)
    let n = c(
        &mut m,
        STDIO,
        "__stdio_common_vfprintf",
        &[0, 0, out, fmt, 0, va],
    );
    let want = "vol=-42  3.25|z   |00be 4000000000% -5\n";
    assert_eq!(n as usize, want.len());
    assert_eq!(String::from_utf8_lossy(stdout(&m)), want);
    assert!(stderr(&m).is_empty());
    let fmt = guest_str(&mut m, "oops %s");
    let va = words(&mut m, &[name]);
    c(
        &mut m,
        STDIO,
        "__stdio_common_vfprintf",
        &[0, 0, err, fmt, 0, va],
    );
    assert_eq!(String::from_utf8_lossy(stderr(&m)), "oops vol");
}

#[test]
fn get_module_handle_ex_by_name_and_by_address() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let out = scratch(&mut m, &[0u8; 4]);
    let k = guest_wstr(&mut m, "kernel32.dll");
    assert_eq!(k32(&mut m, "GetModuleHandleExW", &[0, k, out]), 1);
    let kh = k32(&mut m, "GetModuleHandleW", &[k]);
    assert_eq!(m.mem().read_u32(out).unwrap(), kh);

    let nope = guest_wstr(&mut m, "zzz.dll");
    m.mem_mut().write_u32(out, 0xDEAD).unwrap();
    assert_eq!(k32(&mut m, "GetModuleHandleExW", &[0, nope, out]), 0);
    assert_eq!(last_error(&m), 126);
    assert_eq!(m.mem().read_u32(out).unwrap(), 0);

    // FROM_ADDRESS (4) with PIN (1): an address inside a loaded translated module.
    let mut src: HashMap<String, Vec<u8>> = HashMap::new();
    let p =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../x86-jit/tests/fixtures/link");
    src.insert("a.dll".into(), std::fs::read(p.join("a.dll")).unwrap());
    src.insert("b.dll".into(), std::fs::read(p.join("b.dll")).unwrap());
    m.set_module_source(Box::new(src));
    m.register_host("host.dll", "hostfn", |m| {
        m.set_eax(0);
        Ok(x86_jit::HostRet::Ret)
    });
    let a = m.load_library("a.dll").unwrap();
    let inside = m.get_proc_address(a, "add_mul").unwrap();
    assert_eq!(k32(&mut m, "GetModuleHandleExW", &[5, inside, out]), 1);
    assert_eq!(m.mem().read_u32(out).unwrap(), a);
    assert_eq!(k32(&mut m, "GetModuleHandleExW", &[4, 0x0000_1000, out]), 0);
    assert_eq!(last_error(&m), 126);
}

#[test]
fn waveout_has_no_driver_so_a_mod_can_disable_its_audio() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let h = scratch(&mut m, &[0xEEu8; 4]);
    let fmt = scratch(
        &mut m,
        &[
            1, 0, 1, 0, 0x44, 0xAC, 0, 0, 0x88, 0x58, 1, 0, 2, 0, 16, 0, 0, 0,
        ],
    );
    // WAVE_MAPPER = -1, no callback.
    assert_eq!(
        winmm(&mut m, "waveOutOpen", &[h, u32::MAX, fmt, 0, 0, 0]),
        6
    );
    assert_eq!(m.mem().read_u32(h).unwrap(), 0, "no handle handed out");
    // Everything else sees a handle that was never opened (MMSYSERR_INVALHANDLE).
    let hdr = scratch(&mut m, &[0u8; 32]);
    for (name, args) in [
        ("waveOutPrepareHeader", vec![1, hdr, 32]),
        ("waveOutWrite", vec![1, hdr, 32]),
        ("waveOutUnprepareHeader", vec![1, hdr, 32]),
        ("waveOutReset", vec![1]),
        ("waveOutClose", vec![1]),
        ("waveOutPause", vec![1]),
        ("waveOutRestart", vec![1]),
        ("waveOutSetVolume", vec![1, 0xFFFF_FFFF]),
    ] {
        assert_eq!(winmm(&mut m, name, &args), 5, "{name}");
    }
}

#[test]
fn virtual_protect_to_executable_drops_stale_translations() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    // `mov eax, 1; ret`
    let f = scratch(&mut m, &[0xB8, 1, 0, 0, 0, 0xC3]);
    assert_eq!(m.call(f, &[]).unwrap(), 1);
    // A hook patches the function the way a mod does: unprotect, write, restore.
    let old = scratch(&mut m, &[0u8; 4]);
    assert_eq!(k32(&mut m, "VirtualProtect", &[f, 6, 0x40, old]), 1);
    m.mem_mut()
        .write_bytes(f, &[0xB8, 2, 0, 0, 0, 0xC3])
        .unwrap();
    assert_eq!(k32(&mut m, "VirtualProtect", &[f, 6, 0x20, old]), 1);
    assert_eq!(m.call(f, &[]).unwrap(), 2, "the patched bytes run");
}

const STR: &str = "api-ms-win-crt-string-l1-1-0.dll";
const CONV: &str = "api-ms-win-crt-convert-l1-1-0.dll";

#[test]
fn string_functions_work_on_guest_c_strings() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let a = guest_str(&mut m, "Musicc.Play_rouge");
    let b = guest_str(&mut m, "musicc.play_ROUGE");
    let c1 = guest_str(&mut m, "Musicd");
    assert_eq!(c(&mut m, STR, "strlen", &[a]), 17);
    assert_ne!(c(&mut m, STR, "strcmp", &[a, b]), 0, "strcmp is case-sensitive");
    assert_eq!(c(&mut m, STR, "strcmp", &[a, a]), 0);
    assert_eq!(c(&mut m, STR, "_stricmp", &[a, b]), 0);
    assert!((c(&mut m, STR, "_stricmp", &[a, c1]) as i32) < 0, "'c' < 'd' ignoring case");
    assert!((c(&mut m, STR, "strcmp", &[c1, a]) as i32) > 0);
    let dst = scratch(&mut m, &[0xAAu8; 32]);
    assert_eq!(c(&mut m, STR, "strcpy", &[dst, a]), dst);
    let mut got = [0u8; 18];
    m.mem().read_bytes(dst, &mut got).unwrap();
    assert_eq!(&got, b"Musicc.Play_rouge\0");
    assert_ne!(c(&mut m, STR, "isalnum", &[u32::from(b'q')]), 0);
    assert_ne!(c(&mut m, STR, "isalnum", &[u32::from(b'7')]), 0);
    assert_eq!(c(&mut m, STR, "isalnum", &[u32::from(b'_')]), 0);
    assert_eq!(c(&mut m, STR, "isalnum", &[0xE9]), 0, "bytes above 127 are not alphanumeric in the C locale");
}

#[test]
fn atof_returns_the_value_in_st0() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    for (s, want) in [("0.25", 0.25), ("  -12.5e1xyz", -125.0), ("abc", 0.0), ("3", 3.0)] {
        let p = guest_str(&mut m, s);
        c(&mut m, CONV, "atof", &[p]);
        assert_eq!(m.st0(), want, "{s}");
        m.fpu_pop();
    }
}

#[test]
fn vsprintf_formats_into_the_buffer_and_returns_the_length() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let buf = scratch(&mut m, &[0x55u8; 64]);
    let fmt = guest_str(&mut m, "%s id %d");
    let name = guest_str(&mut m, "bank");
    let va = words(&mut m, &[name, 41877507]);
    // (options lo, options hi, buffer, size, format, locale, va_list)
    let n = c(&mut m, STDIO, "__stdio_common_vsprintf", &[0, 0, buf, 64, fmt, 0, va]);
    let want = "bank id 41877507";
    assert_eq!(n as usize, want.len());
    let mut got = vec![0u8; want.len() + 1];
    m.mem().read_bytes(buf, &mut got).unwrap();
    assert_eq!(&got[..want.len()], want.as_bytes());
    assert_eq!(got[want.len()], 0, "NUL terminated");
    // A buffer that is too small truncates and still terminates; the result is the full length.
    let buf2 = scratch(&mut m, &[0x55u8; 8]);
    let n = c(&mut m, STDIO, "__stdio_common_vsprintf", &[0, 0, buf2, 5, fmt, 0, va]);
    assert_eq!(n as usize, want.len());
    let mut got = [0u8; 6];
    m.mem().read_bytes(buf2, &mut got).unwrap();
    assert_eq!(&got, b"bank\0\x55");
}
