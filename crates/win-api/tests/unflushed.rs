//! Bytes the guest buffered but never flushed (the engine's log writer holds 4096 of them), which
//! the host can still read from guest memory when the run ends in a crash.

mod common;

use win_api::testing::{guest_str, scratch, stdcall};

const GENERIC_WRITE: u32 = 0x4000_0000;
const CREATE_ALWAYS: u32 = 2;

/// An `FArchiveFileWriter`'s tail: handle, error device, position, count, 4096-byte buffer.
fn archive(m: &mut x86_jit::Machine, handle: u32) -> u32 {
    let mut obj = vec![0u8; 16 + 4096];
    obj[0..4].copy_from_slice(&handle.to_le_bytes());
    scratch(m, &obj)
}

fn set_state(m: &mut x86_jit::Machine, obj: u32, pos: u32, text: &[u8]) {
    let count = text.len() as u32;
    m.mem_mut().write_u32(obj + 8, pos).unwrap();
    m.mem_mut().write_u32(obj + 12, count).unwrap();
    m.mem_mut().write_bytes(obj + 16, text).unwrap();
}

#[test]
fn unflushed_buffer_of_a_written_file_is_readable() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let p = guest_str(&mut m, "Test.log");
    let h = stdcall(&mut m, "kernel32.dll", "CreateFileA", &[p, GENERIC_WRITE, 1, 0, CREATE_ALWAYS, 0x80, 0]).unwrap();
    let obj = archive(&mut m, h);
    // A full buffer goes out through WriteFile (the archive's Flush), as the engine does.
    let full = vec![b'a'; 4096];
    set_state(&mut m, obj, 4096, &full);
    let n = scratch(&mut m, &[0; 4]);
    assert_eq!(stdcall(&mut m, "kernel32.dll", "WriteFile", &[h, obj + 16, 4096, n, 0]).unwrap(), 1);
    // Then 18 more bytes sit in the buffer: count 18, nothing written.
    set_state(&mut m, obj, 4096 + 18, b"last line, no flush");
    m.mem_mut().write_u32(obj + 12, 18).unwrap();
    let pending = win_api::unflushed_writes(&m);
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert!(pending[0].0.ends_with("Test.log"), "{:?}", pending[0].0);
    assert_eq!(pending[0].1, b"last line, no flus");
}

#[test]
fn a_flushed_or_unrelated_buffer_reports_nothing() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let p = guest_str(&mut m, "Test.log");
    let h = stdcall(&mut m, "kernel32.dll", "CreateFileA", &[p, GENERIC_WRITE, 1, 0, CREATE_ALWAYS, 0x80, 0]).unwrap();
    let obj = archive(&mut m, h);
    set_state(&mut m, obj, 10, b"0123456789");
    let n = scratch(&mut m, &[0; 4]);
    stdcall(&mut m, "kernel32.dll", "WriteFile", &[h, obj + 16, 10, n, 0]).unwrap();
    m.mem_mut().write_u32(obj + 12, 0).unwrap(); // Flush zeroes the count
    assert!(win_api::unflushed_writes(&m).is_empty());
    // A write from a buffer that is not an archive (the handle is not 16 bytes before it).
    let raw = scratch(&mut m, &[7u8; 64]);
    stdcall(&mut m, "kernel32.dll", "WriteFile", &[h, raw + 32, 10, n, 0]).unwrap();
    assert!(win_api::unflushed_writes(&m).is_empty());
}

#[test]
fn flushing_for_the_guest_completes_the_file_once() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let p = guest_str(&mut m, "Test.log");
    let h = stdcall(&mut m, "kernel32.dll", "CreateFileA", &[p, GENERIC_WRITE, 1, 0, CREATE_ALWAYS, 0x80, 0]).unwrap();
    let obj = archive(&mut m, h);
    set_state(&mut m, obj, 4, b"head");
    let n = scratch(&mut m, &[0; 4]);
    stdcall(&mut m, "kernel32.dll", "WriteFile", &[h, obj + 16, 4, n, 0]).unwrap();
    set_state(&mut m, obj, 4 + 5, b"tail\n");
    let path = win_api::unflushed_writes(&m).remove(0).0;
    assert_eq!(win_api::flush_unflushed(&mut m), 5);
    assert_eq!(std::fs::read(path).unwrap(), b"headtail\n");
    // The count is zero now: a second flush writes nothing.
    assert_eq!(win_api::flush_unflushed(&mut m), 0);
    assert!(win_api::unflushed_writes(&m).is_empty());
}

#[test]
fn a_machine_without_the_os_layer_has_nothing_pending() {
    let mut m = x86_jit::Machine::new(guest_mem::GuestMemory::new().unwrap()).unwrap();
    assert!(win_api::unflushed_writes(&m).is_empty());
    assert_eq!(win_api::flush_unflushed(&mut m), 0);
}
