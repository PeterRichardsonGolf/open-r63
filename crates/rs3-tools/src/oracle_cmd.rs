//! `rs3 oracle-log`: the game's own log (RavenShield.log / UCC.log), normalised for comparison
//! and commit (machine-specific values masked).

use std::path::Path;
use std::process::ExitCode;

pub fn run(log: &Path) -> Result<ExitCode, Box<dyn std::error::Error>> {
    let bytes = std::fs::read(log)?;
    print!(
        "{}",
        rs3_re::gamelog::normalise_log(&String::from_utf8_lossy(&bytes))
    );
    Ok(ExitCode::SUCCESS)
}
