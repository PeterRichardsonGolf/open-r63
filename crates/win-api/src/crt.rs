//! The Universal CRT apisets (`api-ms-win-crt-*`) that MinGW-built community DLL mods import:
//! the few functions they actually call, hosted. The game's own msvcrt/msvcr71 stay translated.

use x86_jit::{ExecError, HostRet, Machine};

use crate::{Win32Error, alloc_guest, cp1252_char, heap, read_cstr, read_wstr, state, state_mut};

pub(crate) const RUNTIME: &str = "api-ms-win-crt-runtime-l1-1-0.dll";
pub(crate) const STDIO: &str = "api-ms-win-crt-stdio-l1-1-0.dll";
pub(crate) const PRIVATE: &str = "api-ms-win-crt-private-l1-1-0.dll";
pub(crate) const STRING: &str = "api-ms-win-crt-string-l1-1-0.dll";
pub(crate) const CONVERT: &str = "api-ms-win-crt-convert-l1-1-0.dll";
pub(crate) const HEAP: &str = "api-ms-win-crt-heap-l1-1-0.dll";
pub(crate) const UTILITY: &str = "api-ms-win-crt-utility-l1-1-0.dll";
pub(crate) const LOCALE: &str = "api-ms-win-crt-locale-l1-1-0.dll";
pub(crate) const MATH: &str = "api-ms-win-crt-math-l1-1-0.dll";
pub(crate) const ENVIRONMENT: &str = "api-ms-win-crt-environment-l1-1-0.dll";
pub(crate) const FILESYSTEM: &str = "api-ms-win-crt-filesystem-l1-1-0.dll";

pub(crate) const FUNCTIONS: &[(&str, &str, x86_jit::HostFn)] = &[
    (RUNTIME, "_initterm", initterm),
    (RUNTIME, "_initterm_e", initterm_e),
    (RUNTIME, "abort", abort),
    (STDIO, "__acrt_iob_func", acrt_iob_func),
    (STDIO, "__stdio_common_vfprintf", stdio_common_vfprintf),
    (PRIVATE, "memcpy", memcpy),
    (STRING, "strlen", strlen),
    (STRING, "strcpy", strcpy),
    (STRING, "strcmp", strcmp),
    (STRING, "_stricmp", stricmp),
    (STRING, "isalnum", isalnum),
    (CONVERT, "atof", atof),
    (STDIO, "__stdio_common_vsprintf", stdio_common_vsprintf),
    (STDIO, "__stdio_common_vfwprintf", stdio_common_vfwprintf),
    (STDIO, "__stdio_common_vswprintf", stdio_common_vswprintf),
    (STDIO, "_wfopen", wfopen),
    (STDIO, "fclose", fclose),
    (STDIO, "fflush", fflush),
    (STDIO, "fread", fread),
    (STDIO, "fgetc", fgetc),
    (STDIO, "fputc", fputc),
    (STDIO, "fputwc", fputwc),
    (STDIO, "fseek", fseek),
    (STDIO, "_fseeki64", fseeki64),
    (STDIO, "_ftelli64", ftelli64),
    (RUNTIME, "_errno", errno),
    (RUNTIME, "__sys_nerr", sys_nerr),
    (RUNTIME, "strerror", strerror),
    (RUNTIME, "strerror_s", strerror_s),
    (RUNTIME, "_assert", assert_failed),
    (RUNTIME, "_beginthreadex", beginthreadex),
    (RUNTIME, "_initialize_onexit_table", initialize_onexit_table),
    (
        RUNTIME,
        "_register_onexit_function",
        register_onexit_function,
    ),
    (RUNTIME, "_execute_onexit_table", execute_onexit_table),
    (HEAP, "malloc", malloc),
    (HEAP, "calloc", calloc),
    (HEAP, "realloc", realloc),
    (HEAP, "free", free),
    (HEAP, "_aligned_malloc", aligned_malloc),
    (HEAP, "_aligned_free", aligned_free),
    (PRIVATE, "memmove", memcpy),
    (PRIVATE, "memcmp", memcmp),
    (PRIVATE, "memchr", memchr),
    (PRIVATE, "wcschr", wcschr),
    (PRIVATE, "wcsrchr", wcsrchr),
    (STRING, "memset", memset),
    (STRING, "strncmp", strncmp),
    (STRING, "strnlen", strnlen),
    (STRING, "wcslen", wcslen),
    (STRING, "wcsnlen", wcsnlen),
    (STRING, "wcscpy", wcscpy),
    (STRING, "wcscat", wcscat),
    (STRING, "wcscmp", wcscmp),
    (STRING, "wcsncmp", wcsncmp),
    (STRING, "_wcsicmp", wcsicmp),
    (STRING, "_wcsnicmp", wcsnicmp),
    (CONVERT, "strtol", strtol),
    (CONVERT, "strtoul", strtoul),
    (CONVERT, "strtoll", strtoll),
    (CONVERT, "strtoull", strtoull),
    (CONVERT, "wcstol", wcstol),
    (CONVERT, "wcstoul", wcstoul),
    (CONVERT, "wcstoll", wcstoll),
    (CONVERT, "wcstoull", wcstoull),
    (CONVERT, "strtof", strtof),
    (CONVERT, "wcstod", wcstod),
    (CONVERT, "mbrtowc", mbrtowc),
    (CONVERT, "wcrtomb", wcrtomb),
    (UTILITY, "qsort", qsort),
    (LOCALE, "___lc_codepage_func", lc_codepage),
    (LOCALE, "___mb_cur_max_func", mb_cur_max),
    (LOCALE, "localeconv", localeconv),
    (MATH, "__setusermatherr", setusermatherr),
    (ENVIRONMENT, "getenv", getenv),
    (FILESYSTEM, "_lock_file", lock_file),
    (FILESYSTEM, "_unlock_file", lock_file),
];

/// Guest addresses of the fake `FILE` structures for stdin, stdout and stderr.
struct Files([u32; 3]);

/// What the runtime keeps in guest memory, made when first asked for, and the open streams.
#[derive(Default)]
struct Crt {
    /// `errno` by thread id.
    errno: std::collections::HashMap<u32, u32>,
    sys_nerr: u32,
    strerror: u32,
    lconv: u32,
    /// `getenv` results by variable (upper case): the text and where it is.
    env: std::collections::HashMap<String, (String, u32)>,
    /// Streams from [`wfopen`] by their guest `FILE*`.
    streams: std::collections::HashMap<u32, Stream>,
}

struct Stream {
    /// Buffered for reading.
    file: std::io::BufReader<std::fs::File>,
    /// Opened with `a`: every write goes to the end.
    append: bool,
}

fn crt(m: &mut Machine) -> &mut Crt {
    if m.ext::<Crt>().is_none() {
        m.set_ext(Crt::default());
    }
    m.ext_mut::<Crt>().expect("just installed")
}

fn ret(m: &mut Machine, v: u32) -> Result<HostRet, ExecError> {
    m.set_eax(v);
    Ok(HostRet::Ret)
}

/// A 64-bit result, in EDX:EAX.
fn ret64(m: &mut Machine, v: u64) -> Result<HostRet, ExecError> {
    m.cpu_mut().gpr[2] = (v >> 32) as u32;
    ret(m, v as u32)
}

/// `void _initterm(PVFV* first, PVFV* last)`: calls each non-null entry in order.
fn initterm(m: &mut Machine) -> Result<HostRet, ExecError> {
    run_table(m)?;
    Ok(HostRet::Ret)
}

/// `int _initterm_e(PIFV* first, PIFV* last)`: stops at the first non-zero result and returns it.
fn initterm_e(m: &mut Machine) -> Result<HostRet, ExecError> {
    let r = run_table(m)?;
    m.set_eax(r);
    Ok(HostRet::Ret)
}

fn run_table(m: &mut Machine) -> Result<u32, ExecError> {
    let (first, last) = (m.arg(0)?, m.arg(1)?);
    let mut p = first;
    while p < last {
        let f = m.mem().read_u32(p)?;
        if f != 0 {
            let r = m.call(f, &[])?;
            if r != 0 {
                return Ok(r);
            }
        }
        p += 4;
    }
    Ok(0)
}

/// `void abort(void)`: the guest gave up. Stops with a named error (the crash bundle shows it).
fn abort(_m: &mut Machine) -> Result<HostRet, ExecError> {
    Err(ExecError::Host("guest called abort()".into()))
}

/// `void* memcpy(void* dst, const void* src, size_t n)`; overlap-safe.
fn memcpy(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (dst, src, n) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let mut buf = vec![0u8; n as usize];
    m.mem().read_bytes(src, &mut buf)?;
    m.mem_mut().write_bytes(dst, &buf)?;
    m.set_eax(dst);
    Ok(HostRet::Ret)
}

/// `FILE* __acrt_iob_func(unsigned index)`: 0 = stdin, 1 = stdout, 2 = stderr.
fn acrt_iob_func(m: &mut Machine) -> Result<HostRet, ExecError> {
    let i = m.arg(0)? as usize;
    if m.ext::<Files>().is_none() {
        let mut a = [0u32; 3];
        for slot in &mut a {
            *slot = alloc_guest(m, &[0u8; 64])?;
        }
        m.set_ext(Files(a));
    }
    let p = m.ext::<Files>().and_then(|f| f.0.get(i).copied());
    m.set_eax(p.unwrap_or(0));
    Ok(HostRet::Ret)
}

/// `int __stdio_common_vfprintf(uint64 options, FILE*, const char* fmt, _locale_t, va_list)`:
/// formats into the process's stdout or stderr buffer (what the telemetry shows) and returns the
/// length. Other streams are formatted and discarded.
fn stdio_common_vfprintf(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (stream, fmt, va) = (m.arg(2)?, m.arg(3)?, m.arg(5)?);
    let fmt = read_cstr_bytes(m, fmt)?;
    let out = format_printf(m, &fmt, va)?;
    if console_write(m, stream, &out) {
        eprint!("[guest stdio] {}", String::from_utf8_lossy(&out));
    }
    m.set_eax(out.len() as u32);
    Ok(HostRet::Ret)
}

/// Adds to the process's captured stdout or stderr; false when `stream` is no console stream.
fn console_write(m: &mut Machine, stream: u32, out: &[u8]) -> bool {
    let which = m
        .ext::<Files>()
        .and_then(|f| f.0.iter().position(|&p| p == stream));
    match which {
        Some(1) => state_mut(m).stdout.extend_from_slice(out),
        Some(2) => state_mut(m).stderr.extend_from_slice(out),
        _ => {}
    }
    which.is_some()
}

/// `_CRT_INTERNAL_PRINTF_LEGACY_WIDE_SPECIFIERS`: in a wide format, `%s` is a wide string.
const LEGACY_WIDE_SPECIFIERS: u32 = 4;
/// `_CRT_INTERNAL_PRINTF_STANDARD_SNPRINTF_BEHAVIOR`: too long a result returns its full length.
const STANDARD_SNPRINTF: u32 = 2;

/// The text of a wide `printf` call.
fn format_wide(m: &Machine, options: u32, fmt: u32, va: u32) -> Result<String, ExecError> {
    let fmt = read_wstr(m, fmt)?;
    let out = format_printf_as(m, fmt.as_bytes(), va, options & LEGACY_WIDE_SPECIFIERS != 0)?;
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// `int __stdio_common_vfwprintf(uint64 options, FILE*, const wchar_t* fmt, _locale_t, va_list)`:
/// as [`stdio_common_vfprintf`]; returns the length in wide characters.
fn stdio_common_vfwprintf(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (options, stream, fmt, va) = (m.arg(0)?, m.arg(2)?, m.arg(3)?, m.arg(5)?);
    let out = format_wide(m, options, fmt, va)?;
    if console_write(m, stream, out.as_bytes()) {
        eprint!("[guest stdio] {out}");
    }
    ret(m, out.encode_utf16().count() as u32)
}

/// `int __stdio_common_vswprintf(uint64 options, wchar_t* buf, size_t count, const wchar_t* fmt,
/// _locale_t, va_list)`: a result that does not fit is cut and still ends in NUL, and the call
/// returns -1 unless the options ask for the full length. No buffer: only the length.
fn stdio_common_vswprintf(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (options, buf, count, fmt, va) = (m.arg(0)?, m.arg(2)?, m.arg(3)?, m.arg(4)?, m.arg(6)?);
    let mut units: Vec<u16> = format_wide(m, options, fmt, va)?.encode_utf16().collect();
    let full = units.len() as u32;
    if buf == 0 && count == 0 {
        return ret(m, full);
    }
    if count > 0 {
        units.truncate(count as usize - 1);
        write_wstr(m, buf, &units)?;
    }
    let fits = full < count;
    ret(
        m,
        if fits || options & STANDARD_SNPRINTF != 0 {
            full
        } else {
            u32::MAX
        },
    )
}

/// `size_t strlen(const char*)`.
fn strlen(m: &mut Machine) -> Result<HostRet, ExecError> {
    let s = read_cstr_bytes(m, m.arg(0)?)?;
    m.set_eax(s.len() as u32);
    Ok(HostRet::Ret)
}

/// `char* strcpy(char* dst, const char* src)`: copies the NUL too; returns `dst`.
fn strcpy(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (dst, src) = (m.arg(0)?, m.arg(1)?);
    let mut s = read_cstr_bytes(m, src)?;
    s.push(0);
    m.mem_mut().write_bytes(dst, &s)?;
    m.set_eax(dst);
    Ok(HostRet::Ret)
}

fn compare(a: &[u8], b: &[u8], fold: bool) -> u32 {
    let f = |c: u8| if fold { c.to_ascii_lowercase() } else { c };
    let ord = a.iter().map(|&c| f(c)).cmp(b.iter().map(|&c| f(c)));
    ord as i32 as u32
}

/// `int strcmp(const char*, const char*)`: byte order, sign only.
fn strcmp(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (a, b) = (read_cstr_bytes(m, m.arg(0)?)?, read_cstr_bytes(m, m.arg(1)?)?);
    m.set_eax(compare(&a, &b, false));
    Ok(HostRet::Ret)
}

/// `int _stricmp(const char*, const char*)`: ASCII case folded (the C locale).
fn stricmp(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (a, b) = (read_cstr_bytes(m, m.arg(0)?)?, read_cstr_bytes(m, m.arg(1)?)?);
    m.set_eax(compare(&a, &b, true));
    Ok(HostRet::Ret)
}

/// `int isalnum(int)`: the C locale (ASCII letters and digits only).
fn isalnum(m: &mut Machine) -> Result<HostRet, ExecError> {
    let c = m.arg(0)?;
    m.set_eax(u32::from(u8::try_from(c).is_ok_and(|b| b.is_ascii_alphanumeric())));
    Ok(HostRet::Ret)
}

/// `double atof(const char*)`: the longest numeric prefix after leading white space (0 if
/// none); the result goes back in ST(0).
fn atof(m: &mut Machine) -> Result<HostRet, ExecError> {
    let s = read_cstr_bytes(m, m.arg(0)?)?;
    let s = String::from_utf8_lossy(&s);
    let t = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let ok = |n: usize| t[..n].parse::<f64>().ok();
    let v = (1..=t.len())
        .rev()
        .filter(|&n| t.is_char_boundary(n))
        .find_map(ok)
        .unwrap_or(0.0);
    m.fpu_push(v);
    Ok(HostRet::Ret)
}

/// `int __stdio_common_vsprintf(uint64 options, char* buf, size_t size, const char* fmt,
/// _locale_t, va_list)`: formats into `buf` (cut to `size - 1` bytes, always NUL terminated
/// when `size > 0`) and returns the full length.
fn stdio_common_vsprintf(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (buf, size, fmt, va) = (m.arg(2)?, m.arg(3)?, m.arg(4)?, m.arg(6)?);
    let fmt = read_cstr_bytes(m, fmt)?;
    let mut out = format_printf(m, &fmt, va)?;
    let full = out.len() as u32;
    if size > 0 {
        out.truncate(size as usize - 1);
        out.push(0);
        m.mem_mut().write_bytes(buf, &out)?;
    }
    m.set_eax(full);
    Ok(HostRet::Ret)
}

// Streams. Every call on one is whole: guest threads switch only at blocking calls.

const EINVAL: u32 = 22;
const ENOENT: u32 = 2;
const EACCES: u32 = 13;
const EBADF: u32 = 9;
const ENOMEM: u32 = 12;
const ERANGE: u32 = 34;
const EILSEQ: u32 = 42;
const EOF: u32 = u32::MAX;

/// `FILE* _wfopen(const wchar_t* path, const wchar_t* mode)`: binary modes (`rb`, `wb`, `ab`, with
/// or without `+`). A text mode would have to translate line ends: refused with `EINVAL`.
fn wfopen(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (path, mode) = (read_wstr(m, m.arg(0)?)?, read_wstr(m, m.arg(1)?)?);
    let update = mode.contains('+');
    let how = match mode.chars().next() {
        Some('r') => Some(crate::kernel32::file::StreamMode::Read { update }),
        Some('w') => Some(crate::kernel32::file::StreamMode::Create),
        Some('a') => Some(crate::kernel32::file::StreamMode::Append),
        _ => None,
    };
    let Some(how) = how.filter(|_| mode.contains('b')) else {
        eprintln!("[win-api] _wfopen({path}, {mode}): only binary modes are implemented");
        set_errno(m, EINVAL)?;
        return ret(m, 0);
    };
    match crate::kernel32::file::open_stream(m, &path, how) {
        Ok(file) => {
            let p = alloc_guest(m, &[0u8; 64])?;
            let file = std::io::BufReader::new(file);
            let append = matches!(how, crate::kernel32::file::StreamMode::Append);
            crt(m).streams.insert(p, Stream { file, append });
            ret(m, p)
        }
        Err(e) => {
            let missing = matches!(e, Win32Error::FILE_NOT_FOUND | Win32Error::PATH_NOT_FOUND);
            set_errno(m, if missing { ENOENT } else { EACCES })?;
            ret(m, 0)
        }
    }
}

/// `int fclose(FILE*)`
fn fclose(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    if crt(m).streams.remove(&p).is_none() {
        set_errno(m, EBADF)?;
        return ret(m, EOF);
    }
    crate::free_guest(m, p)?;
    ret(m, 0)
}

/// `int fflush(FILE*)`: writes are not buffered.
fn fflush(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0)
}

fn read_stream(m: &mut Machine, p: u32, n: usize) -> Vec<u8> {
    use std::io::Read;
    let mut b = Vec::new();
    if let Some(f) = crt(m).streams.get_mut(&p) {
        // What came before an error counts, as with a short read.
        let _ = (&mut f.file).take(n as u64).read_to_end(&mut b);
    }
    b
}

/// `size_t fread(void* buf, size_t size, size_t count, FILE*)`: the whole items read.
fn fread(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (buf, size, count, p) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    if size == 0 || count == 0 {
        return ret(m, 0);
    }
    let Some(n) = size.checked_mul(count) else {
        set_errno(m, EINVAL)?;
        return ret(m, 0);
    };
    let b = read_stream(m, p, n as usize);
    m.mem_mut().write_bytes(buf, &b)?;
    ret(m, b.len() as u32 / size)
}

/// `int fgetc(FILE*)`
fn fgetc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    let b = read_stream(m, p, 1);
    ret(m, b.first().map_or(EOF, |&b| u32::from(b)))
}

/// Writes at the stream's position, or at the end in append mode; false when it is no open stream or
/// cannot be written.
fn write_stream(m: &mut Machine, p: u32, bytes: &[u8]) -> bool {
    use std::io::{Seek, SeekFrom, Write};
    if console_write(m, p, bytes) {
        return true;
    }
    crt(m).streams.get_mut(&p).is_some_and(|Stream { file: f, append }| {
        // This drops what was read ahead and puts the file where the guest thinks it is.
        let to = if *append {
            Ok(SeekFrom::End(0))
        } else {
            f.stream_position().map(SeekFrom::Start)
        };
        to.and_then(|to| f.seek(to)).is_ok()
            && f.get_mut().write_all(bytes).is_ok()
    })
}

/// `int fputc(int, FILE*)`
fn fputc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (c, p) = (m.arg(0)? as u8, m.arg(1)?);
    let ok = write_stream(m, p, &[c]);
    ret(m, if ok { u32::from(c) } else { EOF })
}

/// `wint_t fputwc(wchar_t, FILE*)`: the "C" locale writes one byte per character and refuses
/// characters above 255.
fn fputwc(m: &mut Machine) -> Result<HostRet, ExecError> {
    const WEOF: u32 = 0xFFFF;
    let (c, p) = (m.arg(0)? & 0xFFFF, m.arg(1)?);
    let Ok(b) = u8::try_from(c) else {
        set_errno(m, EILSEQ)?;
        return ret(m, WEOF);
    };
    let ok = write_stream(m, p, &[b]);
    ret(m, if ok { c } else { WEOF })
}

fn seek_stream(m: &mut Machine, p: u32, offset: i64, whence: u32) -> Result<HostRet, ExecError> {
    use std::io::{Seek, SeekFrom};
    let to = match whence {
        0 => u64::try_from(offset).ok().map(SeekFrom::Start),
        1 => Some(SeekFrom::Current(offset)),
        2 => Some(SeekFrom::End(offset)),
        _ => None,
    };
    let done = to.is_some_and(|to| {
        crt(m)
            .streams
            .get_mut(&p)
            .is_some_and(|f| f.file.seek(to).is_ok())
    });
    if !done {
        set_errno(m, EINVAL)?;
    }
    ret(m, if done { 0 } else { u32::MAX })
}

/// `int fseek(FILE*, long, int)`
fn fseek(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (p, offset, whence) = (m.arg(0)?, m.arg(1)? as i32, m.arg(2)?);
    seek_stream(m, p, i64::from(offset), whence)
}

/// A 64-bit argument starting at 32-bit slot `n`.
fn arg64(m: &Machine, n: u32) -> Result<u64, ExecError> {
    Ok(u64::from(m.arg(n)?) | u64::from(m.arg(n + 1)?) << 32)
}

/// `int _fseeki64(FILE*, __int64, int)`
fn fseeki64(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (p, offset, whence) = (m.arg(0)?, arg64(m, 1)? as i64, m.arg(3)?);
    seek_stream(m, p, offset, whence)
}

/// `__int64 _ftelli64(FILE*)`
fn ftelli64(m: &mut Machine) -> Result<HostRet, ExecError> {
    use std::io::Seek;
    let p = m.arg(0)?;
    let at = crt(m)
        .streams
        .get_mut(&p)
        .and_then(|f| f.file.stream_position().ok());
    if at.is_none() {
        set_errno(m, EINVAL)?;
    }
    ret64(m, at.unwrap_or(u64::MAX))
}

/// `void _lock_file(FILE*)` / `_unlock_file`: see the note on streams above.
fn lock_file(_m: &mut Machine) -> Result<HostRet, ExecError> {
    Ok(HostRet::Ret)
}

// Errors.

/// The running thread's `errno` cell.
fn errno_at(m: &mut Machine) -> Result<u32, ExecError> {
    let tid = state(m).threads.current_tid();
    if let Some(&p) = crt(m).errno.get(&tid) {
        return Ok(p);
    }
    let p = alloc_guest(m, &[0u8; 4])?;
    crt(m).errno.insert(tid, p);
    Ok(p)
}

fn set_errno(m: &mut Machine, code: u32) -> Result<(), ExecError> {
    let p = errno_at(m)?;
    m.mem_mut().write_u32(p, code)?;
    Ok(())
}

/// `int* _errno(void)`: each thread has its own.
fn errno(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = errno_at(m)?;
    ret(m, p)
}

/// The runtime's texts by `errno`; the numbers without one (and those past the end) are unknown.
const ERRORS: [&str; 43] = [
    "No error",
    "Operation not permitted",
    "No such file or directory",
    "No such process",
    "Interrupted function call",
    "Input/output error",
    "No such device or address",
    "Arg list too long",
    "Exec format error",
    "Bad file descriptor",
    "No child processes",
    "Resource temporarily unavailable",
    "Not enough space",
    "Permission denied",
    "Bad address",
    "Unknown error",
    "Resource device",
    "File exists",
    "Improper link",
    "No such device",
    "Not a directory",
    "Is a directory",
    "Invalid argument",
    "Too many open files in system",
    "Too many open files",
    "Inappropriate I/O control operation",
    "Unknown error",
    "File too large",
    "No space left on device",
    "Invalid seek",
    "Read-only file system",
    "Too many links",
    "Broken pipe",
    "Domain error",
    "Result too large",
    "Unknown error",
    "Resource deadlock avoided",
    "Unknown error",
    "Filename too long",
    "No locks available",
    "Function not implemented",
    "Directory not empty",
    "Illegal byte sequence",
];

fn error_text(code: u32) -> &'static str {
    ERRORS
        .get(code as usize)
        .copied()
        .unwrap_or("Unknown error")
}

/// `int* __sys_nerr(void)`: how many texts there are.
fn sys_nerr(m: &mut Machine) -> Result<HostRet, ExecError> {
    if crt(m).sys_nerr == 0 {
        let p = alloc_guest(m, &(ERRORS.len() as u32).to_le_bytes())?;
        crt(m).sys_nerr = p;
    }
    let p = crt(m).sys_nerr;
    ret(m, p)
}

/// `char* strerror(int)`: one buffer, overwritten by the next call.
fn strerror(m: &mut Machine) -> Result<HostRet, ExecError> {
    let text = error_text(m.arg(0)?);
    if crt(m).strerror == 0 {
        let p = alloc_guest(m, &[0u8; 64])?;
        crt(m).strerror = p;
    }
    let p = crt(m).strerror;
    m.mem_mut().write_bytes(p, format!("{text}\0").as_bytes())?;
    ret(m, p)
}

/// `errno_t strerror_s(char* buf, size_t size, int)`: cut to the buffer, always NUL terminated.
fn strerror_s(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (buf, size, text) = (m.arg(0)?, m.arg(1)?, error_text(m.arg(2)?));
    if buf == 0 || size == 0 {
        set_errno(m, EINVAL)?;
        return ret(m, EINVAL);
    }
    let mut b = text.as_bytes().to_vec();
    b.truncate(size as usize - 1);
    b.push(0);
    m.mem_mut().write_bytes(buf, &b)?;
    ret(m, 0)
}

/// `void _assert(const char* text, const char* file, unsigned line)`: stops the run, like `abort`.
fn assert_failed(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (text, file, line) = (
        read_cstr(m, m.arg(0)?)?,
        read_cstr(m, m.arg(1)?)?,
        m.arg(2)?,
    );
    Err(ExecError::Host(format!(
        "guest assertion failed: {text}, {file}, line {line}"
    )))
}

/// `void __setusermatherr(handler)`: no math function is hosted here, so nothing would call it.
fn setusermatherr(_m: &mut Machine) -> Result<HostRet, ExecError> {
    Ok(HostRet::Ret)
}

/// `uintptr_t _beginthreadex(void*, unsigned stack, start, void* arg, unsigned flags, unsigned*)`
fn beginthreadex(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (start, arg, flags, tid_p) = (m.arg(2)?, m.arg(3)?, m.arg(4)?, m.arg(5)?);
    let h = crate::kernel32::proc::start_thread(m, start, arg, flags, tid_p)?;
    ret(m, h)
}

// `_onexit_table_t`: first, last, end. The guest only ever hands the table back.

/// `int _initialize_onexit_table(_onexit_table_t*)`: a table in use is left alone.
fn initialize_onexit_table(m: &mut Machine) -> Result<HostRet, ExecError> {
    let t = m.arg(0)?;
    if t == 0 {
        return ret(m, u32::MAX);
    }
    if m.mem().read_u32(t)? == m.mem().read_u32(t + 8)? {
        m.mem_mut().write_bytes(t, &[0u8; 12])?;
    }
    ret(m, 0)
}

/// `int _register_onexit_function(_onexit_table_t*, _onexit_t)`
fn register_onexit_function(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (t, f) = (m.arg(0)?, m.arg(1)?);
    if t == 0 {
        return ret(m, u32::MAX);
    }
    let (first, last, end) = (
        m.mem().read_u32(t)?,
        m.mem().read_u32(t + 4)?,
        m.mem().read_u32(t + 8)?,
    );
    let last = if last == end {
        let used = last - first;
        let size = (2 * used).max(32 * 4);
        let Ok(p) = resize(m, first, size) else {
            return ret(m, u32::MAX);
        };
        m.mem_mut().write_u32(t, p)?;
        m.mem_mut().write_u32(t + 8, p + size)?;
        p + used
    } else {
        last
    };
    m.mem_mut().write_u32(last, f)?;
    m.mem_mut().write_u32(t + 4, last + 4)?;
    ret(m, 0)
}

/// `int _execute_onexit_table(_onexit_table_t*)`: runs the functions last first, also those they
/// register, and leaves the table empty.
fn execute_onexit_table(m: &mut Machine) -> Result<HostRet, ExecError> {
    let t = m.arg(0)?;
    if t == 0 {
        return ret(m, u32::MAX);
    }
    loop {
        let (first, last) = (m.mem().read_u32(t)?, m.mem().read_u32(t + 4)?);
        if first == last {
            if first != 0 {
                crate::free_guest(m, first)?;
            }
            m.mem_mut().write_bytes(t, &[0u8; 12])?;
            return ret(m, 0);
        }
        m.mem_mut().write_u32(t + 4, last - 4)?;
        let f = m.mem().read_u32(last - 4)?;
        if f != 0 {
            m.call(f, &[])?;
        }
    }
}

// Memory: all of it from the process heap.

fn process_heap(m: &Machine) -> u32 {
    state(m).heaps.process
}

fn resize(m: &mut Machine, p: u32, size: u32) -> Result<u32, Win32Error> {
    let h = process_heap(m);
    if p == 0 {
        heap::alloc(m, h, size, false)
    } else {
        heap::realloc(m, h, p, size, false)
    }
}

/// The block, or null with `ENOMEM`.
fn ret_block(m: &mut Machine, r: Result<u32, Win32Error>) -> Result<HostRet, ExecError> {
    if r.is_err() {
        set_errno(m, ENOMEM)?;
    }
    ret(m, r.unwrap_or(0))
}

/// `void* malloc(size_t)`
fn malloc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let r = resize(m, 0, m.arg(0)?);
    ret_block(m, r)
}

/// `void* calloc(size_t count, size_t size)`
fn calloc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = process_heap(m);
    let r = match m.arg(0)?.checked_mul(m.arg(1)?) {
        Some(n) => heap::alloc(m, h, n, true),
        None => Err(Win32Error::NOT_ENOUGH_MEMORY),
    };
    ret_block(m, r)
}

/// `void* realloc(void*, size_t)`: size 0 frees the block.
fn realloc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (p, size) = (m.arg(0)?, m.arg(1)?);
    if p != 0 && size == 0 {
        free_block(m, p);
        return ret(m, 0);
    }
    let r = resize(m, p, size);
    ret_block(m, r)
}

fn free_block(m: &mut Machine, p: u32) {
    let h = process_heap(m);
    if p != 0 && heap::free(m, h, p).is_err() {
        eprintln!("[win-api] free(0x{p:08x}): not a block of the runtime's heap");
    }
}

/// `void free(void*)`
fn free(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    free_block(m, p);
    Ok(HostRet::Ret)
}

/// `void* _aligned_malloc(size_t size, size_t alignment)`: the dword before the block says where the
/// heap's own block starts.
fn aligned_malloc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (size, align) = (m.arg(0)?, m.arg(1)?);
    if !align.is_power_of_two() {
        set_errno(m, EINVAL)?;
        return ret(m, 0);
    }
    let align = align.max(4);
    let whole = size.checked_add(align).and_then(|n| n.checked_add(4));
    let Some(Ok(p)) = whole.map(|n| resize(m, 0, n)) else {
        return ret_block(m, Err(Win32Error::NOT_ENOUGH_MEMORY));
    };
    let at = (p + 4).next_multiple_of(align);
    m.mem_mut().write_u32(at - 4, p)?;
    ret(m, at)
}

/// `void _aligned_free(void*)`
fn aligned_free(m: &mut Machine) -> Result<HostRet, ExecError> {
    let at = m.arg(0)?;
    if at != 0 {
        let p = m.mem().read_u32(at - 4)?;
        free_block(m, p);
    }
    Ok(HostRet::Ret)
}

/// `void* memset(void*, int, size_t)`
fn memset(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (p, c, n) = (m.arg(0)?, m.arg(1)? as u8, m.arg(2)?);
    m.mem().check(p, n as usize)?;
    m.mem_mut().write_bytes(p, &vec![c; n as usize])?;
    ret(m, p)
}

/// `int memcmp(const void*, const void*, size_t)`
fn memcmp(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (a, b, n) = (m.arg(0)?, m.arg(1)?, m.arg(2)? as usize);
    let (x, y) = (m.mem().read_vec(a, n)?, m.mem().read_vec(b, n)?);
    ret(m, x.cmp(&y) as i32 as u32)
}

/// `void* memchr(const void*, int, size_t)`: reads no further than the match.
fn memchr(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (p, c, n) = (m.arg(0)?, m.arg(1)? as u8, m.arg(2)?);
    for i in 0..n {
        if m.mem().read_u8(p + i)? == c {
            return ret(m, p + i);
        }
    }
    ret(m, 0)
}

/// `void qsort(void* base, size_t count, size_t size, int (*compare)(const void*, const void*))`: a
/// merge sort, so any answers of the comparison end it.
fn qsort(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (base, count, size, compare) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    // The order as addresses of the untouched items, which is what the comparison takes.
    let mut order: Vec<u32> = (0..count).map(|i| base + i * size).collect();
    let mut run = 1;
    while run < order.len() {
        let mut merged = Vec::with_capacity(order.len());
        for pair in order.chunks(2 * run) {
            let (mut a, mut b) = pair.split_at(run.min(pair.len()));
            while let (Some(&x), Some(&y)) = (a.first(), b.first()) {
                if m.call(compare, &[x, y])? as i32 <= 0 {
                    merged.push(x);
                    a = &a[1..];
                } else {
                    merged.push(y);
                    b = &b[1..];
                }
            }
            merged.extend_from_slice(a);
            merged.extend_from_slice(b);
        }
        order = merged;
        run *= 2;
    }
    let mut sorted = Vec::with_capacity(count as usize * size as usize);
    let mut item = vec![0u8; size as usize];
    for at in order {
        m.mem().read_bytes(at, &mut item)?;
        sorted.extend_from_slice(&item);
    }
    m.mem_mut().write_bytes(base, &sorted)?;
    Ok(HostRet::Ret)
}

// Strings. The locale is always "C": bytes and UTF-16 units compare by value, only ASCII folds.

/// Up to `max` units before the terminator.
fn read_units(m: &Machine, p: u32, max: u32) -> Result<Vec<u16>, ExecError> {
    let mut v = Vec::new();
    while (v.len() as u32) < max {
        match m.mem().read_u16(p.wrapping_add(2 * v.len() as u32))? {
            0 => break,
            u => v.push(u),
        }
    }
    Ok(v)
}

fn write_wstr(m: &mut Machine, p: u32, units: &[u16]) -> Result<(), ExecError> {
    let b: Vec<u8> = units
        .iter()
        .chain(&[0])
        .flat_map(|u| u.to_le_bytes())
        .collect();
    m.mem_mut().write_bytes(p, &b)?;
    Ok(())
}

/// Up to `max` bytes before the terminator.
fn read_bytes_max(m: &Machine, p: u32, max: u32) -> Result<Vec<u8>, ExecError> {
    let mut v = Vec::new();
    while (v.len() as u32) < max {
        match m.mem().read_u8(p.wrapping_add(v.len() as u32))? {
            0 => break,
            b => v.push(b),
        }
    }
    Ok(v)
}

/// `int strncmp(const char*, const char*, size_t)`
fn strncmp(m: &mut Machine) -> Result<HostRet, ExecError> {
    let n = m.arg(2)?;
    let (a, b) = (
        read_bytes_max(m, m.arg(0)?, n)?,
        read_bytes_max(m, m.arg(1)?, n)?,
    );
    ret(m, compare(&a, &b, false))
}

/// `size_t strnlen(const char*, size_t)`
fn strnlen(m: &mut Machine) -> Result<HostRet, ExecError> {
    let n = read_bytes_max(m, m.arg(0)?, m.arg(1)?)?.len();
    ret(m, n as u32)
}

/// `size_t wcslen(const wchar_t*)`
fn wcslen(m: &mut Machine) -> Result<HostRet, ExecError> {
    let n = read_units(m, m.arg(0)?, u32::MAX)?.len();
    ret(m, n as u32)
}

/// `size_t wcsnlen(const wchar_t*, size_t)`
fn wcsnlen(m: &mut Machine) -> Result<HostRet, ExecError> {
    let n = read_units(m, m.arg(0)?, m.arg(1)?)?.len();
    ret(m, n as u32)
}

/// `wchar_t* wcscpy(wchar_t* dst, const wchar_t* src)`
fn wcscpy(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (dst, src) = (m.arg(0)?, m.arg(1)?);
    let s = read_units(m, src, u32::MAX)?;
    write_wstr(m, dst, &s)?;
    ret(m, dst)
}

/// `wchar_t* wcscat(wchar_t* dst, const wchar_t* src)`
fn wcscat(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (dst, src) = (m.arg(0)?, m.arg(1)?);
    let s = read_units(m, src, u32::MAX)?;
    let end = dst + 2 * read_units(m, dst, u32::MAX)?.len() as u32;
    write_wstr(m, end, &s)?;
    ret(m, dst)
}

fn compare_wide(m: &mut Machine, max: u32, fold: bool) -> Result<HostRet, ExecError> {
    let f = |u: u16| {
        if fold && u < 128 {
            u16::from((u as u8).to_ascii_lowercase())
        } else {
            u
        }
    };
    let (a, b) = (
        read_units(m, m.arg(0)?, max)?,
        read_units(m, m.arg(1)?, max)?,
    );
    let ord = a.iter().map(|&u| f(u)).cmp(b.iter().map(|&u| f(u)));
    ret(m, ord as i32 as u32)
}

/// `int wcscmp(const wchar_t*, const wchar_t*)`
fn wcscmp(m: &mut Machine) -> Result<HostRet, ExecError> {
    compare_wide(m, u32::MAX, false)
}

/// `int wcsncmp(const wchar_t*, const wchar_t*, size_t)`
fn wcsncmp(m: &mut Machine) -> Result<HostRet, ExecError> {
    compare_wide(m, m.arg(2)?, false)
}

/// `int _wcsicmp(const wchar_t*, const wchar_t*)`
fn wcsicmp(m: &mut Machine) -> Result<HostRet, ExecError> {
    compare_wide(m, u32::MAX, true)
}

/// `int _wcsnicmp(const wchar_t*, const wchar_t*, size_t)`
fn wcsnicmp(m: &mut Machine) -> Result<HostRet, ExecError> {
    compare_wide(m, m.arg(2)?, true)
}

/// Where `c` is in a wide string: the terminator can be asked for too.
fn find_unit(m: &mut Machine, last: bool) -> Result<HostRet, ExecError> {
    let (p, c) = (m.arg(0)?, m.arg(1)? as u16);
    let mut s = read_units(m, p, u32::MAX)?;
    s.push(0);
    let at = if last {
        s.iter().rposition(|&u| u == c)
    } else {
        s.iter().position(|&u| u == c)
    };
    ret(m, at.map_or(0, |i| p + 2 * i as u32))
}

/// `wchar_t* wcschr(const wchar_t*, wchar_t)`
fn wcschr(m: &mut Machine) -> Result<HostRet, ExecError> {
    find_unit(m, false)
}

/// `wchar_t* wcsrchr(const wchar_t*, wchar_t)`
fn wcsrchr(m: &mut Machine) -> Result<HostRet, ExecError> {
    find_unit(m, true)
}

// Numbers.

/// The text at argument 0 as ASCII, one byte per character (others become 0xFF, which ends any
/// number), with the size of a character for the end pointer.
fn number_text(m: &Machine, wide: bool) -> Result<(Vec<u8>, u32), ExecError> {
    let p = m.arg(0)?;
    if wide {
        let s = read_units(m, p, u32::MAX)?;
        Ok((
            s.iter()
                .map(|&u| if u < 128 { u as u8 } else { 0xFF })
                .collect(),
            2,
        ))
    } else {
        Ok((read_cstr_bytes(m, p)?, 1))
    }
}

/// Stores the address after `used` characters at the end pointer (argument 1), unless null.
fn store_end(m: &mut Machine, used: usize, unit: u32) -> Result<(), ExecError> {
    let (p, end) = (m.arg(0)?, m.arg(1)?);
    if end != 0 {
        m.mem_mut().write_u32(end, p + unit * used as u32)?;
    }
    Ok(())
}

fn leading_space(s: &[u8]) -> usize {
    s.iter().take_while(|b| matches!(b, b' ' | 9..=13)).count()
}

/// The sign, magnitude (clamped to `u128`) and length of the integer `s` starts with; length 0
/// without one.
fn integer_prefix(s: &[u8], base: u32) -> (bool, u128, usize) {
    let mut i = leading_space(s);
    let neg = s.get(i) == Some(&b'-');
    i += usize::from(matches!(s.get(i), Some(b'-' | b'+')));
    let digit = |i: usize, base: u32| s.get(i).and_then(|&b| char::from(b).to_digit(base));
    let hex = s.get(i) == Some(&b'0')
        && matches!(s.get(i + 1), Some(b'x' | b'X'))
        && digit(i + 2, 16).is_some();
    let base = match base {
        0 if hex => 16,
        0 if s.get(i) == Some(&b'0') => 8,
        0 => 10,
        b => b,
    };
    if base == 16 && hex {
        i += 2;
    }
    let start = i;
    let mut v = 0u128;
    while let Some(d) = digit(i, base) {
        v = v
            .saturating_mul(u128::from(base))
            .saturating_add(u128::from(d));
        i += 1;
    }
    if i == start {
        (false, 0, 0)
    } else {
        (neg, v, i)
    }
}

/// The `strtol` family: `bits` wide. Out of range gives the nearest limit and `ERANGE`; an unsigned
/// one takes a minus sign and wraps, as C says.
fn parse_integer(
    m: &mut Machine,
    wide: bool,
    signed: bool,
    bits: u32,
) -> Result<HostRet, ExecError> {
    let base = m.arg(2)?;
    if base == 1 || base > 36 {
        set_errno(m, EINVAL)?;
        return ret64(m, 0);
    }
    let (s, unit) = number_text(m, wide)?;
    let (neg, v, used) = integer_prefix(&s, base);
    store_end(m, used, unit)?;
    let limit = match (signed, neg) {
        (true, true) => 1u128 << (bits - 1),
        (true, false) => (1u128 << (bits - 1)) - 1,
        (false, _) => (1u128 << bits) - 1,
    };
    if v > limit {
        set_errno(m, ERANGE)?;
    }
    let mag = v.min(limit) as u64;
    // An unsigned overflow is the largest value whatever the sign.
    let r = if neg && (signed || v <= limit) {
        mag.wrapping_neg()
    } else {
        mag
    };
    if bits == 64 {
        ret64(m, r)
    } else {
        ret(m, r as u32)
    }
}

/// `long strtol(const char*, char** end, int base)`
fn strtol(m: &mut Machine) -> Result<HostRet, ExecError> {
    parse_integer(m, false, true, 32)
}

/// `unsigned long strtoul(const char*, char** end, int base)`
fn strtoul(m: &mut Machine) -> Result<HostRet, ExecError> {
    parse_integer(m, false, false, 32)
}

/// `long long strtoll(const char*, char** end, int base)`
fn strtoll(m: &mut Machine) -> Result<HostRet, ExecError> {
    parse_integer(m, false, true, 64)
}

/// `unsigned long long strtoull(const char*, char** end, int base)`
fn strtoull(m: &mut Machine) -> Result<HostRet, ExecError> {
    parse_integer(m, false, false, 64)
}

/// `long wcstol(const wchar_t*, wchar_t** end, int base)`
fn wcstol(m: &mut Machine) -> Result<HostRet, ExecError> {
    parse_integer(m, true, true, 32)
}

/// `unsigned long wcstoul(const wchar_t*, wchar_t** end, int base)`
fn wcstoul(m: &mut Machine) -> Result<HostRet, ExecError> {
    parse_integer(m, true, false, 32)
}

/// `long long wcstoll(const wchar_t*, wchar_t** end, int base)`
fn wcstoll(m: &mut Machine) -> Result<HostRet, ExecError> {
    parse_integer(m, true, true, 64)
}

/// `unsigned long long wcstoull(const wchar_t*, wchar_t** end, int base)`
fn wcstoull(m: &mut Machine) -> Result<HostRet, ExecError> {
    parse_integer(m, true, false, 64)
}

/// The value and length of the number `s` starts with: decimal, `inf`, `infinity` or `nan` (not
/// hexadecimal floats). Length 0 without one.
fn float_prefix(s: &[u8]) -> (f64, usize) {
    let start = leading_space(s);
    let mut i = start + usize::from(matches!(s.get(start), Some(b'-' | b'+')));
    let digits = |mut i: usize| {
        let from = i;
        while s.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        i - from
    };
    let word = |w: &str| {
        s[i..]
            .get(..w.len())
            .is_some_and(|t| t.eq_ignore_ascii_case(w.as_bytes()))
    };
    if let Some(w) = ["infinity", "inf", "nan"].into_iter().find(|w| word(w)) {
        i += w.len();
    } else {
        let whole = digits(i);
        i += whole;
        let mut fraction = 0;
        if s.get(i) == Some(&b'.') {
            fraction = digits(i + 1);
            if whole + fraction > 0 {
                i += 1 + fraction;
            }
        }
        if whole + fraction == 0 {
            return (0.0, 0);
        }
        if matches!(s.get(i), Some(b'e' | b'E')) {
            let sign = usize::from(matches!(s.get(i + 1), Some(b'-' | b'+')));
            let n = digits(i + 1 + sign);
            if n > 0 {
                i += 1 + sign + n;
            }
        }
    }
    let text = std::str::from_utf8(&s[start..i]).unwrap_or("0");
    (text.parse().unwrap_or(0.0), i)
}

/// Whether the number read from `text` overflowed: infinite, but written in digits.
fn overflowed(text: &[u8], v: f64) -> bool {
    v.is_infinite() && text.iter().any(u8::is_ascii_digit)
}

/// `float strtof(const char*, char** end)`: the result goes back in ST(0).
fn strtof(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (s, unit) = number_text(m, false)?;
    let (v, used) = float_prefix(&s);
    store_end(m, used, unit)?;
    let v = f64::from(v as f32);
    if overflowed(&s[..used], v) {
        set_errno(m, ERANGE)?;
    }
    m.fpu_push(v);
    Ok(HostRet::Ret)
}

/// `double wcstod(const wchar_t*, wchar_t** end)`: the result goes back in ST(0).
fn wcstod(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (s, unit) = number_text(m, true)?;
    let (v, used) = float_prefix(&s);
    store_end(m, used, unit)?;
    if overflowed(&s[..used], v) {
        set_errno(m, ERANGE)?;
    }
    m.fpu_push(v);
    Ok(HostRet::Ret)
}

/// `size_t mbrtowc(wchar_t*, const char*, size_t, mbstate_t*)`: in the "C" locale a byte is a
/// character of the same value.
fn mbrtowc(m: &mut Machine) -> Result<HostRet, ExecError> {
    const INCOMPLETE: u32 = -2i32 as u32;
    let (out, s, n) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    if s == 0 {
        return ret(m, 0);
    }
    if n == 0 {
        return ret(m, INCOMPLETE);
    }
    let b = m.mem().read_u8(s)?;
    if out != 0 {
        m.mem_mut().write_u16(out, u16::from(b))?;
    }
    ret(m, u32::from(b != 0))
}

/// `size_t wcrtomb(char*, wchar_t, mbstate_t*)`: characters above 255 do not exist in the "C"
/// locale.
fn wcrtomb(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (out, c) = (m.arg(0)?, m.arg(1)? & 0xFFFF);
    if out == 0 {
        return ret(m, 1);
    }
    let Ok(b) = u8::try_from(c) else {
        set_errno(m, EILSEQ)?;
        return ret(m, u32::MAX);
    };
    m.mem_mut().write_u8(out, b)?;
    ret(m, 1)
}

/// `unsigned ___lc_codepage_func(void)`: 0, the "C" locale.
fn lc_codepage(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0)
}

/// `int ___mb_cur_max_func(void)`: one byte per character.
fn mb_cur_max(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 1)
}

/// `struct lconv* localeconv(void)`: the "C" locale. A point for decimals, nothing else is set.
fn localeconv(m: &mut Machine) -> Result<HostRet, ExecError> {
    if crt(m).lconv == 0 {
        // Ten char*, eight char (CHAR_MAX: not available), eight wchar_t*, then the texts: "." and
        // "" for both widths.
        const TEXTS: u32 = 40 + 8 + 32;
        let p = alloc_guest(m, &[0u8; TEXTS as usize + 8])?;
        m.mem_mut()
            .write_bytes(p + TEXTS, &[b'.', 0, 0, 0, b'.', 0, 0, 0])?;
        let (point, empty) = (p + TEXTS, p + TEXTS + 1);
        let (wide_point, wide_empty) = (p + TEXTS + 4, p + TEXTS + 6);
        for i in 0..10 {
            m.mem_mut()
                .write_u32(p + 4 * i, if i == 0 { point } else { empty })?;
        }
        m.mem_mut().write_bytes(p + 40, &[127; 8])?;
        for i in 0..8 {
            m.mem_mut()
                .write_u32(p + 48 + 4 * i, if i == 0 { wide_point } else { wide_empty })?;
        }
        crt(m).lconv = p;
    }
    let p = crt(m).lconv;
    ret(m, p)
}

/// `char* getenv(const char*)`: the guest's environment, the name in any case. The text stays where
/// it is until the variable changes.
fn getenv(m: &mut Machine) -> Result<HostRet, ExecError> {
    let name = read_cstr(m, m.arg(0)?)?.to_uppercase();
    let value = state(m)
        .env
        .iter()
        .find(|(k, _)| k.to_uppercase() == name)
        .map(|(_, v)| v.clone());
    let Some(value) = value else {
        return ret(m, 0);
    };
    if let Some((text, p)) = crt(m).env.get(&name)
        && *text == value
    {
        let p = *p;
        return ret(m, p);
    }
    let mut b = crate::encode_cp1252(&value).0;
    b.push(0);
    let p = alloc_guest(m, &b)?;
    crt(m).env.insert(name, (value, p));
    ret(m, p)
}

fn read_cstr_bytes(m: &Machine, mut p: u32) -> Result<Vec<u8>, ExecError> {
    let mut v = Vec::new();
    loop {
        match m.mem().read_u8(p)? {
            0 => return Ok(v),
            b => v.push(b),
        }
        p = p.wrapping_add(1);
    }
}

/// A cursor over a guest `va_list` (arguments packed on the stack: 4 bytes, doubles and
/// 64-bit integers 8).
struct VaList(u32);

impl VaList {
    fn u32(&mut self, m: &Machine) -> Result<u32, ExecError> {
        let v = m.mem().read_u32(self.0)?;
        self.0 += 4;
        Ok(v)
    }
    fn u64(&mut self, m: &Machine) -> Result<u64, ExecError> {
        let v = m.mem().read_u64(self.0)?;
        self.0 += 8;
        Ok(v)
    }
}

#[derive(Default)]
struct Spec {
    left: bool,
    plus: bool,
    space: bool,
    alt: bool,
    zero: bool,
    width: usize,
    prec: Option<usize>,
}

fn pad(out: &mut Vec<u8>, body: &[u8], sp: &Spec, numeric: bool) {
    // The width counts characters; the text is UTF-8 here.
    let n = body.iter().filter(|&&b| b & 0xC0 != 0x80).count();
    if n >= sp.width {
        out.extend_from_slice(body);
    } else if sp.left {
        out.extend_from_slice(body);
        out.resize(out.len() + sp.width - n, b' ');
    } else if sp.zero && numeric {
        // Zeros go after the sign / 0x prefix.
        let sign = body
            .iter()
            .take_while(|&&b| matches!(b, b'+' | b'-' | b' '))
            .count();
        let sign = if body[sign..].starts_with(b"0x") || body[sign..].starts_with(b"0X") {
            sign + 2
        } else {
            sign
        };
        out.extend_from_slice(&body[..sign]);
        out.resize(out.len() + sp.width - n, b'0');
        out.extend_from_slice(&body[sign..]);
    } else {
        out.resize(out.len() + sp.width - n, b' ');
        out.extend_from_slice(body);
    }
}

/// C-style `%e`: `d.ddde+XX`.
fn fmt_e(v: f64, prec: usize, upper: bool) -> String {
    let s = format!("{v:.prec$e}");
    let (mant, exp) = s.split_once('e').unwrap_or((&s, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let e = format!(
        "{mant}e{}{:02}",
        if exp < 0 { '-' } else { '+' },
        exp.unsigned_abs()
    );
    if upper { e.to_uppercase() } else { e }
}

fn fmt_g(v: f64, prec: usize, alt: bool, upper: bool) -> String {
    let p = prec.max(1);
    if v == 0.0 {
        return if alt {
            format!("{v:.*}", p - 1)
        } else {
            "0".into()
        };
    }
    let exp = fmt_e(v, p - 1, false)
        .split_once('e')
        .and_then(|(_, e)| e.parse::<i32>().ok())
        .unwrap_or(0);
    let strip = |s: String| -> String {
        if alt || !s.contains('.') {
            return s;
        }
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    };
    if exp < -4 || exp >= p as i32 {
        let e = fmt_e(v, p - 1, upper);
        let (m, x) = e.split_at(e.find(['e', 'E']).unwrap_or(e.len()));
        format!("{}{x}", strip(m.to_owned()))
    } else {
        strip(format!("{v:.*}", (p as i32 - 1 - exp).max(0) as usize))
    }
}

/// `printf` formatting over a guest `va_list`: flags `-+ #0`, width, precision (also `*`),
/// length `h hh l ll z j t I64 w`, and `d i u x X o c s p f F e E g G %`.
fn format_printf(m: &Machine, fmt: &[u8], va: u32) -> Result<Vec<u8>, ExecError> {
    format_printf_as(m, fmt, va, false)
}

/// [`format_printf`], where a plain `%s` or `%c` is wide when `wide_default` (`%S` then is not).
fn format_printf_as(
    m: &Machine,
    fmt: &[u8],
    va: u32,
    wide_default: bool,
) -> Result<Vec<u8>, ExecError> {
    let mut va = VaList(va);
    let mut out = Vec::new();
    let mut i = 0;
    while i < fmt.len() {
        if fmt[i] != b'%' {
            out.push(fmt[i]);
            i += 1;
            continue;
        }
        i += 1;
        let mut sp = Spec::default();
        while let Some(&f) = fmt.get(i) {
            match f {
                b'-' => sp.left = true,
                b'+' => sp.plus = true,
                b' ' => sp.space = true,
                b'#' => sp.alt = true,
                b'0' => sp.zero = true,
                _ => break,
            }
            i += 1;
        }
        if fmt.get(i) == Some(&b'*') {
            let w = va.u32(m)? as i32;
            sp.left |= w < 0;
            sp.width = w.unsigned_abs() as usize;
            i += 1;
        } else {
            while let Some(d) = fmt.get(i).filter(|b| b.is_ascii_digit()) {
                sp.width = sp.width * 10 + usize::from(d - b'0');
                i += 1;
            }
        }
        if fmt.get(i) == Some(&b'.') {
            i += 1;
            if fmt.get(i) == Some(&b'*') {
                let p = va.u32(m)? as i32;
                sp.prec = (p >= 0).then_some(p as usize);
                i += 1;
            } else {
                let mut p = 0usize;
                while let Some(d) = fmt.get(i).filter(|b| b.is_ascii_digit()) {
                    p = p * 10 + usize::from(d - b'0');
                    i += 1;
                }
                sp.prec = Some(p);
            }
        }
        // Length: bits of the integer argument (32 or 64), and whether `s`/`c` are wide.
        let (mut wide64, mut short, mut wide_chr) = (false, 0u8, wide_default);
        loop {
            match fmt.get(i) {
                Some(b'l') if fmt.get(i + 1) == Some(&b'l') => {
                    wide64 = true;
                    i += 2;
                }
                Some(b'l') => {
                    wide_chr = true;
                    i += 1;
                }
                Some(b'h') => {
                    short += 1;
                    wide_chr = false;
                    i += 1;
                }
                Some(b'j') => {
                    wide64 = true;
                    i += 1;
                }
                Some(b'z' | b't') => i += 1,
                Some(b'w') => {
                    wide_chr = true;
                    i += 1;
                }
                Some(b'I') if fmt[i..].starts_with(b"I64") => {
                    wide64 = true;
                    i += 3;
                }
                Some(b'I') if fmt[i..].starts_with(b"I32") => i += 3,
                _ => break,
            }
        }
        let Some(&conv) = fmt.get(i) else { break };
        i += 1;
        match conv {
            b'%' => out.push(b'%'),
            b'd' | b'i' => {
                let v: i64 = if wide64 {
                    va.u64(m)? as i64
                } else {
                    let r = va.u32(m)?;
                    match short {
                        0 => i64::from(r as i32),
                        1 => i64::from(r as i16),
                        _ => i64::from(r as i8),
                    }
                };
                let mut digits = v.unsigned_abs().to_string();
                if let Some(p) = sp.prec {
                    while digits.len() < p {
                        digits.insert(0, '0');
                    }
                }
                let sign = if v < 0 {
                    "-"
                } else if sp.plus {
                    "+"
                } else if sp.space {
                    " "
                } else {
                    ""
                };
                sp.zero &= sp.prec.is_none();
                pad(&mut out, format!("{sign}{digits}").as_bytes(), &sp, true);
            }
            b'u' | b'x' | b'X' | b'o' => {
                let v: u64 = if wide64 {
                    va.u64(m)?
                } else {
                    let r = va.u32(m)?;
                    match short {
                        0 => u64::from(r),
                        1 => u64::from(r as u16),
                        _ => u64::from(r as u8),
                    }
                };
                let mut digits = match conv {
                    b'u' => v.to_string(),
                    b'x' => format!("{v:x}"),
                    b'X' => format!("{v:X}"),
                    _ => format!("{v:o}"),
                };
                if let Some(p) = sp.prec {
                    while digits.len() < p {
                        digits.insert(0, '0');
                    }
                }
                let prefix = match (sp.alt && v != 0, conv) {
                    (true, b'x') => "0x",
                    (true, b'X') => "0X",
                    (true, b'o') => "0",
                    _ => "",
                };
                sp.zero &= sp.prec.is_none();
                pad(&mut out, format!("{prefix}{digits}").as_bytes(), &sp, true);
            }
            b'p' => {
                let v = va.u32(m)?;
                pad(&mut out, format!("{v:08X}").as_bytes(), &sp, false);
            }
            b'c' => {
                let v = va.u32(m)?;
                let ch = if wide_chr {
                    char::from_u32(v & 0xFFFF).unwrap_or('?').to_string()
                } else {
                    cp1252_char(v as u8).to_string()
                };
                pad(&mut out, ch.as_bytes(), &sp, false);
            }
            b's' | b'S' => {
                let p = va.u32(m)?;
                // `%s` is narrow unless `l`/`w`; `%S` is the opposite (MSVC).
                let wide = wide_chr != (conv == b'S');
                let mut s = if p == 0 {
                    "(null)".to_owned()
                } else if wide {
                    read_wstr(m, p)?
                } else {
                    read_cstr(m, p)?
                };
                if let Some(n) = sp.prec {
                    s = s.chars().take(n).collect();
                }
                pad(&mut out, s.as_bytes(), &sp, false);
            }
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' => {
                let v = f64::from_bits(va.u64(m)?);
                let prec = sp.prec.unwrap_or(6);
                let mut body = if v.is_nan() {
                    "nan".to_owned()
                } else if v.is_infinite() {
                    "inf".to_owned()
                } else {
                    match conv {
                        b'f' | b'F' => format!("{:.prec$}", v.abs()),
                        b'e' | b'E' => fmt_e(v.abs(), prec, conv == b'E'),
                        _ => fmt_g(v.abs(), prec, sp.alt, conv == b'G'),
                    }
                };
                let neg = v.is_sign_negative() && !v.is_nan();
                let sign = if neg {
                    "-"
                } else if sp.plus {
                    "+"
                } else if sp.space {
                    " "
                } else {
                    ""
                };
                body.insert_str(0, sign);
                sp.zero &= v.is_finite();
                pad(&mut out, body.as_bytes(), &sp, true);
            }
            // `%n` and anything unknown: print it literally rather than guess an argument.
            other => {
                out.push(b'%');
                out.push(other);
            }
        }
    }
    Ok(out)
}
