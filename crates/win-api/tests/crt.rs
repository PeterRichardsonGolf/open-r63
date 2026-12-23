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

const HEAP: &str = "api-ms-win-crt-heap-l1-1-0.dll";

fn bytes(m: &Machine, at: u32, n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    m.mem().read_bytes(at, &mut b).unwrap();
    b
}

fn errno(m: &mut Machine) -> u32 {
    let p = c(m, RT, "_errno", &[]);
    m.mem().read_u32(p).unwrap()
}

#[test]
fn onexit_table_runs_its_functions_last_first() {
    use common::Op::Digit;
    let d = common::dirs();
    let mut m = common::machine(&d);
    let (table, order) = (words(&mut m, &[7, 7, 7]), words(&mut m, &[0]));
    assert_eq!(c(&mut m, RT, "_initialize_onexit_table", &[table]), 0);
    for digit in 1..=3 {
        let f = common::routine(&mut m, &[Digit(order, digit)], 0, 0);
        assert_eq!(c(&mut m, RT, "_register_onexit_function", &[table, f]), 0);
    }
    assert_eq!(c(&mut m, RT, "_execute_onexit_table", &[table]), 0);
    assert_eq!(m.mem().read_u32(order).unwrap(), 321);
    assert_eq!(c(&mut m, RT, "_execute_onexit_table", &[table]), 0);
    assert_eq!(m.mem().read_u32(order).unwrap(), 321, "each runs once");
    // More than one block's worth.
    let count = words(&mut m, &[0]);
    let f = counting_fn(&mut m, count, 0);
    for _ in 0..100 {
        assert_eq!(c(&mut m, RT, "_register_onexit_function", &[table, f]), 0);
    }
    c(&mut m, RT, "_execute_onexit_table", &[table]);
    assert_eq!(m.mem().read_u32(count).unwrap(), 100);
}

#[test]
fn aligned_malloc_is_aligned_and_freed() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let mut first = 0;
    for round in 0..200 {
        let p = c(&mut m, HEAP, "_aligned_malloc", &[0x10_0000, 64]);
        assert!(p != 0 && p.is_multiple_of(64), "{p:#x}");
        m.mem_mut().write_bytes(p, &[1; 16]).unwrap();
        m.mem_mut().write_u32(p + 0x10_0000 - 4, 1).unwrap();
        if round == 0 {
            first = p;
        }
        // 200 MB in all: it only fits again and again because it is freed.
        assert_eq!(p, first, "the freed block is used again");
        c(&mut m, HEAP, "_aligned_free", &[p]);
    }
    c(&mut m, HEAP, "_aligned_free", &[0]);
    assert_eq!(c(&mut m, HEAP, "_aligned_malloc", &[16, 3]), 0);
    assert_eq!(errno(&mut m), 22, "EINVAL");
}

#[test]
fn malloc_family() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let p = c(&mut m, HEAP, "malloc", &[8]);
    m.mem_mut().write_bytes(p, b"abcdefgh").unwrap();
    let p = c(&mut m, HEAP, "realloc", &[p, 4000]);
    assert_eq!(bytes(&m, p, 8), b"abcdefgh");
    c(&mut m, HEAP, "free", &[p]);
    let z = c(&mut m, HEAP, "calloc", &[10, 100]);
    assert_eq!(bytes(&m, z, 1000), [0; 1000]);
    assert_eq!(c(&mut m, HEAP, "realloc", &[z, 0]), 0);
    assert_eq!(
        c(&mut m, HEAP, "calloc", &[0x1_0000, 0x1_0000]),
        0,
        "overflow"
    );
    assert_eq!(errno(&mut m), 12, "ENOMEM");
}

#[test]
fn string_functions_compare_copy_and_search() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let (abc, up, abd) = (
        guest_wstr(&mut m, "abc"),
        guest_wstr(&mut m, "ABC"),
        guest_wstr(&mut m, "abd"),
    );
    let sign = |v: u32| (v as i32).signum();
    assert_eq!(sign(c(&mut m, STR, "wcscmp", &[abc, abd])), -1);
    assert_eq!(sign(c(&mut m, STR, "wcscmp", &[abc, up])), 1);
    assert_eq!(c(&mut m, STR, "wcsncmp", &[abc, abd, 2]), 0);
    assert_eq!(c(&mut m, STR, "_wcsicmp", &[abc, up]), 0);
    assert_eq!(c(&mut m, STR, "_wcsnicmp", &[up, abd, 2]), 0);
    assert_eq!(c(&mut m, STR, "wcslen", &[abc]), 3);
    assert_eq!(c(&mut m, STR, "wcsnlen", &[abc, 2]), 2);
    let buf = scratch(&mut m, &[0xEE; 32]);
    assert_eq!(c(&mut m, STR, "wcscpy", &[buf, abc]), buf);
    assert_eq!(c(&mut m, STR, "wcscat", &[buf, abd]), buf);
    assert_eq!(win_api::read_wstr(&m, buf).unwrap(), "abcabd");
    assert_eq!(c(&mut m, PRIV, "wcschr", &[buf, u32::from(b'b')]), buf + 2);
    assert_eq!(c(&mut m, PRIV, "wcsrchr", &[buf, u32::from(b'b')]), buf + 8);
    assert_eq!(
        c(&mut m, PRIV, "wcschr", &[buf, 0]),
        buf + 12,
        "the terminator is found too"
    );
    assert_eq!(c(&mut m, PRIV, "wcschr", &[buf, u32::from(b'z')]), 0);
    let (a, b) = (guest_str(&mut m, "same1"), guest_str(&mut m, "same2"));
    assert_eq!(c(&mut m, STR, "strncmp", &[a, b, 4]), 0);
    assert_eq!(sign(c(&mut m, STR, "strncmp", &[a, b, 5])), -1);
    assert_eq!(c(&mut m, STR, "strnlen", &[a, 99]), 5);
    assert_eq!(sign(c(&mut m, PRIV, "memcmp", &[b, a, 5])), 1);
    assert_eq!(c(&mut m, PRIV, "memchr", &[a, u32::from(b'e'), 5]), a + 3);
    assert_eq!(c(&mut m, PRIV, "memchr", &[a, u32::from(b'1'), 4]), 0);
    assert_eq!(c(&mut m, STR, "memset", &[a, 0x141, 3]), a);
    assert_eq!(bytes(&m, a, 5), b"AAAe1");
}

#[test]
fn numbers_parse_with_their_limits_and_end() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let end = words(&mut m, &[0]);
    let mut n = |name: &str, text: &str, base: u32, wide: bool| {
        let s = if wide {
            guest_wstr(&mut m, text)
        } else {
            guest_str(&mut m, text)
        };
        let p = c(&mut m, RT, "_errno", &[]);
        m.mem_mut().write_u32(p, 0).unwrap();
        let v = c(&mut m, CONV, name, &[s, end, base]);
        let v = u64::from(m.cpu().gpr[2]) << 32 | u64::from(v);
        let used = (m.mem().read_u32(end).unwrap() - s) / if wide { 2 } else { 1 };
        (v, used, errno(&mut m))
    };
    let low = |r: (u64, u32, u32)| (r.0 as u32, r.1, r.2);
    assert_eq!(low(n("strtol", "  -42x", 10, false)), (-42i32 as u32, 5, 0));
    assert_eq!(low(n("strtol", "0x1Fg", 0, false)), (0x1F, 4, 0));
    assert_eq!(
        low(n("strtol", "0x", 16, false)),
        (0, 1, 0),
        "only the zero"
    );
    assert_eq!(low(n("strtol", "017", 0, false)), (15, 3, 0));
    assert_eq!(low(n("strtol", "none", 10, false)), (0, 0, 0));
    assert_eq!(
        low(n("strtol", "2147483648", 10, false)),
        (0x7FFF_FFFF, 10, 34),
        "ERANGE"
    );
    assert_eq!(
        low(n("wcstol", "-2147483649", 10, true)),
        (0x8000_0000, 11, 34)
    );
    assert_eq!(
        low(n("strtoul", "-1", 10, false)),
        (0xFFFF_FFFF, 2, 0),
        "it wraps"
    );
    assert_eq!(
        low(n("wcstoul", "4294967296", 10, true)),
        (0xFFFF_FFFF, 10, 34)
    );
    assert_eq!(
        n("strtoll", "-5000000000", 10, false),
        (-5_000_000_000i64 as u64, 11, 0)
    );
    assert_eq!(
        n("wcstoll", "9223372036854775808", 10, true),
        (i64::MAX as u64, 19, 34)
    );
    assert_eq!(
        n("strtoull", "18446744073709551615", 10, false),
        (u64::MAX, 20, 0)
    );
    assert_eq!(n("wcstoull", "ff", 16, true), (255, 2, 0));
}

#[test]
fn floats_come_back_in_st0() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let (end, out) = (words(&mut m, &[0]), words(&mut m, &[0, 0]));
    // `double* f(text, end)`: call the function, fstp qword [out].
    let mut n = |name: &str, text: &str| {
        let s = if name == "wcstod" {
            guest_wstr(&mut m, text)
        } else {
            guest_str(&mut m, text)
        };
        let mut code = vec![0x68];
        code.extend(end.to_le_bytes());
        code.push(0x68);
        code.extend(s.to_le_bytes());
        code.push(0xB8);
        code.extend(m.thunk_for(CONV, name).to_le_bytes());
        code.extend([0xFF, 0xD0, 0x83, 0xC4, 8, 0xDD, 0x1D]);
        code.extend(out.to_le_bytes());
        code.push(0xC3);
        let f = scratch(&mut m, &code);
        m.call(f, &[]).unwrap();
        let used = (m.mem().read_u32(end).unwrap() - s) / if name == "wcstod" { 2 } else { 1 };
        (f64::from_bits(m.mem().read_u64(out).unwrap()), used)
    };
    assert_eq!(n("strtof", " 1.5e2rest"), (150.0, 6));
    assert_eq!(
        n("strtof", "0.1"),
        (f64::from(0.1f32), 3),
        "rounded to a float"
    );
    assert_eq!(n("wcstod", "-.25"), (-0.25, 4));
    assert_eq!(n("wcstod", "3.e"), (3.0, 2));
    assert_eq!(n("wcstod", "."), (0.0, 0));
    assert_eq!(n("wcstod", "-inf"), (f64::NEG_INFINITY, 4));
    assert_eq!(n("wcstod", "1e999"), (f64::INFINITY, 5));
    assert_eq!(errno(&mut m), 34, "ERANGE");
}

#[test]
fn qsort_sorts_with_the_guests_comparison() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    // `int cmp(const int* a, const int* b)`: *a - *b.
    let cmp = scratch(
        &mut m,
        &[
            0x8B, 0x44, 0x24, 4, 0x8B, 0, 0x8B, 0x4C, 0x24, 8, 0x2B, 1, 0xC3,
        ],
    );
    // Pairs of key and original place: equal keys show that nothing got lost.
    let keys = [5u32, 3, 9, 3, 1, 7, 7, 0, 2];
    let items: Vec<u32> = keys
        .iter()
        .enumerate()
        .flat_map(|(i, &k)| [k, i as u32])
        .collect();
    let at = words(&mut m, &items);
    c(
        &mut m,
        "api-ms-win-crt-utility-l1-1-0.dll",
        "qsort",
        &[at, 9, 8, cmp],
    );
    let got: Vec<(u32, u32)> = (0..9)
        .map(|i| {
            (
                m.mem().read_u32(at + 8 * i).unwrap(),
                m.mem().read_u32(at + 8 * i + 4).unwrap(),
            )
        })
        .collect();
    let mut want: Vec<(u32, u32)> = keys.iter().copied().zip(0..).collect();
    want.sort();
    assert_eq!(got, want);
}

#[test]
fn wide_printf_cuts_and_counts() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let fmt = guest_wstr(&mut m, "%ls=%5d|%hs|%s");
    let (w, a) = (guest_wstr(&mut m, "k\u{e9}y"), guest_str(&mut m, "narrow"));
    let va = words(&mut m, &[w, 42, a, w]);
    let buf = scratch(&mut m, &[0xEE; 128]);
    let want = "k\u{e9}y=   42|narrow|k\u{e9}y";
    // Bit 2: `%s` in a wide format is wide.
    let n = want.encode_utf16().count() as u32;
    assert_eq!(
        c(
            &mut m,
            STDIO,
            "__stdio_common_vswprintf",
            &[4, 0, buf, 64, fmt, 0, va]
        ),
        n
    );
    assert_eq!(win_api::read_wstr(&m, buf).unwrap(), want);
    assert_eq!(
        c(
            &mut m,
            STDIO,
            "__stdio_common_vswprintf",
            &[4, 0, buf, 5, fmt, 0, va]
        ),
        u32::MAX
    );
    assert_eq!(win_api::read_wstr(&m, buf).unwrap(), "k\u{e9}y=");
    assert_eq!(
        c(
            &mut m,
            STDIO,
            "__stdio_common_vswprintf",
            &[6, 0, buf, 5, fmt, 0, va]
        ),
        n,
        "the length it needs"
    );
    assert_eq!(
        c(
            &mut m,
            STDIO,
            "__stdio_common_vswprintf",
            &[4, 0, 0, 0, fmt, 0, va]
        ),
        n
    );
}

#[test]
fn streams_read_write_and_seek() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let before = common::snapshot(&d.game);
    let (rb, wb, ab, text) = (
        guest_wstr(&mut m, "rb"),
        guest_wstr(&mut m, "wb"),
        guest_wstr(&mut m, "ab"),
        guest_wstr(&mut m, "w"),
    );
    let path = guest_wstr(&mut m, r"C:\RS3\System\Core.u");
    let buf = scratch(&mut m, &[0u8; 16]);
    let f = c(&mut m, STDIO, "_wfopen", &[path, rb]);
    assert_ne!(f, 0);
    assert_eq!(c(&mut m, STDIO, "fgetc", &[f]), u32::from(b'c'));
    assert_eq!(
        c(&mut m, STDIO, "fread", &[buf, 2, 8, f]),
        1,
        "whole items only"
    );
    assert_eq!(bytes(&m, buf, 3), b"ore");
    assert_eq!(c(&mut m, STDIO, "fgetc", &[f]), u32::MAX, "EOF");
    assert_eq!(
        c(&mut m, STDIO, "_fseeki64", &[f, -3i32 as u32, u32::MAX, 2]),
        0
    );
    assert_eq!(c(&mut m, STDIO, "_ftelli64", &[f]), 1);
    assert_eq!(c(&mut m, STDIO, "fseek", &[f, -9i32 as u32, 0]), u32::MAX);
    assert_eq!(
        c(&mut m, STDIO, "fputc", &[65, f]),
        u32::MAX,
        "opened for reading"
    );
    assert_eq!(c(&mut m, STDIO, "fclose", &[f]), 0);
    assert_eq!(c(&mut m, STDIO, "fclose", &[f]), u32::MAX);

    let new = guest_wstr(&mut m, r"C:\RS3\System\new.bin");
    assert_eq!(c(&mut m, STDIO, "_wfopen", &[new, rb]), 0);
    assert_eq!(errno(&mut m), 2, "ENOENT");
    let f = c(&mut m, STDIO, "_wfopen", &[new, wb]);
    c(&mut m, STDIO, "fputc", &[65, f]);
    c(&mut m, STDIO, "fputwc", &[66, f]);
    assert_eq!(
        c(&mut m, STDIO, "fputwc", &[0x3042, f]),
        0xFFFF,
        "no such character in the C locale"
    );
    c(&mut m, STDIO, "fclose", &[f]);
    let f = c(&mut m, STDIO, "_wfopen", &[new, ab]);
    c(&mut m, STDIO, "fputc", &[67, f]);
    assert_eq!(c(&mut m, STDIO, "fflush", &[f]), 0);
    c(&mut m, STDIO, "fclose", &[f]);
    let f = c(&mut m, STDIO, "_wfopen", &[new, rb]);
    assert_eq!(c(&mut m, STDIO, "fread", &[buf, 1, 16, f]), 3);
    assert_eq!(bytes(&m, buf, 3), b"ABC");
    // A write after a read goes where the guest thinks it is, not after what was read ahead.
    let update = guest_wstr(&mut m, "r+b");
    let f = c(&mut m, STDIO, "_wfopen", &[new, update]);
    assert_eq!(c(&mut m, STDIO, "fgetc", &[f]), u32::from(b'A'));
    c(&mut m, STDIO, "fputc", &[u32::from(b'x'), f]);
    assert_eq!(c(&mut m, STDIO, "fgetc", &[f]), u32::from(b'C'));
    c(&mut m, STDIO, "fseek", &[f, 0, 0]);
    assert_eq!(c(&mut m, STDIO, "fread", &[buf, 1, 16, f]), 3);
    assert_eq!(bytes(&m, buf, 3), b"AxC");
    assert_eq!(
        c(&mut m, STDIO, "_wfopen", &[new, text]),
        0,
        "text modes are refused"
    );
    assert_eq!(errno(&mut m), 22, "EINVAL");
    assert_eq!(
        common::snapshot(&d.game),
        before,
        "the game folder is untouched"
    );
}

/// Append mode writes at the end wherever the stream was moved to, and reads where it was moved to.
#[test]
fn append_mode_writes_at_the_end_after_a_seek() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let new = guest_wstr(&mut m, r"C:\RS3\System\log.bin");
    let buf = scratch(&mut m, &[0u8; 16]);
    for (mode, letters) in [("ab", *b"AB"), ("a+b", *b"CD")] {
        let mode = guest_wstr(&mut m, mode);
        let f = c(&mut m, STDIO, "_wfopen", &[new, mode]);
        assert_ne!(f, 0);
        for letter in letters {
            assert_eq!(c(&mut m, STDIO, "fseek", &[f, 0, 0]), 0);
            let l = u32::from(letter);
            assert_eq!(c(&mut m, STDIO, "fputc", &[l, f]), l);
        }
        c(&mut m, STDIO, "fclose", &[f]);
    }
    let mode = guest_wstr(&mut m, "a+b");
    let f = c(&mut m, STDIO, "_wfopen", &[new, mode]);
    c(&mut m, STDIO, "fseek", &[f, 1, 0]);
    assert_eq!(c(&mut m, STDIO, "fgetc", &[f]), u32::from(b'B'));
    c(&mut m, STDIO, "fputc", &[u32::from(b'E'), f]);
    assert_eq!(c(&mut m, STDIO, "_ftelli64", &[f]), 5, "after the write");
    c(&mut m, STDIO, "fseek", &[f, 0, 0]);
    assert_eq!(c(&mut m, STDIO, "fread", &[buf, 1, 16, f]), 5);
    assert_eq!(bytes(&m, buf, 5), b"ABCDE");
}

#[test]
fn errors_have_texts_and_a_cell_per_thread() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let text = c(&mut m, RT, "strerror", &[2]);
    assert_eq!(
        win_api::read_cstr(&m, text).unwrap(),
        "No such file or directory"
    );
    let buf = scratch(&mut m, &[0xEE; 16]);
    assert_eq!(c(&mut m, RT, "strerror_s", &[buf, 8, 22]), 0);
    assert_eq!(win_api::read_cstr(&m, buf).unwrap(), "Invalid");
    let n = c(&mut m, RT, "__sys_nerr", &[]);
    assert_eq!(m.mem().read_u32(n).unwrap(), 43);
    let mine = c(&mut m, RT, "_errno", &[]);
    let seen = words(&mut m, &[0]);
    let start = common::routine(
        &mut m,
        &[common::Op::Std(RT, "_errno", &[]), common::Op::Save(seen)],
        3,
        4,
    );
    let tid = words(&mut m, &[0]);
    let h = c(&mut m, RT, "_beginthreadex", &[0, 0, start, 0, 0, tid]);
    assert_eq!(
        k32(&mut m, "GetThreadId", &[h]),
        m.mem().read_u32(tid).unwrap()
    );
    assert_eq!(
        k32(&mut m, "WaitForSingleObjectEx", &[h, 0xFFFF_FFFF, 1]),
        0
    );
    let theirs = m.mem().read_u32(seen).unwrap();
    assert!(theirs != 0 && theirs != mine);
}

#[test]
fn the_c_locale_and_the_environment() {
    const LOC: &str = "api-ms-win-crt-locale-l1-1-0.dll";
    const ENV: &str = "api-ms-win-crt-environment-l1-1-0.dll";
    let d = common::dirs();
    let mut m = common::machine(&d);
    let l = c(&mut m, LOC, "localeconv", &[]);
    let point = m.mem().read_u32(l).unwrap();
    let thousands = m.mem().read_u32(l + 4).unwrap();
    assert_eq!(win_api::read_cstr(&m, point).unwrap(), ".");
    assert_eq!(win_api::read_cstr(&m, thousands).unwrap(), "");
    let wide = m.mem().read_u32(l + 48).unwrap();
    assert_eq!(win_api::read_wstr(&m, wide).unwrap(), ".");
    assert_eq!(c(&mut m, LOC, "___mb_cur_max_func", &[]), 1);
    let (out, e9) = (scratch(&mut m, &[0u8; 4]), scratch(&mut m, &[0xE9, 0]));
    assert_eq!(c(&mut m, CONV, "mbrtowc", &[out, e9, 2, 0]), 1);
    assert_eq!(m.mem().read_u32(out).unwrap(), 0xE9);
    assert_eq!(c(&mut m, CONV, "mbrtowc", &[out, e9, 0, 0]), -2i32 as u32);
    assert_eq!(c(&mut m, CONV, "wcrtomb", &[out, 0x3042, 0]), u32::MAX);
    let (name, value) = (guest_str(&mut m, "RS3_T"), guest_str(&mut m, "yes"));
    assert_eq!(c(&mut m, ENV, "getenv", &[name]), 0);
    assert_eq!(k32(&mut m, "SetEnvironmentVariableA", &[name, value]), 1);
    let lower = guest_str(&mut m, "rs3_t");
    let p = c(&mut m, ENV, "getenv", &[lower]);
    assert_eq!(win_api::read_cstr(&m, p).unwrap(), "yes");
}
