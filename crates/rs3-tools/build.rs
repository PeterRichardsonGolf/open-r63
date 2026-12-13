//! `RS3_GIT`: the commit this binary was built from (for crash bundles), `unknown` outside git.

fn main() {
    let git = std::process::Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=RS3_GIT={git}");
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    println!("cargo:rerun-if-changed=../../.git/refs/heads");
    // Pin cosh/sinh to their GLIBC_2.2.5 versions (see src/glibc_compat.rs).
    let t = |k: &str| std::env::var(k).unwrap_or_default();
    if t("CARGO_CFG_TARGET_OS") == "linux"
        && t("CARGO_CFG_TARGET_ARCH") == "x86_64"
        && t("CARGO_CFG_TARGET_ENV") == "gnu"
    {
        println!("cargo:rustc-link-arg-bins=-Wl,--wrap=cosh,--wrap=sinh");
    }
}
