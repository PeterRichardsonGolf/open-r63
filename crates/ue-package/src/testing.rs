//! Synthetic package builder for tests. No real game bytes are ever committed.

use crate::summary::{MAGIC, SAVED_BUILD_MIN_LICENSEE};

/// Appends a UE compact index.
pub fn write_index(out: &mut Vec<u8>, value: i32) {
    let mut v = value.unsigned_abs();
    let mut b0 = (v & 0x3F) as u8;
    if value < 0 {
        b0 |= 0x80;
    }
    v >>= 6;
    if v != 0 {
        b0 |= 0x40;
    }
    out.push(b0);
    let mut written = 1;
    while v != 0 {
        let mut b = (v & 0x7F) as u8;
        v >>= 7;
        written += 1;
        if v != 0 && written < 5 {
            b |= 0x80;
        }
        out.push(b);
    }
}

/// Appends an ANSI FString (length includes the trailing NUL).
pub fn write_fstring(out: &mut Vec<u8>, s: &str) {
    if s.is_empty() {
        out.push(0);
        return;
    }
    write_index(out, s.len() as i32 + 1);
    out.extend_from_slice(s.as_bytes());
    out.push(0);
}

struct Import {
    class_package: usize,
    class_name: usize,
    package: i32,
    name: usize,
}

struct Export {
    class: i32,
    super_: i32,
    package: i32,
    name: usize,
    flags: u32,
    payload: Vec<u8>,
    serial_override: Option<(u32, u32)>,
}

/// Builds a package laid out like the real files: header, names, payloads, imports, exports.
pub struct PackageBuilder {
    version: u16,
    licensee: u16,
    names: Vec<(String, u32)>,
    imports: Vec<Import>,
    exports: Vec<Export>,
}

impl PackageBuilder {
    pub fn new(licensee: u16) -> Self {
        Self {
            version: 118,
            licensee,
            names: Vec::new(),
            imports: Vec::new(),
            exports: Vec::new(),
        }
    }

    pub fn version(mut self, version: u16) -> Self {
        self.version = version;
        self
    }

    /// Adds a name table entry (always appended, even if it repeats).
    pub fn name(mut self, name: &str, flags: u32) -> Self {
        self.names.push((name.to_owned(), flags));
        self
    }

    /// Index of `name`, appending it (flags 0) if missing.
    pub fn intern(&mut self, name: &str) -> usize {
        if let Some(i) = self.names.iter().position(|(n, _)| n == name) {
            return i;
        }
        self.names.push((name.to_owned(), 0));
        self.names.len() - 1
    }

    pub fn import(
        mut self,
        class_package: &str,
        class_name: &str,
        package: i32,
        name: &str,
    ) -> Self {
        let class_package = self.intern(class_package);
        let class_name = self.intern(class_name);
        let name = self.intern(name);
        self.imports.push(Import {
            class_package,
            class_name,
            package,
            name,
        });
        self
    }

    pub fn export(
        mut self,
        class: i32,
        super_: i32,
        package: i32,
        name: &str,
        flags: u32,
        payload: &[u8],
    ) -> Self {
        let name = self.intern(name);
        self.export_with_name_index(class, super_, package, name, flags, payload)
    }

    /// Like `export`, but with a raw (possibly invalid) name index.
    pub fn export_with_name_index(
        mut self,
        class: i32,
        super_: i32,
        package: i32,
        name: usize,
        flags: u32,
        payload: &[u8],
    ) -> Self {
        self.exports.push(Export {
            class,
            super_,
            package,
            name,
            flags,
            payload: payload.to_vec(),
            serial_override: None,
        });
        self
    }

    /// Forces export `index`'s serial size/offset (for corrupt-input tests).
    pub fn serial_override(mut self, index: usize, size: u32, offset: u32) -> Self {
        self.exports[index].serial_override = Some((size, offset));
        self
    }

    pub fn build(&self) -> Vec<u8> {
        let has_build = self.licensee >= SAVED_BUILD_MIN_LICENSEE;
        let header_len = 56 + 8 + if has_build { 4 } else { 0 };

        let mut body = Vec::new();
        for (name, flags) in &self.names {
            write_fstring(&mut body, name);
            body.extend_from_slice(&flags.to_le_bytes());
        }
        let mut serials = Vec::new();
        for e in &self.exports {
            let offset = (header_len + body.len()) as u32;
            serials.push((e.payload.len() as u32, offset));
            body.extend_from_slice(&e.payload);
        }
        let import_offset = (header_len + body.len()) as u32;
        for i in &self.imports {
            write_index(&mut body, i.class_package as i32);
            write_index(&mut body, i.class_name as i32);
            body.extend_from_slice(&i.package.to_le_bytes());
            write_index(&mut body, i.name as i32);
        }
        let export_offset = (header_len + body.len()) as u32;
        for (e, (size, offset)) in self.exports.iter().zip(serials) {
            let (size, offset) = e.serial_override.unwrap_or((size, offset));
            write_index(&mut body, e.class);
            write_index(&mut body, e.super_);
            body.extend_from_slice(&e.package.to_le_bytes());
            write_index(&mut body, e.name as i32);
            body.extend_from_slice(&e.flags.to_le_bytes());
            write_index(&mut body, size as i32);
            if size > 0 {
                write_index(&mut body, offset as i32);
            }
        }

        let mut out = Vec::with_capacity(header_len + body.len());
        out.extend_from_slice(&MAGIC.to_le_bytes());
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&self.licensee.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes()); // package flags
        let counts = [
            self.names.len() as u32,
            header_len as u32,
            self.exports.len() as u32,
            export_offset,
            self.imports.len() as u32,
            import_offset,
        ];
        for v in counts {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&[0xAB; 16]); // guid
        out.extend_from_slice(&1u32.to_le_bytes()); // one generation
        out.extend_from_slice(&(self.exports.len() as u32).to_le_bytes());
        out.extend_from_slice(&(self.names.len() as u32).to_le_bytes());
        if has_build {
            out.extend_from_slice(&412u32.to_le_bytes());
        }
        assert_eq!(out.len(), header_len);
        out.extend_from_slice(&body);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Reader;

    #[test]
    fn write_index_round_trips() {
        for v in [
            0,
            1,
            -1,
            63,
            64,
            -64,
            8191,
            8192,
            -8192,
            1 << 20,
            i32::MAX,
            -i32::MAX,
        ] {
            let mut b = Vec::new();
            write_index(&mut b, v);
            assert_eq!(Reader::new(&b).index().unwrap(), v, "{v}");
        }
    }
}
