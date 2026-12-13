//! Keep the Linux binary loadable on older glibc.
//!
//! glibc 2.44 added `cosh`/`sinh` as new default-versioned symbols (`GLIBC_2.44`). A build on a
//! 2.44 host would then refuse to start on a 2.43 host, though the old `GLIBC_2.2.5` versions
//! still exist (and compute the same thing). `build.rs` passes `--wrap=cosh`/`--wrap=sinh`, so
//! every reference (naga's constant evaluator calls them) lands on the shims below, which bind
//! the old version explicitly. `tools/check-glibc.sh` fails the build if anything newer than
//! 2.43 slips in.

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
std::arch::global_asm!(
    ".symver rs3_old_cosh, cosh@GLIBC_2.2.5",
    ".symver rs3_old_sinh, sinh@GLIBC_2.2.5",
    ".globl __wrap_cosh",
    ".type __wrap_cosh, @function",
    "__wrap_cosh:",
    "jmp rs3_old_cosh@PLT",
    ".globl __wrap_sinh",
    ".type __wrap_sinh, @function",
    "__wrap_sinh:",
    "jmp rs3_old_sinh@PLT",
);
