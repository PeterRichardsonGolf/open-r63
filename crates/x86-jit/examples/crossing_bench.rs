//! What a call from guest code into a host function costs, natively: ns per call, the best and
//! the worst of eleven runs. Build in release mode and pin to one core.
//!
//! - `guest leaf`: a call to a guest `ret`, the floor.
//! - `empty host call`: into a host function that does nothing and back.
//! - `HeapAlloc + HeapFree`: a pair in an otherwise empty heap (the block is always in cache).
//! - `heap churn`: one random block of many live ones is freed and allocated anew, so the
//!   heap's own tables and the block are cold, as in a game.
//! - `cold`: before each call 32 KiB of a 32 MiB buffer are read, so the call's own data has
//!   left the first cache, and each call goes to one of 256 functions in random order. The
//!   difference between the two lines is the cost of the crossing.
#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
fn main() {
    native::main();
}

#[cfg(not(all(any(target_os = "linux", windows), target_arch = "x86_64")))]
fn main() {}

#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
mod native {
    use std::time::Instant;

    use guest_mem::{GuestMemory, Prot};
    use iced_x86::code_asm::*;
    use x86_jit::{ExecError, HostRet, Machine};

    const CODE: u32 = 0x0040_0000;
    const LEAF: u32 = CODE + 0xF000;
    /// The live blocks' addresses, for the churn.
    const SLOTS: u32 = 0x0100_0000;
    /// The addresses of the 256 host functions, then of as many guest ones.
    const TABLE: u32 = 0x0120_0000;
    /// What the cold test reads.
    const COLD: u32 = 0x0200_0000;
    const COLD_SIZE: u32 = 0x0200_0000;
    const CALLS: u32 = 1_000_000;

    fn nothing(_: &mut Machine) -> Result<HostRet, ExecError> {
        Ok(HostRet::Ret)
    }

    /// Runs `body` `calls` times; the best and the worst of eleven, in ns per iteration.
    fn time(m: &mut Machine, calls: u32, body: impl Fn(&mut CodeAssembler)) -> (f64, f64) {
        let mut a = CodeAssembler::new(32).unwrap();
        let mut top = a.create_label();
        a.mov(esi, calls).unwrap();
        a.mov(edi, 0x9E37_79B9u32).unwrap();
        a.set_label(&mut top).unwrap();
        body(&mut a);
        a.dec(esi).unwrap();
        a.jnz(top).unwrap();
        a.ret().unwrap();
        let bytes = a.assemble(u64::from(CODE)).unwrap();
        m.mem_mut().write_bytes(CODE, &bytes).unwrap();
        let runs = (0..11).map(|_| {
            let t = Instant::now();
            m.call(CODE, &[]).unwrap();
            t.elapsed().as_nanos() as f64 / f64::from(calls)
        });
        runs.fold((f64::MAX, 0.0), |(lo, hi), v| (lo.min(v), hi.max(v)))
    }

    pub fn main() {
        let mut mem = GuestMemory::new_identity().unwrap();
        mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
        mem.map(SLOTS, 0x10_0000, Prot::RW).unwrap();
        mem.map(TABLE, 0x1000, Prot::RW).unwrap();
        mem.map(COLD, COLD_SIZE, Prot::RW).unwrap();
        mem.write_bytes(COLD, &vec![1; COLD_SIZE as usize]).unwrap();
        // 256 guest functions of one instruction each, 16 bytes apart.
        for k in 0..256 {
            mem.write_bytes(LEAF - 0x1000 + k * 16, &[0xC3]).unwrap();
        }
        mem.write_bytes(LEAF, &[0xC3]).unwrap();
        let mut m = Machine::new_native(mem).unwrap();
        let dir = std::env::temp_dir().join(format!("rs3-crossing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        win_api::install(&mut m, win_api::ProcessConfig::new(&dir, dir.join("overlay")));
        let host = m.register_host("test.dll", "nothing", nothing);
        let (alloc, free) = (m.thunk_for("kernel32.dll", "HeapAlloc"), m.thunk_for("kernel32.dll", "HeapFree"));
        let heap = win_api::testing::stdcall(&mut m, "kernel32.dll", "GetProcessHeap", &[]).unwrap();

        let show = |what: &str, (lo, hi): (f64, f64)| println!("{what:<44} {lo:8.1} .. {hi:8.1} ns");
        for (what, at) in [("guest leaf", LEAF), ("empty host call", host)] {
            let t = time(&mut m, CALLS, |a| {
                a.mov(eax, at).unwrap();
                a.call(eax).unwrap();
            });
            show(what, t);
        }
        // Allocates `size` bytes; the address is in eax.
        let new_block = |a: &mut CodeAssembler, size: i32| {
            a.push(size).unwrap();
            a.push(0).unwrap();
            a.push(heap as i32).unwrap();
            a.mov(eax, alloc).unwrap();
            a.call(eax).unwrap();
        };
        for size in [16, 64, 256, 1024] {
            let t = time(&mut m, CALLS, |a| {
                new_block(a, size);
                a.push(eax).unwrap();
                a.push(0).unwrap();
                a.push(heap as i32).unwrap();
                a.mov(eax, free).unwrap();
                a.call(eax).unwrap();
            });
            show(&format!("HeapAlloc + HeapFree, {size} bytes, two calls"), t);
        }
        // The slots start at zero; freeing null is allowed.
        for live in [0x1000u32, 0x4_0000] {
            let t = time(&mut m, CALLS, |a| {
                a.imul_3(edi, edi, 0x0019_660D).unwrap();
                a.add(edi, 0x3C6E_F35F).unwrap();
                a.mov(ebx, edi).unwrap();
                a.shr(ebx, 8).unwrap();
                a.and(ebx, (live - 1) as i32).unwrap();
                a.push(dword_ptr(ebx * 4 + SLOTS)).unwrap();
                a.push(0).unwrap();
                a.push(heap as i32).unwrap();
                a.mov(eax, free).unwrap();
                a.call(eax).unwrap();
                new_block(a, 64);
                a.mov(dword_ptr(ebx * 4 + SLOTS), eax).unwrap();
            });
            show(&format!("heap churn, 64 bytes, {live} live, two calls"), t);
        }
        for k in 0..256u32 {
            let at = m.register_host("test.dll", &format!("nothing{k}"), nothing);
            m.mem_mut().write_bytes(TABLE + k * 4, &at.to_le_bytes()).unwrap();
            m.mem_mut().write_bytes(TABLE + 0x400 + k * 4, &(LEAF - 0x1000 + k * 16).to_le_bytes()).unwrap();
        }
        for (what, table) in [("cold: guest leaf, with the reads", TABLE + 0x400), ("cold: empty host call, with the reads", TABLE)] {
            let t = time(&mut m, CALLS / 10, |a| {
                a.imul_3(edi, edi, 0x0019_660D).unwrap();
                a.add(edi, 0x3C6E_F35F).unwrap();
                a.mov(ebx, edi).unwrap();
                a.and(ebx, (COLD_SIZE - 0x8000) as i32).unwrap();
                a.mov(ecx, 512).unwrap();
                let mut next = a.create_label();
                a.set_label(&mut next).unwrap();
                a.add(eax, dword_ptr(ebx + COLD)).unwrap();
                a.add(ebx, 64).unwrap();
                a.dec(ecx).unwrap();
                a.jnz(next).unwrap();
                a.mov(eax, edi).unwrap();
                a.shr(eax, 24).unwrap();
                a.call(dword_ptr(eax * 4 + table)).unwrap();
            });
            show(what, t);
        }
        println!("{} crossings", m.crossings());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
