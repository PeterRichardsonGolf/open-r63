//! Guest structured exception handling: hand-assembled `fs:[0]` frames and handlers.
//!
//! Handlers follow the x86 SEH ABI: `cdecl EXCEPTION_DISPOSITION handler(EXCEPTION_RECORD*,
//! void* frame, CONTEXT*, void* dispatcher_context)`. They write what they observed into DATA.

use guest_mem::{GuestMemory, Prot};
use iced_x86::BlockEncoderOptions;
use iced_x86::code_asm::*;
use x86_jit::{ExecError, Machine, seh};

const CODE: u32 = 0x0040_0000;
const HANDLER: u32 = 0x0040_1000;
const HANDLER2: u32 = 0x0040_2000;
const DATA: u32 = 0x0041_0000;
const END: u32 = 0xFFFF_FFFF;

// DATA layout.
const VALUE: u32 = DATA; // 0x1234, read after the handler repairs EAX
const SEEN_CODE: u32 = DATA + 0x10;
const SEEN_ADDR: u32 = DATA + 0x14;
const SEEN_NPARAMS: u32 = DATA + 0x18;
const SEEN_P0: u32 = DATA + 0x1C;
const SEEN_P1: u32 = DATA + 0x20;
const SEARCH_CALLS: u32 = DATA + 0x24;
const UNWIND_CALLS: u32 = DATA + 0x28;
const SAVED_FRAME: u32 = DATA + 0x2C;
const SEEN_CTX_ESP: u32 = DATA + 0x30;
const RAISE_ARGS: u32 = DATA + 0x40;

const CTX_EAX: i32 = 0xB0;
const CTX_ESP: i32 = 0xC4;

fn machine() -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    m.mem_mut().write_u32(VALUE, 0x1234).unwrap();
    m.register_host("kernel32.dll", "RaiseException", seh::raise_exception);
    m.register_host("kernel32.dll", "RtlUnwind", seh::rtl_unwind);
    m
}

/// Assembles at `at`; returns the addresses of `labels` in order.
fn place(
    m: &mut Machine,
    at: u32,
    build: impl FnOnce(&mut CodeAssembler) -> Result<Vec<CodeLabel>, IcedError>,
) -> Vec<u32> {
    let mut a = CodeAssembler::new(32).unwrap();
    let labels = build(&mut a).unwrap();
    let r = a
        .assemble_options(
            u64::from(at),
            BlockEncoderOptions::RETURN_NEW_INSTRUCTION_OFFSETS,
        )
        .unwrap();
    m.mem_mut()
        .write_bytes(at, r.inner.code_buffer.as_slice())
        .unwrap();
    labels
        .iter()
        .map(|l| r.label_ip(l).unwrap() as u32)
        .collect()
}

/// Pushes an SEH frame for `handler` and links it into `fs:[0]`.
fn push_frame(a: &mut CodeAssembler, handler: u32) -> Result<(), IcedError> {
    a.push(handler)?;
    a.push(dword_ptr(0).fs())?;
    a.mov(dword_ptr(0).fs(), esp)
}

/// Unlinks the frame at `[esp]` and drops it.
fn pop_frame(a: &mut CodeAssembler) -> Result<(), IcedError> {
    a.mov(eax, dword_ptr(esp))?;
    a.mov(dword_ptr(0).fs(), eax)?;
    a.add(esp, 8)
}

/// Handler: records the exception, points the context's EAX at VALUE, continues execution.
fn repairing_handler(a: &mut CodeAssembler) -> Result<Vec<CodeLabel>, IcedError> {
    a.mov(edx, dword_ptr(esp + 4))?; // record
    a.mov(ecx, dword_ptr(edx))?;
    a.mov(dword_ptr(SEEN_CODE), ecx)?;
    a.mov(ecx, dword_ptr(edx + 0xC))?;
    a.mov(dword_ptr(SEEN_ADDR), ecx)?;
    a.mov(ecx, dword_ptr(edx + 0x10))?;
    a.mov(dword_ptr(SEEN_NPARAMS), ecx)?;
    a.mov(ecx, dword_ptr(edx + 0x14))?;
    a.mov(dword_ptr(SEEN_P0), ecx)?;
    a.mov(ecx, dword_ptr(edx + 0x18))?;
    a.mov(dword_ptr(SEEN_P1), ecx)?;
    a.mov(edx, dword_ptr(esp + 12))?; // context
    a.mov(ecx, dword_ptr(edx + CTX_ESP))?;
    a.mov(dword_ptr(SEEN_CTX_ESP), ecx)?;
    a.mov(dword_ptr(edx + CTX_EAX), VALUE)?;
    a.xor(eax, eax)?; // ExceptionContinueExecution
    a.ret()?;
    Ok(vec![])
}

/// main: one frame, `mov ecx,[eax]` with EAX = 0 faults; the handler repairs EAX and the
/// instruction is retried. Returns ECX. Labels: [fault].
fn faulting_main(a: &mut CodeAssembler) -> Result<Vec<CodeLabel>, IcedError> {
    let mut fault = a.create_label();
    push_frame(a, HANDLER)?;
    a.xor(eax, eax)?;
    a.set_label(&mut fault)?;
    a.mov(ecx, dword_ptr(eax))?;
    pop_frame(a)?;
    a.mov(eax, ecx)?;
    a.ret()?;
    Ok(vec![fault])
}

#[test]
fn seh_handler_continue_execution() {
    let mut m = machine();
    place(&mut m, HANDLER, repairing_handler);
    place(&mut m, CODE, faulting_main);
    assert_eq!(m.call(CODE, &[]), Ok(0x1234));
    assert_eq!(
        m.mem().read_u32(m.cpu().fs_base).unwrap(),
        END,
        "chain restored"
    );
}

#[test]
fn access_violation_reaches_seh_handler() {
    let mut m = machine();
    place(&mut m, HANDLER, repairing_handler);
    let fault = place(&mut m, CODE, faulting_main)[0];
    let esp_at_call = m.cpu().gpr[4];
    m.call(CODE, &[]).unwrap();
    let r = |a| m.mem().read_u32(a).unwrap();
    assert_eq!(r(SEEN_CODE), 0xC000_0005, "EXCEPTION_ACCESS_VIOLATION");
    assert_eq!(r(SEEN_ADDR), fault, "ExceptionAddress = faulting EIP");
    assert_eq!(r(SEEN_NPARAMS), 2);
    assert_eq!(r(SEEN_P0), 0, "read");
    assert_eq!(r(SEEN_P1), 0, "faulting address");
    // ESP at the fault: return address + the 8-byte frame below the caller's ESP.
    assert_eq!(r(SEEN_CTX_ESP), esp_at_call - 4 - 8);
}

#[test]
fn unhandled_fault_without_frames_stays_a_page_fault() {
    let mut m = machine();
    place(&mut m, CODE, |a| {
        a.xor(eax, eax)?;
        a.mov(eax, dword_ptr(eax))?;
        a.ret()?;
        Ok(vec![])
    });
    assert!(matches!(
        m.call(CODE, &[]),
        Err(ExecError::PageFault { addr: 0, .. })
    ));
}

#[test]
fn seh_continue_search_walks_chain() {
    let mut m = machine();
    place(&mut m, HANDLER, repairing_handler);
    // Inner handler: counts and passes.
    place(&mut m, HANDLER2, |a| {
        a.inc(dword_ptr(SEARCH_CALLS))?;
        a.mov(eax, 1)?; // ExceptionContinueSearch
        a.ret()?;
        Ok(vec![])
    });
    place(&mut m, CODE, |a| {
        push_frame(a, HANDLER)?;
        push_frame(a, HANDLER2)?;
        a.xor(eax, eax)?;
        a.mov(ecx, dword_ptr(eax))?;
        pop_frame(a)?;
        pop_frame(a)?;
        a.mov(eax, ecx)?;
        a.ret()?;
        Ok(vec![])
    });
    assert_eq!(m.call(CODE, &[]), Ok(0x1234));
    assert_eq!(m.mem().read_u32(SEARCH_CALLS).unwrap(), 1);
    assert_eq!(m.mem().read_u32(m.cpu().fs_base).unwrap(), END);
}

#[test]
fn search_past_last_frame_is_unhandled() {
    let mut m = machine();
    place(&mut m, HANDLER2, |a| {
        a.mov(eax, 1)?;
        a.ret()?;
        Ok(vec![])
    });
    let fault = place(&mut m, CODE, |a| {
        let mut fault = a.create_label();
        push_frame(a, HANDLER2)?;
        a.xor(eax, eax)?;
        a.set_label(&mut fault)?;
        a.mov(ecx, dword_ptr(eax))?;
        a.ret()?;
        Ok(vec![fault])
    })[0];
    assert_eq!(
        m.call(CODE, &[]),
        Err(ExecError::UnhandledException {
            code: 0xC000_0005,
            eip: fault
        })
    );
}

#[test]
fn raise_exception_resumes_after_the_call() {
    let mut m = machine();
    place(&mut m, HANDLER, repairing_handler);
    let raise = m.thunk_for("kernel32.dll", "RaiseException");
    m.mem_mut().write_u32(RAISE_ARGS, 0xAAAA).unwrap();
    m.mem_mut().write_u32(RAISE_ARGS + 4, 0xBBBB).unwrap();
    let after = place(&mut m, CODE, |a| {
        let mut after = a.create_label();
        push_frame(a, HANDLER)?;
        a.mov(esi, 77)?;
        a.push(RAISE_ARGS)?;
        a.push(2)?;
        a.push(0)?;
        a.push(0xE06D_7363u32)?;
        a.mov(eax, raise)?;
        a.call(eax)?;
        a.set_label(&mut after)?;
        pop_frame(a)?;
        a.mov(eax, esi)?;
        a.ret()?;
        Ok(vec![after])
    })[0];
    assert_eq!(
        m.call(CODE, &[]),
        Ok(77),
        "ESP and callee-saved registers survive"
    );
    let r = |a| m.mem().read_u32(a).unwrap();
    assert_eq!(r(SEEN_CODE), 0xE06D_7363);
    assert_eq!(r(SEEN_ADDR), after);
    assert_eq!(
        (r(SEEN_NPARAMS), r(SEEN_P0), r(SEEN_P1)),
        (2, 0xAAAA, 0xBBBB)
    );
}

#[test]
fn noncontinuable_raise_is_not_resumed() {
    let mut m = machine();
    // Continues anything except STATUS_NONCONTINUABLE_EXCEPTION, which it passes on.
    place(&mut m, HANDLER, |a| {
        let mut pass = a.create_label();
        a.mov(edx, dword_ptr(esp + 4))?;
        a.inc(dword_ptr(SEARCH_CALLS))?;
        a.cmp(dword_ptr(edx), 0xC000_0025u32)?;
        a.je(pass)?;
        a.xor(eax, eax)?;
        a.ret()?;
        a.set_label(&mut pass)?;
        a.mov(eax, 1)?;
        a.ret()?;
        Ok(vec![])
    });
    let raise = m.thunk_for("kernel32.dll", "RaiseException");
    place(&mut m, CODE, |a| {
        push_frame(a, HANDLER)?;
        a.push(0)?;
        a.push(0)?;
        a.push(1)?; // EXCEPTION_NONCONTINUABLE
        a.push(0xE000_0001u32)?;
        a.mov(eax, raise)?;
        a.call(eax)?;
        pop_frame(a)?;
        a.ret()?;
        Ok(vec![])
    });
    assert!(matches!(
        m.call(CODE, &[]),
        Err(ExecError::UnhandledException {
            code: 0xC000_0025,
            ..
        })
    ));
    assert_eq!(m.mem().read_u32(SEARCH_CALLS).unwrap(), 2);
}

/// main: an outer frame whose handler catches (RtlUnwind, then jumps to `cont` like a C++
/// catch), and an inner frame whose handler only counts calls. Returns 55.
fn catching_program(m: &mut Machine) {
    let unwind = m.thunk_for("kernel32.dll", "RtlUnwind");
    let cont = place(m, CODE, |a| {
        let mut cont = a.create_label();
        a.push(ebp)?;
        a.mov(ebp, esp)?;
        push_frame(a, HANDLER)?; // outer frame at ebp-8
        push_frame(a, HANDLER2)?; // inner frame at ebp-16
        a.xor(eax, eax)?;
        a.mov(eax, dword_ptr(eax))?;
        a.mov(eax, 0xBAD)?; // never reached: the catch resumes at `cont`
        a.ret()?;
        a.set_label(&mut cont)?;
        pop_frame(a)?;
        a.mov(esp, ebp)?;
        a.pop(ebp)?;
        a.mov(eax, 55)?;
        a.ret()?;
        Ok(vec![cont])
    })[0];
    // Outer handler: on first pass, unwind to its own frame and resume at `cont`.
    place(m, HANDLER, |a| {
        let mut search = a.create_label();
        a.mov(ecx, dword_ptr(esp + 4))?; // record
        a.mov(edx, dword_ptr(esp + 8))?; // establisher frame
        a.test(dword_ptr(ecx + 4), 6)?; // EXCEPTION_UNWINDING | EXCEPTION_EXIT_UNWIND
        a.jnz(search)?;
        a.mov(dword_ptr(SAVED_FRAME), edx)?;
        a.push(0)?; // return value
        a.push(ecx)?; // record
        a.push(0)?; // target ip
        a.push(edx)?; // target frame
        a.mov(eax, unwind)?;
        a.call(eax)?;
        a.mov(edx, dword_ptr(SAVED_FRAME))?;
        a.mov(esp, edx)?;
        a.lea(ebp, dword_ptr(edx + 8))?;
        a.mov(eax, cont)?;
        a.jmp(eax)?;
        a.set_label(&mut search)?;
        a.mov(eax, 1)?;
        a.ret()?;
        Ok(vec![])
    });
    // Inner handler: counts search and unwind calls separately.
    place(m, HANDLER2, |a| {
        let mut unwinding = a.create_label();
        a.mov(ecx, dword_ptr(esp + 4))?;
        a.test(dword_ptr(ecx + 4), 2)?;
        a.jnz(unwinding)?;
        a.inc(dword_ptr(SEARCH_CALLS))?;
        a.mov(eax, 1)?;
        a.ret()?;
        a.set_label(&mut unwinding)?;
        a.inc(dword_ptr(UNWIND_CALLS))?;
        a.mov(eax, 1)?;
        a.ret()?;
        Ok(vec![])
    });
}

#[test]
fn rtl_unwind_calls_unwinding_handlers() {
    let mut m = machine();
    catching_program(&mut m);
    assert_eq!(m.call(CODE, &[]), Ok(55));
    let r = |a| m.mem().read_u32(a).unwrap();
    assert_eq!(r(SEARCH_CALLS), 1, "inner handler searched once");
    assert_eq!(r(UNWIND_CALLS), 1, "inner handler unwound once");
    assert_eq!(r(m.cpu().fs_base), END, "chain restored");
}

#[test]
fn repeated_catches_leave_no_host_state() {
    let mut m = machine();
    catching_program(&mut m);
    for i in 1..=50 {
        assert_eq!(m.call(CODE, &[]), Ok(55), "round {i}");
    }
    assert_eq!(m.mem().read_u32(UNWIND_CALLS).unwrap(), 50);
    assert_eq!(
        m.seh_pending(),
        0,
        "no dispatch left pending after each catch"
    );
}

#[test]
fn divide_error_reaches_seh_handler() {
    let mut m = machine();
    place(&mut m, HANDLER, |a| {
        a.mov(edx, dword_ptr(esp + 4))?;
        a.mov(ecx, dword_ptr(edx))?;
        a.mov(dword_ptr(SEEN_CODE), ecx)?;
        a.mov(edx, dword_ptr(esp + 12))?;
        // Skip the 2-byte `div ecx`.
        a.add(dword_ptr(edx + 0xB8), 2)?;
        a.xor(eax, eax)?;
        a.ret()?;
        Ok(vec![])
    });
    place(&mut m, CODE, |a| {
        push_frame(a, HANDLER)?;
        a.xor(ecx, ecx)?;
        a.xor(edx, edx)?;
        a.mov(eax, 9)?;
        a.div(ecx)?;
        pop_frame(a)?;
        a.mov(eax, 3)?;
        a.ret()?;
        Ok(vec![])
    });
    assert_eq!(m.call(CODE, &[]), Ok(3));
    assert_eq!(m.mem().read_u32(SEEN_CODE).unwrap(), 0xC000_0094);
}

/// A handler that raises and catches its own exception (like msvcr71's `CallCatchBlock`
/// catching a rethrow) and then answers the outer dispatch. The inner dispatch is abandoned
/// by a catch, so the outer handler's return must pair with the outer dispatch.
#[test]
fn handler_return_pairs_with_its_dispatch_after_a_nested_catch() {
    const SAVED_CTX: u32 = DATA + 0x60;
    let mut m = machine();
    let raise = m.thunk_for("kernel32.dll", "RaiseException");
    let unwind = m.thunk_for("kernel32.dll", "RtlUnwind");
    // Outer handler.
    let cont = place(&mut m, HANDLER, |a| {
        let mut cont = a.create_label();
        a.push(ebp)?;
        a.mov(ebp, esp)?;
        a.mov(edx, dword_ptr(ebp + 16))?; // context
        a.mov(dword_ptr(SAVED_CTX), edx)?;
        push_frame(a, HANDLER2)?; // inner frame at ebp-8
        a.mov(dword_ptr(SAVED_FRAME), esp)?;
        a.push(0)?;
        a.push(0)?;
        a.push(0)?;
        a.push(0xE000_0002u32)?;
        a.mov(eax, raise)?;
        a.call(eax)?;
        a.mov(eax, 0xBAD)?; // not reached
        a.pop(ebp)?;
        a.ret()?;
        a.set_label(&mut cont)?;
        pop_frame(a)?;
        a.mov(edx, dword_ptr(SAVED_CTX))?;
        a.mov(dword_ptr(edx + CTX_EAX), VALUE)?;
        a.xor(eax, eax)?; // ExceptionContinueExecution for the fault
        a.pop(ebp)?;
        a.ret()?;
        Ok(vec![cont])
    })[0];
    // Inner handler: catches the inner exception and resumes the outer handler at `cont`.
    place(&mut m, HANDLER2, |a| {
        let mut search = a.create_label();
        a.mov(ecx, dword_ptr(esp + 4))?;
        a.test(dword_ptr(ecx + 4), 6)?;
        a.jnz(search)?;
        a.inc(dword_ptr(SEARCH_CALLS))?;
        a.push(0)?;
        a.push(ecx)?;
        a.push(0)?;
        a.push(dword_ptr(SAVED_FRAME))?;
        a.mov(eax, unwind)?;
        a.call(eax)?;
        a.mov(esp, dword_ptr(SAVED_FRAME))?;
        a.lea(ebp, dword_ptr(esp + 8))?;
        a.mov(eax, cont)?;
        a.jmp(eax)?;
        a.set_label(&mut search)?;
        a.mov(eax, 1)?;
        a.ret()?;
        Ok(vec![])
    });
    place(&mut m, CODE, faulting_main);
    assert_eq!(m.call(CODE, &[]), Ok(0x1234));
    assert_eq!(m.mem().read_u32(SEARCH_CALLS).unwrap(), 1);
    assert_eq!(m.mem().read_u32(m.cpu().fs_base).unwrap(), END);
    assert_eq!(m.seh_pending(), 0);
}

/// A host function that calls back into guest code (like LoadLibrary running DllMain): a fault
/// in the callback must not be handled by guest frames outside the nested call; the nested
/// call reports it to its host caller instead.
fn nest(m: &mut Machine) -> Result<x86_jit::HostRet, ExecError> {
    let r = match m.call(CODE + 0x800, &[]) {
        Ok(v) => v,
        Err(ExecError::UnhandledException { code, .. }) => 0xDEAD_0000 | (code & 0xFFFF),
        Err(e) => return Err(e),
    };
    m.set_eax(r);
    Ok(x86_jit::HostRet::Ret)
}

#[test]
fn exceptions_do_not_cross_a_nested_host_call() {
    let mut m = machine();
    let nest_thunk = m.register_host("test.dll", "nest", nest);
    // Outer handler: counts and passes. It sits outside the nested call.
    place(&mut m, HANDLER, |a| {
        a.inc(dword_ptr(SEARCH_CALLS))?;
        a.mov(eax, 1)?;
        a.ret()?;
        Ok(vec![])
    });
    place(&mut m, CODE + 0x800, |a| {
        a.xor(eax, eax)?;
        a.mov(eax, dword_ptr(eax))?;
        a.ret()?;
        Ok(vec![])
    });
    place(&mut m, CODE, |a| {
        push_frame(a, HANDLER)?;
        a.mov(eax, nest_thunk)?;
        a.call(eax)?;
        a.mov(ecx, eax)?;
        pop_frame(a)?;
        a.mov(eax, ecx)?;
        a.ret()?;
        Ok(vec![])
    });
    assert_eq!(m.call(CODE, &[]), Ok(0xDEAD_0005));
    assert_eq!(
        m.mem().read_u32(SEARCH_CALLS).unwrap(),
        0,
        "outer frame not consulted"
    );
    assert_eq!(m.mem().read_u32(m.cpu().fs_base).unwrap(), END);
}

/// Handler: records the exception and resumes 2 bytes past the faulting instruction.
fn skipping_handler(a: &mut CodeAssembler) -> Result<Vec<CodeLabel>, IcedError> {
    a.mov(edx, dword_ptr(esp + 4))?; // record
    a.mov(ecx, dword_ptr(edx))?;
    a.mov(dword_ptr(SEEN_CODE), ecx)?;
    a.mov(ecx, dword_ptr(edx + 0xC))?;
    a.mov(dword_ptr(SEEN_ADDR), ecx)?;
    a.mov(edx, dword_ptr(esp + 12))?; // context
    a.add(dword_ptr(edx + 0xB8), 2)?; // Eip past ud2
    a.xor(eax, eax)?; // ExceptionContinueExecution
    a.ret()?;
    Ok(vec![])
}

#[test]
fn an_instruction_the_translator_cannot_run_raises_illegal_instruction() {
    let mut m = machine();
    place(&mut m, HANDLER, skipping_handler);
    let at = place(&mut m, CODE, |a| {
        let mut bad = a.create_label();
        push_frame(a, HANDLER)?;
        a.mov(eax, 5)?;
        a.set_label(&mut bad)?;
        a.ud2()?;
        a.mov(eax, 7)?;
        a.mov(ecx, dword_ptr(esp))?;
        a.mov(dword_ptr(0).fs(), ecx)?;
        a.add(esp, 8)?;
        a.ret()?;
        Ok(vec![bad])
    })[0];
    assert_eq!(
        m.call(CODE, &[]),
        Ok(7),
        "the guest's handler resumed after it"
    );
    assert_eq!(
        m.mem().read_u32(SEEN_CODE).unwrap(),
        0xC000_001D,
        "STATUS_ILLEGAL_INSTRUCTION"
    );
    assert_eq!(m.mem().read_u32(SEEN_ADDR).unwrap(), at);

    // With no handler, the run stops with the instruction named.
    let mut m = machine();
    place(&mut m, CODE, |a| {
        a.ud2()?;
        Ok(vec![])
    });
    match m.call(CODE, &[]) {
        Err(x86_jit::ExecError::Unsupported { eip, mnemonic }) => {
            assert_eq!(eip, CODE);
            assert!(mnemonic.contains("Ud2"), "{mnemonic}");
        }
        other => panic!("expected the named error, got {other:?}"),
    }
}

/// The last access violation is kept for crash reports: the SEH record the guest sees is gone
/// by the time an unhandled one reaches the host, and the address and registers are what
/// tell a dangling pointer from a bad index.
#[test]
fn last_fault_keeps_the_address_and_registers() {
    let mut m = machine();
    // Registers exact at a fault: fast registers off.
    m.set_fast_regs(false);
    assert_eq!(m.last_fault(), None);
    place(&mut m, HANDLER2, |a| {
        a.mov(eax, 1)?; // ExceptionContinueSearch
        a.ret()?;
        Ok(vec![])
    });
    let fault = place(&mut m, CODE, |a| {
        let mut fault = a.create_label();
        push_frame(a, HANDLER2)?;
        a.mov(esi, 0x0DED_BEEFu32)?;
        a.mov(ecx, 0x1111u32)?;
        a.set_label(&mut fault)?;
        a.mov(ebx, dword_ptr(esi))?;
        a.ret()?;
        Ok(vec![fault])
    })[0];
    assert!(matches!(
        m.call(CODE, &[]),
        Err(ExecError::UnhandledException { code: 0xC000_0005, .. })
    ));
    let f = m.last_fault().expect("a fault was recorded");
    assert_eq!((f.eip, f.addr, f.write), (fault, 0x0DED_BEEF, false));
    assert_eq!(f.gpr[6], 0x0DED_BEEF, "ESI");
    assert_eq!(f.gpr[1], 0x1111, "ECX");
}

/// A call through a bad code pointer faults on the instruction fetch, not on an access: the
/// crash report still needs the registers and the stack, whose top word is the return address,
/// i.e. who made the call.
#[test]
fn a_jump_to_unmapped_code_keeps_the_registers_and_the_return_address() {
    let mut m = machine();
    place(&mut m, CODE, |a| {
        a.mov(esi, 0x1234u32)?;
        a.mov(eax, 0x0055_0065u32)?;
        a.call(eax)?;
        a.ret()?;
        Ok(vec![])
    });
    assert!(matches!(
        m.call(CODE, &[]),
        Err(ExecError::PageFault { eip: 0x0055_0065, .. })
    ));
    let f = m.last_fault().expect("the fetch fault was recorded");
    assert_eq!((f.eip, f.addr, f.write), (0x0055_0065, 0x0055_0065, false));
    assert_eq!(f.gpr[6], 0x1234, "ESI");
    let ret = m.mem().read_u32(f.gpr[4]).unwrap();
    assert!(ret > CODE && ret < CODE + 0x20, "the return address is on the stack: {ret:x}");
}

/// The counts that decide whether exact registers at a guest access fault matter in play
/// (design: translator-v2 spec section 11): faults, those given to a handler, and whether the
/// handler resumed at the faulting instruction or a catch unwound past it.
#[test]
fn guest_access_faults_are_counted_by_outcome() {
    let mut m = machine();
    place(&mut m, CODE, |a| {
        a.xor(eax, eax)?;
        a.mov(eax, dword_ptr(eax))?;
        a.ret()?;
        Ok(vec![])
    });
    assert!(m.call(CODE, &[]).is_err());
    let f = m.fault_stats();
    assert_eq!((f.access, f.to_seh, f.resumed, f.caught), (1, 0, 0, 0), "no frame: {f:?}");

    let mut m = machine();
    place(&mut m, HANDLER, repairing_handler);
    place(&mut m, CODE, faulting_main);
    assert_eq!(m.call(CODE, &[]), Ok(0x1234));
    let f = m.fault_stats();
    assert_eq!((f.access, f.to_seh, f.resumed, f.caught), (1, 1, 1, 0), "resumed: {f:?}");

    let mut m = machine();
    catching_program(&mut m);
    assert_eq!(m.call(CODE, &[]), Ok(55));
    let f = m.fault_stats();
    assert_eq!((f.access, f.to_seh, f.resumed, f.caught), (1, 1, 0, 1), "caught: {f:?}");
}
