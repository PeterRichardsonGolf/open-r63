//! What the script profiler's call-outs cost per script call: a guest loop calls a function with
//! `UObject::CallFunction`'s 1.60 entry instructions many times, timed without and with the
//! call-outs. Run it on purpose (`cargo test --release --test script_prof_cost -- --ignored
//! --nocapture`); it prints nanoseconds per call and asserts nothing about them. Synthetic code
//! built with the assembler, no game files.

use std::time::Instant;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use rs3_launch::hle::script_calls;
use x86_jit::Machine;

const CODE: u32 = 0x3000_0000;
const DATA: u32 = 0x3100_0000;
const CALL: u32 = CODE;
const LOOP: u32 = CODE + 0x100;
const SITE: u32 = CODE + 0x200;
const TRAMP: u32 = CODE + 0x300;
const CALLS: u32 = 1_000_000;

fn put(mem: &mut GuestMemory, at: u32, a: &mut CodeAssembler) {
    mem.write_bytes(at, &a.assemble(u64::from(at)).unwrap()).unwrap();
}

fn machine() -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1000, Prot::RWX).unwrap();
    mem.map(DATA, 0x1000, Prot::RW).unwrap();
    // CallFunction's entry (the one the call-out expects), then count the call and return.
    let mut a = CodeAssembler::new(32).unwrap();
    a.push(ebp).unwrap();
    a.lea(ebp, ptr(esp - 0x6c)).unwrap();
    a.sub(esp, 0x4a4).unwrap();
    a.inc(dword_ptr(DATA)).unwrap();
    a.add(esp, 0x4a4).unwrap();
    a.pop(ebp).unwrap();
    a.ret_1(0xc).unwrap();
    put(&mut mem, CALL, &mut a);
    // The loop: CALLS times, `CALL(0, 0, func)`.
    let mut a = CodeAssembler::new(32).unwrap();
    let mut again = a.create_label();
    a.push(esi).unwrap();
    a.mov(esi, CALLS).unwrap();
    a.set_label(&mut again).unwrap();
    a.push(DATA + 0x100).unwrap();
    a.push(0).unwrap();
    a.push(0).unwrap();
    a.call(u64::from(CALL)).unwrap();
    a.dec(esi).unwrap();
    a.jnz(again).unwrap();
    a.pop(esi).unwrap();
    a.ret().unwrap();
    put(&mut mem, LOOP, &mut a);
    // A ProcessEvent call site, never run: the call-outs need one.
    let mut a = CodeAssembler::new(32).unwrap();
    a.call(dword_ptr(esi + 0x84)).unwrap();
    a.movzx(ecx, word_ptr(esi + 0x7e)).unwrap();
    put(&mut mem, SITE, &mut a);
    Machine::new(mem).unwrap()
}

fn time(m: &mut Machine) -> f64 {
    m.call(LOOP, &[]).unwrap(); // translated, warm
    let t = Instant::now();
    m.call(LOOP, &[]).unwrap();
    t.elapsed().as_secs_f64() * 1e9 / f64::from(CALLS)
}

#[test]
#[ignore = "a measurement: run with --ignored --nocapture"]
fn script_call_out_cost() {
    let mut m = machine();
    let off = (0..5).map(|_| time(&mut m)).fold(f64::MAX, f64::min);
    assert!(script_calls::install_at(&mut m, CALL, SITE, TRAMP).unwrap());
    let on = (0..5).map(|_| time(&mut m)).fold(f64::MAX, f64::min);
    let counted = script_calls::take_counts(&mut m).values().map(|&n| u64::from(n)).sum::<u64>();
    assert_eq!(counted, 10 * u64::from(CALLS));
    assert_eq!(script_calls::depth(&m), 0);
    eprintln!("per call: {off:.1} ns without the call-outs, {on:.1} ns with them: {:.1} ns each", on - off);
}
