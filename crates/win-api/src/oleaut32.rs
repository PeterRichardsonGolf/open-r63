//! oleaut32.dll: BSTRs and VARIANT basics (R6GameService imports these by ordinal). BSTRs
//! live on the process heap: a 4-byte byte-length prefix, UTF-16 data, a NUL.

use x86_jit::{ExecError, HostRet, Machine};

use crate::{Entry, heap, state};

const O: &str = "oleaut32.dll";
const VT_BSTR: u16 = 8;

/// Each function under its ordinal (as imported) and its name (for `GetProcAddress`).
pub(crate) const FUNCTIONS: &[Entry] = &[
    (O, "#2", sys_alloc_string),
    (O, "SysAllocString", sys_alloc_string),
    (O, "#4", sys_alloc_string_len),
    (O, "SysAllocStringLen", sys_alloc_string_len),
    (O, "#5", sys_realloc_string_len),
    (O, "SysReAllocStringLen", sys_realloc_string_len),
    (O, "#6", sys_free_string),
    (O, "SysFreeString", sys_free_string),
    (O, "#7", sys_string_len),
    (O, "SysStringLen", sys_string_len),
    (O, "#8", variant_init),
    (O, "VariantInit", variant_init),
    (O, "#9", variant_clear),
    (O, "VariantClear", variant_clear),
];

fn ret(m: &mut Machine, v: u32, args: u32) -> Result<HostRet, ExecError> {
    m.set_eax(v);
    Ok(HostRet::RetN(4 * args))
}

/// A new BSTR of `len` characters, copied from `src` when it is not NULL.
fn alloc_bstr(m: &mut Machine, src: u32, len: u32) -> Result<u32, ExecError> {
    let h = state(m).heaps.process;
    let bytes = len
        .checked_mul(2)
        .ok_or_else(|| ExecError::Host("BSTR too long".into()))?;
    let Ok(block) = heap::alloc(m, h, bytes + 6, false) else {
        return Ok(0);
    };
    let mut data = vec![0u8; bytes as usize];
    if src != 0 {
        m.mem().read_bytes(src, &mut data)?;
    }
    let mem = m.mem_mut();
    mem.write_u32(block, bytes)?;
    mem.write_bytes(block + 4, &data)?;
    mem.write_u16(block + 4 + bytes, 0)?;
    Ok(block + 4)
}

fn free_bstr(m: &mut Machine, b: u32) {
    if b != 0 {
        let h = state(m).heaps.process;
        let _ = heap::free(m, h, b - 4);
    }
}

fn wcslen(m: &Machine, p: u32) -> Result<u32, ExecError> {
    let mut n = 0;
    while m.mem().read_u16(p + 2 * n)? != 0 {
        n += 1;
    }
    Ok(n)
}

/// `BSTR SysAllocString(const OLECHAR*)`
fn sys_alloc_string(m: &mut Machine) -> Result<HostRet, ExecError> {
    let src = m.arg(0)?;
    let b = if src == 0 {
        0
    } else {
        let n = wcslen(m, src)?;
        alloc_bstr(m, src, n)?
    };
    ret(m, b, 1)
}

/// `BSTR SysAllocStringLen(const OLECHAR*, UINT)`
fn sys_alloc_string_len(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (src, len) = (m.arg(0)?, m.arg(1)?);
    let b = alloc_bstr(m, src, len)?;
    ret(m, b, 2)
}

/// `INT SysReAllocStringLen(BSTR*, const OLECHAR*, UINT)`
fn sys_realloc_string_len(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (pb, src, len) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let old = m.mem().read_u32(pb)?;
    let b = alloc_bstr(m, src, len)?;
    if b == 0 {
        return ret(m, 0, 3);
    }
    free_bstr(m, old);
    m.mem_mut().write_u32(pb, b)?;
    ret(m, 1, 3)
}

/// `void SysFreeString(BSTR)`
fn sys_free_string(m: &mut Machine) -> Result<HostRet, ExecError> {
    let b = m.arg(0)?;
    free_bstr(m, b);
    Ok(HostRet::RetN(4))
}

/// `UINT SysStringLen(BSTR)`: characters, from the length prefix.
fn sys_string_len(m: &mut Machine) -> Result<HostRet, ExecError> {
    let b = m.arg(0)?;
    let n = if b == 0 {
        0
    } else {
        m.mem().read_u32(b - 4)? / 2
    };
    ret(m, n, 1)
}

/// `void VariantInit(VARIANT*)`: `VT_EMPTY`.
fn variant_init(m: &mut Machine) -> Result<HostRet, ExecError> {
    let v = m.arg(0)?;
    m.mem_mut().write_u16(v, 0)?;
    Ok(HostRet::RetN(4))
}

/// `HRESULT VariantClear(VARIANT*)`: frees a BSTR payload; other payloads hold no memory we
/// own. Leaves `VT_EMPTY`.
fn variant_clear(m: &mut Machine) -> Result<HostRet, ExecError> {
    let v = m.arg(0)?;
    if m.mem().read_u16(v)? == VT_BSTR {
        let b = m.mem().read_u32(v + 8)?;
        free_bstr(m, b);
    }
    m.mem_mut().write_u16(v, 0)?;
    ret(m, 0, 1)
}
