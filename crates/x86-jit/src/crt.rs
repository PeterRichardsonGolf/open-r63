//! Fallback host-side shims for `msvcr71.dll`, used only when the real `msvcr71.dll` is not
//! provided (R1 mode), plus [`load_and_init`].
//!
//! R1 policy ("first unimplemented call"): only functions a trap has actually named are
//! implemented here; everything else stays a trap thunk that reports `dll!name`.

use guest_mem::Prot;
use pe_loader::LoadedImage;

use crate::{ExecError, HostRet, Machine};

/// Guest heap for `malloc` & co: 64 MiB at `0x2000_0000`. Bump allocation with a 16-byte
/// header holding the block size (needed by `realloc`); `free` does not reclaim in R1.
pub const HEAP_BASE: u32 = 0x2000_0000;
pub const HEAP_SIZE: u32 = 0x0400_0000;
const HDR: u32 = 16;

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn wide_compare_semantics() {
        assert_eq!(wcscmp_impl(&w("abc"), &w("abc"), None, false), 0);
        assert!(wcscmp_impl(&w("None"), &w("none"), None, false) < 0);
        assert_eq!(wcscmp_impl(&w("None"), &w("none"), None, true), 0);
        assert_eq!(
            wcscmp_impl(&w("Engine.Actor"), &w("engine"), Some(4), true),
            0
        );
        assert!(wcscmp_impl(&w("Engine"), &w("Engine.Actor"), None, true) < 0);
    }
}

#[derive(Debug, Default)]
pub struct CrtState {
    heap_next: u32,
    pub heap_bytes: u64,
}

impl Machine {
    /// 32-bit stack argument `n` of the current host call (cdecl/stdcall: `[esp + 4 + 4n]`).
    pub fn arg(&self, n: u32) -> Result<u32, ExecError> {
        Ok(self
            .mem()
            .read_u32(self.cpu().gpr[crate::cpu::ESP].wrapping_add(4 + 4 * n))?)
    }

    /// 64-bit float stack argument starting at 32-bit slot `n`.
    pub fn arg_f64(&self, n: u32) -> Result<f64, ExecError> {
        Ok(self
            .mem()
            .read_f64(self.cpu().gpr[crate::cpu::ESP].wrapping_add(4 + 4 * n))?)
    }

    pub fn set_eax(&mut self, v: u32) {
        self.cpu_mut().gpr[crate::cpu::EAX] = v;
    }

    /// Pushes `v` onto the x87 stack (float return values).
    pub fn fpu_push(&mut self, v: f64) {
        let f = &mut self.cpu_mut().fpu;
        f.top = f.top.wrapping_sub(1) & 7;
        f.st[usize::from(f.top)] = v;
        f.tag &= !(1 << f.top);
    }

    /// Pops the x87 stack (what a caller's `fstp` does after a float return).
    pub fn fpu_pop(&mut self) {
        let f = &mut self.cpu_mut().fpu;
        f.tag |= 1 << f.top;
        f.top = (f.top + 1) & 7;
    }

    /// Allocates `size` bytes of zeroed guest heap, 16-byte aligned.
    pub fn heap_alloc(&mut self, size: u32) -> Result<u32, ExecError> {
        if self.crt.heap_next == 0 {
            return Err(ExecError::Host(
                "guest heap not installed (call crt::install_fallback_shims)".into(),
            ));
        }
        let total = size
            .checked_add(HDR + 15)
            .ok_or(ExecError::Host("allocation too large".into()))?
            & !15;
        let at = self.crt.heap_next;
        if u64::from(at) + u64::from(total) > u64::from(HEAP_BASE + HEAP_SIZE) {
            return Err(ExecError::Host(format!(
                "guest heap exhausted allocating {size} bytes"
            )));
        }
        self.crt.heap_next = at + total;
        self.crt.heap_bytes += u64::from(total);
        self.mem_mut().write_u32(at, size)?;
        Ok(at + HDR)
    }
}

fn malloc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let size = m.arg(0)?;
    let p = m.heap_alloc(size)?;
    m.set_eax(p);
    Ok(HostRet::Ret)
}

fn calloc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let size = m
        .arg(0)?
        .checked_mul(m.arg(1)?)
        .ok_or(ExecError::Host("calloc overflow".into()))?;
    let p = m.heap_alloc(size)?;
    m.set_eax(p);
    Ok(HostRet::Ret)
}

fn realloc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (old, size) = (m.arg(0)?, m.arg(1)?);
    let p = m.heap_alloc(size)?;
    if old != 0 {
        if !(HEAP_BASE + HDR..HEAP_BASE + HEAP_SIZE).contains(&old) {
            return Err(ExecError::Host(format!(
                "realloc of pointer 0x{old:08x} not from the guest heap"
            )));
        }
        let old_size = m.mem().read_u32(old - HDR)?;
        let mut buf = vec![0u8; old_size.min(size) as usize];
        m.mem().read_bytes(old, &mut buf)?;
        m.mem_mut().write_bytes(p, &buf)?;
    }
    m.set_eax(p);
    Ok(HostRet::Ret)
}

fn free(_m: &mut Machine) -> Result<HostRet, ExecError> {
    Ok(HostRet::Ret)
}

/// `_initterm(begin, end)`: calls every non-null function pointer in `[begin, end)`.
fn initterm(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (begin, end) = (m.arg(0)?, m.arg(1)?);
    let mut p = begin;
    while p < end {
        let f = m.mem().read_u32(p)?;
        if f != 0 {
            m.call(f, &[])?;
        }
        p += 4;
    }
    Ok(HostRet::Ret)
}

/// `_onexit(f)` / `__dllonexit(f, ...)`: registration succeeds (exit-time calls are not run in R1).
fn onexit(m: &mut Machine) -> Result<HostRet, ExecError> {
    let f = m.arg(0)?;
    m.set_eax(f);
    Ok(HostRet::Ret)
}

fn floor(m: &mut Machine) -> Result<HostRet, ExecError> {
    let v = m.arg_f64(0)?;
    m.fpu_push(v.floor());
    Ok(HostRet::Ret)
}

fn ceil(m: &mut Machine) -> Result<HostRet, ExecError> {
    let v = m.arg_f64(0)?;
    m.fpu_push(v.ceil());
    Ok(HostRet::Ret)
}

fn sqrt(m: &mut Machine) -> Result<HostRet, ExecError> {
    let v = m.arg_f64(0)?;
    m.fpu_push(v.sqrt());
    Ok(HostRet::Ret)
}

/// Reads a NUL-terminated UTF-16 string (bounded at 1 MiB characters).
fn wide_at(m: &Machine, mut p: u32) -> Result<Vec<u16>, ExecError> {
    let mut out = Vec::new();
    loop {
        let c = m.mem().read_u16(p)?;
        if c == 0 || out.len() >= 1 << 20 {
            return Ok(out);
        }
        out.push(c);
        p = p.wrapping_add(2);
    }
}

/// The "C" locale `towlower`, which is what msvcr71's `_wcsicmp` uses by default: only A-Z.
fn lower_c(c: u16) -> u16 {
    if (u16::from(b'A')..=u16::from(b'Z')).contains(&c) {
        c + 32
    } else {
        c
    }
}

fn wcscmp_impl(a: &[u16], b: &[u16], n: Option<usize>, fold: bool) -> i32 {
    let len = n.unwrap_or(usize::MAX);
    for k in 0..len {
        let ca = a.get(k).copied().unwrap_or(0);
        let cb = b.get(k).copied().unwrap_or(0);
        let (ca, cb) = if fold {
            (lower_c(ca), lower_c(cb))
        } else {
            (ca, cb)
        };
        if ca != cb {
            return i32::from(ca) - i32::from(cb);
        }
        if ca == 0 {
            return 0;
        }
    }
    0
}

fn wcslen(m: &mut Machine) -> Result<HostRet, ExecError> {
    let n = wide_at(m, m.arg(0)?)?.len() as u32;
    m.set_eax(n);
    Ok(HostRet::Ret)
}

fn wcscmp(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (a, b) = (wide_at(m, m.arg(0)?)?, wide_at(m, m.arg(1)?)?);
    m.set_eax(wcscmp_impl(&a, &b, None, false) as u32);
    Ok(HostRet::Ret)
}

fn wcsicmp(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (a, b) = (wide_at(m, m.arg(0)?)?, wide_at(m, m.arg(1)?)?);
    m.set_eax(wcscmp_impl(&a, &b, None, true) as u32);
    Ok(HostRet::Ret)
}

fn wcsnicmp(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (a, b, n) = (wide_at(m, m.arg(0)?)?, wide_at(m, m.arg(1)?)?, m.arg(2)?);
    m.set_eax(wcscmp_impl(&a, &b, Some(n as usize), true) as u32);
    Ok(HostRet::Ret)
}

fn isnan(m: &mut Machine) -> Result<HostRet, ExecError> {
    let v = m.arg_f64(0)?;
    m.set_eax(u32::from(v.is_nan()));
    Ok(HostRet::Ret)
}

/// Registers every fallback `msvcr71` shim and maps the guest heap. Only for machines that
/// do not load the translated `msvcr71.dll`.
pub fn install_fallback_shims(m: &mut Machine) {
    if m.crt.heap_next == 0 {
        m.mem_mut()
            .map(HEAP_BASE, HEAP_SIZE, Prot::RW)
            .expect("map guest heap");
        m.crt.heap_next = HEAP_BASE;
    }
    let crt: &[(&str, crate::HostFn)] = &[
        ("malloc", malloc),
        ("calloc", calloc),
        ("realloc", realloc),
        ("free", free),
        ("_initterm", initterm),
        ("_onexit", onexit),
        ("__dllonexit", onexit),
        ("floor", floor),
        ("ceil", ceil),
        ("sqrt", sqrt),
        ("wcslen", wcslen),
        ("wcscmp", wcscmp),
        ("_wcsicmp", wcsicmp),
        ("_wcsnicmp", wcsnicmp),
        ("_isnan", isnan),
    ];
    for &(name, f) in crt {
        m.register_host("msvcr71.dll", name, f);
    }
}

/// Imports that are data, not code: the IAT slot gets the address of a guest variable.
/// Consulted only for DLLs that are not loaded modules (fallback mode).
pub(crate) fn data_import(
    m: &mut Machine,
    dll: &str,
    name: &str,
) -> Result<Option<u32>, ExecError> {
    Ok(match (dll, name) {
        ("msvcr71.dll", "_adjust_fdiv") if m.crt.heap_next != 0 => Some(m.heap_alloc(4)?),
        _ => None,
    })
}

/// Loads a PE image through the module linker (see [`crate::link`]) and returns it.
pub fn load_and_init(m: &mut Machine, name: &str, bytes: &[u8]) -> Result<LoadedImage, ExecError> {
    let base = m.load_module(name, bytes)?;
    Ok(m.module(base).expect("just loaded").clone())
}
