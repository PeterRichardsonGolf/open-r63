//! Whether this CPU and kernel can run 32-bit guest code natively.

use iced_x86::code_asm::*;

use crate::native::NativeUnavailable;

/// `__USER32_CS`: the kernel's 32-bit user code segment.
pub(crate) const USER32_CS: u64 = 0x23;
/// `__USER_CS`: the 64-bit user code segment.
pub(crate) const USER_CS: u64 = 0x33;

/// All checks; nothing they do outlives the call.
pub(crate) fn probe() -> Result<(), NativeUnavailable> {
    fsgsbase()?;
    ldt()?;
    low_memory()?;
    compat32()
}

/// [`probe`] without the low 4 GiB, which the caller's identity memory already holds.
pub(crate) fn check_available() -> Result<(), NativeUnavailable> {
    fsgsbase()?;
    ldt()?;
    compat32()
}

fn fsgsbase() -> Result<(), NativeUnavailable> {
    // The kernel sets HWCAP2_FSGSBASE (bit 1) only when the CPU has it and it is enabled.
    // SAFETY: getauxval only reads the auxiliary vector.
    let hwcap2 = unsafe { libc::getauxval(libc::AT_HWCAP2) };
    if hwcap2 & 2 != 0 {
        Ok(())
    } else {
        Err(NativeUnavailable::NoFsgsbase)
    }
}

fn ldt() -> Result<(), NativeUnavailable> {
    let mut buf = [0u8; 16];
    // SAFETY: modify_ldt(0, ...) reads the LDT into `buf`, at most its length.
    let rc = unsafe { libc::syscall(libc::SYS_modify_ldt, 0, buf.as_mut_ptr(), buf.len()) };
    if rc >= 0 {
        Ok(())
    } else {
        Err(NativeUnavailable::LdtDenied)
    }
}

fn low_memory() -> Result<(), NativeUnavailable> {
    match guest_mem::GuestMemory::new_identity() {
        Ok(m) => {
            drop(m);
            Ok(())
        }
        Err(_) => Err(NativeUnavailable::LowMemoryTaken),
    }
}

/// Far-returns into a 32-bit stub that far-returns straight back, in a forked child.
fn compat32() -> Result<(), NativeUnavailable> {
    // Assembled before the fork. Assembling allocates and takes locks, and a lock another
    // thread holds at the fork stays locked in the child for ever: the child would hang, and
    // this thread with it.
    let code = assemble(PROBE_PAGE).ok_or(NativeUnavailable::NoCompat32)?;
    // SAFETY: the child only maps a page, copies the stub, runs it and `_exit`s, with no
    // allocation and no lock; the parent waits.
    unsafe {
        let pid = libc::fork();
        if pid < 0 {
            return Err(NativeUnavailable::NoCompat32);
        }
        if pid == 0 {
            // A kernel without a 32-bit code segment kills the child: no core file for it.
            let none = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
            libc::setrlimit(libc::RLIMIT_CORE, &raw const none);
            libc::_exit(if round_trip(&code) { 0 } else { 1 });
        }
        let mut status = 0;
        if libc::waitpid(pid, &mut status, 0) != pid {
            return Err(NativeUnavailable::NoCompat32);
        }
        if libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0 {
            Ok(())
        } else {
            Err(NativeUnavailable::NoCompat32)
        }
    }
}

/// Page layout (one page below 2 GiB): the 64-bit entry, the 32-bit stub, the 64-bit landing,
/// the saved host RSP, and a small stack the 32-bit side uses for its far return.
/// The child's stub page (fixed: the low 4 GiB may be all reserved by guest memory).
const PROBE_PAGE: u64 = 0x7FF0_0000;
const ENTRY: u64 = 0x000;
const STUB32: u64 = 0x100;
const LANDING: u64 = 0x200;
const SAVED_RSP: u64 = 0x300;
const STACK_TOP: u64 = 0xF00;

/// Runs the round trip with `code` in this (child) process. It must not allocate or lock (see
/// `compat32`). Returns false if the page could not be mapped;
/// a kernel without a 32-bit code segment kills the process with SIGSEGV instead.
fn round_trip(code: &[(u64, Vec<u8>)]) -> bool {
    // SAFETY: this runs only in the forked child, which exits right after: replacing
    // whatever its copy of the address space holds at PROBE_PAGE (an identity guest
    // reservation, typically) harms nothing. The page sits below 2 GiB so its address fits
    // a sign-extended 32-bit push.
    unsafe {
        let p = libc::mmap(
            PROBE_PAGE as *mut libc::c_void,
            0x1000,
            libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED,
            -1,
            0,
        );
        if p == libc::MAP_FAILED {
            return false;
        }
        for (off, bytes) in code {
            std::ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                (p as *mut u8).add(*off as usize),
                bytes.len(),
            );
        }
        let entry: extern "C" fn() = std::mem::transmute(PROBE_PAGE + ENTRY);
        entry();
        true
    }
}

fn assemble(base: u64) -> Option<Vec<(u64, Vec<u8>)>> {
    let saved = base + SAVED_RSP;
    // 64-bit entry: save RSP, switch to the low stack, far-return into the 32-bit stub.
    let mut a = CodeAssembler::new(64).ok()?;
    a.mov(rax, saved).ok()?;
    a.mov(qword_ptr(rax), rsp).ok()?;
    a.mov(esp, (base + STACK_TOP) as u32).ok()?;
    a.push(USER32_CS as i32).ok()?;
    a.push((base + STUB32) as i32).ok()?;
    a.db(&[0x48, 0xCB]).ok()?; // retfq
    let entry = a.assemble(base + ENTRY).ok()?;
    // 32-bit stub: far-return to the 64-bit landing.
    let mut b = CodeAssembler::new(32).ok()?;
    b.push(USER_CS as u32).ok()?;
    b.push((base + LANDING) as u32).ok()?;
    b.retf().ok()?;
    let stub = b.assemble(base + STUB32).ok()?;
    // 64-bit landing: restore RSP and return to the caller of the entry.
    let mut c = CodeAssembler::new(64).ok()?;
    c.mov(rax, saved).ok()?;
    c.mov(rsp, qword_ptr(rax)).ok()?;
    c.ret().ok()?;
    let landing = c.assemble(base + LANDING).ok()?;
    Some(vec![(ENTRY, entry), (STUB32, stub), (LANDING, landing)])
}
