//! Native execution: FS follows the guest thread. A cooperative thread switch (a host function
//! changing `Cpu::fs_base`) makes the guest see the other thread's TEB through `fs:`.
#![cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]

use std::sync::Mutex;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, HostRet, Machine};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;
const IAT: u32 = DATA + 0x100;
/// The second thread's TEB (the first is the machine's own).
const TEB2: u32 = 0x7FFD_C000;

static LOCK: Mutex<()> = Mutex::new(());

/// Swaps the running guest thread's TEB between the main one and TEB2, as a cooperative switch
/// inside a blocking call does.
fn toggle_teb(m: &mut Machine) -> Result<HostRet, ExecError> {
    let main = m.mem().read_u32(DATA + 0x80)?;
    let c = m.cpu_mut();
    c.fs_base = if c.fs_base == TEB2 { main } else { TEB2 };
    Ok(HostRet::Ret)
}

fn machine() -> Machine {
    let mut mem = GuestMemory::new_identity().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    mem.map(TEB2, 0x1000, Prot::RW).unwrap();
    mem.write_u32(TEB2 + 0x18, TEB2).unwrap();
    mem.write_u32(TEB2, 0xFFFF_FFFF).unwrap();
    let mut m = Machine::new_native(mem).unwrap();
    let main = m.cpu().fs_base;
    m.mem_mut().write_u32(DATA + 0x80, main).unwrap();
    let t = m.register_host("test.dll", "toggle_teb", toggle_teb);
    m.mem_mut().write_u32(IAT, t).unwrap();
    m
}

#[test]
fn switch_in_host_fn_resumes_other_thread_with_its_teb() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine();
    let mut a = CodeAssembler::new(32).unwrap();
    for slot in 0..3u32 {
        a.mov(eax, dword_ptr(0x18).fs()).unwrap();
        a.mov(dword_ptr(DATA + 4 * slot), eax).unwrap();
        if slot < 2 {
            a.call(dword_ptr(IAT)).unwrap();
        }
    }
    a.ret().unwrap();
    let code = a.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &code).unwrap();
    let main = m.cpu().fs_base;
    m.call(CODE, &[]).unwrap();
    let r = |o| m.mem().read_u32(DATA + o).unwrap();
    assert_eq!([r(0), r(4), r(8)], [main, TEB2, main]);
}

/// On Linux these are LDT entries; Windows needs none and counts the thread blocks it has seen.
#[test]
fn one_ldt_entry_per_teb() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine();
    let mut a = CodeAssembler::new(32).unwrap();
    let mut top = a.create_label();
    a.mov(esi, 1000).unwrap();
    a.set_label(&mut top).unwrap();
    a.call(dword_ptr(IAT)).unwrap();
    a.call(dword_ptr(IAT)).unwrap();
    a.dec(esi).unwrap();
    a.jnz(top).unwrap();
    a.ret().unwrap();
    let code = a.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &code).unwrap();
    m.call(CODE, &[]).unwrap();
    assert_eq!(
        m.native_teb_selectors(),
        2,
        "the main TEB and TEB2, each once"
    );
}
