//! End to end: `RS3_EXEC=native` on a machine whose low 4 GiB is taken falls back to the JIT and
//! says why (its own binary: it takes low memory for the whole process).
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use rs3_launch::backend::{self, Choice};
use x86_jit::ExecMode;

#[test]
fn native_with_low_memory_taken_runs_the_jit_and_says_why() {
    // The fallback is what this test checks: the both-mode runner's RS3_EXEC_REQUIRE=1 would make
    // it a panic.
    // SAFETY: the only test in this binary; nothing else reads the environment.
    unsafe { std::env::remove_var("RS3_EXEC_REQUIRE") };
    // SAFETY: one page at a fixed low address that nothing else in this process uses.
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
    let (m, why) = backend::new_machine(Choice::Native, Default::default());
    assert_eq!(m.exec_mode(), ExecMode::Jit);
    let why = why.expect("a reason");
    assert!(why.contains("low 4 GiB"), "{why}");
    let v = backend::exec_json(&m, 1);
    assert_eq!(v["backend"], "jit");
    assert_eq!(v["fallback_reason"], why.as_str());
}
