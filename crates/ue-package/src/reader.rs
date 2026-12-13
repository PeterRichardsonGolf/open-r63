//! Little-endian archive reader: primitives, compact indices and FStrings.

use crate::error::{PackageError, Result};

pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn at(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn seek(&mut self, pos: usize) {
        self.pos = pos;
    }

    /// A second reader over the same bytes, positioned at `pos`.
    pub fn clone_at(&self, pos: usize) -> Reader<'a> {
        Reader {
            data: self.data,
            pos,
        }
    }

    /// Total length of the underlying bytes.
    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.remaining() {
            return Err(PackageError::Truncated {
                offset: self.pos,
                needed: n - self.remaining(),
            });
        }
        let out = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(out)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.bytes(N)?.try_into().expect("length checked"))
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    pub fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.array()?))
    }

    pub fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    pub fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.array()?))
    }

    /// UE compact index: byte 0 = sign (bit 7), continue (bit 6), 6 value bits;
    /// bytes 1..=3 = continue (bit 7), 7 value bits; byte 4 = 4 value bits.
    pub fn index(&mut self) -> Result<i32> {
        let start = self.pos;
        let b0 = self.u8()?;
        let negative = b0 & 0x80 != 0;
        let mut value = u32::from(b0 & 0x3F);
        if b0 & 0x40 != 0 {
            let mut shift = 6;
            loop {
                let b = self.u8()?;
                if shift == 27 {
                    if b > 0x0F {
                        return Err(PackageError::BadIndex {
                            offset: start,
                            what: "compact",
                            value: i64::from(b),
                        });
                    }
                    value |= u32::from(b) << shift;
                    break;
                }
                value |= u32::from(b & 0x7F) << shift;
                if b & 0x80 == 0 {
                    break;
                }
                shift += 7;
            }
        }
        let value = value as i32; // at most 31 bits by construction
        Ok(if negative { -value } else { value })
    }

    /// FString: compact length; positive = Latin-1 bytes, negative = UTF-16LE units.
    /// The length includes a trailing NUL, which is stripped.
    pub fn fstring(&mut self) -> Result<String> {
        let start = self.pos;
        let len = self.index()?;
        if len == 0 {
            return Ok(String::new());
        }
        let bad = || PackageError::BadString { offset: start };
        if len > 0 {
            let raw = self.bytes(len as usize)?;
            let (last, body) = raw.split_last().ok_or_else(bad)?;
            if *last != 0 {
                return Err(bad());
            }
            Ok(body.iter().map(|&b| char::from(b)).collect())
        } else {
            let units = len.unsigned_abs() as usize;
            let raw = self.bytes(units.checked_mul(2).ok_or_else(bad)?)?;
            let mut u16s: Vec<u16> = raw
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            if u16s.pop() != Some(0) {
                return Err(bad());
            }
            String::from_utf16(&u16s).map_err(|_| bad())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_index_vectors() {
        let cases: &[(&[u8], i32)] = &[
            (&[0x00], 0),
            (&[0x3F], 63),
            (&[0x40, 0x01], 64),
            (&[0x81], -1),
            (&[0x7F, 0x7F], 8191),
            (&[0x40, 0x80, 0x01], 8192),
            (&[0xC0, 0x80, 0x01], -8192),
            // 5-byte max: 6+7+7+7+4 bits; the 5th byte carries only 4 value bits.
            (&[0x7F, 0xFF, 0xFF, 0xFF, 0x0F], 0x7FFF_FFFF),
        ];
        for (bytes, want) in cases {
            assert_eq!(Reader::new(bytes).index().unwrap(), *want, "{bytes:02x?}");
        }
    }

    #[test]
    fn compact_index_fifth_byte_overflow_is_error() {
        assert!(matches!(
            Reader::new(&[0x7F, 0xFF, 0xFF, 0xFF, 0x7F]).index(),
            Err(PackageError::BadIndex { offset: 0, .. })
        ));
    }

    #[test]
    fn compact_index_truncated() {
        assert!(matches!(
            Reader::new(&[0x40]).index(),
            Err(PackageError::Truncated { offset: 1, .. })
        ));
    }

    #[test]
    fn fstring_ansi() {
        assert_eq!(
            Reader::new(&[5, b'N', b'o', b'n', b'e', 0])
                .fstring()
                .unwrap(),
            "None"
        );
    }

    #[test]
    fn fstring_utf16() {
        // length -3 => 3 UTF-16 code units incl. NUL
        assert_eq!(
            Reader::new(&[0x83, b'H', 0, 0x01, 0x04, 0, 0])
                .fstring()
                .unwrap(),
            "H\u{0401}"
        );
    }

    #[test]
    fn fstring_empty() {
        assert_eq!(Reader::new(&[0]).fstring().unwrap(), "");
    }

    #[test]
    fn fstring_length_past_eof() {
        assert!(Reader::new(&[0x3F, b'a']).fstring().is_err());
    }

    #[test]
    fn fstring_missing_nul_is_error() {
        assert!(matches!(
            Reader::new(&[2, b'a', b'b']).fstring(),
            Err(PackageError::BadString { offset: 0 })
        ));
    }

    #[test]
    fn primitives_little_endian() {
        let mut r = Reader::new(&[0x01, 0x34, 0x12, 0x78, 0x56, 0x34, 0x12]);
        assert_eq!(r.u8().unwrap(), 1);
        assert_eq!(r.u16().unwrap(), 0x1234);
        assert_eq!(r.u32().unwrap(), 0x1234_5678);
        assert_eq!(r.remaining(), 0);
        assert!(matches!(
            r.u8(),
            Err(PackageError::Truncated {
                offset: 7,
                needed: 1
            })
        ));
    }
}
