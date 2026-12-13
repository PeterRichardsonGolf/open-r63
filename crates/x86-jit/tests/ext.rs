//! Typed extension slots on `Machine` (state of hosted OS layers such as `win-api`).

use guest_mem::GuestMemory;
use x86_jit::Machine;

#[derive(Debug, PartialEq)]
struct Counter(u32);

#[test]
fn ext_slot_set_get_and_with() {
    let mut m = Machine::new(GuestMemory::new().unwrap()).unwrap();
    assert!(m.ext::<Counter>().is_none());
    m.set_ext(Counter(1));
    m.ext_mut::<Counter>().unwrap().0 += 1;
    assert_eq!(m.ext::<Counter>(), Some(&Counter(2)));
    // with_ext lends the state and the machine at the same time.
    let esp = m.with_ext::<Counter, _>(|m, c| {
        c.0 += 10;
        m.cpu().gpr[4]
    });
    assert_ne!(esp, 0);
    assert_eq!(m.ext::<Counter>(), Some(&Counter(12)));
}

#[test]
#[should_panic(expected = "Counter")]
fn with_ext_panics_naming_missing_state() {
    let mut m = Machine::new(GuestMemory::new().unwrap()).unwrap();
    m.with_ext::<Counter, _>(|_, _| ());
}
