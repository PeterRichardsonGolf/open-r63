//! The block every export starts with: optional state frame, then tagged properties.

use std::collections::HashMap;

use crate::error::{PackageError, Result};
use crate::package::Package;
use crate::reader::Reader;
use crate::tables::ObjRef;

/// Object flag: the export carries a script state frame before its properties.
pub const RF_HAS_STACK: u32 = 0x0200_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PropertyKind {
    Byte = 1,
    Int = 2,
    Bool = 3,
    Float = 4,
    Object = 5,
    Name = 6,
    String = 7,
    Class = 8,
    Array = 9,
    Struct = 10,
    Vector = 11,
    Rotator = 12,
    Str = 13,
    Map = 14,
    FixedArray = 15,
}

impl TryFrom<u8> for PropertyKind {
    type Error = u8;

    fn try_from(v: u8) -> std::result::Result<Self, u8> {
        use PropertyKind::*;
        Ok(match v {
            1 => Byte,
            2 => Int,
            3 => Bool,
            4 => Float,
            5 => Object,
            6 => Name,
            7 => String,
            8 => Class,
            9 => Array,
            10 => Struct,
            11 => Vector,
            12 => Rotator,
            13 => Str,
            14 => Map,
            15 => FixedArray,
            other => return Err(other),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyTag {
    pub name: String,
    pub kind: PropertyKind,
    pub struct_name: Option<String>,
    /// Size as declared in the tag.
    pub size: u32,
    /// Bytes the value really occupies. Differs from `size` only for Raven Shield arrays of
    /// structs whose elements are tagged-property lists: their declared size undercounts.
    pub actual_size: u32,
    pub array_index: u32,
    pub bool_value: bool,
    /// Absolute file offset of the value bytes.
    pub value_offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateFrame {
    pub node: ObjRef,
    pub state_node: ObjRef,
    pub probe_mask: u64,
    pub latent_action: u32,
    /// Bytecode offset in `node`; present only when `node` is not null.
    pub offset: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeadingBlock {
    pub state: Option<StateFrame>,
    pub tags: Vec<PropertyTag>,
    /// Absolute offset just past the block (after `None`, or after the state frame for classes).
    pub end: usize,
}

fn name_at<'p>(pkg: &'p Package, r: &mut Reader<'_>) -> Result<&'p str> {
    let offset = r.pos();
    let idx = r.index()?;
    usize::try_from(idx)
        .ok()
        .filter(|&i| i < pkg.names.len())
        .map(|i| pkg.name(i))
        .ok_or(PackageError::BadIndex {
            offset,
            what: "name",
            value: i64::from(idx),
        })
}

pub(crate) fn object_ref(pkg: &Package, r: &mut Reader<'_>) -> Result<ObjRef> {
    let offset = r.pos();
    let raw = r.index()?;
    let obj = ObjRef::from_raw(raw);
    let in_range = match obj {
        ObjRef::Null => true,
        ObjRef::Import(i) => i < pkg.imports.len(),
        ObjRef::Export(i) => i < pkg.exports.len(),
    };
    if in_range {
        Ok(obj)
    } else {
        Err(PackageError::BadIndex {
            offset,
            what: "object",
            value: i64::from(raw),
        })
    }
}

fn read_state_frame(pkg: &Package, r: &mut Reader<'_>) -> Result<StateFrame> {
    let node = object_ref(pkg, r)?;
    let state_node = object_ref(pkg, r)?;
    let probe_mask = r.u64()?;
    let latent_action = r.u32()?;
    let offset = if node != ObjRef::Null {
        Some(r.index()?)
    } else {
        None
    };
    Ok(StateFrame {
        node,
        state_node,
        probe_mask,
        latent_action,
        offset,
    })
}

fn read_array_index(r: &mut Reader<'_>) -> Result<u32> {
    let b = u32::from(r.u8()?);
    Ok(if b < 0x80 {
        b
    } else if b & 0xC0 == 0x80 {
        ((b & 0x7F) << 8) | u32::from(r.u8()?)
    } else {
        ((b & 0x3F) << 24) | (u32::from(r.u8()?) << 16) | (u32::from(r.u16()?.swap_bytes()))
    })
}

/// Reads the state frame (if flagged) and the tagged property list of export `export`.
/// UClass exports (null class) carry struct data instead of tags, so they stop after the frame.
pub fn read_leading_block(pkg: &Package, export: usize) -> Result<LeadingBlock> {
    let e = &pkg.exports[export];
    let start = e.serial_offset as usize;
    let end_limit = start + e.serial_size as usize;
    if e.serial_size == 0 {
        return Ok(LeadingBlock {
            state: None,
            tags: Vec::new(),
            end: start,
        });
    }
    // Bound the reader to this export so nothing reads into the next one.
    let data = &pkg.data()[..end_limit];
    let mut r = Reader::at(data, start);
    let state = if e.flags & RF_HAS_STACK != 0 {
        Some(read_state_frame(pkg, &mut r)?)
    } else {
        None
    };
    if e.class == ObjRef::Null {
        return Ok(LeadingBlock {
            state,
            tags: Vec::new(),
            end: r.pos(),
        });
    }
    let mut cx = Ctx {
        pkg,
        memo: HashMap::new(),
        budget: REPARSE_BUDGET,
    };
    let tags = read_tags(&mut cx, &mut r, 0)?;
    Ok(LeadingBlock {
        state,
        tags,
        end: r.pos(),
    })
}

/// Deepest nesting of struct arrays followed while re-parsing undercounted arrays.
const MAX_NESTING: usize = 8;

/// Upper bound on uncached look-ahead parses per export. Real exports need a handful;
/// the cap keeps hostile input linear in time and bounded in recursion depth.
const REPARSE_BUDGET: usize = 256;

/// Per-export state for the struct-array heuristic.
struct Ctx<'p> {
    pkg: &'p Package,
    /// `(position, depth)` -> does a tag list starting there parse through its `None`?
    memo: HashMap<(usize, usize), bool>,
    budget: usize,
}

/// True if the rest of the tag list, starting at `pos`, parses through its `None`.
fn rest_parses(cx: &mut Ctx<'_>, r: &Reader<'_>, pos: usize, depth: usize) -> bool {
    if pos > r.len() {
        return false;
    }
    if let Some(&known) = cx.memo.get(&(pos, depth)) {
        return known;
    }
    if cx.budget == 0 {
        return false;
    }
    cx.budget -= 1;
    let ok = read_tags(cx, &mut r.clone_at(pos), depth).is_ok();
    cx.memo.insert((pos, depth), ok);
    ok
}

/// Re-reads an array value as `count` structs, each a tagged-property list ending in `None`.
/// Returns the real byte length if the rest of the enclosing list then parses.
fn struct_array_len(
    cx: &mut Ctx<'_>,
    r: &Reader<'_>,
    value_offset: usize,
    depth: usize,
) -> Option<usize> {
    if depth >= MAX_NESTING {
        return None;
    }
    let mut rr = r.clone_at(value_offset);
    let count = rr.index().ok()?;
    if !(0..=65_536).contains(&count) {
        return None;
    }
    for _ in 0..count {
        read_tags(cx, &mut rr, depth + 1).ok()?;
    }
    let end = rr.pos();
    rest_parses(cx, r, end, depth).then_some(end - value_offset)
}

/// Reads tags up to and including the `None` terminator.
fn read_tags(cx: &mut Ctx<'_>, r: &mut Reader<'_>, depth: usize) -> Result<Vec<PropertyTag>> {
    let pkg = cx.pkg;
    let mut tags = Vec::new();
    loop {
        let name = name_at(pkg, r)?;
        if name.eq_ignore_ascii_case("None") {
            return Ok(tags);
        }
        let info_at = r.pos();
        let info = r.u8()?;
        let kind = PropertyKind::try_from(info & 0x0F).map_err(|t| PackageError::Invalid {
            offset: info_at,
            reason: format!("unknown property type {t}"),
        })?;
        let array_flag = info & 0x80 != 0;
        let struct_name = if kind == PropertyKind::Struct {
            Some(name_at(pkg, r)?.to_owned())
        } else {
            None
        };
        let size = match (info >> 4) & 0x07 {
            0 => 1,
            1 => 2,
            2 => 4,
            3 => 12,
            4 => 16,
            5 => u32::from(r.u8()?),
            6 => u32::from(r.u16()?),
            _ => r.u32()?,
        };
        let (array_index, bool_value, size) = if kind == PropertyKind::Bool {
            (0, array_flag, 0)
        } else if array_flag {
            (read_array_index(r)?, false, size)
        } else {
            (0, false, size)
        };
        let value_offset = r.pos();
        let mut actual_size = size;
        if kind == PropertyKind::Array
            && !rest_parses(cx, r, value_offset + size as usize, depth)
            && let Some(len) = struct_array_len(cx, r, value_offset, depth)
        {
            actual_size = len as u32;
        }
        if actual_size as usize > r.remaining() {
            return Err(PackageError::Invalid {
                offset: value_offset,
                reason: format!(
                    "property {name} value of {actual_size} bytes runs past the export end"
                ),
            });
        }
        r.seek(value_offset + actual_size as usize);
        tags.push(PropertyTag {
            name: name.to_owned(),
            kind,
            struct_name,
            size,
            actual_size,
            array_index,
            bool_value,
            value_offset,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::Package;
    use crate::testing::{PackageBuilder, write_index};

    // Name indices: None=0, Health=1, Vector=2, bOn=3, Items=4, Loc=5
    fn names(b: PackageBuilder) -> PackageBuilder {
        b.name("None", 0)
            .name("Health", 0)
            .name("Vector", 0)
            .name("bOn", 0)
            .name("Items", 0)
            .name("Loc", 0)
    }

    fn one_export(flags: u32, payload: &[u8]) -> Package {
        // class = import 0 ("Engine.Actor") so the export is not a UClass
        let b = names(PackageBuilder::new(14))
            .import("Core", "Class", 0, "Actor")
            .export(-1, 0, 0, "Obj", flags, payload);
        Package::from_bytes(b.build()).unwrap()
    }

    #[test]
    fn int_tag() {
        let mut p = vec![1, 0x22];
        p.extend_from_slice(&100i32.to_le_bytes());
        p.push(0);
        let pkg = one_export(0, &p);
        let block = read_leading_block(&pkg, 0).unwrap();
        assert_eq!(block.state, None);
        assert_eq!(block.tags.len(), 1);
        let t = &block.tags[0];
        assert_eq!(
            (t.name.as_str(), t.kind, t.size, t.array_index),
            ("Health", PropertyKind::Int, 4, 0)
        );
        assert_eq!(
            &pkg.data()[t.value_offset..t.value_offset + 4],
            &100i32.to_le_bytes()
        );
        assert_eq!(block.end, pkg.exports[0].serial_offset as usize + p.len());
    }

    #[test]
    fn bool_tag_true() {
        let pkg = one_export(0, &[3, 0x83, 0]);
        let t = &read_leading_block(&pkg, 0).unwrap().tags[0];
        assert_eq!(
            (t.kind, t.bool_value, t.size, t.array_index),
            (PropertyKind::Bool, true, 0, 0)
        );
    }

    #[test]
    fn struct_tag_with_name() {
        let mut p = vec![5, 0x5A, 2, 12];
        p.extend_from_slice(&[0u8; 12]);
        p.push(0);
        let pkg = one_export(0, &p);
        let t = &read_leading_block(&pkg, 0).unwrap().tags[0];
        assert_eq!(
            (t.kind, t.struct_name.as_deref(), t.size),
            (PropertyKind::Struct, Some("Vector"), 12)
        );
    }

    #[test]
    fn array_index_two_byte() {
        let mut p = vec![4, 0xA2, 0x81, 0x00];
        p.extend_from_slice(&7i32.to_le_bytes());
        p.push(0);
        let pkg = one_export(0, &p);
        let t = &read_leading_block(&pkg, 0).unwrap().tags[0];
        assert_eq!((t.kind, t.array_index), (PropertyKind::Int, 256));
    }

    #[test]
    fn array_index_four_byte() {
        let mut p = vec![4, 0xA2, 0xC0, 0x01, 0x02, 0x03];
        p.extend_from_slice(&7i32.to_le_bytes());
        p.push(0);
        let pkg = one_export(0, &p);
        assert_eq!(
            read_leading_block(&pkg, 0).unwrap().tags[0].array_index,
            0x01_0203
        );
    }

    #[test]
    fn struct_array_with_undercounted_size_is_reparsed() {
        // Items: array (size code 5) declared 3 bytes, but really holds
        // count=1, then one struct as tags [Health Int 7, None] = 1 + 1+1+4 + 1 = 8 bytes.
        let mut p = vec![4, 0x59, 3, 1, 1, 0x22];
        p.extend_from_slice(&7i32.to_le_bytes());
        p.push(0); // element None
        p.extend_from_slice(&[3, 0x83]); // bOn=true after the array
        p.push(0);
        let pkg = one_export(0, &p);
        let block = read_leading_block(&pkg, 0).unwrap();
        let names: Vec<_> = block.tags.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Items", "bOn"]);
        assert_eq!((block.tags[0].size, block.tags[0].actual_size), (3, 8));
        assert!(block.tags[1].bool_value);
    }

    #[test]
    fn plain_array_uses_declared_size() {
        // Items: array of 2 ints, declared size 9 = count byte + 8; next tag is valid.
        let mut p = vec![4, 0x59, 9, 2];
        p.extend_from_slice(&[1, 0, 0, 0, 2, 0, 0, 0]);
        p.push(0);
        let pkg = one_export(0, &p);
        let t = &read_leading_block(&pkg, 0).unwrap().tags[0];
        assert_eq!((t.size, t.actual_size), (9, 9));
    }

    fn many_empty_arrays(n: usize, terminator: u8) -> Vec<u8> {
        let mut p = Vec::new();
        for _ in 0..n {
            p.extend_from_slice(&[4, 0x59, 1, 0]); // Items: array, declared 1 byte, count 0
        }
        p.push(terminator);
        p
    }

    #[test]
    fn many_array_tags_parse_in_linear_time() {
        let start = std::time::Instant::now();
        let pkg = one_export(0, &many_empty_arrays(40, 0));
        assert_eq!(read_leading_block(&pkg, 0).unwrap().tags.len(), 40);
        assert!(
            start.elapsed() < std::time::Duration::from_secs(1),
            "took {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn many_array_tags_with_bad_terminator_fail_fast() {
        let start = std::time::Instant::now();
        let pkg = one_export(0, &many_empty_arrays(40, 0x3F)); // name 63 does not exist
        assert!(read_leading_block(&pkg, 0).is_err());
        assert!(
            start.elapsed() < std::time::Duration::from_secs(1),
            "took {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn state_frame_with_bad_object_ref_is_error() {
        let mut p = vec![0x3F, 0]; // node = export 62, which does not exist
        p.extend_from_slice(&0u64.to_le_bytes());
        p.extend_from_slice(&0u32.to_le_bytes());
        p.extend_from_slice(&[0, 0]);
        let pkg = one_export(RF_HAS_STACK, &p);
        assert!(matches!(
            read_leading_block(&pkg, 0),
            Err(crate::PackageError::BadIndex { what: "object", .. })
        ));
    }

    #[test]
    fn stack_frame_then_tags() {
        let mut p = vec![0, 0]; // node 0, state node 0
        p.extend_from_slice(&u64::MAX.to_le_bytes());
        p.extend_from_slice(&7u32.to_le_bytes());
        p.extend_from_slice(&[3, 0x03, 0]); // bOn=false, None
        let pkg = one_export(RF_HAS_STACK, &p);
        let block = read_leading_block(&pkg, 0).unwrap();
        let s = block.state.unwrap();
        assert_eq!(
            (s.node, s.probe_mask, s.latent_action, s.offset),
            (crate::ObjRef::Null, u64::MAX, 7, None)
        );
        assert_eq!(block.tags.len(), 1);
        assert!(!block.tags[0].bool_value);
    }

    #[test]
    fn stack_frame_with_node_reads_offset() {
        let mut p = vec![0x81, 0]; // node = import 0
        p.extend_from_slice(&0u64.to_le_bytes());
        p.extend_from_slice(&0u32.to_le_bytes());
        write_index(&mut p, 300);
        p.push(0);
        let pkg = one_export(RF_HAS_STACK, &p);
        assert_eq!(
            read_leading_block(&pkg, 0).unwrap().state.unwrap().offset,
            Some(300)
        );
    }

    #[test]
    fn value_past_export_end_is_error() {
        let pkg = one_export(0, &[1, 0x22, 1, 2]); // Int needs 4 bytes, only 2 left
        assert!(matches!(
            read_leading_block(&pkg, 0),
            Err(crate::PackageError::Invalid { .. })
        ));
    }

    #[test]
    fn unknown_type_is_error() {
        let pkg = one_export(0, &[1, 0x00, 0]);
        assert!(matches!(
            read_leading_block(&pkg, 0),
            Err(crate::PackageError::Invalid { .. })
        ));
    }

    #[test]
    fn class_export_has_no_tags() {
        // A UClass export (class = Null) carries struct data, not tags, after the UObject part.
        let b = names(PackageBuilder::new(14)).export(0, 0, 0, "MyClass", 0, &[0xFF, 0xFF, 0xFF]);
        let pkg = Package::from_bytes(b.build()).unwrap();
        let block = read_leading_block(&pkg, 0).unwrap();
        assert!(block.tags.is_empty());
        assert_eq!(block.end, pkg.exports[0].serial_offset as usize);
    }

    #[test]
    fn empty_export_is_empty_block() {
        let pkg = one_export(0, &[]);
        assert_eq!(read_leading_block(&pkg, 0).unwrap().tags.len(), 0);
    }
}
