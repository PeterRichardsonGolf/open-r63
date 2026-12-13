//! The frame's per-draw uniform blocks, one `UNIFORM_STRIDE` slot each.
//!
//! Most draws in a frame repeat a block an earlier draw already wrote (in a measured mission
//! frame: 284 draws, 49 distinct blocks), so an identical block is written once and shared.

use std::hash::Hasher;

use crate::geocache::{Fx, FxMap};

#[derive(Default)]
pub(crate) struct UniformPool {
    data: Vec<u8>,
    /// Hash of a block's floats -> its offset (checked byte for byte on a hit).
    seen: FxMap<u64, u32>,
}

impl UniformPool {
    /// The offset of a `stride`-byte slot holding `block` (zero-padded): an earlier identical
    /// one, else a new one.
    pub(crate) fn push(&mut self, block: &[f32], stride: usize) -> u32 {
        let mut h = Fx::default();
        for f in block {
            h.write_u32(f.to_bits());
        }
        let key = h.finish();
        let len = block.len() * 4;
        if let Some(&at) = self.seen.get(&key) {
            let slot = &self.data[at as usize..at as usize + stride];
            if slot[..len]
                .as_chunks::<4>()
                .0
                .iter()
                .zip(block)
                .all(|(b, f)| *b == f.to_le_bytes())
                && slot[len..].iter().all(|&b| b == 0)
            {
                return at;
            }
        }
        let at = self.data.len();
        self.data.reserve(stride);
        for f in block {
            self.data.extend_from_slice(&f.to_le_bytes());
        }
        self.data.resize(at + stride, 0);
        self.seen.insert(key, at as u32);
        at as u32
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.data
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        self.data.clear();
        self.seen.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::UniformPool;

    #[test]
    fn an_identical_block_shares_its_slot() {
        let mut p = UniformPool::default();
        let a = p.push(&[1.0, 2.0, 3.0], 256);
        let b = p.push(&[4.0, 5.0], 256);
        let c = p.push(&[1.0, 2.0, 3.0], 256);
        assert_eq!((a, b, c), (0, 256, 0));
        assert_eq!(p.bytes().len(), 512);
        assert_eq!(&p.bytes()[256..264], [4.0f32.to_le_bytes(), 5.0f32.to_le_bytes()].concat());
        assert!(p.bytes()[264..512].iter().all(|&x| x == 0));
    }

    #[test]
    fn a_shorter_block_with_the_same_prefix_is_not_shared() {
        let mut p = UniformPool::default();
        let a = p.push(&[1.0, 0.0], 256);
        let b = p.push(&[1.0], 256);
        // Same bytes once zero-padded: sharing is correct either way, but different floats
        // must never share.
        let c = p.push(&[1.0, 7.0], 256);
        assert_eq!(a, 0);
        assert!(b == 0 || b == 256);
        assert_ne!(c, a);
    }

    #[test]
    fn clearing_starts_a_new_frame() {
        let mut p = UniformPool::default();
        p.push(&[9.0], 256);
        p.clear();
        assert!(p.is_empty());
        assert_eq!(p.push(&[1.0], 256), 0);
        assert_eq!(p.push(&[9.0], 256), 256);
    }
}
