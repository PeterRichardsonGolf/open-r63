//! Guest calls and returns without the dispatcher (`RS3_CHAIN`): by default every block exit,
//! calls and returns included, chains straight to the next translated block; with
//! `RS3_CHAIN=nest` a call runs its callee as a host call and goes on at the return site when
//! the callee comes back with that address. Every case runs unchained, chained and nested and
//! must agree; the exit counters say which path ran.

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, HostRet, Machine};

const CODE: u32 = 0x0040_0000;
/// Functions go at CODE + n * FN.
const FN: u32 = 0x1000;
const DATA: u32 = 0x0050_0000;
/// Not mapped.
const HOLE: u32 = 0x0060_0000;
const EBX: usize = 3;

/// The three chaining modes: `RS3_CHAIN=0`; the default, where calls and returns chain like
/// jumps; `RS3_CHAIN=nest`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Off,
    Flat,
    Nest,
}

const MODES: [Mode; 3] = [Mode::Off, Mode::Flat, Mode::Nest];

fn machine(mode: Mode) -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    m.set_chain(mode != Mode::Off);
    m.set_call_nesting(mode == Mode::Nest);
    m.set_exit_stats(true);
    m
}

/// Function `n`'s address.
fn f(n: u32) -> u32 {
    CODE + n * FN
}

/// Assembles function `n`; returns the addresses of `marks` labels it set.
fn put<const K: usize>(
    m: &mut Machine,
    n: u32,
    build: impl FnOnce(&mut CodeAssembler, &mut [CodeLabel; K]) -> Result<(), IcedError>,
) -> [u32; K] {
    let mut a = CodeAssembler::new(32).unwrap();
    let mut marks: [CodeLabel; K] = std::array::from_fn(|_| a.create_label());
    build(&mut a, &mut marks).unwrap();
    let r = a
        .assemble_options(
            u64::from(f(n)),
            iced_x86::BlockEncoderOptions::RETURN_NEW_INSTRUCTION_OFFSETS,
        )
        .unwrap();
    m.mem_mut().write_bytes(f(n), r.inner.code_buffer.as_slice()).unwrap();
    marks.map(|l| r.label_ip(&l).unwrap() as u32)
}

/// Enough instructions that the function is not spliced into its callers as a small leaf.
fn pad(a: &mut CodeAssembler) -> Result<(), IcedError> {
    for _ in 0..40 {
        a.nop()?;
    }
    Ok(())
}

fn stat(m: &Machine, name: &str) -> u64 {
    m.exit_counts()
        .into_iter()
        .find(|e| e.0 == name)
        .unwrap_or_else(|| panic!("no exit counter {name}"))
        .1
}

/// Runs `setup` on an unchained machine, one whose calls and returns chain like jumps (the
/// default), and one whose calls nest (`RS3_CHAIN=nest`); calls f(0) on each with `args`,
/// checks they agree, and returns the nesting machine and the result.
fn both(setup: impl Fn(&mut Machine), args: &[u32]) -> (Machine, Result<u32, ExecError>) {
    let mut off = machine(Mode::Off);
    setup(&mut off);
    let want = off.call(f(0), args);
    assert_eq!(stat(&off, "call_nested"), 0, "RS3_CHAIN=0 nests no calls");
    assert_eq!(stat(&off, "chained"), 0, "RS3_CHAIN=0 chains nothing");
    let mut flat = machine(Mode::Flat);
    setup(&mut flat);
    assert_eq!(flat.call(f(0), args), want, "flat chained and unchained runs differ");
    assert_eq!(stat(&flat, "call_nested"), 0, "flat chaining nests no calls");
    let mut on = machine(Mode::Nest);
    setup(&mut on);
    let got = on.call(f(0), args);
    assert_eq!(got, want, "chained and unchained runs differ");
    assert_eq!(on.cpu().call_depth, 0, "the host call depth is back to zero");
    (on, got)
}

/// f0: 50 times f1; f1 calls f2, f2 calls f3, each adds 1 to eax.
fn nest(m: &mut Machine) {
    put(m, 0, |a, _: &mut [_; 0]| {
        let mut top = a.create_label();
        a.push(esi)?;
        a.xor(eax, eax)?;
        a.mov(esi, 50)?;
        a.set_label(&mut top)?;
        a.call(u64::from(f(1)))?;
        a.dec(esi)?;
        a.jnz(top)?;
        a.pop(esi)?;
        a.ret()
    });
    for n in 1..3 {
        put(m, n, |a, _: &mut [_; 0]| {
            pad(a)?;
            a.call(u64::from(f(n + 1)))?;
            a.inc(eax)?;
            a.ret()
        });
    }
    put(m, 3, |a, _: &mut [_; 0]| {
        pad(a)?;
        a.inc(eax)?;
        a.ret()
    });
}

#[test]
fn nested_calls_return_to_their_call_sites_directly() {
    let (m, r) = both(nest, &[]);
    assert_eq!(r.unwrap(), 150);
    // 150 calls; the first at each site goes through the stub that translates its callee, which
    // the counters leave out.
    assert!(stat(&m, "call_nested") >= 140, "{:?}", m.exit_counts());
    assert!(stat(&m, "ret_hit") >= 140, "{:?}", m.exit_counts());
    assert!(stat(&m, "ret_miss") <= 4, "{:?}", m.exit_counts());
}

#[test]
fn a_ret_to_a_pushed_address_goes_there() {
    // f1: `push x; ret` jumps to x with the call's return address still on the stack;
    // x: eax = 5 and a real return to f0, which adds 1.
    let (m, r) = both(
        |m| {
            put(m, 0, |a, _: &mut [_; 0]| {
                a.call(u64::from(f(1)))?;
                a.inc(eax)?;
                a.ret()
            });
            put(m, 1, |a, _: &mut [_; 0]| {
                pad(a)?;
                a.push(f(2))?;
                a.ret()
            });
            put(m, 2, |a, _: &mut [_; 0]| {
                a.mov(eax, 5)?;
                a.ret()
            });
        },
        &[],
    );
    assert_eq!(r.unwrap(), 6);
    assert!(stat(&m, "ret_miss") >= 1, "{:?}", m.exit_counts());
}

#[test]
fn a_rewritten_return_address_is_followed() {
    // f1 overwrites its return address with f2; f2 returns to f0's caller.
    let (m, r) = both(
        |m| {
            put(m, 0, |a, _: &mut [_; 0]| {
                a.call(u64::from(f(1)))?;
                a.mov(eax, 1)?;
                a.ret()
            });
            put(m, 1, |a, _: &mut [_; 0]| {
                pad(a)?;
                a.mov(dword_ptr(esp), f(2))?;
                a.ret()
            });
            put(m, 2, |a, _: &mut [_; 0]| {
                a.mov(eax, 0x77)?;
                a.ret()
            });
        },
        &[],
    );
    assert_eq!(r.unwrap(), 0x77);
    assert!(stat(&m, "ret_miss") >= 1, "{:?}", m.exit_counts());
}

#[test]
fn a_ret_on_another_stack_goes_where_that_stack_says() {
    // f1 saves ESP, switches to a stack at DATA + 0x800 holding f2, and returns into f2;
    // f2 switches back and returns to f0 with eax = 9; f0 adds 1.
    let (m, r) = both(
        |m| {
            m.mem_mut().write_u32(DATA + 0x800, f(2)).unwrap();
            put(m, 0, |a, _: &mut [_; 0]| {
                a.call(u64::from(f(1)))?;
                a.inc(eax)?;
                a.ret()
            });
            put(m, 1, |a, _: &mut [_; 0]| {
                pad(a)?;
                a.mov(dword_ptr(DATA), esp)?;
                a.mov(esp, DATA + 0x800)?;
                a.ret()
            });
            put(m, 2, |a, _: &mut [_; 0]| {
                a.mov(esp, dword_ptr(DATA))?;
                a.mov(eax, 9)?;
                a.ret()
            });
        },
        &[],
    );
    assert_eq!(r.unwrap(), 10);
    assert!(stat(&m, "ret_miss") >= 1, "{:?}", m.exit_counts());
}

/// f0(n) = n == 0 ? 0 : f1(n - 1) + 1 and f1 the same calling f0, recursing on the guest stack.
/// (Two functions: a function calling itself keeps the call inside its own translation.)
fn recursion(m: &mut Machine) {
    for (n, other) in [(0, 1), (1, 0)] {
        put(m, n, |a, _: &mut [_; 0]| {
            let mut done = a.create_label();
            a.mov(eax, dword_ptr(esp + 4))?;
            a.test(eax, eax)?;
            a.jz(done)?;
            a.dec(eax)?;
            a.push(eax)?;
            a.call(u64::from(f(other)))?;
            a.add(esp, 4)?;
            a.inc(eax)?;
            a.set_label(&mut done)?;
            a.ret()
        });
    }
}

#[test]
fn recursion_deeper_than_the_host_call_limit_is_exact() {
    // 100,000 guest frames (800 KB of the 1 MiB guest stack): one host frame per guest call
    // would overflow the test thread's host stack long before.
    let (m, r) = both(recursion, &[100_000]);
    assert_eq!(r.unwrap(), 100_000);
    assert!(stat(&m, "call_nested") > 0, "{:?}", m.exit_counts());
}

#[test]
fn a_small_host_call_limit_falls_back_and_stays_exact() {
    let mut m = machine(Mode::Nest);
    m.set_call_depth_limit(4);
    recursion(&mut m);
    assert_eq!(m.call(f(0), &[1000]).unwrap(), 1000);
    assert_eq!(m.cpu().call_depth, 0);
    // Four calls nest (the first through the stub that translates its callee, which is not
    // counted); the deeper ones chain like jumps, and their returns come back through the four
    // waiting frames (here each sees its own return address: the two call sites alternate),
    // then through the dispatch loop.
    assert_eq!(stat(&m, "call_nested"), 3, "{:?}", m.exit_counts());
    assert!(stat(&m, "chained") >= 990, "{:?}", m.exit_counts());
    assert_eq!(stat(&m, "ret_hit"), 4, "{:?}", m.exit_counts());
}

/// Emits one guest instruction.
type Emit = fn(&mut CodeAssembler) -> Result<(), IcedError>;

/// f0 calls through `call` (100 times) the function at [DATA], [ebx+4] or edx, and swaps
/// [DATA] between f1 (edi += 1) and f2 (edi += 100) after each call.
fn changing_target(m: &mut Machine, call: Emit) {
    m.mem_mut().write_u32(DATA, f(1)).unwrap();
    put(m, 0, |a, _: &mut [_; 0]| {
        let mut top = a.create_label();
        a.push(esi)?;
        a.push(edi)?;
        a.push(ebx)?;
        a.mov(ebx, DATA - 4)?;
        a.xor(edi, edi)?;
        a.mov(esi, 100)?;
        a.set_label(&mut top)?;
        a.mov(edx, dword_ptr(DATA))?;
        call(a)?;
        a.mov(eax, dword_ptr(DATA))?;
        a.xor(eax, f(1) ^ f(2))?;
        a.mov(dword_ptr(DATA), eax)?;
        a.dec(esi)?;
        a.jnz(top)?;
        a.mov(eax, edi)?;
        a.pop(ebx)?;
        a.pop(edi)?;
        a.pop(esi)?;
        a.ret()
    });
    for (n, add) in [(1, 1), (2, 100)] {
        put(m, n, |a, _: &mut [_; 0]| {
            pad(a)?;
            a.add(edi, add)?;
            a.ret()
        });
    }
}

#[test]
fn an_indirect_call_whose_target_changes_reaches_each_target() {
    let forms: [Emit; 3] = [
        |a| a.call(dword_ptr(DATA)),
        |a| a.call(dword_ptr(ebx + 4)),
        |a| a.call(edx),
    ];
    for call in forms {
        let (m, r) = both(|m| changing_target(m, call), &[]);
        assert_eq!(r.unwrap(), 50 + 50 * 100);
        assert!(stat(&m, "ret_hit") >= 90, "{:?}", m.exit_counts());
    }
}

/// f0 sums f1() over 10 calls; f1 returns `v`.
fn sum_of_calls(m: &mut Machine, v: u32) {
    put(m, 0, |a, _: &mut [_; 0]| {
        let mut top = a.create_label();
        a.push(esi)?;
        a.push(edi)?;
        a.xor(edi, edi)?;
        a.mov(esi, 10)?;
        a.set_label(&mut top)?;
        a.call(u64::from(f(1)))?;
        a.add(edi, eax)?;
        a.dec(esi)?;
        a.jnz(top)?;
        a.mov(eax, edi)?;
        a.pop(edi)?;
        a.pop(esi)?;
        a.ret()
    });
    put_value(m, v);
}

/// f1: padding, then `mov eax, v; ret` (the same length for any `v`).
fn put_value(m: &mut Machine, v: u32) {
    put(m, 1, |a, _: &mut [_; 0]| {
        pad(a)?;
        a.mov(eax, v)?;
        a.ret()
    });
}

#[test]
fn a_patched_callee_runs_as_patched() {
    for mode in MODES {
        let mut m = machine(mode);
        sum_of_calls(&mut m, 1);
        assert_eq!(m.call(f(0), &[]).unwrap(), 10);
        assert_eq!(m.call(f(0), &[]).unwrap(), 10);
        put_value(&mut m, 3);
        m.forget_translations_in(f(1), FN);
        assert_eq!(m.call(f(0), &[]).unwrap(), 30, "{mode:?}");
    }
}

/// Bumps the immediate of the `mov eax, imm32` at f0's return site (address at DATA + 0x10)
/// and forgets its translation, as a mod patching code would.
fn patch_return_site(m: &mut Machine) -> Result<HostRet, ExecError> {
    let site = m.mem().read_u32(DATA + 0x10)?;
    let v = m.mem().read_u32(site + 1)?;
    m.mem_mut().write_u32(site + 1, v + 1)?;
    m.forget_translations_in(site, 5);
    Ok(HostRet::Ret)
}

#[test]
fn a_return_site_patched_while_its_call_runs_runs_as_patched() {
    // f0: call f1; mov eax, imm; ret. f1 calls a host function that bumps the imm: the return
    // lands in the new code, not in a translation made before (each run patches again).
    for mode in MODES {
        let mut m = machine(mode);
        let host = m.register_host("host.dll", "patch", patch_return_site);
        m.mem_mut().write_u32(DATA, host).unwrap();
        let [site] = put(&mut m, 0, |a, [site]| {
            a.call(u64::from(f(1)))?;
            a.set_label(site)?;
            a.mov(eax, 1u32)?;
            a.ret()
        });
        m.mem_mut().write_u32(DATA + 0x10, site).unwrap();
        put(&mut m, 1, |a, _: &mut [_; 0]| {
            pad(a)?;
            a.call(dword_ptr(DATA))?;
            a.ret()
        });
        for want in 2..6 {
            assert_eq!(m.call(f(0), &[]).unwrap(), want, "{mode:?}");
        }
    }
}

#[test]
fn a_fault_inside_a_callee_reports_its_instruction() {
    for mode in MODES {
        let mut m = machine(mode);
        // Registers exact at a fault: fast registers off.
        m.set_fast_regs(false);
        put(&mut m, 0, |a, _: &mut [_; 0]| {
            a.call(u64::from(f(1)))?;
            a.ret()
        });
        let [bad] = put(&mut m, 1, |a, [bad]| {
            pad(a)?;
            a.call(u64::from(f(2)))?;
            a.mov(ebx, 5)?;
            a.set_label(bad)?;
            a.mov(eax, dword_ptr(HOLE + 8))?;
            a.ret()
        });
        put(&mut m, 2, |a, _: &mut [_; 0]| {
            pad(a)?;
            a.ret()
        });
        // Twice: the second run has every block translated and linked.
        for _ in 0..2 {
            match m.call(f(0), &[]) {
                Err(ExecError::PageFault { eip, addr, write }) => {
                    assert_eq!((eip, addr, write), (bad, HOLE + 8, false), "{mode:?}");
                }
                r => panic!("expected a page fault, got {r:?}"),
            }
            assert_eq!(m.cpu().gpr[EBX], 5);
            assert_eq!(m.cpu().call_depth, 0, "{mode:?}");
        }
        assert_eq!(stat(&m, "call_nested") > 0, mode == Mode::Nest, "{mode:?}");
    }
}

#[test]
fn the_block_budget_still_ends_an_endless_call_loop() {
    for mode in MODES {
        let mut m = machine(mode);
        put(&mut m, 0, |a, _: &mut [_; 0]| {
            let mut top = a.create_label();
            a.set_label(&mut top)?;
            a.call(u64::from(f(1)))?;
            a.jmp(top)
        });
        put(&mut m, 1, |a, _: &mut [_; 0]| {
            pad(a)?;
            a.ret()
        });
        m.set_budget(10_000);
        let before = m.blocks_run;
        assert_eq!(m.call(f(0), &[]), Err(ExecError::BudgetExceeded), "{mode:?}");
        let run = m.blocks_run - before;
        assert!((10_000..=10_002).contains(&run), "{mode:?}: {run} blocks");
        assert_eq!(m.cpu().call_depth, 0);
    }
}

fn fail(m: &mut Machine) -> Result<HostRet, ExecError> {
    if m.arg(0)? == 0xDEAD {
        return Err(ExecError::Host("boom".into()));
    }
    m.set_eax(m.arg(0)? * 2);
    Ok(HostRet::RetN(4))
}

/// Calls guest f3(x) = x + 1 from the host and returns its result times 10.
fn into_guest(m: &mut Machine) -> Result<HostRet, ExecError> {
    let x = m.arg(0)?;
    let r = m.call(f(3), &[x])?;
    m.set_eax(r * 10);
    Ok(HostRet::RetN(4))
}

/// f0(x) calls f1(x), which calls the host function at [DATA] with x.
fn host_in_callee(m: &mut Machine, host: x86_jit::HostFn) {
    let t = m.register_host("host.dll", "h", host);
    m.mem_mut().write_u32(DATA, t).unwrap();
    put(m, 0, |a, _: &mut [_; 0]| {
        a.push(dword_ptr(esp + 4))?;
        a.call(u64::from(f(1)))?;
        a.add(esp, 4)?;
        a.ret()
    });
    put(m, 1, |a, _: &mut [_; 0]| {
        pad(a)?;
        a.push(dword_ptr(esp + 4))?;
        a.call(dword_ptr(DATA))?;
        a.ret()
    });
    put(m, 3, |a, _: &mut [_; 0]| {
        pad(a)?;
        a.mov(eax, dword_ptr(esp + 4))?;
        a.inc(eax)?;
        a.ret()
    });
}

#[test]
fn host_calls_from_a_callee_return_errors_and_run_guest_code() {
    let (_, r) = both(|m| host_in_callee(m, fail), &[21]);
    assert_eq!(r.unwrap(), 42);
    let (mut m, r) = both(|m| host_in_callee(m, fail), &[0xDEAD]);
    assert_eq!(r, Err(ExecError::Host("boom".into())));
    // The machine goes on after the error.
    assert_eq!(m.call(f(0), &[4]).unwrap(), 8);
    let (_, r) = both(|m| host_in_callee(m, into_guest), &[4]);
    assert_eq!(r.unwrap(), 50);
}

#[test]
fn the_machine_says_which_chaining_it_runs() {
    let names: Vec<&str> = MODES.iter().map(|&m| machine(m).chain_mode()).collect();
    assert_eq!(names, ["off", "flat", "nest"]);
}

/// Turns chaining off from inside a hosted function, as a mistaken caller might.
fn chain_off(m: &mut Machine) -> Result<HostRet, ExecError> {
    m.set_chain(false);
    m.set_eax(7);
    Ok(HostRet::Ret)
}

#[test]
fn turning_chaining_off_from_a_hosted_function_waits_for_the_next_entry() {
    // The blocks running now (and the dispatch loop under them) use the chaining calling
    // convention: the switch must not reach them mid-run.
    for mode in [Mode::Flat, Mode::Nest] {
        let mut m = machine(mode);
        let host = m.register_host("host.dll", "off", chain_off);
        m.mem_mut().write_u32(DATA, host).unwrap();
        put(&mut m, 0, |a, _: &mut [_; 0]| {
            a.call(u64::from(f(1)))?;
            a.inc(eax)?;
            a.ret()
        });
        put(&mut m, 1, |a, _: &mut [_; 0]| {
            pad(a)?;
            a.call(dword_ptr(DATA))?;
            a.ret()
        });
        assert_eq!(m.chain_mode(), if mode == Mode::Nest { "nest" } else { "flat" });
        assert_eq!(m.call(f(0), &[]).unwrap(), 8, "{mode:?}");
        assert_eq!(m.chain_mode(), "off", "{mode:?}: applied once the run is over");
        assert_eq!(m.call(f(0), &[]).unwrap(), 8, "{mode:?}");
    }
}
