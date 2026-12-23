//! The native-execution stub page and context block (Linux x86-64).
//!
//! Everything sits below 4 GiB at fixed guest addresses inside identity guest memory:
//!
//! - **Thunk slots** `THUNK_BASE + 16*i` (and the sentinel at `SENTINEL_RET`): each is
//!   `mov dword [ctx.exit_eip], <slot address>; jmp common_exit` (15 bytes). It touches no register
//!   and no flag, so the guest state at the crossing is exactly the state at the call.
//! - **`common_exit`** (32-bit): stores EAX..EDI, ESP, EFLAGS, the guest x87 control word and
//!   MXCSR into the context block, loads the host's, and far-returns to `landing` (CS 0x33).
//! - **`landing`** (64-bit): restores the host RSP, clean flags (0x202) and the FS base, and
//!   returns from `enter`.
//! - **`enter`** (64-bit, `extern "C" fn()`): saves the callee-saved registers, RSP, the FS base
//!   and the host x87 control word and MXCSR, then far-returns into `resume` (CS 0x23).
//! - **`resume`** (32-bit): loads the guest control word, MXCSR, a pending float return (ST(0)),
//!   ESP, EFLAGS and EAX..EDI from the context block and jumps to its EIP.
//!
//! The context block layout is [`Ctx`]; the stubs address its fields absolutely.

use iced_x86::code_asm::*;

/// `__USER32_CS` and `__USER_CS`.
pub(crate) const USER32_CS: u32 = 0x23;
pub(crate) const USER_CS: u32 = 0x33;

/// The context block, shared by the stubs and the host side. `repr(C)`: the stubs use the
/// offsets of [`Ctx::OFFSETS`].
#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Ctx {
    /// Host RSP while the guest runs (one level; the nesting stack lives on the host side).
    pub host_rsp: u64,
    /// Host FS base, restored with `wrfsbase` on the way out.
    pub host_fsbase: u64,
    /// Guest EAX, ECX, EDX, EBX, ESP, EBP, ESI, EDI (the `Cpu::gpr` order).
    pub gpr: [u32; 8],
    pub eflags: u32,
    /// Where `resume` jumps.
    pub eip: u32,
    /// The thunk slot (or sentinel) the guest left through.
    pub exit_eip: u32,
    pub guest_cw: u16,
    pub host_cw: u16,
    pub guest_mxcsr: u32,
    pub host_mxcsr: u32,
    /// The guest FS selector loaded by `resume` (0: leave FS alone).
    pub fs_sel: u32,
    /// A guest fault, filled by the signal handler (`exit_eip` is then `FAULT_EXIT` and `eip`
    /// the faulting instruction).
    pub fault_sig: u32,
    pub fault_trap: u32,
    pub fault_err: u32,
    pub fault_addr: u32,
    /// Non-zero: `resume` pushes [`Ctx::fret`] onto the x87 stack before jumping (a host function
    /// returned a float in ST(0)), then clears it.
    pub fret_pending: u32,
    /// The float a host function returned.
    pub fret: f64,
    /// The guest's x87 status word at the last exit (its TOP should be 0 at a call).
    pub guest_sw: u32,
}

/// Field offsets in [`Ctx`].
pub(crate) mod off {
    pub const HOST_RSP: u32 = 0;
    pub const HOST_FSBASE: u32 = 8;
    pub const GPR: u32 = 16;
    pub const EFLAGS: u32 = 48;
    pub const EIP: u32 = 52;
    pub const EXIT_EIP: u32 = 56;
    pub const GUEST_CW: u32 = 60;
    pub const HOST_CW: u32 = 62;
    pub const GUEST_MXCSR: u32 = 64;
    pub const HOST_MXCSR: u32 = 68;
    pub const FS_SEL: u32 = 72;
    pub const FRET_PENDING: u32 = 92;
    pub const FRET: u32 = 96;
    pub const GUEST_SW: u32 = 104;
}

const _: () = {
    assert!(std::mem::offset_of!(Ctx, host_fsbase) == off::HOST_FSBASE as usize);
    assert!(std::mem::offset_of!(Ctx, gpr) == off::GPR as usize);
    assert!(std::mem::offset_of!(Ctx, eflags) == off::EFLAGS as usize);
    assert!(std::mem::offset_of!(Ctx, eip) == off::EIP as usize);
    assert!(std::mem::offset_of!(Ctx, exit_eip) == off::EXIT_EIP as usize);
    assert!(std::mem::offset_of!(Ctx, guest_cw) == off::GUEST_CW as usize);
    assert!(std::mem::offset_of!(Ctx, host_cw) == off::HOST_CW as usize);
    assert!(std::mem::offset_of!(Ctx, guest_mxcsr) == off::GUEST_MXCSR as usize);
    assert!(std::mem::offset_of!(Ctx, host_mxcsr) == off::HOST_MXCSR as usize);
    assert!(std::mem::offset_of!(Ctx, fs_sel) == off::FS_SEL as usize);
    assert!(std::mem::offset_of!(Ctx, fret_pending) == off::FRET_PENDING as usize);
    assert!(std::mem::offset_of!(Ctx, fret) == off::FRET as usize);
    assert!(std::mem::offset_of!(Ctx, guest_sw) == off::GUEST_SW as usize);
};

/// Addresses of the routines in the stub page.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stubs {
    pub enter: u32,
    pub common_exit: u32,
    pub landing: u32,
}

/// Bytes of one thunk slot: `mov dword [ctx.exit_eip], slot; jmp common_exit`.
pub(crate) fn slot(slot_addr: u32, ctx: u32, common_exit: u32) -> Vec<u8> {
    let mut a = CodeAssembler::new(32).expect("32-bit assembler");
    a.mov(dword_ptr(ctx + off::EXIT_EIP), slot_addr)
        .expect("asm");
    a.jmp(u64::from(common_exit)).expect("asm");
    let b = a.assemble(u64::from(slot_addr)).expect("assemble slot");
    debug_assert!(b.len() <= 16, "thunk slot is {} bytes", b.len());
    b
}

/// Assembles `common_exit`, `landing`, `enter` and `resume` at `page` (one 4 KiB page, below
/// 4 GiB). Returns the page's bytes and the routine addresses.
pub(crate) fn page(page: u32, ctx: u32) -> (Vec<u8>, Stubs) {
    const COMMON_EXIT: u32 = 0x000;
    const LANDING: u32 = 0x200;
    const ENTER: u32 = 0x400;
    const RESUME: u32 = 0x600;
    let f = |o: u32| ctx + o;
    let gpr = |i: u32| ctx + off::GPR + 4 * i;

    // common_exit (32-bit). Store every GPR first (ESP as it is at the slot: pointing at the
    // return address), then the flags with one push, which writes below the saved ESP.
    let mut a = CodeAssembler::new(32).unwrap();
    a.mov(dword_ptr(gpr(0)), eax).unwrap();
    a.mov(dword_ptr(gpr(1)), ecx).unwrap();
    a.mov(dword_ptr(gpr(2)), edx).unwrap();
    a.mov(dword_ptr(gpr(3)), ebx).unwrap();
    a.mov(dword_ptr(gpr(4)), esp).unwrap();
    a.mov(dword_ptr(gpr(5)), ebp).unwrap();
    a.mov(dword_ptr(gpr(6)), esi).unwrap();
    a.mov(dword_ptr(gpr(7)), edi).unwrap();
    a.pushfd().unwrap();
    a.pop(dword_ptr(f(off::EFLAGS))).unwrap();
    a.fnstcw(word_ptr(f(off::GUEST_CW))).unwrap();
    a.fnstsw(word_ptr(f(off::GUEST_SW))).unwrap();
    a.stmxcsr(dword_ptr(f(off::GUEST_MXCSR))).unwrap();
    a.fldcw(word_ptr(f(off::HOST_CW))).unwrap();
    a.ldmxcsr(dword_ptr(f(off::HOST_MXCSR))).unwrap();
    a.push(USER_CS).unwrap();
    a.push(page + LANDING).unwrap();
    a.retf().unwrap();
    let common_exit = a.assemble(u64::from(page + COMMON_EXIT)).unwrap();

    // landing (64-bit): host RSP and FS base back, callee-saved registers, return from `enter`.
    let mut a = CodeAssembler::new(64).unwrap();
    a.mov(rax, u64::from(ctx)).unwrap();
    a.mov(rsp, qword_ptr(rax + off::HOST_RSP as i32)).unwrap();
    // Host code gets clean flags: the guest's DF (or AC) must never reach Rust.
    a.push(0x202).unwrap();
    a.popfq().unwrap();
    a.mov(rcx, qword_ptr(rax + off::HOST_FSBASE as i32))
        .unwrap();
    a.wrfsbase(rcx).unwrap();
    a.pop(r15).unwrap();
    a.pop(r14).unwrap();
    a.pop(r13).unwrap();
    a.pop(r12).unwrap();
    a.pop(rbp).unwrap();
    a.pop(rbx).unwrap();
    a.ret().unwrap();
    let landing = a.assemble(u64::from(page + LANDING)).unwrap();

    // enter (64-bit, extern "C" fn()): save the host side, far-return into `resume`.
    let mut a = CodeAssembler::new(64).unwrap();
    a.push(rbx).unwrap();
    a.push(rbp).unwrap();
    a.push(r12).unwrap();
    a.push(r13).unwrap();
    a.push(r14).unwrap();
    a.push(r15).unwrap();
    a.mov(rax, u64::from(ctx)).unwrap();
    a.mov(qword_ptr(rax + off::HOST_RSP as i32), rsp).unwrap();
    a.rdfsbase(rcx).unwrap();
    a.mov(qword_ptr(rax + off::HOST_FSBASE as i32), rcx)
        .unwrap();
    a.fnstcw(word_ptr(rax + off::HOST_CW as i32)).unwrap();
    a.stmxcsr(dword_ptr(rax + off::HOST_MXCSR as i32)).unwrap();
    // Push CS and RIP through a register: `push imm32` sign-extends, and a stub at 0xFFFFFxxx
    // would become a non-canonical RIP the far return refuses.
    a.mov(eax, USER32_CS).unwrap();
    a.push(rax).unwrap();
    a.mov(eax, page + RESUME).unwrap();
    a.push(rax).unwrap();
    a.db(&[0x48, 0xCB]).unwrap(); // retfq
    let enter = a.assemble(u64::from(page + ENTER)).unwrap();

    // resume (32-bit): FS (when set), the guest FP modes, ESP, flags, the GPRs, then EIP.
    let mut a = CodeAssembler::new(32).unwrap();
    let mut no_fs = a.create_label();
    a.mov(eax, dword_ptr(f(off::FS_SEL))).unwrap();
    a.test(eax, eax).unwrap();
    a.jz(no_fs).unwrap();
    a.mov(fs, ax).unwrap();
    a.set_label(&mut no_fs).unwrap();
    a.fldcw(word_ptr(f(off::GUEST_CW))).unwrap();
    a.ldmxcsr(dword_ptr(f(off::GUEST_MXCSR))).unwrap();
    // A host function's float return: ST(0), loaded under the guest's control word.
    let mut no_fret = a.create_label();
    a.cmp(dword_ptr(f(off::FRET_PENDING)), 0).unwrap();
    a.je(no_fret).unwrap();
    a.fld(qword_ptr(f(off::FRET))).unwrap();
    a.mov(dword_ptr(f(off::FRET_PENDING)), 0).unwrap();
    a.set_label(&mut no_fret).unwrap();
    a.mov(esp, dword_ptr(gpr(4))).unwrap();
    a.push(dword_ptr(f(off::EFLAGS))).unwrap();
    a.popfd().unwrap();
    a.mov(eax, dword_ptr(gpr(0))).unwrap();
    a.mov(ecx, dword_ptr(gpr(1))).unwrap();
    a.mov(edx, dword_ptr(gpr(2))).unwrap();
    a.mov(ebx, dword_ptr(gpr(3))).unwrap();
    a.mov(ebp, dword_ptr(gpr(5))).unwrap();
    a.mov(esi, dword_ptr(gpr(6))).unwrap();
    a.mov(edi, dword_ptr(gpr(7))).unwrap();
    a.jmp(dword_ptr(f(off::EIP))).unwrap();
    let resume = a.assemble(u64::from(page + RESUME)).unwrap();

    let mut bytes = vec![0xCC; 0x1000];
    for (o, b) in [
        (COMMON_EXIT, common_exit),
        (LANDING, landing),
        (ENTER, enter),
        (RESUME, resume),
    ] {
        assert!(b.len() <= 0x200, "stub at {o:#x} is {} bytes", b.len());
        bytes[o as usize..o as usize + b.len()].copy_from_slice(&b);
    }
    (
        bytes,
        Stubs {
            enter: page + ENTER,
            common_exit: page + COMMON_EXIT,
            landing: page + LANDING,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::super::run::{CTX_PAGE, STUB_PAGE};
    use super::*;

    /// 64-bit FNV-1a.
    fn fnv(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xCBF2_9CE4_8422_2325, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01B3)
        })
    }

    /// The bytes that run on Linux, as recorded before the stubs learned about another system.
    #[test]
    fn the_linux_stub_page_keeps_its_bytes() {
        let (bytes, stubs) = page(STUB_PAGE, CTX_PAGE);
        assert_eq!(bytes.len(), 0x1000);
        assert_eq!(
            (stubs.common_exit, stubs.landing, stubs.enter),
            (STUB_PAGE, STUB_PAGE + 0x200, STUB_PAGE + 0x400)
        );
        // common_exit, landing, enter, resume: each ends where the page's 0xCC filling starts.
        let lens = [0x000, 0x200, 0x400, 0x600].map(|at| {
            let part: &[u8] = &bytes[at..at + 0x200];
            part.iter()
                .rposition(|&b| b != 0xCC)
                .map_or(0, |last| last + 1)
        });
        let slot = slot(crate::THUNK_BASE, CTX_PAGE, stubs.common_exit);
        assert_eq!(
            (lens, fnv(&bytes), slot.len(), fnv(&slot)),
            (
                [94, 39, 53, 110],
                0x75D6_BBFA_7C0B_9011,
                15,
                0x6B73_3379_8716_4458
            )
        );
    }
}
