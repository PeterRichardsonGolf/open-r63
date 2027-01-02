//! `Malloc(0)` (`malloczero`) on a stand-in for the allocator of `UCC.exe`, built with the assembler: the check, and
//! functions that count the messages and the requests to the C library. The code runs, so the tests see what the game
//! would get. No game bytes.

mod synth412;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use rs3_launch::malloczero;
use x86_jit::Machine;

const EXE: u32 = 0x0040_0000;
/// `Malloc` up to the size, the size, the check's jump, and what follows the message.
const MALLOC: u32 = EXE + 0x19d0;
const SIZE: u32 = EXE + 0x19ed;
const JUMP: u32 = EXE + 0x19fd;
const ON: u32 = EXE + 0x1a14;
const TEXT: u32 = EXE + 0xa754;
const FILE: u32 = EXE + 0xa75c;
/// The import slots, and the functions they reach here.
const ASSERT_SLOT: u32 = EXE + 0xa0a4;
const MALLOC_SLOT: u32 = EXE + 0xa2a0;
const ASSERT: u32 = EXE + 0x5000;
const CRT_MALLOC: u32 = EXE + 0x5100;

const DATA: u32 = 0x3000_0000;
/// The messages, the line of the last one, the requests, and the size of the last one.
const MESSAGES: u32 = DATA;
const LINE: u32 = DATA + 4;
const REQUESTS: u32 = DATA + 8;
const ASKED: u32 = DATA + 12;
const BLOCK: u32 = 0x1234_5670;
const STACK: u32 = 0x3100_0000;

/// The allocator with the message's line number as given.
fn exe(line: i32) -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(EXE, 0x1_1000, Prot::RWX).unwrap();
    mem.map(DATA, 0x1000, Prot::RW).unwrap();
    mem.map(STACK, 0x1_0000, Prot::RW).unwrap();
    mem.write_bytes(TEXT, b"Size>0\0").unwrap();
    mem.write_u32(ASSERT_SLOT, ASSERT).unwrap();
    mem.write_u32(MALLOC_SLOT, CRT_MALLOC).unwrap();
    synth412::nops(&mut mem, MALLOC, SIZE);
    synth412::put(&mut mem, MALLOC, |a| {
        a.push(ebp).unwrap();
        a.mov(ebp, esp).unwrap();
        a.sub(esp, 0x18).unwrap();
        a.push(ebx).unwrap();
        a.push(esi).unwrap();
    });
    synth412::put(&mut mem, SIZE, |a| {
        a.mov(esi, dword_ptr(ebp + 8)).unwrap();
        a.test(esi, esi).unwrap();
        a.push(edi).unwrap();
        a.mov(dword_ptr(ebp - 0x10), esp).unwrap();
        a.mov(dword_ptr(ebp - 4), 0).unwrap();
        a.ja(u64::from(ON)).unwrap();
        a.push(line).unwrap();
        a.push(FILE as i32).unwrap();
        a.push(TEXT as i32).unwrap();
        a.call(dword_ptr(ASSERT_SLOT)).unwrap();
        a.add(esp, 0xc).unwrap();
        a.push(esi).unwrap();
        a.call(dword_ptr(MALLOC_SLOT)).unwrap();
        a.add(esp, 4).unwrap();
        a.pop(edi).unwrap();
        a.pop(esi).unwrap();
        a.pop(ebx).unwrap();
        a.mov(esp, ebp).unwrap();
        a.pop(ebp).unwrap();
        a.ret_1(8).unwrap();
    });
    synth412::put(&mut mem, ASSERT, |a| {
        a.inc(dword_ptr(MESSAGES)).unwrap();
        a.mov(eax, dword_ptr(esp + 12)).unwrap();
        a.mov(dword_ptr(LINE), eax).unwrap();
        a.ret().unwrap();
    });
    synth412::put(&mut mem, CRT_MALLOC, |a| {
        a.inc(dword_ptr(REQUESTS)).unwrap();
        a.mov(eax, dword_ptr(esp + 4)).unwrap();
        a.mov(dword_ptr(ASKED), eax).unwrap();
        a.mov(eax, BLOCK).unwrap();
        a.ret().unwrap();
    });
    let mut m = Machine::new(mem).unwrap();
    m.cpu_mut().gpr[4] = STACK + 0x8000;
    m
}

fn read(m: &Machine, at: u32) -> u32 {
    m.mem().read_u32(at).unwrap()
}

/// `Malloc(size)`: the block, the messages it logged, and the size the C library was asked for.
fn malloc(m: &mut Machine, size: u32) -> (u32, u32, u32) {
    let (messages, requests) = (read(m, MESSAGES), read(m, REQUESTS));
    let block = m.call(MALLOC, &[size, 0]).unwrap();
    assert_eq!(read(m, REQUESTS), requests + 1);
    (block, read(m, MESSAGES) - messages, read(m, ASKED))
}

#[test]
fn a_request_for_nothing_gets_a_block_and_the_others_are_as_before() {
    let mut m = exe(21);
    // As it is in the file; also so that there is a translation to forget.
    assert_eq!(malloc(&mut m, 0), (BLOCK, 1, 0));
    assert_eq!(read(&m, LINE), 21);
    for size in [1, 16, 0x8000_0000] {
        assert_eq!(malloc(&mut m, size), (BLOCK, 0, size));
    }
    let line = malloczero::apply(&mut m);
    assert_eq!(line, "[malloc-zero] a request for 0 bytes gets a small block, as in the original");
    for size in [0, 1, 16, 0x8000_0000] {
        assert_eq!(malloc(&mut m, size), (BLOCK, 0, size));
    }
}

#[test]
fn only_the_jump_changes() {
    let mut m = exe(21);
    let code = |m: &Machine| {
        let mut b = vec![0u8; 0x1_1000];
        m.mem().read_bytes(EXE, &mut b).unwrap();
        b
    };
    let before = code(&m);
    assert!(malloczero::install(&mut m).unwrap());
    let changed: Vec<u32> =
        before.iter().zip(code(&m)).zip(EXE..).filter(|((a, b), _)| **a != *b).map(|(_, at)| at).collect();
    assert_eq!(changed, [JUMP]);
}

#[test]
fn another_program_is_left_alone_and_the_log_says_so() {
    let (mut line, mut text, mut code, mut again) = (exe(22), exe(21), exe(21), exe(21));
    text.mem_mut().write_bytes(TEXT, b"Size>1").unwrap();
    synth412::nops(code.mem_mut(), ON, ON + 1);
    assert!(malloczero::install(&mut again).unwrap());
    for (what, m) in [("line", &mut line), ("text", &mut text), ("code", &mut code), ("already done", &mut again)] {
        let mut before = vec![0u8; 0x100];
        m.mem().read_bytes(MALLOC, &mut before).unwrap();
        let said = malloczero::apply(m);
        let mut after = vec![0u8; 0x100];
        m.mem().read_bytes(MALLOC, &mut after).unwrap();
        assert!(before == after, "{what}");
        assert_eq!(said, "[malloc-zero] UCC.exe is not the 1.60 one: a request for 0 bytes still ends the game", "{what}");
    }
}
