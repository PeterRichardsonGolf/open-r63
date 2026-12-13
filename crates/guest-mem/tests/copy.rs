use guest_mem::{GuestMemory, Prot};

#[test]
fn copy_within_moves_bytes_between_guest_ranges() {
    let mut m = GuestMemory::new().unwrap();
    let a = 0x0500_0000;
    m.map(a, 0x3000, Prot::RW).unwrap();
    let data: Vec<u8> = (0..0x1800u32).map(|i| (i * 7) as u8).collect();
    m.write_bytes(a + 0x10, &data).unwrap();
    m.copy_within(a + 0x10, a + 0x1800, 0x1800 - 0x10).unwrap();
    let mut out = vec![0u8; 0x1800 - 0x10];
    m.read_bytes(a + 0x1800, &mut out).unwrap();
    assert_eq!(out, data[..0x1800 - 0x10]);
}

#[test]
fn copy_within_overlapping_downwards_is_a_memmove() {
    let mut m = GuestMemory::new().unwrap();
    let a = 0x0500_0000;
    m.map(a, 0x1000, Prot::RW).unwrap();
    m.write_bytes(a, &[1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
    m.copy_within(a + 2, a, 6).unwrap();
    let mut out = [0u8; 8];
    m.read_bytes(a, &mut out).unwrap();
    assert_eq!(out, [3, 4, 5, 6, 7, 8, 7, 8]);
}

#[test]
fn copy_within_into_or_from_unmapped_memory_fails_and_writes_nothing() {
    let mut m = GuestMemory::new().unwrap();
    let a = 0x0500_0000;
    m.map(a, 0x1000, Prot::RW).unwrap();
    m.write_bytes(a, &[9; 16]).unwrap();
    assert!(m.copy_within(a, a + 0xFF8, 16).is_err());
    assert_eq!(m.read_u64(a + 0xFF8).unwrap(), 0);
    assert!(m.copy_within(a + 0xFF8, a, 16).is_err());
    assert_eq!(m.read_u8(a).unwrap(), 9);
}
