//! Normalising the game's own log (RavenShield.log / UCC.log) for comparison and commit.

use rs3_re::gamelog::normalise_log;

const LOG: &str = "Log: Log file open, 01/02/03 04:05:06\r
Init: Detected: Microsoft Windows NT 6.2 (Build: 9200)\r
Init: Version: 412\r
Init: Base directory: S:\\some\\place\\system\\\r
Init: Computer: SOMEHOST\r
Init: User: someone\r
Init: CPU Page size=4096, Processors=7\r
Init: CPU Speed=1234.567890 MHz\r
Init: Memory total: Phys=1234567K Pagef=2345678K Virt=3456789K\r
Init: Working set: 2000000 / 2000000\r
Log: Bound to Core.dll\r
Log: D3D Device: 1234M of video memory\r
Log: \tsome_driver.dll/Some Adapter\r
Init: D3D Device: szDescription=Some Adapter\r
Init: D3D Device: dwVendorId=4660\r
Log: Enter SetRes: 640x480 Fullscreen 0\r
Log: Startup time: 3.086066 seconds\r
Init: WinSock: I am somehost (203.0.113.9)\r
Log: Bound to DareAudio.dll\r
Uninitialized: Log file closed, 01/02/03 04:05:07\r
";

#[test]
fn machine_specific_lines_are_masked() {
    let n = normalise_log(LOG);
    for secret in [
        "SOMEHOST",
        "someone",
        "somehost",
        "203.0.113.9",
        "S:\\some",
        "Processors=7",
        "1234.567890",
        "1234567K",
        "1234M",
        "4660",
        "Some Adapter",
    ] {
        assert!(!n.contains(secret), "{secret} leaked:\n{n}");
    }
    assert!(n.contains("Init: Computer: <masked>"));
    assert!(n.contains("Log: Log file open, <time>"));
    assert!(n.contains("Log: Startup time: <masked>"));
}

#[test]
fn engine_facts_are_kept_in_order() {
    let n = normalise_log(LOG);
    let lines: Vec<&str> = n.lines().collect();
    assert_eq!(lines[2], "Init: Version: 412");
    assert!(lines.contains(&"Log: Bound to Core.dll"));
    assert!(lines.contains(&"Log: Enter SetRes: 640x480 Fullscreen 0"));
    let core = lines
        .iter()
        .position(|l| *l == "Log: Bound to Core.dll")
        .unwrap();
    let setres = lines
        .iter()
        .position(|l| l.starts_with("Log: Enter SetRes"))
        .unwrap();
    assert!(core < setres);
    assert!(!n.contains('\r'));
}

#[test]
fn lines_matching_a_skip_pattern_are_dropped() {
    let n = rs3_re::gamelog::normalise_log_skipping(LOG, &["DareAudio"]);
    assert!(!n.contains("DareAudio"));
    assert!(n.contains("Bound to Core.dll"));
}
