//! The detour helper (`hle::detour`): function-entry and mid-function hooks over synthetic guest code.

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::{CodeAssembler, IcedError, dword_ptr};
use rs3_launch::hle::detour::{self, Detour};
use x86_jit::{ExecError, HostRet, Machine};

const CODE: u32 = 0x0040_0000;
const STUB: u32 = CODE + 0x800;
const HELPER: u32 = CODE + 0x100;

fn machine(code: &[u8]) -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    let mut m = Machine::new(mem).unwrap();
    m.mem_mut().write_bytes(CODE, code).unwrap();
    m
}

/// 32-bit machine code assembled at address 0 (the fixtures are position-independent).
fn asm(f: impl FnOnce(&mut CodeAssembler) -> Result<(), IcedError>) -> Vec<u8> {
    let mut a = CodeAssembler::new(32).unwrap();
    f(&mut a).unwrap();
    a.assemble(0).unwrap()
}

/// `int add(int a, int b)`, cdecl: `mov eax, [esp+4]; add eax, [esp+8]; ret`.
fn add_code() -> Vec<u8> {
    use iced_x86::code_asm::registers::gpr32::*;
    asm(|a| {
        a.mov(eax, dword_ptr(esp + 4))?;
        a.add(eax, dword_ptr(esp + 8))?;
        a.ret()
    })
}

#[derive(Default)]
struct Seen {
    calls: u32,
    detour: Option<Detour>,
}

fn original(m: &Machine) -> u32 {
    m.ext::<Seen>().unwrap().detour.unwrap().original
}

fn count_and_pass(m: &mut Machine) -> Result<HostRet, ExecError> {
    m.ext_mut::<Seen>().unwrap().calls += 1;
    let o = original(m);
    Ok(detour::pass(m, o))
}

fn install(m: &mut Machine, host: x86_jit::HostFn) {
    m.set_ext(Seen::default());
    let d = detour::entry_at(m, CODE, STUB, "TestEntry", host).unwrap();
    m.ext_mut::<Seen>().unwrap().detour = Some(d);
}

#[test]
fn an_entry_detour_runs_the_host_then_the_original() {
    let mut m = machine(&add_code());
    install(&mut m, count_and_pass);
    assert_eq!(m.call(CODE, &[2, 3]).unwrap(), 5);
    assert_eq!(m.call(CODE, &[40, 2]).unwrap(), 42);
    assert_eq!(m.ext::<Seen>().unwrap().calls, 2);
}

#[test]
fn the_host_can_change_an_argument() {
    fn ten(m: &mut Machine) -> Result<HostRet, ExecError> {
        let esp = m.cpu().gpr[4];
        m.mem_mut().write_u32(esp + 4, 10)?;
        let o = original(m);
        Ok(detour::pass(m, o))
    }
    let mut m = machine(&add_code());
    install(&mut m, ten);
    assert_eq!(m.call(CODE, &[2, 3]).unwrap(), 13);
}

#[test]
fn the_original_can_be_called_from_the_host() {
    // The host replaces the function: it calls the original with its own arguments and returns that.
    fn replace(m: &mut Machine) -> Result<HostRet, ExecError> {
        m.ext_mut::<Seen>().unwrap().calls += 1;
        let o = original(m);
        let r = m.call(o, &[20, 22])?;
        m.cpu_mut().gpr[0] = r;
        Ok(HostRet::Ret)
    }
    let mut m = machine(&add_code());
    install(&mut m, replace);
    assert_eq!(m.call(CODE, &[1, 1]).unwrap(), 42);
    assert_eq!(m.ext::<Seen>().unwrap().calls, 1, "the original's run did not come back through the detour");
}

/// `push ebx; mov ebx, [esp+8]; lea eax, [ebx+ebx]; pop ebx; ret`.
fn double_code() -> Vec<u8> {
    use iced_x86::code_asm::registers::gpr32::*;
    asm(|a| {
        a.push(ebx)?;
        a.mov(ebx, dword_ptr(esp + 8))?;
        a.lea(eax, dword_ptr(ebx + ebx))?;
        a.pop(ebx)?;
        a.ret()
    })
}
/// `xor ecx, ecx; cmp ecx, 1` (carry set); the site: `mov eax, [esp+4]; mov edx, eax`; then
/// `sbb eax, eax; ret`: -1 while the carry set before the site holds.
fn carry_code() -> Vec<u8> {
    use iced_x86::code_asm::registers::gpr32::*;
    let code = asm(|a| {
        // ECX, not EAX: the assembler gives `cmp eax, imm` its 5-byte short-accumulator form.
        a.xor(ecx, ecx)?;
        a.cmp(ecx, 1)?;
        a.mov(eax, dword_ptr(esp + 4))?;
        a.mov(edx, eax)?;
        a.sbb(eax, eax)?;
        a.ret()
    });
    // The site is the `mov eax, [esp+4]` after the 5 bytes of `xor` and `cmp`.
    assert_eq!(code.len(), 14, "the carry fixture's layout");
    code
}
const CARRY_SITE: u32 = CODE + 5;

fn kept(m: &mut Machine, arg: u32) -> (u32, [u32; 4]) {
    let c = m.cpu_mut();
    (c.gpr[3], c.gpr[5], c.gpr[6], c.gpr[7]) = (0xB0B0, 0xB5B5, 0x5151, 0xD1D1);
    let eax = m.call(CODE, &[arg]).unwrap();
    let g = m.cpu().gpr;
    (eax, [g[3], g[5], g[6], g[7]])
}

#[test]
fn a_detour_keeps_every_register_and_flag() {
    // Entry: the callee-saved registers and the result equal a run without the detour.
    let mut plain = machine(&double_code());
    let want = kept(&mut plain, 21);
    let mut m = machine(&double_code());
    install(&mut m, count_and_pass);
    assert_eq!(kept(&mut m, 21), want);
    assert_eq!(want.0, 42);
    // Mid: the carry flag set before the site is still set after the host ran.
    fn nothing(m: &mut Machine) -> Result<HostRet, ExecError> {
        m.ext_mut::<Seen>().unwrap().calls += 1;
        Ok(HostRet::Ret)
    }
    let mut plain = machine(&carry_code());
    let want = kept(&mut plain, 7);
    let mut m = machine(&carry_code());
    m.set_ext(Seen::default());
    detour::mid_at(&mut m, CARRY_SITE, STUB, "TestMid", nothing).unwrap();
    assert_eq!(kept(&mut m, 7), want);
    assert_eq!(want.0, u32::MAX);
    assert_eq!(m.ext::<Seen>().unwrap().calls, 1);
}

#[test]
fn a_mid_hook_changes_a_register_at_the_site() {
    // mov ecx, 5; [site] mov eax, ecx; add eax, ecx; nop; ret
    let code = [0xB9, 5, 0, 0, 0, 0x8B, 0xC1, 0x03, 0xC1, 0x90, 0xC3];
    fn seven(m: &mut Machine) -> Result<HostRet, ExecError> {
        assert_eq!(m.cpu().gpr[1], 5);
        // The site's ESP: the caller's return address is on top there.
        let esp = detour::site_esp(m);
        m.ext_mut::<Seen>().unwrap().calls = m.mem().read_u32(esp)?;
        m.cpu_mut().gpr[1] = 7;
        Ok(HostRet::Ret)
    }
    let mut m = machine(&code);
    m.set_ext(Seen::default());
    let stub = detour::mid_at(&mut m, CODE + 5, STUB, "TestMidReg", seven).unwrap();
    assert_eq!(stub, STUB);
    assert_eq!(m.call(CODE, &[]).unwrap(), 14);
    assert_ne!(m.ext::<Seen>().unwrap().calls, 0, "the return address was read at the site's ESP");
}

#[test]
fn a_displaced_call_is_relocated() {
    // call HELPER; inc eax; ret        HELPER: mov eax, 0x77; ret
    let mut code = vec![0xE8];
    code.extend((HELPER - (CODE + 5)).to_le_bytes());
    code.extend([0x40, 0xC3]);
    let mut m = machine(&code);
    m.mem_mut().write_bytes(HELPER, &[0xB8, 0x77, 0, 0, 0, 0xC3]).unwrap();
    install(&mut m, count_and_pass);
    assert_eq!(m.call(CODE, &[]).unwrap(), 0x78);
    assert_eq!(m.ext::<Seen>().unwrap().calls, 1);
}

#[test]
fn a_relative_branch_in_the_first_bytes_is_refused() {
    // jz +2; mov eax, 1; ret: a short conditional branch cannot be moved.
    let code = [0x74, 0x02, 0xB8, 1, 0, 0, 0, 0xC3];
    let mut m = machine(&code);
    assert!(detour::entry_at(&mut m, CODE, STUB, "TestRefused", count_and_pass).is_err());
    // Nothing was written.
    let mut now = [0u8; 8];
    m.mem().read_bytes(CODE, &mut now).unwrap();
    assert_eq!(now, code);
}
