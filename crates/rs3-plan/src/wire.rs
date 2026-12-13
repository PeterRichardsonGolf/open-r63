//! Binary reading and writing: little-endian ints and floats, Unreal `FString`s.
//!
//! An `FString` is a compact index (sign bit 0x80, continuation 0x40, 6 data bits in the first
//! byte, 7 in each next byte with 0x80 as continuation), then the characters. A positive length
//! counts 8-bit characters including the NUL; a negative length counts UTF-16 code units
//! including the NUL. Zero is the empty string.

use crate::PlanError;

pub(crate) struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    fn take(&mut self, n: usize, what: &'static str) -> Result<&'a [u8], PlanError> {
        if self.remaining() < n {
            return Err(PlanError::Truncated {
                offset: self.pos,
                wanted: n,
                what,
            });
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    pub fn u8(&mut self, what: &'static str) -> Result<u8, PlanError> {
        Ok(self.take(1, what)?[0])
    }

    pub fn i32(&mut self, what: &'static str) -> Result<i32, PlanError> {
        Ok(i32::from_le_bytes(self.take(4, what)?.try_into().unwrap()))
    }

    pub fn f32(&mut self, what: &'static str) -> Result<f32, PlanError> {
        Ok(f32::from_le_bytes(self.take(4, what)?.try_into().unwrap()))
    }

    fn compact_index(&mut self, what: &'static str) -> Result<i32, PlanError> {
        let b0 = self.u8(what)?;
        let negative = b0 & 0x80 != 0;
        let mut value = (b0 & 0x3f) as i32;
        if b0 & 0x40 != 0 {
            let mut shift = 6;
            loop {
                let b = self.u8(what)?;
                value |= ((b & 0x7f) as i32) << shift;
                shift += 7;
                if b & 0x80 == 0 {
                    break;
                }
                if shift > 27 {
                    return Err(PlanError::Malformed {
                        offset: self.pos,
                        what,
                    });
                }
            }
        }
        Ok(if negative { -value } else { value })
    }

    pub fn string(&mut self, what: &'static str) -> Result<String, PlanError> {
        let start = self.pos;
        let len = self.compact_index(what)?;
        if len == 0 {
            return Ok(String::new());
        }
        let bad = PlanError::Malformed {
            offset: start,
            what,
        };
        if len > 0 {
            let raw = self.take(len as usize, what)?;
            let (text, nul) = raw.split_at(raw.len() - 1);
            if nul != [0] {
                return Err(bad);
            }
            // 8-bit characters are Latin-1.
            Ok(text.iter().map(|&b| b as char).collect())
        } else {
            let n = len.unsigned_abs() as usize;
            let raw = self.take(n * 2, what)?;
            let units: Vec<u16> = raw
                .chunks(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            let (text, nul) = units.split_at(units.len() - 1);
            if nul != [0] {
                return Err(bad);
            }
            String::from_utf16(text).map_err(|_| bad)
        }
    }
}

#[derive(Default)]
pub(crate) struct Writer {
    pub buf: Vec<u8>,
}

impl Writer {
    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn i32(&mut self, v: i32) {
        self.buf.extend(v.to_le_bytes());
    }

    pub fn f32(&mut self, v: f32) {
        self.buf.extend(v.to_le_bytes());
    }

    fn compact_index(&mut self, v: i32) {
        let negative = v < 0;
        let mut rest = v.unsigned_abs();
        let mut b0 = (rest & 0x3f) as u8;
        rest >>= 6;
        if negative {
            b0 |= 0x80;
        }
        if rest != 0 {
            b0 |= 0x40;
        }
        self.u8(b0);
        while rest != 0 {
            let mut b = (rest & 0x7f) as u8;
            rest >>= 7;
            if rest != 0 {
                b |= 0x80;
            }
            self.u8(b);
        }
    }

    /// 8-bit when every character fits Latin-1, else UTF-16, as the engine does.
    pub fn string(&mut self, s: &str) {
        if s.is_empty() {
            self.compact_index(0);
        } else if s.chars().all(|c| (c as u32) < 0x100) {
            self.compact_index(s.chars().count() as i32 + 1);
            self.buf.extend(s.chars().map(|c| c as u8));
            self.u8(0);
        } else {
            let units: Vec<u16> = s.encode_utf16().collect();
            self.compact_index(-(units.len() as i32 + 1));
            for u in units {
                self.buf.extend(u.to_le_bytes());
            }
            self.buf.extend([0, 0]);
        }
    }
}
