//! Translating blocks before the guest needs them, from a list a previous run saved.

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{Machine, Pretranslated};

const CODE: u32 = 0x0040_0000;

/// eax = 10 * k: a loop calling a small function that adds `k`.
fn machine(k: u32) -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.write_bytes(CODE, &code(k)).unwrap();
    Machine::new(mem).unwrap()
}

fn code(k: u32) -> Vec<u8> {
    let mut a = CodeAssembler::new(32).unwrap();
    let mut top = a.create_label();
    let mut sub = a.create_label();
    a.xor(eax, eax).unwrap();
    a.mov(ecx, 10u32).unwrap();
    a.set_label(&mut top).unwrap();
    a.call(sub).unwrap();
    a.dec(ecx).unwrap();
    a.jnz(top).unwrap();
    a.ret().unwrap();
    a.set_label(&mut sub).unwrap();
    a.add(eax, k as i32).unwrap();
    a.ret().unwrap();
    a.assemble(u64::from(CODE)).unwrap()
}

#[test]
fn a_recorded_block_is_translated_before_it_runs_and_runs_the_same() {
    let mut first = machine(3);
    let want = first.call(CODE, &[]).unwrap();
    let log = first.translation_log();
    assert!(!log.is_empty());
    assert!(log.iter().any(|r| r.entry == CODE));

    let mut second = machine(3);
    assert_eq!(second.blocks_translated(), 0);
    for r in &log {
        assert_eq!(second.pretranslate(r), Pretranslated::Done);
    }
    assert_eq!(second.blocks_translated(), log.len());
    // Again: nothing to do.
    assert_eq!(second.pretranslate(&log[0]), Pretranslated::Present);
    let before = second.blocks_translated();
    assert_eq!(second.call(CODE, &[]).unwrap(), want);
    assert_eq!(second.blocks_translated(), before, "the run translated nothing new");
}

#[test]
fn a_block_whose_guest_bytes_changed_is_left_alone() {
    let mut first = machine(3);
    first.call(CODE, &[]).unwrap();
    let log = first.translation_log();
    // Same layout, a different constant in the callee: the callee's record is stale.
    let mut other = machine(4);
    let results: Vec<_> = log.iter().map(|r| other.pretranslate(r)).collect();
    assert!(results.contains(&Pretranslated::Stale), "{results:?}");
    // A stale entry is not cached, so the run translates it itself and gets the new answer.
    assert_eq!(other.call(CODE, &[]).unwrap(), 40);
}

#[test]
fn unmapped_memory_is_reported_not_a_crash() {
    let mut first = machine(3);
    first.call(CODE, &[]).unwrap();
    let mut rec = first.translation_log().remove(0);
    rec.entry = 0x0090_0000;
    rec.spans = vec![(0x0090_0000, 0x0090_0010)];
    let mut m = machine(3);
    assert_eq!(m.pretranslate(&rec), Pretranslated::Unmapped);
}

#[test]
fn a_block_translated_early_follows_a_patch_of_its_code() {
    // A seed or list makes blocks exist before the guest runs them; patched code must still win.
    let mut first = machine(3);
    first.call(CODE, &[]).unwrap();
    let log = first.translation_log();
    let mut m = machine(3);
    for r in &log {
        assert_eq!(m.pretranslate(r), Pretranslated::Done);
    }
    assert_eq!(m.call(CODE, &[]).unwrap(), 30, "the early translation runs");
    // The guest patches the callee's constant in place, and the host drops what was made from it.
    m.mem_mut().write_bytes(CODE, &code(4)).unwrap();
    m.forget_translations_in(CODE, 0x100);
    assert_eq!(m.call(CODE, &[]).unwrap(), 40, "the patched code runs");
}

#[test]
fn a_list_of_early_translations_survives_a_second_pass() {
    // The saved list is what the run holds: early blocks are saved again (the seed keeps its
    // place across runs) and a second pass over them finds everything present.
    let mut first = machine(3);
    first.call(CODE, &[]).unwrap();
    let log = first.translation_log();
    let mut m = machine(3);
    for r in &log {
        m.pretranslate(r);
    }
    assert_eq!(m.translation_log(), log);
    for r in &log {
        assert_eq!(m.pretranslate(r), Pretranslated::Present);
    }
}

#[test]
fn a_fingerprint_is_taken_from_the_bytes_that_are_there() {
    let mut first = machine(3);
    first.call(CODE, &[]).unwrap();
    let log = first.translation_log();
    let main = log.iter().find(|r| r.entry == CODE).unwrap();
    // The same ranges in another machine holding the same bytes: the same fingerprint.
    let m = machine(3);
    assert_eq!(m.fingerprint(&main.spans), Some(main.hash));
    // Other bytes, another fingerprint; an unmapped range, none.
    assert_ne!(machine(4).fingerprint(&main.spans), Some(main.hash));
    assert_eq!(m.fingerprint(&[(0x7000_0000, 0x7000_0010)]), None);
    assert_eq!(m.fingerprint(&[(CODE + 0xfff0, CODE + 0x1_0020)]), None, "runs off the mapping");
}

#[test]
fn a_block_is_translated_from_the_bytes_that_are_there_without_a_hash() {
    let mut m = machine(3);
    assert!(!m.is_translated(CODE));
    assert_eq!(m.pretranslate_here(CODE), Pretranslated::Done);
    assert!(m.is_translated(CODE));
    assert_eq!(m.pretranslate_here(CODE), Pretranslated::Present);
    assert_eq!(m.call(CODE, &[]).unwrap(), 30);
    // Bytes that are not code any build would run: the translator refuses, nothing is held.
    assert_ne!(m.pretranslate_here(0x7000_0000), Pretranslated::Done);
    assert!(!m.is_translated(0x7000_0000));
}

#[test]
fn code_size_counts_bytes_and_insns_of_each_block() {
    fn block(at: u32, k: i32) -> Machine {
        let mut mem = GuestMemory::new().unwrap();
        mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
        let mut a = CodeAssembler::new(32).unwrap();
        // Three instructions, ending the block.
        a.mov(eax, k).unwrap();
        a.add(eax, 2).unwrap();
        a.ret().unwrap();
        mem.write_bytes(at, &a.assemble(u64::from(at)).unwrap()).unwrap();
        Machine::new(mem).unwrap()
    }
    let mut m = block(CODE, 1);
    assert_eq!(m.stats().code.blocks, 0);
    assert_eq!(m.call(CODE, &[]).unwrap(), 3);
    let one = m.stats().code;
    assert_eq!(one.guest_insns, 3);
    assert!(one.host_bytes > 0);
    assert_eq!(one.blocks, 1);

    // A second block adds to each total.
    let mut a = CodeAssembler::new(32).unwrap();
    a.mov(eax, 5i32).unwrap();
    a.add(eax, 2).unwrap();
    a.ret().unwrap();
    m.mem_mut().write_bytes(CODE + 0x100, &a.assemble(u64::from(CODE + 0x100)).unwrap()).unwrap();
    assert_eq!(m.call(CODE + 0x100, &[]).unwrap(), 7);
    let two = m.stats().code;
    assert_eq!(two.blocks, 2);
    assert_eq!(two.guest_insns, 6);
    assert!(two.host_bytes > one.host_bytes);
}

#[test]
fn code_totals_are_cumulative_and_count_what_was_forgotten() {
    let mut m = machine(3);
    m.call(CODE, &[]).unwrap();
    let a = m.stats().code;
    assert_eq!(a.forgotten, 0);
    m.forget_translations();
    let b = m.stats().code;
    assert_eq!(b.forgotten, a.blocks, "every translation dropped is counted");
    assert_eq!(b.host_bytes, a.host_bytes, "totals do not shrink");
    // The same code translates again: the totals rise, the forgotten count stays.
    m.call(CODE, &[]).unwrap();
    let c = m.stats().code;
    assert_eq!(c.blocks, a.blocks * 2);
    assert_eq!(c.host_bytes, a.host_bytes * 2);
    assert_eq!(c.forgotten, a.blocks);
}
