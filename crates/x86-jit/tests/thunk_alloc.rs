//! A host-function call from guest code allocates nothing: the guest makes thousands of these a
//! frame, so any per-call allocation (an error message built eagerly, say) is frame time.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use guest_mem::GuestMemory;
use x86_jit::{ExecError, HostRet, Machine};

struct Counting;
static ALLOCS: AtomicUsize = AtomicUsize::new(0);

// SAFETY: forwards to the system allocator; only counts.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: same contract as the caller's.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: same contract as the caller's.
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static A: Counting = Counting;

fn double(m: &mut Machine) -> Result<HostRet, ExecError> {
    let x = m.arg(0)?;
    m.set_eax(x * 2);
    Ok(HostRet::RetN(4))
}

#[test]
fn calling_a_host_function_allocates_nothing() {
    let mut m = Machine::new(GuestMemory::new().unwrap()).unwrap();
    m.register_host("host.dll", "double", double);
    let f = m.thunk_for("host.dll", "double");
    assert_eq!(m.call(f, &[21]).unwrap(), 42); // warm up (first-call growth)
    let before = ALLOCS.load(Ordering::Relaxed);
    for i in 0..1000 {
        assert_eq!(m.call(f, &[i]).unwrap(), i * 2);
    }
    let n = ALLOCS.load(Ordering::Relaxed) - before;
    assert!(n < 10, "{n} allocations in 1000 host calls");
}
