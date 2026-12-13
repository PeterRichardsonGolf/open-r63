//! Recovers `GRegisterNative` registrations (native index -> exec function) from
//! Raven Shield 1.60 engine DLLs.
//!
//! Two code shapes exist (observed 2026-11-24):
//! - `Core.dll` inlines registration: it loads the dword at `slot` into a register and stores
//!   it in entry `N` of `GNatives`.
//! - Other DLLs push `slot` and `N` and call `GRegisterNative` through its import.
//!
//! `slot` is a `.data` dword holding the address of an exported `Class::execName`.

pub mod gamelog;

use std::collections::HashMap;

use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

/// Highest native index the engine allocates (`GNatives` has 4096 entries).
const MAX_NATIVES: u32 = 4096;
/// Instructions to look ahead from the load of `slot` for the store into `GNatives`.
const STORE_WINDOW: u32 = 12;

#[derive(Debug, thiserror::Error)]
pub enum ReError {
    #[error("PE parse error: {0}")]
    Pe(#[from] object::Error),
    #[error("{0}")]
    Layout(String),
}

/// One exported exec native and the `GNatives` index it registers under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeEntry {
    pub dll: String,
    pub class: String,
    pub function: String,
    /// `None`: not registered by index; the VM binds it by name.
    pub index: Option<u16>,
    pub rva: u32,
}

/// Addresses the scanner needs, all as virtual addresses.
#[derive(Debug, Clone, Default)]
pub struct ScanContext {
    /// `.data` slot VA -> index into the caller's exec list.
    pub slots: HashMap<u32, usize>,
    /// VA of `GNatives` (Core.dll only; the inlined shape writes into it).
    pub gnatives: Option<u32>,
    /// VA of the IAT entry for `GRegisterNative` (non-Core DLLs).
    pub register_iat: Option<u32>,
}

/// `[disp32]` with no base or index register, else `None`.
fn absolute_mem(ins: &Instruction, operand: u32) -> Option<u32> {
    (ins.op_kind(operand) == OpKind::Memory
        && ins.memory_base() == Register::None
        && ins.memory_index() == Register::None)
        .then(|| ins.memory_displacement32())
}

fn push_immediate(ins: &Instruction) -> Option<u32> {
    if ins.mnemonic() != Mnemonic::Push {
        return None;
    }
    match ins.op0_kind() {
        OpKind::Immediate32 | OpKind::Immediate8to32 | OpKind::Immediate8 => {
            Some(ins.immediate(0) as u32)
        }
        _ => None,
    }
}

/// Finds `(exec list index, native index)` registrations in a block of 32-bit code at `base`.
pub fn scan_registrations(code: &[u8], base: u32, ctx: &ScanContext) -> Vec<(usize, u16)> {
    let mut out = Vec::new();
    let mut decoder = Decoder::with_ip(32, code, u64::from(base), DecoderOptions::NONE);
    let mut ins = Instruction::default();
    let (mut prev_push, mut last_push): (Option<u32>, Option<u32>) = (None, None);
    let mut pending: Vec<(Register, usize, u32)> = Vec::new(); // (reg, exec, ttl)
    while decoder.can_decode() {
        decoder.decode_out(&mut ins);

        // Shape B: `slot` and `N` pushed, then the call through the import.
        if let Some(imm) = push_immediate(&ins) {
            prev_push = last_push;
            last_push = Some(imm);
        } else {
            if ins.mnemonic() == Mnemonic::Call
                && ctx.register_iat.is_some()
                && absolute_mem(&ins, 0) == ctx.register_iat
                && let (Some(slot), Some(n)) = (prev_push, last_push)
                && let Some(&exec) = ctx.slots.get(&slot)
                && n < MAX_NATIVES
            {
                out.push((exec, n as u16));
            }
            prev_push = None;
            last_push = None;
        }

        // Shape A: `slot` loaded into a register, later stored in entry `N` of `GNatives`.
        if let Some(gn) = ctx.gnatives {
            if ins.mnemonic() == Mnemonic::Mov {
                if ins.op0_kind() == OpKind::Register {
                    if let Some(&exec) = absolute_mem(&ins, 1).and_then(|a| ctx.slots.get(&a)) {
                        pending.retain(|p| p.0 != ins.op0_register());
                        pending.push((ins.op0_register(), exec, STORE_WINDOW));
                    }
                } else if ins.op1_kind() == OpKind::Register
                    && let Some(dst) = absolute_mem(&ins, 0)
                    && let off = dst.wrapping_sub(gn)
                    && dst >= gn
                    && off.is_multiple_of(4)
                    && off / 4 < MAX_NATIVES
                    && let Some(p) = pending.iter().position(|p| p.0 == ins.op1_register())
                {
                    out.push((pending[p].1, (off / 4) as u16));
                    pending.remove(p);
                }
            }
            for p in &mut pending {
                p.2 -= 1;
            }
            pending.retain(|p| p.2 > 0);
        }
    }
    out
}

/// `?execName@Class@@...` -> `(Class, execName)`.
pub fn parse_exec_export(mangled: &str) -> Option<(String, String)> {
    let rest = mangled.strip_prefix('?')?;
    let (function, rest) = rest.split_once('@')?;
    if !function.starts_with("exec") {
        return None;
    }
    let (class, _) = rest.split_once("@@")?;
    if class.is_empty() || class.contains('@') {
        return None;
    }
    Some((class.to_owned(), function.to_owned()))
}

/// Recovers every exported exec native in `image` and its registered index.
pub fn extract_natives(dll_name: &str, image: &[u8]) -> Result<Vec<NativeEntry>, ReError> {
    use object::LittleEndian as LE;
    use object::pe::IMAGE_SCN_MEM_EXECUTE;
    use object::read::pe::{ImageThunkData, PeFile32};
    use object::{Object, ObjectSection};

    let pe = PeFile32::parse(image)?;
    let image_base = pe.relative_address_base() as u32;

    let mut execs: Vec<(String, String, u32)> = Vec::new(); // class, function, VA
    let mut gnatives = None;
    for export in pe.exports()? {
        let name = String::from_utf8_lossy(export.name());
        let va = export.address() as u32;
        if name.starts_with("?GNatives@@") {
            gnatives = Some(va);
        } else if let Some((class, function)) = parse_exec_export(&name) {
            execs.push((class, function, va));
        }
    }

    let mut register_iat = None;
    if let Some(table) = pe.import_table()? {
        let mut descriptors = table.descriptors()?;
        while let Some(desc) = descriptors.next()? {
            let first_thunk = desc.first_thunk.get(LE);
            let lookup = match desc.original_first_thunk.get(LE) {
                0 => first_thunk,
                n => n,
            };
            let mut thunks = table.thunks(lookup)?;
            let mut i = 0u32;
            while let Some(thunk) = thunks.next::<object::pe::ImageNtHeaders32>()? {
                if !thunk.is_ordinal() {
                    let (_, name) = table.hint_name(thunk.address())?;
                    if name.starts_with(b"?GRegisterNative@@") {
                        register_iat = Some(image_base + first_thunk + 4 * i);
                    }
                }
                i += 1;
            }
        }
    }

    let by_va: HashMap<u32, usize> = execs.iter().enumerate().map(|(i, e)| (e.2, i)).collect();
    let mut ctx = ScanContext {
        slots: HashMap::new(),
        gnatives,
        register_iat,
    };
    let mut code = Vec::new();
    for section in pe.sections() {
        let data = section.data()?;
        let va = section.address() as u32;
        let flags = match section.flags() {
            object::SectionFlags::Coff { characteristics } => characteristics,
            _ => 0,
        };
        if flags & IMAGE_SCN_MEM_EXECUTE != 0 {
            code.push((va, data));
        } else {
            for (k, chunk) in data.as_chunks::<4>().0.iter().enumerate() {
                let v = u32::from_le_bytes(*chunk);
                if let Some(&e) = by_va.get(&v) {
                    ctx.slots.insert(va + 4 * k as u32, e);
                }
            }
        }
    }
    if ctx.gnatives.is_none() && ctx.register_iat.is_none() && !execs.is_empty() {
        return Err(ReError::Layout(format!(
            "{dll_name}: exports exec natives but neither GNatives nor GRegisterNative found"
        )));
    }

    let mut index: Vec<Option<u16>> = vec![None; execs.len()];
    for (va, data) in code {
        for (e, n) in scan_registrations(data, va, &ctx) {
            index[e].get_or_insert(n);
        }
    }
    let mut out: Vec<NativeEntry> = execs
        .into_iter()
        .zip(index)
        .map(|((class, function, va), n)| NativeEntry {
            dll: dll_name.to_owned(),
            class,
            function,
            index: n,
            rva: va - image_base,
        })
        .collect();
    // Indexed natives first by index, then name-bound ones by class/function.
    out.sort_by(|a, b| {
        (a.index.is_none(), a.index, &a.class, &a.function).cmp(&(
            b.index.is_none(),
            b.index,
            &b.class,
            &b.function,
        ))
    });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLOT: u32 = 0x1019_43b4;
    const GNATIVES: u32 = 0x101c_aa70;
    const IAT: u32 = 0x1052_96f8;

    fn ctx() -> ScanContext {
        ScanContext {
            slots: HashMap::from([(SLOT, 0)]),
            gnatives: Some(GNATIVES),
            register_iat: Some(IAT),
        }
    }

    #[test]
    fn inlined_core_stub() {
        // Loads SLOT, checks whether entry 186 of GNatives is 0, and stores the value there.
        let slot = SLOT.to_le_bytes();
        let dst = (GNATIVES + 4 * 186).to_le_bytes();
        let mut code = vec![0xA1];
        code.extend_from_slice(&slot);
        code.extend_from_slice(&[0x83, 0x3D]);
        code.extend_from_slice(&dst);
        code.extend_from_slice(&[0x00, 0x74, 0x05]);
        code.push(0xA3);
        code.extend_from_slice(&dst);
        code.push(0xC3);
        assert_eq!(
            scan_registrations(&code, 0x1015_5000, &ctx()),
            vec![(0, 186)]
        );
    }

    #[test]
    fn call_import_stub() {
        // SLOT and index 0x115 pushed, the call through the import, the caller's clean-up.
        let mut code = vec![0x68];
        code.extend_from_slice(&SLOT.to_le_bytes());
        code.extend_from_slice(&[0x68, 0x15, 0x01, 0x00, 0x00, 0xFF, 0x15]);
        code.extend_from_slice(&IAT.to_le_bytes());
        code.extend_from_slice(&[0x83, 0xC4, 0x08]);
        assert_eq!(
            scan_registrations(&code, 0x1051_f970, &ctx()),
            vec![(0, 277)]
        );
    }

    #[test]
    fn call_import_stub_imm8_index() {
        // SLOT and index 0x70 (a one-byte push), the call through the import.
        let mut code = vec![0x68];
        code.extend_from_slice(&SLOT.to_le_bytes());
        code.extend_from_slice(&[0x6A, 0x70, 0xFF, 0x15]);
        code.extend_from_slice(&IAT.to_le_bytes());
        assert_eq!(
            scan_registrations(&code, 0x1000_1000, &ctx()),
            vec![(0, 0x70)]
        );
    }

    #[test]
    fn unrelated_code_finds_nothing() {
        let code = [0x55, 0x8B, 0xEC, 0x5D, 0xC3];
        assert!(scan_registrations(&code, 0x1000_1000, &ctx()).is_empty());
    }

    #[test]
    fn parses_msvc_exec_export_names() {
        assert_eq!(
            parse_exec_export("?execAbs@UObject@@QAEXAAUFFrame@@QAX@Z"),
            Some(("UObject".to_owned(), "execAbs".to_owned()))
        );
        assert_eq!(
            parse_exec_export("?GNatives@@3PAP8UObject@@AEXAAUFFrame@@QAX@ZA"),
            None
        );
        assert_eq!(
            parse_exec_export("?StaticClass@UObject@@SAPAVUClass@@XZ"),
            None
        );
    }
}
