//! Build 412's modules told by their PE header numbers (`TimeDateStamp`, `SizeOfImage`,
//! `CheckSum`), recorded as plain numbers in `data/pe-identity-1.60.csv`. A gate that needs to
//! know "this is the module whose code we read" asks here, never compares the module's bytes.
//!
//! The table keeps only a `CheckSum` of 0 (the field left unset, as most modules leave it). A
//! module whose header carries a real checksum (a sum over the file's bytes) has an empty cell
//! there, and its `CheckSum` is not compared: no checksum of a shipped file is kept in git.

use guest_mem::GuestMemory;

/// `module,TimeDateStamp,SizeOfImage,CheckSum` for each module something is gated on.
const PE_IDENTITY: &str = include_str!("../../../data/pe-identity-1.60.csv");

/// A module's PE header numbers. `checksum` is `None` in a table row whose `CheckSum` cell is
/// empty (not compared); a header read from memory or a file always has it. Lists that keep
/// identities of shipped files (setup's stock list) store `None` and compare only
/// `time_date_stamp` and `size_of_image`: no checksum of a shipped file is kept.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PeIdentity {
    pub time_date_stamp: u32,
    pub size_of_image: u32,
    pub checksum: Option<u32>,
}

/// Build 412's header numbers for `module` (any case), if the table has it.
pub fn build_412(module: &str) -> Option<PeIdentity> {
    PE_IDENTITY.lines().skip(1).find_map(|l| {
        let f: Vec<&str> = l.split(',').map(str::trim).collect();
        if f.len() != 4 || !f[0].eq_ignore_ascii_case(module) {
            return None;
        }
        Some(PeIdentity {
            time_date_stamp: f[1].parse().ok()?,
            size_of_image: f[2].parse().ok()?,
            checksum: if f[3].is_empty() { None } else { Some(f[3].parse().ok()?) },
        })
    })
}

/// The header numbers of the PE32 image mapped at `base` (None when there is no PE header).
pub fn pe_identity(mem: &GuestMemory, base: u32) -> Option<PeIdentity> {
    if mem.read_u16(base).ok()? != 0x5A4D {
        return None;
    }
    let nt = mem.read_u32(base.checked_add(0x3c)?).ok()?;
    if nt >= 0x1000 {
        return None;
    }
    let pe = base + nt;
    if mem.read_u32(pe).ok()? != 0x4550 {
        return None;
    }
    let opt = pe + 24;
    if mem.read_u16(opt).ok()? != 0x10b {
        return None;
    }
    Some(PeIdentity {
        time_date_stamp: mem.read_u32(pe + 8).ok()?,
        size_of_image: mem.read_u32(opt + 56).ok()?,
        checksum: Some(mem.read_u32(opt + 64).ok()?),
    })
}

/// The header numbers of a PE32 file from its first bytes (None when there is no PE header).
/// The same rules as [`pe_identity`]: `MZ`, the PE header within the first 4 KiB, `PE\0\0`,
/// and a PE32 optional header. About 0x1060 bytes from the start of the file are enough.
pub fn pe_identity_of_file(bytes: &[u8]) -> Option<PeIdentity> {
    let u16_at = |at: usize| Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    if u16_at(0)? != 0x5A4D {
        return None;
    }
    let nt = u32_at(0x3c)?;
    if nt >= 0x1000 {
        return None;
    }
    let pe = nt as usize;
    if u32_at(pe)? != 0x4550 {
        return None;
    }
    let opt = pe + 24;
    if u16_at(opt)? != 0x10b {
        return None;
    }
    Some(PeIdentity {
        time_date_stamp: u32_at(pe + 8)?,
        size_of_image: u32_at(opt + 56)?,
        checksum: Some(u32_at(opt + 64)?),
    })
}

/// Whether the image at `base` has build 412's header numbers for `module` (its `CheckSum`
/// only when the table records one).
pub fn image_is_412(mem: &GuestMemory, base: u32, module: &str) -> bool {
    match (pe_identity(mem, base), build_412(module)) {
        (Some(have), Some(want)) => {
            have.time_date_stamp == want.time_date_stamp
                && have.size_of_image == want.size_of_image
                && (want.checksum.is_none() || have.checksum == want.checksum)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u32 = 0x1000_0000;

    /// A PE32 header at `BASE` with these numbers.
    fn header(stamp: u32, size: u32, sum: u32) -> GuestMemory {
        let mut mem = GuestMemory::new().unwrap();
        mem.map(BASE, 0x1000, guest_mem::Prot::RW).unwrap();
        mem.write_u16(BASE, 0x5A4D).unwrap();
        mem.write_u32(BASE + 0x3c, 0x80).unwrap();
        mem.write_u32(BASE + 0x80, 0x4550).unwrap();
        mem.write_u32(BASE + 0x88, stamp).unwrap();
        mem.write_u16(BASE + 0x98, 0x10b).unwrap();
        mem.write_u32(BASE + 0x98 + 56, size).unwrap();
        mem.write_u32(BASE + 0x98 + 64, sum).unwrap();
        mem
    }

    /// A PE32 file's first bytes with these numbers.
    fn file_header(stamp: u32, size: u32, sum: u32) -> Vec<u8> {
        let mut b = vec![0u8; 0x200];
        b[0..2].copy_from_slice(&0x5A4Du16.to_le_bytes());
        b[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        b[0x80..0x84].copy_from_slice(&0x4550u32.to_le_bytes());
        b[0x88..0x8c].copy_from_slice(&stamp.to_le_bytes());
        b[0x98..0x9a].copy_from_slice(&0x10bu16.to_le_bytes());
        b[0x98 + 56..0x98 + 60].copy_from_slice(&size.to_le_bytes());
        b[0x98 + 64..0x98 + 68].copy_from_slice(&sum.to_le_bytes());
        b
    }

    /// A file's header gives the same numbers as the mapped image's.
    #[test]
    fn file_identity_reads_the_header_numbers() {
        let id = pe_identity_of_file(&file_header(0x3f00_1234, 0x0005_6000, 7)).unwrap();
        assert_eq!(
            id,
            PeIdentity { time_date_stamp: 0x3f00_1234, size_of_image: 0x0005_6000, checksum: Some(7) }
        );
    }

    /// Not a PE32 file (no `MZ`, no `PE`, a PE32+ header, a header past 4 KiB, cut short): None.
    #[test]
    fn file_identity_refuses_what_is_not_pe32() {
        let good = file_header(1, 2, 3);
        let mut no_mz = good.clone();
        no_mz[0] = b'X';
        let mut no_pe = good.clone();
        no_pe[0x80] = 0;
        let mut pe64 = good.clone();
        pe64[0x98..0x9a].copy_from_slice(&0x20bu16.to_le_bytes());
        let mut far = good.clone();
        far[0x3c..0x40].copy_from_slice(&0x1000u32.to_le_bytes());
        for bad in [&no_mz[..], &no_pe, &pe64, &far, &good[..0x98 + 60], &[][..]] {
            assert_eq!(pe_identity_of_file(bad), None);
        }
    }

    /// Every row has numbers; a `CheckSum` is either 0 or left out, never a real checksum.
    #[test]
    fn the_table_keeps_no_real_checksum() {
        let mut rows = PE_IDENTITY.lines();
        assert_eq!(rows.next(), Some("module,TimeDateStamp,SizeOfImage,CheckSum"));
        for r in rows {
            let id = build_412(r.split(',').next().unwrap()).unwrap_or_else(|| panic!("{r}"));
            assert!(matches!(id.checksum, None | Some(0)), "{r}");
        }
    }

    /// A recorded `CheckSum` of 0 is compared; an empty cell compares only the other numbers.
    #[test]
    fn checksum_is_compared_only_when_recorded() {
        let core = build_412("Core.dll").unwrap();
        assert_eq!(core.checksum, Some(0));
        assert!(image_is_412(&header(core.time_date_stamp, core.size_of_image, 0), BASE, "Core.dll"));
        assert!(!image_is_412(&header(core.time_date_stamp, core.size_of_image, 1), BASE, "Core.dll"));
        let mfc = build_412("MFC71.dll").unwrap();
        assert_eq!(mfc.checksum, None);
        for sum in [0, 1, 0x1234_5678] {
            assert!(image_is_412(&header(mfc.time_date_stamp, mfc.size_of_image, sum), BASE, "mfc71.dll"));
        }
        assert!(!image_is_412(&header(mfc.time_date_stamp + 1, mfc.size_of_image, 0), BASE, "MFC71.dll"));
        assert!(!image_is_412(&header(mfc.time_date_stamp, mfc.size_of_image + 1, 0), BASE, "MFC71.dll"));
    }
}
