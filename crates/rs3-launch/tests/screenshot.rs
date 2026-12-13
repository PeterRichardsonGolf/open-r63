//! The F12 screenshot key saves numbered PNGs.

#[test]
fn screenshots_are_numbered_pngs() {
    let dir = std::env::temp_dir().join(format!("rs3-shots-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let img = rs3_launch::Image {
        w: 2,
        h: 1,
        rgba: vec![255, 0, 0, 255, 0, 255, 0, 255],
    };
    let a = rs3_launch::save_screenshot(&dir, &img).unwrap();
    let b = rs3_launch::save_screenshot(&dir, &img).unwrap();
    assert_eq!(a.file_name().unwrap(), "rs3-0001.png");
    assert_eq!(b.file_name().unwrap(), "rs3-0002.png");
    assert_eq!(&std::fs::read(&a).unwrap()[1..4], b"PNG");
    let _ = std::fs::remove_dir_all(&dir);
}
