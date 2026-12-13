//! Where the CRT's `_ftol` lives, found without keeping its code.
//!
//! Every 1.60 module that links the CRT statically carries a copy of `_ftol` (the value in ST0
//! truncated toward zero into EDX:EAX and popped). Calls to a copy become an inline truncation
//! (`lift::ftol_leaf`). A copy is known by three facts, checked when its module is mapped
//! ([`Machine::load_module`]):
//! 1. the module is build 412's (its PE header numbers, [`crate::pe_id`]);
//! 2. the copy sits at that module's RVA in [`FTOL_RVAS`];
//! 3. the code there has `_ftol`'s shape ([`has_ftol_facts`]).
//!
//! An embedder (or a test) can also name an address itself with [`Machine::add_ftol`].

use guest_mem::GuestMemory;
use iced_x86::{Code, Decoder, DecoderOptions, FlowControl, OpKind, Register};

use crate::Machine;

/// Each build 412 module (its loader key) that links `_ftol`, and the RVA of its copy.
pub const FTOL_RVAS: [(&str, u32); 14] = [
    ("core.dll", 0x4e410),
    ("engine.dll", 0x20557c),
    ("d3ddrv.dll", 0x2a83c),
    ("r6engine.dll", 0x42934),
    ("r6game.dll", 0x13170),
    ("fire.dll", 0xbb60),
    ("ipdrv.dll", 0x10980),
    ("window.dll", 0x250c4),
    ("editor.dll", 0x6e1b4),
    ("sndext_ret.dll", 0x2390),
    ("sndext_vsr.dll", 0x2390),
    ("mfc71.dll", 0x38f48),
    ("msvcp71.dll", 0x1929),
    // Iron Wrath's game module (also in the Community Edition's mods).
    ("mp2game.dll", 0xa0f8),
];

/// The function's length in bytes, from its entry through its `ret`.
pub const FTOL_LEN: u32 = 0x75;

/// Whether the code at `at` has `_ftol`'s shape: [`FTOL_LEN`] bytes of instructions that
/// - set up an aligned frame, and end by tearing it down and returning;
/// - store the value as a 64-bit integer and load it back: the rounding it then corrects;
/// - touch only their own stack frame (every memory operand is ESP-based);
/// - call nothing, trap nowhere, and branch only inside themselves.
pub fn has_ftol_facts(mem: &GuestMemory, at: u32) -> bool {
    let mut code = vec![0u8; FTOL_LEN as usize];
    if mem.read_bytes(at, &mut code).is_err() {
        return false;
    }
    let mut d = Decoder::with_ip(32, &code, u64::from(at), DecoderOptions::NONE);
    let mut insns = Vec::new();
    while d.can_decode() {
        let i = d.decode();
        if i.is_invalid() {
            return false;
        }
        insns.push(i);
    }
    let end = u64::from(at) + u64::from(FTOL_LEN);
    let n = insns.len();
    if n < 6 || insns[n - 1].next_ip() != end {
        return false;
    }
    let head = insns[0].code() == Code::Push_r32
        && insns[0].op0_register() == Register::EBP
        && insns[1].mnemonic() == iced_x86::Mnemonic::Mov
        && insns[1].op0_register() == Register::EBP
        && insns[1].op1_kind() == OpKind::Register
        && insns[1].op1_register() == Register::ESP
        && insns[2].mnemonic() == iced_x86::Mnemonic::Sub
        && insns[2].op0_register() == Register::ESP
        && insns[3].mnemonic() == iced_x86::Mnemonic::And
        && insns[3].op0_register() == Register::ESP;
    let tail = insns[n - 2].code() == Code::Leaved && insns[n - 1].code() == Code::Retnd;
    let round_trip = insns.windows(2).any(|w| w[0].code() == Code::Fistp_m64int && w[1].code() == Code::Fild_m64int);
    let body = insns[..n - 1].iter().all(|i| {
        let frame_only = (0..i.op_count())
            .all(|k| i.op_kind(k) != OpKind::Memory || (i.memory_base() == Register::ESP && i.memory_index() == Register::None));
        let flow = match i.flow_control() {
            FlowControl::Next => true,
            FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch => {
                i.op0_kind() == OpKind::NearBranch32 && (u64::from(at)..end).contains(&i.near_branch_target())
            }
            _ => false,
        };
        frame_only && flow
    });
    head && tail && round_trip && body
}

/// Where `_ftol` is in the module `name` mapped at `base`, when the module is build 412's, its
/// table entry names an RVA, and the code there has the function's facts.
pub fn find_ftol(mem: &GuestMemory, base: u32, name: &str) -> Option<u32> {
    let key = crate::module_key(name);
    let &(_, rva) = FTOL_RVAS.iter().find(|(m, _)| *m == key)?;
    let at = base.checked_add(rva)?;
    (crate::pe_id::image_is_412(mem, base, &key) && has_ftol_facts(mem, at)).then_some(at)
}

impl Machine {
    /// Names `at` as a copy of the CRT's `_ftol`: calls to it become the inline truncation in
    /// translations made from now on (the caller drops older ones if it needs to).
    pub fn add_ftol(&mut self, at: u32) {
        self.tr.add_ftol(at);
    }

    /// The `_ftol` copies known so far, in address order.
    pub fn ftol_sites(&self) -> Vec<u32> {
        self.tr.ftol_sites()
    }
}
