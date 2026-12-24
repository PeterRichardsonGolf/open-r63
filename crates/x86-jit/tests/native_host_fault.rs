//! A fault in host code is not the guest's: our signal handler hands it to whatever handled the
//! signal before. Each case ends its process, so each runs in a child: this test binary, started
//! again for the one test with [`CHILD`] set.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use std::os::unix::process::ExitStatusExt;
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use guest_mem::{GuestMemory, Prot};
use x86_jit::{ExecError, Machine};

const CHILD: &str = "X86_JIT_HOST_FAULT_CHILD";
/// What the child prints right before it faults.
const READY: &str = "the guest's own fault was caught; now the host fault";
const CODE: u32 = 0x0040_0000;
/// The host address the child reads: never mapped.
const BAD: usize = 8;

fn is_child() -> bool {
    std::env::var_os(CHILD).is_some()
}

/// Runs the test `name` of this binary in a child process: how it ended, and whether it got as
/// far as the host fault.
fn run_child(name: &str) -> (ExitStatus, bool) {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([name, "--exact", "--nocapture"])
        .env(CHILD, "1")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    // The child prints a few lines: the pipe holds them until it has ended.
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(10) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("the child hangs");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let out = child.wait_with_output().unwrap();
    (
        out.status,
        String::from_utf8_lossy(&out.stdout).contains(READY),
    )
}

/// The child: a native machine, a guest fault that our handler catches (so it is in place), then
/// a read of [`BAD`] in host code.
fn fault_in_host_code() -> ! {
    // SAFETY: plain setrlimit; the child is meant to die, without a core file.
    unsafe {
        let none = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        libc::setrlimit(libc::RLIMIT_CORE, &raw const none);
    }
    let mut mem = GuestMemory::new_identity().unwrap();
    mem.map(CODE, 0x1000, Prot::RX).unwrap();
    // mov eax, [0]; ret
    mem.write_bytes(CODE, &[0xA1, 0, 0, 0, 0, 0xC3]).unwrap();
    let mut m = Machine::new_native(mem).unwrap();
    let guest_fault = ExecError::PageFault {
        eip: CODE,
        addr: 0,
        write: false,
    };
    assert_eq!(m.call(CODE, &[]), Err(guest_fault));
    println!("{READY}");
    // SAFETY: none: the read faults, which is the point. The process ends here.
    let v = unsafe { std::ptr::read_volatile(BAD as *const u32) };
    panic!("host address {BAD} reads {v}");
}

unsafe extern "C" fn exit_42(_: libc::c_int, info: *mut libc::siginfo_t, _: *mut libc::c_void) {
    // SAFETY: the kernel's siginfo, handed on by our handler; _exit is safe in a signal handler.
    unsafe {
        libc::_exit(if (*info).si_addr() as usize == BAD {
            42
        } else {
            43
        })
    }
}

#[test]
fn a_host_fault_goes_to_the_handler_before_ours() {
    if is_child() {
        // SAFETY: installs a SIGSEGV handler that only ends the process.
        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = exit_42 as *const () as usize;
            sa.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
            libc::sigemptyset(&mut sa.sa_mask);
            assert_eq!(libc::sigaction(libc::SIGSEGV, &sa, std::ptr::null_mut()), 0);
        }
        fault_in_host_code();
    }
    let (status, ready) = run_child("a_host_fault_goes_to_the_handler_before_ours");
    assert!(ready, "the child ended before the host fault: {status}");
    assert_eq!(status.code(), Some(42), "{status}");
}

#[test]
fn a_host_fault_without_a_handler_still_kills_the_process() {
    if is_child() {
        fault_in_host_code();
    }
    let (status, ready) = run_child("a_host_fault_without_a_handler_still_kills_the_process");
    assert!(ready, "the child ended before the host fault: {status}");
    assert_eq!(status.signal(), Some(libc::SIGSEGV), "{status}");
}
