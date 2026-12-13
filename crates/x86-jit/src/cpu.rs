//! Guest CPU state shared between the dispatcher (Rust) and translated blocks (Cranelift code).

/// EFLAGS bits the translator maintains.
pub mod flag {
    pub const CF: u32 = 1 << 0;
    pub const PF: u32 = 1 << 2;
    pub const AF: u32 = 1 << 4;
    pub const ZF: u32 = 1 << 6;
    pub const SF: u32 = 1 << 7;
    pub const DF: u32 = 1 << 10;
    pub const OF: u32 = 1 << 11;
    /// Alignment check (only stored: toggling it identifies a 486 or later).
    pub const AC: u32 = 1 << 18;
    /// CPUID available (toggleable).
    pub const ID: u32 = 1 << 21;
    /// The six arithmetic status flags.
    pub const ARITH: u32 = CF | PF | AF | ZF | SF | OF;
}

/// x87 state. `st` is indexed physically; ST(i) is `st[(top + i) & 7]`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct X87State {
    pub st: [f64; 8],
    pub top: u8,
    pub tag: u8,
    pub cw: u16,
    pub sw: u16,
    /// MMX registers (kept apart from the f64 stack; see `mmx.rs`).
    pub mm: [u64; 8],
}

impl Default for X87State {
    fn default() -> Self {
        // Windows default control word: 53-bit precision, round to nearest, exceptions masked.
        Self {
            st: [0.0; 8],
            top: 0,
            tag: 0xFF,
            cw: 0x027F,
            sw: 0,
            mm: [0; 8],
        }
    }
}

/// The x87 state a translated block holds back from `Cpu` between two write-backs: TOP and the
/// tag bits (the stack values themselves are always stored). A block that faults before the
/// write-back leaves `Cpu` as it was at the last one, and this says what the instructions
/// since then did, so the dispatcher can make `Cpu` exact before the guest sees the fault.
///
/// All positions are relative to the TOP `Cpu` holds: bit `j` of `set` (`clear`) is the tag of
/// physical register `(top + j) & 7`, made empty (valid).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct X87Fixup {
    /// TOP moves up by this much (0..8; a push is 7).
    pub pd: u8,
    pub set: u8,
    pub clear: u8,
}

impl X87Fixup {
    pub fn pack(self) -> u32 {
        u32::from(self.pd) | u32::from(self.set) << 8 | u32::from(self.clear) << 16
    }

    pub fn unpack(v: u32) -> Self {
        Self {
            pd: (v & 7) as u8,
            set: (v >> 8) as u8,
            clear: (v >> 16) as u8,
        }
    }

    /// Brings `fpu` (TOP and tags as of the last write-back) up to date.
    pub fn apply(self, fpu: &mut X87State) {
        let rot = |m: u8| m.rotate_left(u32::from(fpu.top) & 7);
        fpu.tag = (fpu.tag & !rot(self.clear)) | rot(self.set);
        fpu.top = fpu.top.wrapping_add(self.pd) & 7;
    }
}

#[cfg(test)]
mod fixup_tests {
    use super::*;

    #[test]
    fn it_packs_and_unpacks() {
        let f = X87Fixup { pd: 5, set: 0xA0, clear: 0x1F };
        assert_eq!(X87Fixup::unpack(f.pack()), f);
        assert_eq!(X87Fixup::default().pack(), 0);
    }

    #[test]
    fn positions_are_relative_to_the_top_it_holds() {
        // Two pushes at TOP 1: TOP is 7, relative positions 1 and 2 are valid.
        let mut f = X87State { top: 1, tag: 0xFF, ..X87State::default() };
        X87Fixup { pd: 6, set: 0, clear: 0b0000_0110 }.apply(&mut f);
        // (clear bits 1 and 2 are physical 2 and 3 at top 1)
        assert_eq!((f.top, f.tag), (7, !0b0000_1100));
        let mut g = X87State { top: 1, tag: 0x00, ..X87State::default() };
        X87Fixup { pd: 1, set: 0b1, clear: 0 }.apply(&mut g);
        assert_eq!((g.top, g.tag), (2, 0b10));
    }

    #[test]
    fn the_masks_wrap_around_the_register_file() {
        let mut f = X87State { top: 6, tag: 0xFF, ..X87State::default() };
        // clear bits 0 and 3: physical 6 and 1.
        X87Fixup { pd: 0, set: 0, clear: 0b1001 }.apply(&mut f);
        assert_eq!(f.tag, !(1u8 << 6) & !(1u8 << 1));
    }
}

/// One slot of the dispatcher's direct-mapped block table: the guest EIP and the translated
/// block's code (0: empty). Translated blocks read it too, to jump straight to the next block.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct FastSlot {
    pub tag: u32,
    pub _pad: u32,
    pub code: usize,
}

/// Register order of `gpr`: EAX, ECX, EDX, EBX, ESP, EBP, ESI, EDI (x86 encoding order).
#[repr(C)]
#[derive(Debug)]
pub struct Cpu {
    pub gpr: [u32; 8],
    pub eip: u32,
    pub flags: u32,
    pub fs_base: u32,
    pub fault_addr: u32,
    pub fault_write: u32,
    /// With a fault: the x87 state the faulting block had not yet written back, as
    /// [`X87Fixup::pack`] (0: none). The dispatcher applies it ([`X87Fixup::apply`]) and clears it.
    pub fault_fixup: u32,
    pub mem_base: *mut u8,
    pub page_map: *const u8,
    /// The dispatcher's block table (`FAST_SLOTS` entries), for chaining blocks.
    pub fast_table: *const FastSlot,
    /// Blocks that may still chain into the next one before returning to the dispatcher.
    pub chain_left: u32,
    /// Guest calls now running as host calls from their call sites (`RS3_CHAIN=nest`): at
    /// [`crate::lift::CALL_DEPTH`] more calls chain like jumps instead, so the host stack stays
    /// bounded. Saved and restored around every entry into translated code.
    pub call_depth: u32,
    /// With `RS3_EXIT_STATS=1`: how many block exits there were of each kind ([`EXIT_KINDS`]),
    /// then the chaining counters.
    pub exit_counts: [u64; 12],
    pub fpu: X87State,
    /// SSE registers (four 32-bit lanes each), MXCSR, and the staged memory operand.
    pub xmm: [[u32; 4]; 8],
    pub mxcsr: u32,
    pub sse_tmp: [u32; 4],
    /// The `Machine` running this `Cpu`, set at each entry into translated code: the
    /// dispatch loop's hosted calls ([`crate::lift::EXIT_HOST_ERROR`]) reach it through here.
    pub machine: usize,
}

pub const EAX: usize = 0;
pub const ECX: usize = 1;
pub const EDX: usize = 2;
pub const ESP: usize = 4;
pub const EBP: usize = 5;
pub const ESI: usize = 6;
pub const EDI: usize = 7;

/// What ended a block (`exit_counts` index): direct jump, direct call, conditional branch,
/// indirect jump, indirect call, return, fall-through at a block size cut, anything else.
/// Then, with `RS3_CHAIN`: exits that went straight on to the next block from the block table
/// (`chained`), and with `RS3_CHAIN=nest` calls run as host calls from their call sites
/// (`call_nested`) and the returns of those callees: with the call's return address (`ret_hit`:
/// the return site runs next) or with anything else (`ret_miss`: a return elsewhere, or an exit
/// the dispatcher must see). `chained` and `call_nested` count the table hits only, not the
/// misses the shared stubs resolve.
pub const EXIT_KINDS: [&str; 12] = [
    "jmp_direct", "call_direct", "jcc", "jmp_indirect", "call_indirect", "ret", "fallthrough", "other",
    "chained", "call_nested", "ret_hit", "ret_miss",
];

/// `exit_counts` indices of the chaining counters.
pub(crate) const STAT_CHAINED: u8 = 8;
pub(crate) const STAT_NESTED: u8 = 9;
pub(crate) const STAT_RET_HIT: u8 = 10;
pub(crate) const STAT_RET_MISS: u8 = 11;

pub mod off {
    pub const EXIT_COUNTS: i32 = std::mem::offset_of!(super::Cpu, exit_counts) as i32;
    use super::Cpu;
    use std::mem::offset_of;
    pub const GPR: i32 = offset_of!(Cpu, gpr) as i32;
    pub const FLAGS: i32 = offset_of!(Cpu, flags) as i32;
    pub const EIP: i32 = offset_of!(Cpu, eip) as i32;
    pub const FS_BASE: i32 = offset_of!(Cpu, fs_base) as i32;
    pub const FAULT_ADDR: i32 = offset_of!(Cpu, fault_addr) as i32;
    pub const FAULT_WRITE: i32 = offset_of!(Cpu, fault_write) as i32;
    pub const FAULT_FIXUP: i32 = offset_of!(Cpu, fault_fixup) as i32;
    pub const MEM_BASE: i32 = offset_of!(Cpu, mem_base) as i32;
    pub const PAGE_MAP: i32 = offset_of!(Cpu, page_map) as i32;
    pub const FAST_TABLE: i32 = offset_of!(Cpu, fast_table) as i32;
    pub const CHAIN_LEFT: i32 = offset_of!(Cpu, chain_left) as i32;
    pub const CALL_DEPTH: i32 = offset_of!(Cpu, call_depth) as i32;
    const FPU: usize = offset_of!(Cpu, fpu);
    pub const FPU_ST: i32 = (FPU + offset_of!(super::X87State, st)) as i32;
    pub const FPU_CW: i32 = (FPU + offset_of!(super::X87State, cw)) as i32;
    pub const FPU_SW: i32 = (FPU + offset_of!(super::X87State, sw)) as i32;
    pub const FPU_TOP: i32 = (FPU + offset_of!(super::X87State, top)) as i32;
    pub const FPU_TAG: i32 = (FPU + offset_of!(super::X87State, tag)) as i32;
    pub const MM: i32 = (FPU + offset_of!(super::X87State, mm)) as i32;
    pub const SSE_TMP: i32 = offset_of!(Cpu, sse_tmp) as i32;
    pub const XMM: i32 = offset_of!(Cpu, xmm) as i32;
    pub const MXCSR: i32 = offset_of!(Cpu, mxcsr) as i32;
}
