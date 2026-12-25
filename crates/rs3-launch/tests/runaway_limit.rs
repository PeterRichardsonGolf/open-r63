//! The script loop limit (`runaway`) on a synthetic Core.dll: a header with build 412's numbers and
//! the two jump instructions of the script machine built with the assembler, with stand-ins for the
//! functions they call. The code runs, so the tests see what the engine would do. No game bytes.

mod synth412;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use rs3_launch::runaway::{self, LIMIT, STOCK};
use x86_jit::Machine;

const CORE: u32 = 0x1010_0000;
const COUNTER: u32 = CORE + 0xc_ea78;
const COMMAND_LINE: u32 = CORE + 0x2_e540;
const PARSE_PARAM: u32 = CORE + 0x2_f810;
const LOGF: u32 = CORE + 0x2_ef70;
/// `Jump` and `JumpIfNot`: the entry, the RVAs of the limit in the test and in the message.
const JUMP: (u32, u32, u32) = (CORE + 0x1_c410, CORE + 0x1_c417, CORE + 0x1_c43f);
const JUMP_IF_NOT: (u32, u32, u32) = (CORE + 0x1_c480, CORE + 0x1_c487, CORE + 0x1_c4b0);

const DATA: u32 = 0x3000_0000;
/// What `ParseParam` answers (`-norunaway`), the messages logged, the number in the last one.
const NO_RUNAWAY: u32 = DATA;
const MESSAGES: u32 = DATA + 4;
const NUMBER: u32 = DATA + 8;
const STACK: u32 = 0x3100_0000;

/// One jump instruction up to the end of its loop test, then a return.
fn jump(m: &mut Machine, at: u32, limit: i32, pushes: bool) {
    let mem = m.mem_mut();
    let n = synth412::put(mem, at, |a| {
        let mut on = a.create_label();
        let mut reset = a.create_label();
        a.mov(eax, dword_ptr(COUNTER)).unwrap();
        a.inc(eax).unwrap();
        a.cmp(eax, limit).unwrap();
        a.push(esi).unwrap();
        a.mov(esi, dword_ptr(esp + 8)).unwrap();
        if pushes {
            a.push(edi).unwrap();
        }
        a.mov(dword_ptr(COUNTER), eax).unwrap();
        a.jle(on).unwrap();
        a.push(0x1111).unwrap();
        a.call(u64::from(COMMAND_LINE)).unwrap();
        a.push(eax).unwrap();
        a.call(u64::from(PARSE_PARAM)).unwrap();
        a.add(esp, 8).unwrap();
        a.test(eax, eax).unwrap();
        a.jne(reset).unwrap();
        a.push(limit).unwrap();
        a.push(0x2222).unwrap();
        a.push(0x2f9).unwrap();
        a.push(esi).unwrap();
        a.call(u64::from(LOGF)).unwrap();
        a.add(esp, 0x10).unwrap();
        a.set_label(&mut reset).unwrap();
        a.mov(dword_ptr(COUNTER), 0).unwrap();
        a.set_label(&mut on).unwrap();
        if pushes {
            a.pop(edi).unwrap();
        }
        a.pop(esi).unwrap();
        a.ret_1(8).unwrap();
    });
    assert!(
        n <= 0x70,
        "the stand-in fits before the next function: {n:#x}"
    );
}

/// Core.dll as the tests need it, each jump instruction with its own limit.
fn core_with(limits: [u32; 2]) -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CORE, 0x10_0000, Prot::RWX).unwrap();
    mem.map(DATA, 0x1000, Prot::RW).unwrap();
    mem.map(STACK, 0x1_0000, Prot::RW).unwrap();
    synth412::header(&mut mem, CORE, "Core.dll");
    let mut m = Machine::new(mem).unwrap();
    jump(&mut m, JUMP.0, limits[0] as i32, false);
    jump(&mut m, JUMP_IF_NOT.0, limits[1] as i32, true);
    let mem = m.mem_mut();
    synth412::put(mem, COMMAND_LINE, |a| {
        a.xor(eax, eax).unwrap();
        a.ret().unwrap();
    });
    synth412::put(mem, PARSE_PARAM, |a| {
        a.mov(eax, dword_ptr(NO_RUNAWAY)).unwrap();
        a.ret().unwrap();
    });
    synth412::put(mem, LOGF, |a| {
        a.inc(dword_ptr(MESSAGES)).unwrap();
        a.mov(eax, dword_ptr(esp + 0x10)).unwrap();
        a.mov(dword_ptr(NUMBER), eax).unwrap();
        a.ret().unwrap();
    });
    m.cpu_mut().gpr[4] = STACK + 0x8000;
    m
}

fn stock_core() -> Machine {
    core_with([STOCK; 2])
}

fn read(m: &Machine, at: u32) -> u32 {
    m.mem().read_u32(at).unwrap()
}

/// The four places the limit is written: both tests, both messages.
fn limits(m: &Machine) -> [u32; 4] {
    [JUMP.1, JUMP.2, JUMP_IF_NOT.1, JUMP_IF_NOT.2].map(|at| read(m, at))
}

/// Runs the jump at `entry` once with `count` jumps already made: the messages logged so far, the
/// number in the last one, and the count after it.
fn run(m: &mut Machine, entry: u32, count: u32) -> (u32, u32, u32) {
    m.mem_mut().write_u32(COUNTER, count).unwrap();
    m.call_this(entry, 0, &[0, 0]).unwrap();
    (read(m, MESSAGES), read(m, NUMBER), read(m, COUNTER))
}

#[test]
fn the_stand_in_is_laid_out_as_build_412() {
    assert_eq!(limits(&stock_core()), [STOCK; 4]);
}

#[test]
fn both_jumps_get_the_new_limit_in_the_test_and_in_the_message() {
    let mut m = stock_core();
    // Translated before the change: the old code must not stay in use.
    assert_eq!(run(&mut m, JUMP.0, STOCK), (1, STOCK, 0), "1.60 stops here");
    m.mem_mut().write_u32(MESSAGES, 0).unwrap();
    assert!(runaway::install(&mut m, CORE, LIMIT).unwrap());
    assert_eq!(limits(&m), [LIMIT; 4]);
    assert_eq!(runaway::limit(&m), Some(LIMIT));
    for (k, entry) in [JUMP.0, JUMP_IF_NOT.0].into_iter().enumerate() {
        let before = k as u32;
        assert_eq!(
            run(&mut m, entry, STOCK).0,
            before,
            "past the old limit: no message"
        );
        assert_eq!(
            run(&mut m, entry, LIMIT - 1),
            (before, if k == 0 { STOCK } else { LIMIT }, LIMIT),
            "the last jump allowed"
        );
        assert_eq!(
            run(&mut m, entry, LIMIT),
            (before + 1, LIMIT, 0),
            "one more: the message, with the new number"
        );
    }
}

#[test]
fn norunaway_still_only_starts_the_count_again() {
    let mut m = stock_core();
    assert!(runaway::install(&mut m, CORE, LIMIT).unwrap());
    m.mem_mut().write_u32(NO_RUNAWAY, 1).unwrap();
    for entry in [JUMP.0, JUMP_IF_NOT.0] {
        assert_eq!(
            run(&mut m, entry, LIMIT),
            (0, 0, 0),
            "no message, and the count starts again"
        );
    }
}

#[test]
fn another_build_is_left_alone_and_the_log_says_so() {
    let mut other_header = stock_core();
    synth412::restamp(other_header.mem_mut(), CORE);
    let mut other_test = core_with([STOCK, STOCK + 1]);
    let mut other_message = stock_core();
    other_message.mem_mut().write_u32(JUMP_IF_NOT.2, 7).unwrap();
    let mut other_counter = stock_core();
    other_counter
        .mem_mut()
        .write_u32(JUMP_IF_NOT.0 + 1, COUNTER + 4)
        .unwrap();
    let mut other_call = stock_core();
    synth412::nops(other_call.mem_mut(), JUMP.0 + 0x3e, JUMP.0 + 0x43);
    for (what, m) in [
        ("header", &mut other_header),
        ("second test", &mut other_test),
        ("second message", &mut other_message),
        ("second counter", &mut other_counter),
        ("first message", &mut other_call),
    ] {
        let mut before = vec![0u8; 0xf0];
        m.mem().read_bytes(JUMP.0, &mut before).unwrap();
        let line = runaway::apply(m, CORE, None);
        let mut after = vec![0u8; 0xf0];
        m.mem().read_bytes(JUMP.0, &mut after).unwrap();
        assert!(before == after, "{what}: neither jump is changed");
        assert_eq!(
            line, "[runaway] Core.dll is not 1.60 build 412: its script loop limit stays",
            "{what}"
        );
        assert_eq!(runaway::limit(m), None, "{what}");
    }
}

#[test]
fn the_log_names_the_limit_and_the_stock_one_can_be_kept() {
    let mut m = stock_core();
    assert_eq!(
        runaway::apply(&mut m, CORE, Some("0")),
        "[runaway] off: a script loop stops after 1.60's 1000000 jumps"
    );
    assert_eq!(limits(&m), [STOCK; 4]);
    assert_eq!(
        runaway::apply(&mut m, CORE, None),
        "[runaway] a script loop stops after 10000000 jumps in a tick (1.60: 1000000)"
    );
}

#[test]
fn the_environment_value_is_a_number_of_jumps_and_0_is_stock() {
    assert_eq!(LIMIT, 10_000_000);
    assert_eq!(runaway::asked(None), Ok(Some(LIMIT)));
    assert_eq!(runaway::asked(Some("0")), Ok(None));
    assert_eq!(runaway::asked(Some(" 4000000 ")), Ok(Some(4_000_000)));
    assert_eq!(
        runaway::asked(Some("2147483646")),
        Ok(Some(i32::MAX as u32 - 1))
    );
    // The engine compares signed numbers, so no count is ever over i32::MAX.
    for bad in ["", "-1", "lots", "2147483647", "2147483648"] {
        assert!(runaway::asked(Some(bad)).is_err(), "{bad:?}");
    }
}

#[test]
fn an_ignored_value_is_named_in_the_log() {
    let mut m = stock_core();
    assert_eq!(
        runaway::apply(&mut m, CORE, Some("2147483647")),
        "[runaway] RS3_RUNAWAY_LIMIT=2147483647 is ignored: not a number from 0 to 2147483646\n\
         [runaway] a script loop stops after 10000000 jumps in a tick (1.60: 1000000)"
    );
    assert_eq!(limits(&m), [LIMIT; 4]);
}
