//! Synthetic stand-ins for build 412 modules in hook tests: a PE header carrying a module's build
//! 412 numbers (`data/pe-identity-1.60.csv`), `nop` runs for the stretches of a function the
//! hooks decode through, and code built with the assembler. No game bytes.
#![allow(dead_code)]

use guest_mem::GuestMemory;
use iced_x86::code_asm::CodeAssembler;

/// `module`'s row of `data/pe-identity-1.60.csv`: TimeDateStamp, SizeOfImage, CheckSum (0 where
/// the table leaves the cell empty, as it is then not compared).
pub fn identity_row(module: &str) -> (u32, u32, u32) {
    let id = x86_jit::pe_id::build_412(module)
        .unwrap_or_else(|| panic!("{module} is not in the identity table"));
    (id.time_date_stamp, id.size_of_image, id.checksum.unwrap_or(0))
}

/// A PE32 header at `base` with `module`'s build 412 numbers.
pub fn header(mem: &mut GuestMemory, base: u32, module: &str) {
    header_stamped(mem, base, module, None);
}

/// As [`header`], with `stamp` (when given) as the TimeDateStamp instead of build 412's.
pub fn header_stamped(mem: &mut GuestMemory, base: u32, module: &str, stamp: Option<u32>) {
    let (time_date_stamp, size_of_image, checksum) = identity_row(module);
    mem.write_u16(base, 0x5A4D).unwrap();
    mem.write_u32(base + 0x3c, 0x80).unwrap();
    mem.write_u32(base + 0x80, 0x4550).unwrap();
    mem.write_u32(base + 0x88, stamp.unwrap_or(time_date_stamp)).unwrap();
    mem.write_u16(base + 0x98, 0x10b).unwrap();
    mem.write_u32(base + 0x98 + 56, size_of_image).unwrap();
    mem.write_u32(base + 0x98 + 64, checksum).unwrap();
}

/// The TimeDateStamp of the header at `base` changed: another build of the module.
pub fn restamp(mem: &mut GuestMemory, base: u32) {
    let at = base + mem.read_u32(base + 0x3c).unwrap() + 8;
    let v = mem.read_u32(at).unwrap();
    mem.write_u32(at, v ^ 1).unwrap();
}

/// `nop`s over `from..to`: a function's stretch that the hooks decode through on the way to a
/// site.
pub fn nops(mem: &mut GuestMemory, from: u32, to: u32) {
    mem.write_bytes(from, &vec![0x90; (to - from) as usize]).unwrap();
}

/// The code `f` assembles, for address `at`.
pub fn asm(at: u32, f: impl FnOnce(&mut CodeAssembler)) -> Vec<u8> {
    let mut a = CodeAssembler::new(32).unwrap();
    f(&mut a);
    a.assemble(u64::from(at)).unwrap()
}

/// Assembles `f` at `at` and writes it there; returns its length.
pub fn put(mem: &mut GuestMemory, at: u32, f: impl FnOnce(&mut CodeAssembler)) -> u32 {
    let c = asm(at, f);
    mem.write_bytes(at, &c).unwrap();
    c.len() as u32
}
