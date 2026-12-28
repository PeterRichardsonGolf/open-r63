//! Whether this process may run 32-bit guest code: what can be told from the processor and from the
//! rules Windows set for the process, and then a small guest function that does what the game will
//! do all the time ([`self_test`]).

use std::ffi::c_void;

use guest_mem::Prot;
use iced_x86::IcedError;
use iced_x86::code_asm::*;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::SystemInformation::{
    GetNativeSystemInfo, IMAGE_FILE_MACHINE_AMD64, PROCESSOR_ARCHITECTURE_AMD64, SYSTEM_INFO,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetProcessMitigationPolicy, IsProcessorFeaturePresent,
    PF_RDWRFSGSBASE_AVAILABLE, PROCESS_MITIGATION_POLICY, ProcessControlFlowGuardPolicy,
    ProcessDynamicCodePolicy, ProcessUserShadowStackPolicy,
};

use crate::Machine;
use crate::native::NativeUnavailable;

/// The checks that need no memory. The free low 4 GiB is not among them: to reserve it here and
/// give it back would let something else settle there before the machine takes it.
pub(crate) fn probe() -> Result<(), NativeUnavailable> {
    check_available()
}

pub(crate) fn check_available() -> Result<(), NativeUnavailable> {
    // Windows on other processors runs x86-64 programs through a translator of its own.
    if native_processor() != Some(IMAGE_FILE_MACHINE_AMD64) {
        return Err(NativeUnavailable::Processor);
    }
    // SAFETY: reads a flag of the running system.
    if unsafe { IsProcessorFeaturePresent(PF_RDWRFSGSBASE_AVAILABLE) } == 0 {
        return Err(NativeUnavailable::NoFsgsbase);
    }
    allowed(&Rules {
        shadow_stack: policy(ProcessUserShadowStackPolicy),
        control_flow_guard: policy(ProcessControlFlowGuardPolicy),
        dynamic_code: policy(ProcessDynamicCodePolicy),
    })
}

/// The kind of processor this Windows really runs on: `cpuid` would show what a translator claims.
fn native_processor() -> Option<u16> {
    type IsWow64Process2 = unsafe extern "system" fn(HANDLE, *mut u16, *mut u16) -> i32;
    // Windows 10 has it from version 1709 on. As an ordinary import it would keep the program from starting at all
    // on an older one.
    // SAFETY: kernel32 is in every process, and both names end in a zero.
    let found = unsafe {
        let kernel = GetModuleHandleW(windows_sys::w!("kernel32.dll"));
        GetProcAddress(kernel, c"IsWow64Process2".as_ptr().cast())
    };
    let Some(found) = found else { return processor_of_the_system() };
    // SAFETY: the function with this name has this type.
    let ask = unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, IsWow64Process2>(found) };
    let (mut of_process, mut native) = (0, 0);
    // SAFETY: both results are written before it returns.
    let ok = unsafe { ask(GetCurrentProcess(), &mut of_process, &mut native) };
    (ok != 0).then_some(native)
}

/// The same from the older question. A translator answers it with the processor that it plays; no Windows without
/// `IsWow64Process2` translates x86-64 programs.
fn processor_of_the_system() -> Option<u16> {
    // SAFETY: the call fills the structure, which has no value that is not allowed.
    let info = unsafe {
        let mut info: SYSTEM_INFO = std::mem::zeroed();
        GetNativeSystemInfo(&mut info);
        info.Anonymous.Anonymous.wProcessorArchitecture
    };
    (info == PROCESSOR_ARCHITECTURE_AMD64).then_some(IMAGE_FILE_MACHINE_AMD64)
}

/// The flags of the process rules that native mode cannot live with; bit 0 is "on" in each.
#[derive(Debug, Default, Clone, Copy)]
struct Rules {
    shadow_stack: u32,
    control_flow_guard: u32,
    dynamic_code: u32,
}

/// A rule this Windows does not know is off.
fn policy(which: PROCESS_MITIGATION_POLICY) -> u32 {
    let mut flags = 0u32;
    // SAFETY: each of these rules is one 32-bit word of flags.
    let ok = unsafe {
        GetProcessMitigationPolicy(
            GetCurrentProcess(),
            which,
            (&raw mut flags).cast::<c_void>(),
            size_of::<u32>(),
        )
    };
    if ok != 0 { flags } else { 0 }
}

fn allowed(r: &Rules) -> Result<(), NativeUnavailable> {
    for (flags, name) in [
        (r.shadow_stack, "forced shadow stacks"),
        (r.control_flow_guard, "forced control-flow guard"),
        (r.dynamic_code, "no dynamic code"),
    ] {
        if flags & 1 != 0 {
            return Err(NativeUnavailable::ProcessRule(name));
        }
    }
    Ok(())
}

/// Offset of ECX in the guest's exception context.
const CTX_ECX: i32 = 0xAC;
const PAGE: u32 = 0x1000;

/// Runs three small guest functions: one computes, one loses its FS base and reads its thread block,
/// one divides by zero and has its own handler mend that. Leaves the machine as it was, except that its
/// counters show that one exception.
pub(crate) fn self_test(m: &mut Machine) -> Result<(), NativeUnavailable> {
    let no_page = NativeUnavailable::SelfTest("no page for it");
    let at = m
        .mem()
        .find_free(PAGE, 0x1_0000, 0x0040_0000)
        .ok_or(no_page)?;
    m.mem_mut().map(at, PAGE, Prot::RX).map_err(|_| no_page)?;
    let (gpr, flags) = (m.cpu.gpr, m.cpu.flags);
    let teb = m.cpu.fs_base;
    let handlers = m.mem().read_u32(teb);
    let r = run(m, at);
    // A part that failed half way leaves its handler in the chain.
    if let Ok(first) = handlers {
        let _ = m.mem_mut().write_u32(teb, first);
    }
    (m.cpu.gpr, m.cpu.flags) = (gpr, flags);
    if let Some(n) = m.native.as_mut() {
        n.forget_context();
    }
    let unmapped = m.mem_mut().unmap(at, PAGE).map_err(|_| no_page);
    r.and(unmapped)
}

fn run(m: &mut Machine, at: u32) -> Result<(), NativeUnavailable> {
    let teb = m.cpu.fs_base;
    let handler = at + 0x800;
    place(m, handler, |a| {
        // The divisor becomes 1, and the division runs again.
        a.mov(edx, dword_ptr(esp + 12))?;
        a.mov(dword_ptr(edx + CTX_ECX), 1)?;
        a.xor(eax, eax)?;
        a.ret()
    })?;
    part(m, at, "arithmetic", 0x1234 + 0x1111, |a| {
        a.mov(eax, 0x1234)?;
        a.add(eax, 0x1111)?;
        a.ret()
    })?;
    part(m, at, "the thread block", teb, |a| {
        // The flat data selector: its base is 0, as after a context switch.
        a.mov(ecx, 0x2B)?;
        a.mov(fs, cx)?;
        a.mov(eax, dword_ptr(0x18).fs())?;
        a.ret()
    })?;
    part(m, at, "the exception handler", 7, |a| {
        a.push(handler)?;
        a.push(dword_ptr(0).fs())?;
        a.mov(dword_ptr(0).fs(), esp)?;
        a.mov(eax, 7)?;
        a.xor(edx, edx)?;
        a.xor(ecx, ecx)?;
        a.div(ecx)?;
        a.pop(dword_ptr(0).fs())?;
        a.add(esp, 4)?;
        a.ret()
    })
}

fn part(
    m: &mut Machine,
    at: u32,
    name: &'static str,
    want: u32,
    code: impl FnOnce(&mut CodeAssembler) -> Result<(), IcedError>,
) -> Result<(), NativeUnavailable> {
    place(m, at, code)?;
    match m.call(at, &[]) {
        Ok(got) if got == want => Ok(()),
        got => {
            eprintln!("[native] self-test, {name}: wanted 0x{want:x}, got {got:x?}");
            Err(NativeUnavailable::SelfTest(name))
        }
    }
}

fn place(
    m: &mut Machine,
    at: u32,
    code: impl FnOnce(&mut CodeAssembler) -> Result<(), IcedError>,
) -> Result<(), NativeUnavailable> {
    let bytes = CodeAssembler::new(32)
        .and_then(|mut a| {
            code(&mut a)?;
            a.assemble(u64::from(at))
        })
        .map_err(|_| NativeUnavailable::SelfTest("its own code"))?;
    m.mem_mut()
        .write_bytes(at, &bytes)
        .map_err(|_| NativeUnavailable::SelfTest("its own code"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_decide_from_their_flags() {
        let off = Rules::default();
        assert_eq!(allowed(&off), Ok(()));
        // Bits above the first only record or refine a rule that is off.
        let audit = Rules {
            shadow_stack: 2,
            control_flow_guard: 2,
            dynamic_code: 8,
        };
        assert_eq!(allowed(&audit), Ok(()));
        let no = |r, name| assert_eq!(allowed(&r), Err(NativeUnavailable::ProcessRule(name)));
        no(
            Rules {
                shadow_stack: 1,
                ..off
            },
            "forced shadow stacks",
        );
        no(
            Rules {
                control_flow_guard: 3,
                ..off
            },
            "forced control-flow guard",
        );
        no(
            Rules {
                dynamic_code: 1,
                ..off
            },
            "no dynamic code",
        );
    }

    #[test]
    fn this_windows_names_its_processor() {
        assert_eq!(native_processor(), Some(IMAGE_FILE_MACHINE_AMD64));
        assert_eq!(processor_of_the_system(), Some(IMAGE_FILE_MACHINE_AMD64), "as on a Windows without IsWow64Process2");
    }
}
