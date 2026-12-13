//! Reads into a new vector: the same bytes and the same errors as `read_bytes` into a buffer.

use guest_mem::{GuestMemory, MemError, Prot};

fn memory() -> (GuestMemory, u32) {
    let mut m = GuestMemory::new().unwrap();
    let a = 0x0600_0000;
    m.map(a, 0x3000, Prot::RW).unwrap();
    let data: Vec<u8> = (0..0x3000u32).map(|i| (i * 13 + 5) as u8).collect();
    m.write_bytes(a, &data).unwrap();
    (m, a)
}

#[test]
fn read_vec_returns_the_bytes_read_bytes_returns() {
    let (m, a) = memory();
    for (at, len) in [(0, 0), (3, 1), (0xFF0, 0x20), (0x10, 0x2FF0), (0x2FFF, 1)] {
        let mut want = vec![0u8; len];
        m.read_bytes(a + at, &mut want).unwrap();
        assert_eq!(m.read_vec(a + at, len).unwrap(), want, "at {at:#x} len {len:#x}");
    }
}

#[test]
fn read_vec_of_unmapped_memory_fails_as_read_bytes_does() {
    let (m, a) = memory();
    for (at, len) in [(0x2FF0, 0x20), (0x3000, 4), (0x1000_0000, 0x2000)] {
        let mut buf = vec![0u8; len];
        let want = m.read_bytes(a.wrapping_add(at), &mut buf).unwrap_err();
        assert_eq!(m.read_vec(a.wrapping_add(at), len), Err(want));
    }
    assert!(matches!(m.read_vec(0xFFFF_FFF0, 0x20), Err(MemError::Unmapped { .. })));
}

#[test]
fn read_u16s_reads_little_endian_halves() {
    let (m, a) = memory();
    for (at, n) in [(0, 0), (1, 3), (0xFFE, 2), (0x20, 0x17F0)] {
        let mut bytes = vec![0u8; 2 * n];
        m.read_bytes(a + at, &mut bytes).unwrap();
        let want: Vec<u16> = bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(m.read_u16s(a + at, n).unwrap(), want, "at {at:#x} n {n}");
    }
    let mut buf = [0u8; 8];
    let want = m.read_bytes(a + 0x2FFC, &mut buf).unwrap_err();
    assert_eq!(m.read_u16s(a + 0x2FFC, 4), Err(want));
}
