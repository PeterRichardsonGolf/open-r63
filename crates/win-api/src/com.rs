//! Host-implemented COM objects (DirectInput, Direct3D 8).
//!
//! An object is a guest block `[vtable ptr][refcount][data…]`. Each interface's vtable is an
//! array of host-function thunks, built once per interface. Methods are stdcall with `this` as
//! the first argument.

use x86_jit::{ExecError, HostFn, HostRet, Machine};

use crate::{alloc_guest, heap, state, state_mut};

const E_NOINTERFACE: u32 = 0x8000_4002;

/// Creates an object of interface `iface` whose vtable is `methods` (in vtable order, starting
/// with `QueryInterface`, `AddRef`, `Release`). A `None` method is a named trap
/// (`com:<iface>!<method>`). `data_size` bytes of zeroed per-object data
/// follow the header; see [`object_data`]. The reference count starts at 1.
pub fn new_object(
    m: &mut Machine,
    iface: &'static str,
    methods: &[(&'static str, Option<HostFn>)],
    data_size: u32,
) -> Result<u32, ExecError> {
    let vtbl = match state(m).com_vtables.get(iface) {
        Some(&v) => v,
        None => {
            let dll = format!("com:{iface}");
            let thunks: Vec<u8> = methods
                .iter()
                .flat_map(|&(name, f)| {
                    match f {
                        Some(f) => m.register_host(&dll, name, f),
                        None => m.thunk_for(&dll, name),
                    }
                    .to_le_bytes()
                })
                .collect();
            let v = alloc_guest(m, &thunks)?;
            state_mut(m).com_vtables.insert(iface, v);
            v
        }
    };
    let mut block = vec![0u8; 8 + data_size as usize];
    block[..4].copy_from_slice(&vtbl.to_le_bytes());
    block[4..8].copy_from_slice(&1u32.to_le_bytes());
    alloc_guest(m, &block)
}

/// Address of an object's data area.
pub fn object_data(this: u32) -> u32 {
    this + 8
}

/// `ULONG AddRef(this)`
pub fn add_ref(m: &mut Machine) -> Result<HostRet, ExecError> {
    let this = m.arg(0)?;
    let n = m.mem().read_u32(this + 4)?.wrapping_add(1);
    m.mem_mut().write_u32(this + 4, n)?;
    m.set_eax(n);
    Ok(HostRet::RetN(4))
}

/// `ULONG Release(this)`: frees the object when the count reaches zero.
pub fn release(m: &mut Machine) -> Result<HostRet, ExecError> {
    let this = m.arg(0)?;
    let n = m.mem().read_u32(this + 4)?.saturating_sub(1);
    m.mem_mut().write_u32(this + 4, n)?;
    if n == 0 {
        let h = state(m).heaps.process;
        let _ = heap::free(m, h, this);
    }
    m.set_eax(n);
    Ok(HostRet::RetN(4))
}

/// `HRESULT QueryInterface(this, REFIID, void**)` for objects that expose no other interface.
pub fn no_interface(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(2)?;
    if out != 0 {
        m.mem_mut().write_u32(out, 0)?;
    }
    m.set_eax(E_NOINTERFACE);
    Ok(HostRet::RetN(12))
}
