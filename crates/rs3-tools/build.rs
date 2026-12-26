//! `RS3_GIT` (`--version`, crash bundles), and the link options of the Linux programs.

mod git_commit;

fn main() {
    git_commit::tell_cargo();
    // Pin cosh/sinh to their GLIBC_2.2.5 versions (see src/glibc_compat.rs).
    let t = |k: &str| std::env::var(k).unwrap_or_default();
    if t("CARGO_CFG_TARGET_OS") == "linux"
        && t("CARGO_CFG_TARGET_ARCH") == "x86_64"
        && t("CARGO_CFG_TARGET_ENV") == "gnu"
    {
        println!("cargo:rustc-link-arg-bins=-Wl,--wrap=cosh,--wrap=sinh");
    }
}
