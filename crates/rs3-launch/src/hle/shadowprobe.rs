//! Diagnostic switch for the shadow-cost work (`RS3_SHADOW_ABLATE=<list>`): replaces named
//! pieces of the engine's projector code with stubs that do nothing, so a run's cost with and
//! without that piece can be compared. Not for play: the shadows it touches stop drawing.
//! Each stub goes in only over build 412's Engine.dll (its header) when the function's first
//! instructions are build 412's (decoded).

use x86_jit::{ExecError, Machine};

/// A piece of the projector code that can be switched off.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Piece {
    /// `AProjector::Attach`: the whole attach (clipping against the world, receivers lists).
    Attach,
    /// `UModel::AttachProjector`: attaching to the BSP's surfaces.
    Bsp,
    /// `AActor::AttachProjector`: attaching to a static-mesh actor.
    Actor,
    /// `UShadowBitmapMaterial::Get`: the shadow texture (the pawn drawn into a target).
    Get,
}

impl Piece {
    /// RVA in build 412's Engine.dll.
    fn rva(self) -> u32 {
        match self {
            Piece::Attach => 0xf_b160,
            Piece::Bsp => 0xc_ea90,
            Piece::Actor => 0x12_dfa0,
            Piece::Get => 0x12_e6e0,
        }
    }

    /// Whether the code at `at` starts as build 412's does: a frame with an exception record, or
    /// for `Actor` the record without a frame.
    fn head_is_412(self, m: &Machine, at: u32) -> bool {
        use super::identity::{instructions, shape};
        use iced_x86::Register::{EAX, EBP, ESP, FS};
        match self {
            Piece::Actor => instructions(m, at, 2).is_some_and(|i| {
                shape::push_imm(&i[0], u32::MAX)
                    && i[1].mnemonic() == iced_x86::Mnemonic::Mov
                    && i[1].op0_register() == EAX
                    && i[1].segment_prefix() == FS
                    && i[1].memory_base() == iced_x86::Register::None
                    && i[1].memory_displacement32() == 0
            }),
            _ => instructions(m, at, 3).is_some_and(|i| {
                shape::push_reg(&i[0], EBP) && shape::mov_reg(&i[1], EBP, ESP) && shape::push_imm(&i[2], u32::MAX)
            }),
        }
    }

    /// Guest code that returns as the function would, doing nothing.
    pub fn stub(self) -> &'static [u8] {
        match self {
            Piece::Attach => &[0xC3],
            Piece::Bsp => &[0xC2, 0x0C, 0x00],
            Piece::Actor => &[0xC2, 0x04, 0x00],
            Piece::Get => &[0x31, 0xC0, 0xC2, 0x0C, 0x00],
        }
    }
}

/// Parses `attach,bsp,actor,get`.
pub fn parse(list: &str) -> Result<Vec<Piece>, String> {
    list.split(',')
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .map(|w| match w {
            "attach" => Ok(Piece::Attach),
            "bsp" => Ok(Piece::Bsp),
            "actor" => Ok(Piece::Actor),
            "get" => Ok(Piece::Get),
            other => Err(format!("unknown piece '{other}' (attach, bsp, actor, get)")),
        })
        .collect()
}

/// Stubs out `pieces` in Engine.dll (module at `base`); returns those stubbed (none unless
/// Engine.dll is build 412's; a piece whose entry is not build 412's is left alone).
pub fn ablate(m: &mut Machine, base: u32, pieces: &[Piece]) -> Result<Vec<Piece>, ExecError> {
    let mut done = Vec::new();
    if !super::identity::image_is_412(m, base, "Engine.dll") {
        return Ok(done);
    }
    for &p in pieces {
        let at = base + p.rva();
        if p.head_is_412(m, at) {
            super::jump_to_stub(m, at, p.stub())?;
            done.push(p);
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_comma_list_and_rejects_unknown_names() {
        assert_eq!(parse("attach,get").unwrap(), vec![Piece::Attach, Piece::Get]);
        assert_eq!(parse("").unwrap(), vec![]);
        assert!(parse("attach,nope").is_err());
    }

    #[test]
    fn each_stub_pops_the_callers_arguments() {
        // thiscall: the callee pops the stack arguments (`ret n`), so a stub with the wrong n
        // would unbalance the caller's stack.
        assert_eq!(Piece::Attach.stub(), &[0xC3][..]);
        assert_eq!(Piece::Bsp.stub(), &[0xC2, 0x0C, 0x00][..]);
        assert_eq!(Piece::Actor.stub(), &[0xC2, 0x04, 0x00][..]);
        // `Get(double, UViewport*)` returns a pointer: NULL, 12 bytes of arguments.
        assert_eq!(Piece::Get.stub(), &[0x31, 0xC0, 0xC2, 0x0C, 0x00][..]);
    }
}
