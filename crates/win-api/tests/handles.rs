use win_api::HandleTable;

#[test]
fn handles_start_at_0x100_step_4_and_close_once() {
    let mut t: HandleTable<&'static str> = HandleTable::default();
    let a = t.insert("a");
    let b = t.insert("b");
    assert_eq!((a, b), (0x100, 0x104));
    assert_eq!(t.get(b), Some(&"b"));
    assert_eq!(t.close(a), Some("a"));
    assert_eq!(t.close(a), None);
    assert_eq!(t.get(a), None);
    assert_eq!(t.get(0), None);
    assert_eq!(t.insert("c"), 0x108, "handles are not reused");
}
