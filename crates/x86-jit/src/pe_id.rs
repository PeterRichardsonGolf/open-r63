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
/// empty (not compared); a header read from memory always has it.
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
