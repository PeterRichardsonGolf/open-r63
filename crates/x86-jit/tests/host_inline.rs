//! Hosted calls run from the native dispatch loop: a guest loop of host calls does not leave
//! translated code for each one, and errors, panics and nested guest calls still behave.

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, HostRet, Machine};

const CODE: u32 = 0x0040_0000;

fn double(m: &mut Machine) -> Result<HostRet, ExecError> {
    let x = m.arg(0)?;
    if x == 0xDEAD {
        return Err(ExecError::Host("boom".into()));
    }
    if x == 0xBAD {
        panic!("host panic");
    }
    m.set_eax(x.wrapping_mul(2));
    Ok(HostRet::RetN(4))
}

/// Doubles through a nested guest call (guest code at CODE + 0x800 adds its argument twice).
fn double_in_guest(m: &mut Machine) -> Result<HostRet, ExecError> {
    let x = m.arg(0)?;
    let r = m.call(CODE + 0x800, &[x])?;
    m.set_eax(r);
    Ok(HostRet::RetN(4))
}

/// A machine whose guest function at CODE calls `host` for edi = n..1 and returns the sum.
fn setup(host: x86_jit::HostFn, n: u32, poison: Option<(u32, u32)>) -> (Machine, u32) {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1000, Prot::RX).unwrap();
    let mut m = Machine::new(mem).unwrap();
    let thunk = m.register_host("host.dll", "f", host);
    let mut a = CodeAssembler::new(32).unwrap();
    let mut top = a.create_label();
    a.push(esi).unwrap();
    a.push(edi).unwrap();
    a.xor(esi, esi).unwrap();
    a.mov(edi, n).unwrap();
    a.set_label(&mut top).unwrap();
    a.mov(ecx, edi).unwrap();
    if let Some((at, val)) = poison {
        // On iteration `at`, pass `val` instead.
        let mut skip = a.create_label();
        a.cmp(edi, at).unwrap();
        a.jne(skip).unwrap();
        a.mov(ecx, val).unwrap();
        a.set_label(&mut skip).unwrap();
    }
    a.push(ecx).unwrap();
    a.mov(eax, thunk).unwrap();
    a.call(eax).unwrap();
    a.add(esi, eax).unwrap();
    a.dec(edi).unwrap();
    a.jnz(top).unwrap();
    a.mov(eax, esi).unwrap();
    a.pop(edi).unwrap();
    a.pop(esi).unwrap();
    a.ret().unwrap();
    let code = a.assemble(u64::from(CODE)).unwrap();
    let mut b = CodeAssembler::new(32).unwrap();
    b.mov(eax, dword_ptr(esp + 4)).unwrap();
    b.add(eax, eax).unwrap();
    b.ret().unwrap();
    let helper = b.assemble(u64::from(CODE + 0x800)).unwrap();
    m.mem_mut().write_bytes(CODE, &code).unwrap();
    m.mem_mut().write_bytes(CODE + 0x800, &helper).unwrap();
    (m, CODE)
}

#[test]
fn host_calls_in_a_loop_run_without_reentering() {
    let (mut m, f) = setup(double, 1000, None);
    let before = m.enters;
    assert_eq!(m.call(f, &[]).unwrap(), 1000 * 1001);
    let entered = m.enters - before;
    assert!(entered < 100, "{entered} entries for 1000 host calls");
}

#[test]
fn a_host_error_comes_back_as_the_error() {
    let (mut m, f) = setup(double, 10, Some((5, 0xDEAD)));
    let e = m.call(f, &[]).unwrap_err();
    assert!(e.to_string().contains("boom"), "{e}");
}

#[test]
fn a_host_function_can_run_guest_code() {
    let (mut m, f) = setup(double_in_guest, 50, None);
    assert_eq!(m.call(f, &[]).unwrap(), 50 * 51);
    // And the machine still works afterwards.
    assert_eq!(m.call(f, &[]).unwrap(), 50 * 51);
}

#[test]
fn a_panicking_host_function_panics_the_caller() {
    let (mut m, f) = setup(double, 10, Some((3, 0xBAD)));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| m.call(f, &[])));
    let p = r.unwrap_err();
    let msg = p.downcast_ref::<&str>().copied().unwrap_or("");
    assert_eq!(msg, "host panic");
}
