//! The native-execution probe: can this machine run 32-bit guest code in compatibility mode?
#![cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]

use std::sync::Mutex;

use x86_jit::native::{self, NativeUnavailable};

/// The probe reserves the low 4 GiB for a moment, so the tests here take turns.
static LOCK: Mutex<()> = Mutex::new(());

#[test]
fn probe_ok_on_this_machine() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(native::probe(), Ok(()));
}

/// On Windows the probe does not look at the low 4 GiB: the reservation itself does.
#[cfg(target_os = "linux")]
#[test]
fn probe_refuses_when_low_memory_is_taken() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: a fresh anonymous page at a fixed low address that nothing else uses.
    let p = unsafe {
        libc::mmap(
            0x2000_0000 as *mut libc::c_void,
            0x1000,
            libc::PROT_READ,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED_NOREPLACE,
            -1,
            0,
        )
    };
    assert_eq!(p as usize, 0x2000_0000);
    let r = native::probe();
    // SAFETY: the page mapped above.
    unsafe { libc::munmap(p, 0x1000) };
    assert_eq!(r, Err(NativeUnavailable::LowMemoryTaken));
}

#[test]
fn reasons_read_as_sentences() {
    for (why, part) in [
        (NativeUnavailable::Platform, "Windows"),
        (NativeUnavailable::NoCompat32, "32-bit"),
        (NativeUnavailable::LdtDenied, "modify_ldt"),
        (NativeUnavailable::NoFsgsbase, "FSGSBASE"),
        (NativeUnavailable::LowMemoryTaken, "4 GiB"),
        (NativeUnavailable::Processor, "Intel"),
        (NativeUnavailable::ProcessRule("no dynamic code"), "forbids it: no dynamic code"),
        (NativeUnavailable::SelfTest("arithmetic"), "at the start: arithmetic"),
        (NativeUnavailable::VirtualClock, "virtual clock"),
    ] {
        let text = why.to_string();
        assert!(text.contains(part), "{text}");
        assert!(text.contains(' ') && !text.ends_with('.'), "goes into a sentence: {text}");
    }
}

#[cfg(windows)]
mod on_windows {
    use std::ptr::null;

    use guest_mem::GuestMemory;
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
        GetExitCodeProcess, InitializeProcThreadAttributeList, PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY,
        PROCESS_INFORMATION, STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute,
        WaitForSingleObject,
    };
    use x86_jit::Machine;

    use super::*;

    fn mapped_pages(m: &Machine) -> usize {
        (0..=0xF_FFFFu32).filter(|p| m.mem().is_mapped(p << 12, 1)).count()
    }

    #[test]
    fn the_self_test_passes_here_and_leaves_nothing_behind() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut m = Machine::new_native(GuestMemory::new_identity().unwrap()).unwrap();
        let handlers = |m: &Machine| m.mem().read_u32(m.cpu().fs_base).unwrap();
        let before = (mapped_pages(&m), m.cpu().gpr, m.cpu().flags, handlers(&m));
        assert_eq!(m.native_self_test(), Ok(()));
        assert_eq!((mapped_pages(&m), m.cpu().gpr, m.cpu().flags, handlers(&m)), before);
        assert_eq!(m.native_last_context(), None, "its fault is not the game's");
        assert_eq!(m.native_self_test(), Ok(()), "a second time");
    }

    /// On the command line of the children only: a test name to leave out, which no test has.
    const CHILD: &str = "this-is-the-child";

    /// Whether the processor has shadow stacks: without them Windows ignores the rule.
    fn has_shadow_stacks() -> bool {
        std::arch::x86_64::__cpuid(0).eax >= 7 && std::arch::x86_64::__cpuid_count(7, 0).ecx & (1 << 7) != 0
    }

    /// Not a test: what the children below run. Says by its exit code what the probe said.
    #[test]
    #[ignore = "only as a child of each_forced_rule_is_named"]
    fn child_probe() {
        // With `--include-ignored` it would end the whole test program.
        if !std::env::args().any(|a| a == CHILD) {
            return;
        }
        std::process::exit(match native::probe() {
            Ok(()) => 40,
            Err(NativeUnavailable::ProcessRule("forced shadow stacks")) => 41,
            Err(NativeUnavailable::ProcessRule("forced control-flow guard")) => 42,
            Err(NativeUnavailable::ProcessRule("no dynamic code")) => 43,
            Err(_) => 44,
        });
    }

    /// Runs [`child_probe`] in a process of its own with these rules (the two words of
    /// `PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY`), and gives its exit code. Nothing outside that
    /// process changes.
    fn probe_under(rules: [u64; 2]) -> u32 {
        let exe = std::env::current_exe().unwrap();
        let mut line: Vec<u16> =
            format!("\"{}\" --exact on_windows::child_probe --ignored --skip {CHILD}\0", exe.to_str().unwrap())
                .encode_utf16()
                .collect();
        let mut size = 0;
        // SAFETY: the first call only asks for the size; the list, the rules and the command line outlive
        // their use, and both handles are closed once.
        unsafe {
            InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size);
            let mut list = vec![0u64; size.div_ceil(8)];
            let mut start: STARTUPINFOEXW = std::mem::zeroed();
            start.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            start.lpAttributeList = list.as_mut_ptr().cast();
            assert_ne!(InitializeProcThreadAttributeList(start.lpAttributeList, 1, 0, &mut size), 0);
            let ok = UpdateProcThreadAttribute(
                start.lpAttributeList,
                0,
                PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY as usize,
                rules.as_ptr().cast(),
                size_of_val(&rules),
                std::ptr::null_mut(),
                null(),
            );
            assert_ne!(ok, 0, "{}", std::io::Error::last_os_error());
            let mut p: PROCESS_INFORMATION = std::mem::zeroed();
            let ok = CreateProcessW(
                null(),
                line.as_mut_ptr(),
                null(),
                null(),
                0,
                EXTENDED_STARTUPINFO_PRESENT,
                null(),
                null(),
                (&raw const start).cast(),
                &mut p,
            );
            let error = std::io::Error::last_os_error();
            DeleteProcThreadAttributeList(start.lpAttributeList);
            assert_ne!(ok, 0, "{error}");
            let ended = WaitForSingleObject(p.hProcess, 20_000) == WAIT_OBJECT_0;
            let mut code = 0;
            if ended {
                assert_ne!(GetExitCodeProcess(p.hProcess, &mut code), 0, "{}", std::io::Error::last_os_error());
            } else {
                TerminateProcess(p.hProcess, 1);
                WaitForSingleObject(p.hProcess, 5_000);
            }
            CloseHandle(p.hThread);
            CloseHandle(p.hProcess);
            assert!(ended, "the child hangs");
            code
        }
    }

    #[test]
    fn each_forced_rule_is_named() {
        // The "always on" values of the rules' fields.
        const NO_DYNAMIC_CODE: u64 = 1 << 36;
        const CONTROL_FLOW_GUARD: u64 = 1 << 40;
        const SHADOW_STACKS: u64 = 1 << 28; // in the second word
        assert_eq!(probe_under([0, 0]), 40, "no rule");
        assert_eq!(probe_under([NO_DYNAMIC_CODE, 0]), 43);
        assert_eq!(probe_under([CONTROL_FLOW_GUARD, 0]), 42);
        if has_shadow_stacks() {
            assert_eq!(probe_under([0, SHADOW_STACKS]), 41);
        } else {
            println!("no shadow stacks here: that rule is not tested");
        }
    }
}
