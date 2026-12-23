//! The first clock read of the process is a trapped guest `rdtsc`. Alone in this file: any other test in
//! the process could have read the clock before it.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use guest_mem::{GuestMemory, Prot};
use x86_jit::Machine;
use x86_jit::native::NativeOptions;

const CODE: u32 = 0x0040_0000;

#[test]
fn the_first_clock_read_can_be_a_trapped_guest_rdtsc() {
    let mut mem = GuestMemory::new_identity().unwrap();
    mem.map(CODE, 0x1000, Prot::RX).unwrap();
    // rdtsc; ret
    mem.write_bytes(CODE, &[0x0F, 0x31, 0xC3]).unwrap();
    let opts = NativeOptions { virtual_tsc: true, ..Default::default() };
    let mut m = Machine::new_native_with(mem, opts).unwrap();
    let first = m.call(CODE, &[]).unwrap();
    let second = m.call(CODE, &[]).unwrap();
    assert_eq!(x86_jit::native::virtual_tsc_reads(), 2, "both trapped");
    assert!(second > first, "{first} then {second}");
}
