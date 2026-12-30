//! A short `rep movs` / `rep stos` run (DF clear) does not call the string helper at all; a long
//! one still does, once. (Own test binary: the counts are process-wide.)

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::Machine;

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;

fn calls(count: u32, std_flag: bool) -> u64 {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1000, Prot::RX).unwrap();
    mem.map(DATA, 0x4000, Prot::RW).unwrap();
    let mut a = CodeAssembler::new(32).unwrap();
    a.mov(esi, DATA + 0x2000).unwrap();
    a.mov(edi, DATA + 0x3000).unwrap();
    a.mov(ecx, count).unwrap();
    if std_flag { a.std().unwrap() } else { a.cld().unwrap() }
    a.rep().movsd().unwrap();
    a.mov(ecx, count).unwrap();
    a.rep().stosb().unwrap();
    a.cld().unwrap();
    a.ret().unwrap();
    let code = a.assemble(u64::from(CODE)).unwrap();
    mem.write_bytes(CODE, &code).unwrap();
    let mut m = Machine::new(mem).unwrap();
    m.set_exit_stats(true);
    let before: u64 = x86_jit::string_counts().iter().filter(|e| e.0.ends_with(":calls")).map(|e| e.1).sum();
    m.call(CODE, &[]).unwrap();
    let after: u64 = x86_jit::string_counts().iter().filter(|e| e.0.ends_with(":calls")).map(|e| e.1).sum();
    after - before
}

#[test]
fn short_runs_skip_the_helper_and_long_or_backward_runs_use_it() {
    // The inline loop needs guest memory checked by the host's MMU (`hwfault`, Linux only). With
    // the software checks of the other hosts every run goes through the helper.
    let short = if cfg!(all(target_os = "linux", target_arch = "x86_64")) { 0 } else { 2 };
    assert_eq!(calls(1, false), short);
    assert_eq!(calls(3, false), short);
    assert_eq!(calls(16, false), short);
    assert_eq!(calls(17, false), 2, "movsd and stosb");
    assert_eq!(calls(300, false), 2);
    assert_eq!(calls(3, true), 2, "DF set");
}
