//! The MMX ops the sound mixer's resampler runs per sample (saturating add/sub, multiplies,
//! compares, packs, unpacks) lower to inline IR, not a call per instruction. This file is its
//! own test binary, so the translation-time counter it reads sees only these blocks.

use guest_mem::{GuestMemory, Prot};
use iced_x86::Mnemonic;
use iced_x86::code_asm::*;
use x86_jit::{Machine, mmx_helper_lowered};

const CODE: u32 = 0x0040_0000;

/// Ops the hot sound-mixer blocks use, plus their byte and dword siblings.
fn inline_ops() -> Vec<Mnemonic> {
    use Mnemonic::*;
    vec![
        Paddsb, Paddsw, Paddusb, Paddusw, Psubsb, Psubsw, Psubusb, Psubusw, Pmullw, Pmulhw,
        Pmaddwd, Pcmpeqb, Pcmpeqw, Pcmpeqd, Pcmpgtb, Pcmpgtw, Pcmpgtd, Packsswb, Packssdw,
        Packuswb, Punpcklbw, Punpcklwd, Punpckhbw, Punpckhwd,
    ]
}

#[test]
fn mixer_ops_lower_inline() {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    let mut m = Machine::new(mem).unwrap();
    let mut c = CodeAssembler::new(32).unwrap();
    c.paddsb(mm2, mm5).unwrap();
    c.paddsw(mm2, mm5).unwrap();
    c.paddusb(mm2, mm5).unwrap();
    c.paddusw(mm2, mm5).unwrap();
    c.psubsb(mm2, mm5).unwrap();
    c.psubsw(mm2, mm5).unwrap();
    c.psubusb(mm2, mm5).unwrap();
    c.psubusw(mm2, mm5).unwrap();
    c.pmullw(mm2, mm5).unwrap();
    c.pmulhw(mm2, mm5).unwrap();
    c.pmaddwd(mm2, mm5).unwrap();
    c.pcmpeqb(mm2, mm5).unwrap();
    c.pcmpeqw(mm2, mm5).unwrap();
    c.pcmpeqd(mm2, mm5).unwrap();
    c.pcmpgtb(mm2, mm5).unwrap();
    c.pcmpgtw(mm2, mm5).unwrap();
    c.pcmpgtd(mm2, mm5).unwrap();
    c.packsswb(mm2, mm5).unwrap();
    c.packssdw(mm2, mm5).unwrap();
    c.packuswb(mm2, mm5).unwrap();
    c.punpcklbw(mm2, mm5).unwrap();
    c.punpcklwd(mm2, mm5).unwrap();
    c.punpckhbw(mm2, mm5).unwrap();
    c.punpckhwd(mm2, mm5).unwrap();
    c.emms().unwrap();
    c.ret().unwrap();
    let bytes = c.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &bytes).unwrap();
    m.call(CODE, &[]).unwrap_or_else(|e| panic!("{e}"));
    let helper: Vec<_> = mmx_helper_lowered()
        .into_iter()
        .filter(|(op, _)| inline_ops().contains(op))
        .collect();
    assert!(
        helper.is_empty(),
        "still a helper call per instruction: {helper:?}"
    );
}
