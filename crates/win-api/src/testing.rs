//! Test helpers: guest strings and calling hosted functions through real stdcall stubs.

use guest_mem::Prot;
use x86_jit::{ExecError, Machine};

const SCRATCH_SIZE: u32 = 0x10_0000;

struct Scratch {
    next: u32,
    end: u32,
}

/// Copies `bytes` into a scratch region of guest memory (mapped RWX on first use).
pub fn scratch(m: &mut Machine, bytes: &[u8]) -> u32 {
    if m.ext::<Scratch>().is_none() {
        let base = m
            .mem()
            .find_free(SCRATCH_SIZE, 0x1_0000, 0x3000_0000)
            .expect("room for scratch");
        m.mem_mut().map(base, SCRATCH_SIZE, Prot::RWX).unwrap();
        m.set_ext(Scratch {
            next: base,
            end: base + SCRATCH_SIZE,
        });
    }
    let s = m.ext_mut::<Scratch>().unwrap();
    let at = s.next;
    s.next = (at + bytes.len() as u32 + 15) & !15;
    assert!(s.next <= s.end, "test scratch exhausted");
    m.mem_mut().write_bytes(at, bytes).unwrap();
    at
}

/// A NUL-terminated UTF-16 copy of `s` in guest memory.
pub fn guest_wstr(m: &mut Machine, s: &str) -> u32 {
    let b: Vec<u8> = s
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    scratch(m, &b)
}

/// A NUL-terminated ANSI copy of `s` (ASCII only) in guest memory.
pub fn guest_str(m: &mut Machine, s: &str) -> u32 {
    assert!(s.is_ascii());
    let mut b = s.as_bytes().to_vec();
    b.push(0);
    scratch(m, &b)
}

/// Calls `dll!name` from guest code as `push args (right to left); call thunk` and returns EAX.
/// Panics if the callee popped the wrong number of argument bytes (a wrong stdcall `RetN`).
pub fn stdcall(m: &mut Machine, dll: &str, name: &str, args: &[u32]) -> Result<u32, ExecError> {
    invoke(m, dll, name, args, true)
}

/// Like [`stdcall`] for a cdecl callee: panics if it popped any argument bytes.
pub fn cdecl(m: &mut Machine, dll: &str, name: &str, args: &[u32]) -> Result<u32, ExecError> {
    invoke(m, dll, name, args, false)
}

fn invoke(
    m: &mut Machine,
    dll: &str,
    name: &str,
    args: &[u32],
    callee_pops: bool,
) -> Result<u32, ExecError> {
    // Guest code where imports bind to guest code (see `Machine::set_guest_stub`).
    let thunk = m
        .guest_stub(dll, name)
        .unwrap_or_else(|| m.thunk_for(dll, name));
    let mut code = Vec::new();
    for &a in args.iter().rev() {
        code.push(0x68); // push imm32
        code.extend(a.to_le_bytes());
    }
    let call_at = code.len();
    code.extend([0xE8, 0, 0, 0, 0]); // call rel32
    code.extend([0x89, 0xE1]); // mov ecx, esp
    if !callee_pops {
        code.extend([0x81, 0xC4]); // add esp, imm32: the caller cleans up
        code.extend((4 * args.len() as u32).to_le_bytes());
    }
    code.push(0xC3); // ret
    let stub = scratch(m, &code);
    let next = stub + call_at as u32 + 5;
    m.mem_mut()
        .write_u32(stub + call_at as u32 + 1, thunk.wrapping_sub(next))
        .unwrap();
    let esp0 = m.cpu().gpr[4];
    let eax = m.call(stub, &[])?;
    let ecx = m.cpu().gpr[1];
    let want = if callee_pops {
        4 * args.len() as i64
    } else {
        0
    };
    let popped = i64::from(ecx) - i64::from(esp0 - 4 - 4 * args.len() as u32);
    assert_eq!(
        popped, want,
        "{dll}!{name}: callee popped {popped} argument bytes, expected {want}",
    );
    Ok(eax)
}

/// The main guest thread's id.
pub fn main_tid(m: &Machine) -> u32 {
    crate::state(m).threads.main_tid()
}

/// How often the scheduler has switched guest threads.
pub fn thread_switches(m: &Machine) -> u64 {
    crate::state(m).threads.switches
}
