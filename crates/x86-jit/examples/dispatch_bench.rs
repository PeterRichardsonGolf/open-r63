//! Cost of one trip through the native dispatch loop, by how the block ended: direct jump,
//! indirect jump, call plus return. Run with regions and leaf splicing off so every control
//! transfer is a hop (`RS3_REGIONS=0 RS3_LEAF_CALLS=0`), in release mode, pinned to one core.
//! Prints the best of several runs in ns per hop (hops = `blocks_run`).
use std::time::Instant;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::Machine;

const CODE: u32 = 0x0040_0000;
const L2: u32 = CODE + 0x100;
const DATA: u32 = 0x0041_0000;
const ITERS: u32 = 2_000_000;

type Build = fn(&mut CodeAssembler) -> Result<(), IcedError>;

fn put(m: &mut Machine, at: u32, build: Build) {
    let mut a = CodeAssembler::new(32).unwrap();
    build(&mut a).unwrap();
    let bytes = a.assemble(u64::from(at)).unwrap();
    m.mem_mut().write_bytes(at, &bytes).unwrap();
}

fn run(name: &str, first: Build, second: Build) {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    put(&mut m, CODE, first);
    put(&mut m, L2, second);
    m.mem_mut().write_u32(DATA, L2).unwrap();
    let (mut best, mut hops) = (f64::MAX, 0);
    for _ in 0..5 {
        let b0 = m.blocks_run;
        let t = Instant::now();
        m.call(CODE, &[]).unwrap();
        hops = m.blocks_run - b0;
        best = best.min(t.elapsed().as_nanos() as f64 / hops as f64);
    }
    println!("{name:<14} {best:6.2} ns/hop  ({hops} hops)");
}

fn main() {
    let l1 = u64::from(CODE) + 5; // after `mov ecx, imm32`
    let _ = l1;
    run(
        "jmp_direct",
        |a| {
            a.mov(ecx, ITERS)?;
            a.add(eax, 1)?;
            a.jmp(u64::from(L2))
        },
        |a| {
            a.dec(ecx)?;
            a.jnz(u64::from(CODE) + 5)?;
            a.ret()
        },
    );
    run(
        "jmp_indirect",
        |a| {
            a.mov(ecx, ITERS)?;
            a.add(eax, 1)?;
            a.jmp(dword_ptr(DATA))
        },
        |a| {
            a.dec(ecx)?;
            a.jnz(u64::from(CODE) + 5)?;
            a.ret()
        },
    );
    run(
        "call_ret",
        |a| {
            a.mov(ecx, ITERS)?;
            a.call(u64::from(L2))?;
            a.dec(ecx)?;
            a.jnz(u64::from(CODE) + 5)?;
            a.ret()
        },
        |a| {
            a.add(eax, 1)?;
            a.ret()
        },
    );
}
