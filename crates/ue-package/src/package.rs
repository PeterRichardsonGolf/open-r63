//! A loaded package: summary, tables, and the raw bytes behind export payloads.

use std::path::Path;

use crate::error::{PackageError, Result};
use crate::reader::Reader;
use crate::summary::PackageSummary;
use crate::tables::{
    ExportEntry, ImportEntry, NameEntry, ObjRef, read_export, read_import, read_name,
};

/// Deepest outer chain we follow; real packages nest a handful of levels.
const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone)]
pub struct Package {
    pub summary: PackageSummary,
    pub names: Vec<NameEntry>,
    pub imports: Vec<ImportEntry>,
    pub exports: Vec<ExportEntry>,
    data: Vec<u8>,
}

impl Package {
    pub fn open(path: &Path) -> Result<Self> {
        let data = std::fs::read(path).map_err(|e| PackageError::Invalid {
            offset: 0,
            reason: format!("read {}: {e}", path.display()),
        })?;
        Self::from_bytes(data)
    }

    pub fn from_bytes(data: Vec<u8>) -> Result<Self> {
        let summary = PackageSummary::parse(&data)?;
        let mut r = Reader::at(&data, summary.name_offset as usize);
        let names = (0..summary.name_count)
            .map(|_| read_name(&mut r))
            .collect::<Result<Vec<_>>>()?;
        r.seek(summary.import_offset as usize);
        let imports = (0..summary.import_count)
            .map(|_| read_import(&mut r))
            .collect::<Result<Vec<_>>>()?;
        r.seek(summary.export_offset as usize);
        let exports = (0..summary.export_count)
            .map(|_| read_export(&mut r))
            .collect::<Result<Vec<_>>>()?;
        let pkg = Self {
            summary,
            names,
            imports,
            exports,
            data,
        };
        pkg.validate()?;
        Ok(pkg)
    }

    fn validate(&self) -> Result<()> {
        let names = self.names.len();
        let bad_name = |table_offset: u32, value: usize| PackageError::BadIndex {
            offset: table_offset as usize,
            what: "name",
            value: value as i64,
        };
        let check_ref = |r: ObjRef, table_offset: u32| match r {
            ObjRef::Import(i) if i >= self.imports.len() => Err(PackageError::BadIndex {
                offset: table_offset as usize,
                what: "object",
                value: -(i as i64) - 1,
            }),
            ObjRef::Export(i) if i >= self.exports.len() => Err(PackageError::BadIndex {
                offset: table_offset as usize,
                what: "object",
                value: i as i64 + 1,
            }),
            _ => Ok(()),
        };
        let io = self.summary.import_offset;
        for imp in &self.imports {
            for n in [imp.class_package, imp.class_name, imp.object_name] {
                if n >= names {
                    return Err(bad_name(io, n));
                }
            }
            check_ref(imp.package, io)?;
        }
        let eo = self.summary.export_offset;
        for exp in &self.exports {
            if exp.object_name >= names {
                return Err(bad_name(eo, exp.object_name));
            }
            for r in [exp.class, exp.super_, exp.package] {
                check_ref(r, eo)?;
            }
            let end = u64::from(exp.serial_offset) + u64::from(exp.serial_size);
            if end > self.data.len() as u64 {
                return Err(PackageError::Invalid {
                    offset: eo as usize,
                    reason: format!(
                        "export serial range ends at {end}, past file size {}",
                        self.data.len()
                    ),
                });
            }
        }
        for start in (0..self.imports.len())
            .map(ObjRef::Import)
            .chain((0..self.exports.len()).map(ObjRef::Export))
        {
            if self.outer_chain(start).is_none() {
                return Err(PackageError::Invalid {
                    offset: eo as usize,
                    reason: format!(
                        "outer chain of {start:?} is cyclic or deeper than {MAX_DEPTH}"
                    ),
                });
            }
        }
        Ok(())
    }

    fn outer(&self, r: ObjRef) -> ObjRef {
        match r {
            ObjRef::Null => ObjRef::Null,
            ObjRef::Import(i) => self.imports[i].package,
            ObjRef::Export(i) => self.exports[i].package,
        }
    }

    /// The object and its outers, innermost first; `None` on a cycle or excessive depth.
    fn outer_chain(&self, r: ObjRef) -> Option<Vec<ObjRef>> {
        let mut chain = Vec::new();
        let mut cur = r;
        while cur != ObjRef::Null {
            if chain.len() == MAX_DEPTH {
                return None;
            }
            chain.push(cur);
            cur = self.outer(cur);
        }
        Some(chain)
    }

    pub fn name(&self, index: usize) -> &str {
        &self.names[index].name
    }

    pub fn object_name(&self, r: ObjRef) -> &str {
        match r {
            ObjRef::Null => "None",
            ObjRef::Import(i) => self.name(self.imports[i].object_name),
            ObjRef::Export(i) => self.name(self.exports[i].object_name),
        }
    }

    /// Outer chain joined with `.`, outermost first. Validated acyclic at load.
    pub fn object_path(&self, r: ObjRef) -> String {
        let chain = self.outer_chain(r).expect("validated at load");
        chain
            .iter()
            .rev()
            .map(|&o| self.object_name(o))
            .collect::<Vec<_>>()
            .join(".")
    }

    /// Name of the object's class. An export with a null class is itself a class.
    pub fn class_name(&self, r: ObjRef) -> &str {
        match r {
            ObjRef::Null => "None",
            ObjRef::Import(i) => self.name(self.imports[i].class_name),
            ObjRef::Export(i) => match self.exports[i].class {
                ObjRef::Null => "Class",
                class => self.object_name(class),
            },
        }
    }

    pub fn find_export(&self, name: &str) -> Option<usize> {
        self.exports
            .iter()
            .position(|e| self.name(e.object_name).eq_ignore_ascii_case(name))
    }

    pub fn export_data(&self, index: usize) -> &[u8] {
        let e = &self.exports[index];
        &self.data[e.serial_offset as usize..(e.serial_offset + e.serial_size) as usize]
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::PackageError;
    use crate::tables::ObjRef;
    use crate::testing::PackageBuilder;

    fn sample() -> Vec<u8> {
        // import 0: Core.Class "Actor" in package import 1 ("Engine", a Core.Package)
        // export 0: "Outer" (class = Class), export 1: "Inner" inside export 0, class = import 0
        PackageBuilder::new(14)
            .name("None", 0)
            .import("Core", "Class", -2, "Actor")
            .import("Core", "Package", 0, "Engine")
            .export(0, 0, 0, "Outer", 0x0007_0004, &[0x00])
            .export(-1, 0, 1, "Inner", 0x0007_0004, &[0x00, 1, 2, 3])
            .build()
    }

    #[test]
    fn round_trip_builder() {
        let p = Package::from_bytes(sample()).unwrap();
        assert_eq!(p.imports.len(), 2);
        assert_eq!(p.exports.len(), 2);
        assert_eq!(p.object_path(ObjRef::Export(1)), "Outer.Inner");
        assert_eq!(p.object_path(ObjRef::Import(0)), "Engine.Actor");
        assert_eq!(p.class_name(ObjRef::Export(1)), "Actor");
        assert_eq!(p.class_name(ObjRef::Export(0)), "Class");
        assert_eq!(p.class_name(ObjRef::Import(1)), "Package");
        assert_eq!(p.object_name(ObjRef::Null), "None");
        assert_eq!(p.find_export("inner"), Some(1));
        assert_eq!(p.export_data(1), &[0x00, 1, 2, 3]);
    }

    #[test]
    fn zero_size_export_has_no_offset() {
        let b = PackageBuilder::new(14)
            .name("None", 0)
            .export(0, 0, 0, "A", 0, &[])
            .export(0, 0, 0, "B", 0, &[9, 9, 9, 9])
            .build();
        let p = Package::from_bytes(b).unwrap();
        assert_eq!(
            (p.exports[0].serial_size, p.exports[0].serial_offset),
            (0, 0)
        );
        assert_eq!(p.export_data(0).len(), 0);
        assert_eq!(p.export_data(1), &[9, 9, 9, 9]);
    }

    #[test]
    fn truncated_export_table_is_error() {
        let mut b = sample();
        b.truncate(b.len() - 3);
        assert!(matches!(
            Package::from_bytes(b),
            Err(PackageError::Truncated { .. })
        ));
    }

    #[test]
    fn bad_name_index_is_error() {
        let b = PackageBuilder::new(14)
            .name("None", 0)
            .export_with_name_index(0, 0, 0, 99, 0, &[])
            .build();
        assert!(matches!(
            Package::from_bytes(b),
            Err(PackageError::BadIndex { what: "name", .. })
        ));
    }

    #[test]
    fn bad_object_ref_is_error() {
        let b = PackageBuilder::new(14)
            .name("None", 0)
            .export(-5, 0, 0, "X", 0, &[])
            .build();
        assert!(matches!(
            Package::from_bytes(b),
            Err(PackageError::BadIndex { what: "object", .. })
        ));
    }

    #[test]
    fn serial_range_past_eof_is_error() {
        let b = PackageBuilder::new(14)
            .name("None", 0)
            .export(0, 0, 0, "X", 0, &[1, 2])
            .serial_override(0, 2, 1_000_000)
            .build();
        assert!(matches!(
            Package::from_bytes(b),
            Err(PackageError::Invalid { .. })
        ));
    }

    #[test]
    fn package_cycle_is_error() {
        let b = PackageBuilder::new(14)
            .name("None", 0)
            .export(0, 0, 2, "A", 0, &[])
            .export(0, 0, 1, "B", 0, &[])
            .build();
        assert!(matches!(
            Package::from_bytes(b),
            Err(PackageError::Invalid { .. })
        ));
    }

    #[test]
    fn low_licensee_v100_round_trip() {
        let b = PackageBuilder::new(4)
            .version(100)
            .name("None", 0)
            .export(0, 0, 0, "Tex", 0, &[0])
            .build();
        let p = Package::from_bytes(b).unwrap();
        assert_eq!(p.object_path(ObjRef::Export(0)), "Tex");
    }
}
