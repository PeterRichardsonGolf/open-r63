//! Package file summary (header).

use crate::error::{PackageError, Result};
use crate::reader::Reader;

pub const MAGIC: u32 = 0x9E2A_83C1;

/// File versions seen in Raven Shield: 100 (older assets) and 118.
pub const SUPPORTED_VERSIONS: std::ops::RangeInclusive<u16> = 100..=118;
/// Licensee values seen: 4, 7, 8 (v100) and 8..=14 (v118).
pub const MAX_LICENSEE: u16 = 14;
/// From this licensee on, the header carries the Raven Shield build version.
pub const SAVED_BUILD_MIN_LICENSEE: u16 = 11;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Generation {
    pub export_count: u32,
    pub name_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageSummary {
    pub version: u16,
    pub licensee: u16,
    pub flags: u32,
    pub name_count: u32,
    pub name_offset: u32,
    pub export_count: u32,
    pub export_offset: u32,
    pub import_count: u32,
    pub import_offset: u32,
    pub guid: [u8; 16],
    pub generations: Vec<Generation>,
    /// Raven Shield build version the package was saved with (licensee >= 11 only).
    /// The original game rejects packages newer than itself; we only record it.
    pub saved_build: Option<u32>,
}

impl PackageSummary {
    /// Reads and checks the whole header of a package file (`data` is the whole file): the
    /// table counts and offsets must fit in it.
    pub fn parse(data: &[u8]) -> Result<Self> {
        let s = Self::parse_head(data)?;
        let table = [s.name_count, s.name_offset, s.export_count, s.export_offset, s.import_count, s.import_offset];
        for (i, slot) in table.into_iter().enumerate() {
            if slot as usize > data.len() {
                let what = ["name count", "name offset", "export count", "export offset", "import count", "import offset"][i];
                return Err(PackageError::Invalid {
                    offset: 12 + 4 * i,
                    reason: format!("{what} {slot} exceeds file size {}", data.len()),
                });
            }
        }
        // Smallest possible entries: name = empty FString (1) + flags (4); import = 3 one-byte
        // indices + i32 package; export = 3 one-byte indices + i32 + flags + size byte.
        for (what, count, offset, min_entry) in [
            ("name", s.name_count, s.name_offset, 5u32),
            ("import", s.import_count, s.import_offset, 7),
            ("export", s.export_count, s.export_offset, 12),
        ] {
            let room = (data.len() as u32 - offset) / min_entry;
            if count > room {
                return Err(PackageError::Invalid {
                    offset: 12,
                    reason: format!("{what} count {count} cannot fit in {room} entries after offset {offset}"),
                });
            }
        }
        Ok(s)
    }

    /// Reads the header from the first bytes of a package file (`head`; the fixed part, the
    /// generations and the saved build, well under a kilobyte), without checking the tables
    /// against the file's size. For a quick look at many files; [`PackageSummary::parse`] checks
    /// the whole file.
    pub fn parse_head(head: &[u8]) -> Result<Self> {
        let mut r = Reader::new(head);
        let magic = r.u32()?;
        if magic != MAGIC {
            return Err(PackageError::BadMagic(magic));
        }
        let version = r.u16()?;
        let licensee = r.u16()?;
        if !SUPPORTED_VERSIONS.contains(&version) || licensee > MAX_LICENSEE {
            return Err(PackageError::UnsupportedVersion { version, licensee });
        }
        let flags = r.u32()?;
        let mut table = [0u32; 6];
        for slot in &mut table {
            *slot = r.u32()?;
        }
        let [name_count, name_offset, export_count, export_offset, import_count, import_offset] = table;
        let guid: [u8; 16] = r.bytes(16)?.try_into().expect("length checked");
        let gen_offset = r.pos();
        let gen_count = r.u32()? as usize;
        if gen_count.saturating_mul(8) > r.remaining() {
            return Err(PackageError::Invalid {
                offset: gen_offset,
                reason: format!("generation count {gen_count} exceeds the bytes read"),
            });
        }
        let mut generations = Vec::with_capacity(gen_count);
        for _ in 0..gen_count {
            generations.push(Generation { export_count: r.u32()?, name_count: r.u32()? });
        }
        let saved_build = if licensee >= SAVED_BUILD_MIN_LICENSEE { Some(r.u32()?) } else { None };
        Ok(Self {
            version,
            licensee,
            flags,
            name_count,
            name_offset,
            export_count,
            export_offset,
            import_count,
            import_offset,
            guid,
            generations,
            saved_build,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::PackageBuilder;

    #[test]
    fn parses_builder_header() {
        let bytes = PackageBuilder::new(14).name("None", 0x0407_0010).build();
        let s = PackageSummary::parse(&bytes).unwrap();
        assert_eq!(
            (s.version, s.licensee, s.name_offset, s.name_count),
            (118, 14, 68, 1)
        );
        assert_eq!(s.generations.len(), 1);
        assert!(s.saved_build.is_some());
    }

    #[test]
    fn low_licensee_has_no_saved_build() {
        let b = PackageBuilder::new(8).name("None", 0).build();
        let s = PackageSummary::parse(&b).unwrap();
        assert_eq!((s.name_offset, s.saved_build), (64, None));
    }

    #[test]
    fn version_100_accepted() {
        let b = PackageBuilder::new(4).version(100).name("None", 0).build();
        assert_eq!(PackageSummary::parse(&b).unwrap().version, 100);
    }

    #[test]
    fn bad_magic() {
        let mut b = PackageBuilder::new(14).build();
        b[0] = 0;
        assert!(matches!(
            PackageSummary::parse(&b),
            Err(PackageError::BadMagic(_))
        ));
    }

    #[test]
    fn wrong_version() {
        let mut b = PackageBuilder::new(14).build();
        b[4] = 119;
        assert!(matches!(
            PackageSummary::parse(&b),
            Err(PackageError::UnsupportedVersion { version: 119, .. })
        ));
    }

    #[test]
    fn licensee_out_of_range() {
        assert!(PackageSummary::parse(&PackageBuilder::new(15).build()).is_err());
    }

    #[test]
    fn version_out_of_range() {
        assert!(PackageSummary::parse(&PackageBuilder::new(14).version(119).build()).is_err());
    }

    #[test]
    fn absurd_counts_rejected() {
        let mut b = PackageBuilder::new(14).build();
        b[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(
            PackageSummary::parse(&b),
            Err(PackageError::Invalid { .. })
        ));
    }

    #[test]
    fn count_larger_than_table_space_is_rejected() {
        // 1 real name; claim as many names as the file has bytes. Each name needs >= 5 bytes.
        let mut b = PackageBuilder::new(14).name("None", 0).build();
        let len = b.len() as u32;
        b[12..16].copy_from_slice(&len.to_le_bytes());
        assert!(matches!(
            PackageSummary::parse(&b),
            Err(PackageError::Invalid { .. })
        ));
    }

    #[test]
    fn truncated_header_is_error() {
        let b = PackageBuilder::new(14).build();
        assert!(matches!(
            PackageSummary::parse(&b[..14]),
            Err(PackageError::Truncated { .. })
        ));
    }

    #[test]
    fn the_head_alone_gives_the_same_header() {
        let b = PackageBuilder::new(14).name("None", 0).name("Thing", 0).build();
        let full = PackageSummary::parse(&b).unwrap();
        assert_eq!(PackageSummary::parse_head(&b[..120.min(b.len())]).unwrap(), full);
        // A head does not hold the tables, so their sizes are not checked against it.
        let mut big = b.clone();
        big[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(PackageSummary::parse_head(&big).is_ok());
        assert!(PackageSummary::parse(&big).is_err());
    }
}
