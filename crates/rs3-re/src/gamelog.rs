//! The game's own log (`RavenShield.log`, `UCC.log`) normalised for comparison and commit:
//! CRs removed, and machine- or run-specific values (time stamps, host and user names, paths,
//! CPU speed, memory sizes, the video adapter's identity, network addresses) masked.

/// Prefixes whose rest of line is machine- or run-specific.
const MASKED: &[&str] = &[
    "Init: Detected: ",
    "Init: Base directory: ",
    "Init: Computer: ",
    "Init: User: ",
    "Init: CPU Page size=",
    "Init: CPU Detected: ",
    "Init: CPU Features: ",
    "Init: CPU Speed=",
    "Init: Memory total: ",
    "Init: Working set: ",
    "Log: D3D Device: ",
    "Init: D3D Device: ",
    "Init: D3D Detected: ",
    "Log: Startup time: ",
    "Init: WinSock: I am ",
];

/// Prefixes whose rest of line is a time stamp.
const TIMES: &[&str] = &["Log: Log file open, ", "Uninitialized: Log file closed, "];

fn normalise_line(line: &str) -> String {
    let line = line.trim_end_matches('\r');
    if let Some(p) = TIMES.iter().find(|p| line.starts_with(**p)) {
        return format!("{p}<time>");
    }
    if let Some(p) = MASKED.iter().find(|p| line.starts_with(**p)) {
        return format!("{}{}", p.trim_end_matches(['=', ' ']), ": <masked>").replace("::", ":");
    }
    // Adapter list entries ("Log: \t<driver>/<name>").
    if line.starts_with("Log: \t") {
        return "Log: \t<adapter>".into();
    }
    line.to_string()
}

/// The whole log, one normalised line per input line.
pub fn normalise_log(text: &str) -> String {
    normalise_log_skipping(text, &[])
}

/// [`normalise_log`], also dropping lines that contain any of `skip`.
pub fn normalise_log_skipping(text: &str, skip: &[&str]) -> String {
    let mut out = String::new();
    for line in text.lines() {
        if skip.iter().any(|s| line.contains(s)) {
            continue;
        }
        out.push_str(&normalise_line(line));
        out.push('\n');
    }
    out
}
