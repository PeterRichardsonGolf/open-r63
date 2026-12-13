//! `RS3_PRESENT_SHOTS=<dir>@<n>,<n>,...`: screenshots at given Present counts, so movies that
//! play inside one engine tick (no frame loop to hook) can still be captured.

#[test]
fn present_shots_spec_parses() {
    let (dir, at) = d3d8::parse_present_shots("/tmp/x@3, 40,7").unwrap();
    assert_eq!(dir, std::path::PathBuf::from("/tmp/x"));
    assert_eq!(at, vec![3, 7, 40]);
    assert!(d3d8::parse_present_shots("no-at-sign").is_none());
    assert!(d3d8::parse_present_shots("d@x").is_none());
}
