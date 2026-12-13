//! The guest's millisecond clock (`GetTickCount`, `timeGetTime`) as native guest code.
//!
//! Under a virtual clock (`RS3_FIXED_FPS` runs) every read advances the clock a nanosecond, and
//! Core's start-up calibration spins on `timeGetTime` for 3 x 200 ms of it: 600 million reads. A
//! crossing per read costs minutes there, so native mode keeps the clock's cells in guest memory
//! ([`CLOCK_CELLS`], see `x87.rs`) and this stub reads and advances them natively, exactly as
//! `guest_ns` does (one read, one nanosecond; a read past the frame's allowance counted). With the
//! host's clock (play) it jumps to the host function.

use iced_x86::code_asm::*;

use super::run::CTX_PAGE;

/// Where native mode keeps the virtual clock's cells (in the context block's page).
pub(crate) const CLOCK_CELLS: u32 = CTX_PAGE + 0x800;
const NS: u32 = CLOCK_CELLS;
const READS: u32 = CLOCK_CELLS + 8;
const CAP: u32 = CLOCK_CELLS + 16;
const OVERRUNS: u32 = CLOCK_CELLS + 32;
/// `UPTIME_MS` of win-api's clock: the tick count at guest-clock zero.
const UPTIME_MS: u32 = 10_000_000;

const _: () = {
    use crate::x87::VirtualClockCells as C;
    assert!(std::mem::offset_of!(C, ns) == 0);
    assert!(std::mem::offset_of!(C, reads) == 8);
    assert!(std::mem::offset_of!(C, cap) == 16);
    assert!(std::mem::offset_of!(C, overruns) == 32);
};

/// The stub's bytes for address `at`; `host` is the host function's thunk (the host clock's
/// path). stdcall, no arguments; EAX the milliseconds; ECX and EDX clobbered (as the API may).
pub fn tick_stub(at: u32, host: u32) -> Vec<u8> {
    let mut a = CodeAssembler::new(32).expect("32-bit assembler");
    let mut virt = a.create_label();
    let mut no_over = a.create_label();
    let mut host_path = a.create_label();
    a.cmp(dword_ptr(NS + 4), -1).unwrap();
    a.jne(virt).unwrap();
    a.cmp(dword_ptr(NS), -1).unwrap();
    a.je(host_path).unwrap();
    a.set_label(&mut virt).unwrap();
    a.push(ebx).unwrap();
    // off = reads++ (one nanosecond a read; a frame's reads stay below 2^32).
    a.mov(ecx, 1).unwrap();
    a.lock().xadd(dword_ptr(READS), ecx).unwrap();
    // A read past the frame's allowance is counted (cap's high word set: no allowance).
    a.cmp(dword_ptr(CAP + 4), 0).unwrap();
    a.jne(no_over).unwrap();
    a.cmp(ecx, dword_ptr(CAP)).unwrap();
    a.jbe(no_over).unwrap();
    a.lock().add(dword_ptr(OVERRUNS), 1).unwrap();
    a.set_label(&mut no_over).unwrap();
    // ns = base + off; ms = ns / 10^6 in two 64/32 steps, plus the uptime.
    a.mov(eax, dword_ptr(NS)).unwrap();
    a.mov(edx, dword_ptr(NS + 4)).unwrap();
    a.add(eax, ecx).unwrap();
    a.adc(edx, 0).unwrap();
    a.mov(ecx, 1_000_000).unwrap();
    a.mov(ebx, eax).unwrap();
    a.mov(eax, edx).unwrap();
    a.xor(edx, edx).unwrap();
    a.div(ecx).unwrap();
    a.mov(eax, ebx).unwrap();
    a.div(ecx).unwrap();
    a.add(eax, UPTIME_MS).unwrap();
    a.pop(ebx).unwrap();
    a.ret().unwrap();
    a.set_label(&mut host_path).unwrap();
    a.jmp(u64::from(host)).unwrap();
    a.assemble(u64::from(at)).expect("assemble the tick stub")
}
