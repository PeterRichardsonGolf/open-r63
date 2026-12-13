//! A guest string op whose access wraps past 4 GiB must fault, not crash the host
//! (own test binary: before the fix this killed the process).

use guest_mem::{GuestMemory, Prot};
use x86_jit::{ExecError, Machine};

#[test]
fn string_op_wrapping_4gib_faults() {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(0, 0x1000, Prot::RW).unwrap(); // page 0 mapped, so only the start page is unmapped
    mem.map(0x0040_0000, 0x1000, Prot::RX).unwrap();
    mem.map(0x0041_0000, 0x1000, Prot::RW).unwrap();
    // mov esi, 0xFFFFFFFE; mov edi, 0x410000; movsd; ret
    let code = [
        0xBE, 0xFE, 0xFF, 0xFF, 0xFF, 0xBF, 0x00, 0x00, 0x41, 0x00, 0xA5, 0xC3,
    ];
    mem.write_bytes(0x0040_0000, &code).unwrap();
    let mut m = Machine::new(mem).unwrap();
    match m.call(0x0040_0000, &[]) {
        Err(ExecError::PageFault {
            addr, write: false, ..
        }) => assert_eq!(addr, 0xFFFF_FFFE),
        other => panic!("{other:?}"),
    }
}
