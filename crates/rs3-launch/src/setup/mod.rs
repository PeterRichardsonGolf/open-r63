//! First-start setup: find the game in the Steam libraries, tell a stock 1.60 game folder from a
//! changed one, make the profiles and remember what was found.

pub mod check;
pub mod copy;
pub mod releases;
pub mod run;
pub mod state;
pub mod steam;
pub mod stocklist;

/// A size for the player: `under 1 MB`, `640 MB`, `1.1 GB`, `212 GB`.
pub fn size_text(bytes: u64) -> String {
    const MB: f64 = 1_000_000.0;
    let b = bytes as f64;
    if b < MB {
        "under 1 MB".into()
    } else if b < 1000.0 * MB {
        format!("{:.0} MB", b / MB)
    } else if b >= 10_000.0 * MB {
        format!("{:.0} GB", b / (1000.0 * MB))
    } else {
        format!("{:.1} GB", b / (1000.0 * MB))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_in_mb_and_gb() {
        assert_eq!(size_text(1), "under 1 MB");
        assert_eq!(size_text(640_400_000), "640 MB");
        assert_eq!(size_text(212_400_000_000), "212 GB");
        assert_eq!(size_text(1_120_000_000), "1.1 GB");
    }
}
