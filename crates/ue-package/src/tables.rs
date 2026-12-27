//! Name, import and export tables.

use crate::error::{PackageError, Result};
use crate::reader::Reader;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameEntry {
    pub name: String,
    pub flags: u32,
}

/// A reference into the import or export table, decoded from UE's signed index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ObjRef {
    Null,
    Import(usize),
    Export(usize),
}

impl ObjRef {
    pub fn from_raw(raw: i32) -> Self {
        match raw {
            0 => ObjRef::Null,
            n if n < 0 => ObjRef::Import(n.unsigned_abs() as usize - 1),
            n => ObjRef::Export(n as usize - 1),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportEntry {
    /// Name index of the class's package (e.g. "Core").
    pub class_package: usize,
    /// Name index of the class (e.g. "Class").
    pub class_name: usize,
    pub package: ObjRef,
    pub object_name: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportEntry {
    pub class: ObjRef,
    pub super_: ObjRef,
    pub package: ObjRef,
    pub object_name: usize,
    pub flags: u32,
    pub serial_size: u32,
    pub serial_offset: u32,
}

pub(crate) fn non_negative(r: &mut Reader<'_>, what: &'static str) -> Result<usize> {
    let offset = r.pos();
    let v = r.index()?;
    usize::try_from(v).map_err(|_| PackageError::BadIndex {
        offset,
        what,
        value: i64::from(v),
    })
}

pub(crate) fn read_name(r: &mut Reader<'_>) -> Result<NameEntry> {
    Ok(NameEntry {
        name: r.fstring()?,
        flags: r.u32()?,
    })
}

pub(crate) fn read_import(r: &mut Reader<'_>) -> Result<ImportEntry> {
    Ok(ImportEntry {
        class_package: non_negative(r, "name")?,
        class_name: non_negative(r, "name")?,
        package: ObjRef::from_raw(r.i32()?),
        object_name: non_negative(r, "name")?,
    })
}

pub(crate) fn read_export(r: &mut Reader<'_>) -> Result<ExportEntry> {
    let class = ObjRef::from_raw(r.index()?);
    let super_ = ObjRef::from_raw(r.index()?);
    let package = ObjRef::from_raw(r.i32()?);
    let object_name = non_negative(r, "name")?;
    let flags = r.u32()?;
    let size_at = r.pos();
    let serial_size = non_negative(r, "serial size")?;
    let serial_offset = if serial_size > 0 {
        non_negative(r, "serial offset")?
    } else {
        0
    };
    let to_u32 = |v: usize, what: &'static str| {
        u32::try_from(v).map_err(|_| PackageError::BadIndex {
            offset: size_at,
            what,
            value: v as i64,
        })
    };
    Ok(ExportEntry {
        class,
        super_,
        package,
        object_name,
        flags,
        serial_size: to_u32(serial_size, "serial size")?,
        serial_offset: to_u32(serial_offset, "serial offset")?,
    })
}
