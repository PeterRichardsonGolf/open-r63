//! The native-execution stub page and context block (x86-64; [`StubKind`] has what differs by system).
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
//! On Windows, `enter` also saves RDI, RSI, XMM6 and XMM7 (callee-saved there, and the guest uses
//! them) and sets the FS base to the guest's thread block: Windows has no segment selector for it.
//! `landing` restores those registers and leaves FS alone, which 64-bit Windows code does not use.
//! One more routine, **`back_to_32`** (64-bit), takes a fault handler back into 32-bit code:
//! Windows resumes a thread in 64-bit code only.
//!
//! The context block layout is [`Ctx`]; the stubs address its fields absolutely.

use iced_x86::code_asm::*;

/// `__USER32_CS` and `__USER_CS`.
pub(crate) const USER32_CS: u32 = 0x23;
pub(crate) const USER_CS: u32 = 0x33;

/// The system the stubs run on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "each system makes its own kind only")
)]
pub(crate) enum StubKind {
    Linux,
    Windows,
}

/// The context block, shared by the stubs and the host side. `repr(C)`: the stubs use the
/// offsets of [`Ctx::OFFSETS`].
#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Ctx {
    /// Host RSP while the guest runs (one level; the nesting stack lives on the host side).
    pub host_rsp: u64,
    /// Host FS base, restored with `wrfsbase` on the way out (Linux).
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
    /// The guest thread block's address, which `enter` makes the FS base (Windows).
    pub guest_fsbase: u64,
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
    pub const GUEST_FSBASE: u32 = 112;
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
    assert!(std::mem::offset_of!(Ctx, guest_fsbase) == off::GUEST_FSBASE as usize);
};

/// Addresses of the routines in the stub page.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stubs {
    pub enter: u32,
    pub common_exit: u32,
    pub landing: u32,
    /// Only on the Windows page (else 0): expects the FS base in R8 and an `iretq` frame at RSP.
    #[cfg_attr(not(windows), allow(dead_code, reason = "only Windows needs it"))]
    pub back_to_32: u32,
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
/// 4 GiB), and on Windows `back_to_32`. Returns the page's bytes and the routine addresses.
pub(crate) fn page(page: u32, ctx: u32, kind: StubKind) -> (Vec<u8>, Stubs) {
    let windows = kind == StubKind::Windows;
    const COMMON_EXIT: u32 = 0x000;
    const LANDING: u32 = 0x200;
    const ENTER: u32 = 0x400;
    const RESUME: u32 = 0x600;
    const BACK_TO_32: u32 = 0x800;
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

    // landing (64-bit): host RSP and FS base back (Linux), callee-saved registers, return from
    // `enter`.
    let mut a = CodeAssembler::new(64).unwrap();
    a.mov(rax, u64::from(ctx)).unwrap();
    a.mov(rsp, qword_ptr(rax + off::HOST_RSP as i32)).unwrap();
    // Host code gets clean flags: the guest's DF (or AC) must never reach Rust.
    a.push(0x202).unwrap();
    a.popfq().unwrap();
    if windows {
        a.movups(xmm7, xmmword_ptr(rsp + 0x10)).unwrap();
        a.movups(xmm6, xmmword_ptr(rsp)).unwrap();
        a.add(rsp, 0x20).unwrap();
        a.pop(rsi).unwrap();
        a.pop(rdi).unwrap();
    } else {
        a.mov(rcx, qword_ptr(rax + off::HOST_FSBASE as i32))
            .unwrap();
        a.wrfsbase(rcx).unwrap();
    }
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
    if windows {
        a.push(rdi).unwrap();
        a.push(rsi).unwrap();
        a.sub(rsp, 0x20).unwrap();
        a.movups(xmmword_ptr(rsp), xmm6).unwrap();
        a.movups(xmmword_ptr(rsp + 0x10), xmm7).unwrap();
    }
    a.mov(rax, u64::from(ctx)).unwrap();
    a.mov(qword_ptr(rax + off::HOST_RSP as i32), rsp).unwrap();
    if windows {
        // On every entry: a context switch since the last one has dropped it.
        a.mov(rcx, qword_ptr(rax + off::GUEST_FSBASE as i32))
            .unwrap();
        a.wrfsbase(rcx).unwrap();
    } else {
        a.rdfsbase(rcx).unwrap();
        a.mov(qword_ptr(rax + off::HOST_FSBASE as i32), rcx)
            .unwrap();
    }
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

    let mut parts = vec![
        (COMMON_EXIT, common_exit),
        (LANDING, landing),
        (ENTER, enter),
        (RESUME, resume),
    ];
    if windows {
        // back_to_32 (64-bit): the FS base as late as possible, then EIP, CS, EFLAGS, ESP and SS
        // from the frame. R8 does not exist for the guest, and no other register is touched.
        let mut a = CodeAssembler::new(64).unwrap();
        a.wrfsbase(r8).unwrap();
        a.iretq().unwrap();
        parts.push((
            BACK_TO_32,
            a.assemble(u64::from(page + BACK_TO_32)).unwrap(),
        ));
    }

    let mut bytes = vec![0xCC; 0x1000];
    for (o, b) in parts {
        assert!(b.len() <= 0x200, "stub at {o:#x} is {} bytes", b.len());
        bytes[o as usize..o as usize + b.len()].copy_from_slice(&b);
    }
    (
        bytes,
        Stubs {
            enter: page + ENTER,
            common_exit: page + COMMON_EXIT,
            landing: page + LANDING,
            back_to_32: if windows { page + BACK_TO_32 } else { 0 },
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
        let (bytes, stubs) = page(STUB_PAGE, CTX_PAGE, StubKind::Linux);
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

    /// The instructions of the routine at `at` in the page.
    fn routine(bytes: &[u8], at: usize) -> Vec<iced_x86::Instruction> {
        use iced_x86::{Decoder, DecoderOptions, Mnemonic};
        let code = &bytes[at..at + 0x200];
        Decoder::with_ip(64, code, at as u64, DecoderOptions::NONE)
            .into_iter()
            .take_while(|i| i.mnemonic() != Mnemonic::Int3)
            .collect()
    }

    #[test]
    fn the_windows_stubs_save_what_windows_wants() {
        use iced_x86::{Instruction, Mnemonic, Register};
        let (bytes, stubs) = page(STUB_PAGE, CTX_PAGE, StubKind::Windows);
        let enter = routine(&bytes, 0x400);
        let landing = routine(&bytes, 0x200);
        // The registers of `mnemonic`'s first or second operand, in order.
        let regs = |code: &[Instruction], mnemonic: Mnemonic, op: u32| -> Vec<Register> {
            code.iter()
                .filter(|i| i.mnemonic() == mnemonic)
                .map(|i| i.op_register(op))
                .filter(|&r| r != Register::None)
                .collect()
        };
        let mut pushed = regs(&enter, Mnemonic::Push, 0);
        // The far return's CS and RIP come last.
        pushed.truncate(8);
        let mut popped = regs(&landing, Mnemonic::Pop, 0);
        popped.reverse();
        assert_eq!(pushed, popped);
        assert!(pushed.contains(&Register::RDI) && pushed.contains(&Register::RSI));
        let vectors = [Register::XMM6, Register::XMM7];
        assert_eq!(regs(&enter, Mnemonic::Movups, 1), vectors);
        let mut back = regs(&landing, Mnemonic::Movups, 0);
        back.sort();
        assert_eq!(back, vectors);
        let count = |code: &[Instruction], m| code.iter().filter(|i| i.mnemonic() == m).count();
        assert_eq!(count(&enter, Mnemonic::Wrfsbase), 1, "the guest's base");
        assert_eq!(count(&landing, Mnemonic::Wrfsbase), 0, "FS is left alone");
        assert_eq!(stubs.back_to_32, STUB_PAGE + 0x800);
        assert_eq!(count(&routine(&bytes, 0x800), Mnemonic::Iretq), 1);
    }

    /// The Windows stubs on this CPU: 32-bit code and the FS base work the same way here. What this
    /// cannot show is how Windows takes a fault and resumes a thread.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_windows_stubs_run() {
        use std::arch::x86_64::{__m128i, _mm_set1_epi32};
        const SIZE: usize = 0x5000;
        // SAFETY: a fresh mapping below 2 GiB, for this test alone.
        let at = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                SIZE,
                libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_32BIT,
                -1,
                0,
            )
        };
        assert_ne!(at, libc::MAP_FAILED);
        let ctx = at as usize as u32;
        let (stub_page, code, teb, stack) =
            (ctx + 0x1000, ctx + 0x2000, ctx + 0x3000, ctx + 0x5000);
        let (frame, trampoline) = (ctx + 0xC00, code + 0x800);
        let (bytes, stubs) = page(stub_page, ctx, StubKind::Windows);
        let exit = code + 0xF00;
        let guest = |f: &dyn Fn(&mut CodeAssembler), at: u32| {
            let mut a = CodeAssembler::new(32).unwrap();
            f(&mut a);
            a.assemble(u64::from(at)).unwrap()
        };
        // Reads the thread block, changes what the host wants kept, loses the FS base, and leaves for
        // 64-bit code as if a fault handler had run.
        let first = guest(
            &|a| {
                a.mov(eax, dword_ptr(0x18).fs()).unwrap();
                a.xorps(xmm6, xmm6).unwrap();
                a.xorps(xmm7, xmm7).unwrap();
                a.mov(esi, 1).unwrap();
                a.mov(edi, 2).unwrap();
                a.mov(ecx, 0x2B).unwrap();
                a.mov(fs, cx).unwrap();
                a.push(USER_CS).unwrap();
                a.push(trampoline).unwrap();
                a.retf().unwrap();
            },
            code,
        );
        let mut a = CodeAssembler::new(64).unwrap();
        a.mov(r8, u64::from(teb)).unwrap();
        a.mov(rsp, u64::from(frame)).unwrap();
        a.jmp(u64::from(stubs.back_to_32)).unwrap();
        let across = a.assemble(u64::from(trampoline)).unwrap();
        // Back in 32-bit code: the flags, the stack and the thread block again.
        let second = guest(
            &|a| {
                a.pushfd().unwrap();
                a.pop(edx).unwrap();
                a.mov(ebx, dword_ptr(0x18).fs()).unwrap();
                a.jmp(u64::from(exit)).unwrap();
            },
            code + 0x400,
        );
        // Direction, zero and carry flags, which `resume` does not set below.
        const FLAGS: u32 = 0x202 | 0x400 | 0x40 | 1;
        let put = |at: u32, b: &[u8]| {
            // SAFETY: every place is inside the mapping above.
            unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), at as usize as *mut u8, b.len()) };
        };
        put(stub_page, &bytes);
        put(code, &first);
        put(code + 0x400, &second);
        put(trampoline, &across);
        put(exit, &slot(exit, ctx, stubs.common_exit));
        put(teb + 0x18, &0x1234_5678u32.to_le_bytes());
        for (i, v) in [code + 0x400, USER32_CS, FLAGS, stack - 0x40, 0x2B]
            .iter()
            .enumerate()
        {
            put(frame + 8 * i as u32, &u64::from(*v).to_le_bytes());
        }
        let c = ctx as usize as *mut Ctx;
        let mut start = Ctx {
            eip: code,
            eflags: 0x202,
            guest_cw: 0x27F,
            guest_mxcsr: 0x1F80,
            guest_fsbase: u64::from(teb),
            ..Ctx::default()
        };
        start.gpr[4] = stack;
        // SAFETY: plain vectors.
        let (mut v6, mut v7): (__m128i, __m128i) =
            unsafe { (_mm_set1_epi32(0x6666), _mm_set1_epi32(0x7777)) };
        let (mut kept_si, mut kept_di) = (0x5151_5151_5151u64, 0xD1D1_D1D1_D1D1u64);
        // SAFETY: the stubs run the code placed above and return here. 32-bit code needs usable data
        // selectors, and this thread's own FS (its thread-locals) is back before any Rust code runs.
        unsafe {
            c.write(start);
            std::arch::asm!(
                "rdfsbase r12",
                "mov ecx, 0x2B",
                "mov ds, cx",
                "mov es, cx",
                "mov fs, cx",
                "call rax",
                "xor ecx, ecx",
                "mov fs, cx",
                "wrfsbase r12",
                inout("rax") u64::from(stubs.enter) => _,
                inout("rsi") kept_si,
                inout("rdi") kept_di,
                inout("xmm6") v6,
                inout("xmm7") v7,
                out("r12") _,
                clobber_abi("sysv64"),
            );
        }
        // SAFETY: as above; `__m128i` and `[u32; 4]` are the same 16 bytes.
        let (end, v6, v7) = unsafe {
            (
                c.read(),
                std::mem::transmute::<__m128i, [u32; 4]>(v6),
                std::mem::transmute::<__m128i, [u32; 4]>(v7),
            )
        };
        // SAFETY: the mapping made above.
        unsafe { libc::munmap(at, SIZE) };
        assert_eq!(
            (kept_si, kept_di),
            (0x5151_5151_5151, 0xD1D1_D1D1_D1D1),
            "RSI and RDI"
        );
        assert_eq!((v6, v7), ([0x6666; 4], [0x7777; 4]), "XMM6 and XMM7");
        assert_eq!(end.exit_eip, exit);
        assert_eq!(end.gpr[0], 0x1234_5678, "fs:[18h] after `enter`");
        assert_eq!(end.gpr[3], 0x1234_5678, "fs:[18h] after `back_to_32`");
        assert_eq!(end.gpr[2] & 0xFD5, FLAGS & 0xFD5, "the frame's flags");
        assert_eq!(end.gpr[4], stack - 0x40, "the frame's ESP");
        assert_eq!(
            (end.gpr[6], end.gpr[7]),
            (1, 2),
            "the guest's registers survive the way back"
        );
    }
}
