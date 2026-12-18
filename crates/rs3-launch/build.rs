//! `RS3_BUILD_COMMIT`: the short commit this build came from, `unknown` outside a git checkout
//! of this project (a source archive, for example, even one unpacked inside another checkout).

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
    // Only a checkout whose top folder is this workspace's: an archive unpacked inside some
    // other repository must not take that repository's commit.
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let ours = git(&["rev-parse", "--show-toplevel"]).is_some_and(|top| {
        matches!((std::fs::canonicalize(top), std::fs::canonicalize(&here)), (Ok(a), Ok(b)) if a == b)
    });
    let git = |args: &[&str]| if ours { git(args) } else { None };
    let commit = git(&["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=RS3_BUILD_COMMIT={commit}");
    // Rebuild when the checked-out commit moves; with no git, never.
    for p in ["HEAD", "refs/heads"] {
        if let Some(path) = git(&["rev-parse", "--git-path", p]).filter(|f| std::path::Path::new(f).exists()) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    println!("cargo:rerun-if-changed=build.rs");
}
