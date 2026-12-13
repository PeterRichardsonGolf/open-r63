use guest_mem::{GuestMemory, Prot};

#[test]
fn unmap_frees_pages_and_remap_reads_zero() {
    let mut m = GuestMemory::new().unwrap();
    let a = 0x0500_0000;
    m.map(a, 0x3000, Prot::RW).unwrap();
    m.write_u32(a + 0x1000, 0xDEAD_BEEF).unwrap();
    m.unmap(a, 0x3000).unwrap();
    assert!(!m.is_mapped(a, 1));
    assert!(m.read_u32(a + 0x1000).is_err());
    assert_eq!(m.find_free(0x3000, 0x1000, a), Some(a));
    m.map(a, 0x3000, Prot::RW).unwrap();
    assert_eq!(m.read_u32(a + 0x1000).unwrap(), 0);
}

#[test]
fn unmap_of_unmapped_range_is_an_error() {
    let mut m = GuestMemory::new().unwrap();
    assert!(m.unmap(0x0600_0000, 0x1000).is_err());
}
