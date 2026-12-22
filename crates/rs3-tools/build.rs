//! `RS3_GIT`: the commit this binary was built from (`--version`, crash bundles), `unknown` outside
//! a git checkout of this project.

fn main() {
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .filter(|s| !s.is_empty())
    };
    // Only a checkout whose top folder is this workspace's (as in rs3-launch's build.rs): a source
    // archive unpacked inside some other repository must not take that repository's commit.
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let ours = git(&["rev-parse", "--show-toplevel"]).is_some_and(|top| {
        matches!((std::fs::canonicalize(top), std::fs::canonicalize(&here)), (Ok(a), Ok(b)) if a == b)
    });
    let git = |args: &[&str]| if ours { git(args) } else { None };
    let commit = git(&["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=RS3_GIT={commit}");
    // Rebuild when the checked-out commit moves; with no git, never.
    for p in ["HEAD", "refs/heads"] {
        if let Some(path) = git(&["rev-parse", "--git-path", p]).filter(|f| std::path::Path::new(f).exists()) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    println!("cargo:rerun-if-changed=build.rs");
    // Pin cosh/sinh to their GLIBC_2.2.5 versions (see src/glibc_compat.rs).
    let t = |k: &str| std::env::var(k).unwrap_or_default();
    if t("CARGO_CFG_TARGET_OS") == "linux"
        && t("CARGO_CFG_TARGET_ARCH") == "x86_64"
        && t("CARGO_CFG_TARGET_ENV") == "gnu"
    {
        println!("cargo:rustc-link-arg-bins=-Wl,--wrap=cosh,--wrap=sinh");
    }
}
