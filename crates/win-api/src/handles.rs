//! Win32 handle table. Handles start at `0x100` and step by 4; they are never reused, so a
//! stale handle fails with `ERROR_INVALID_HANDLE` instead of reaching a new object.

use std::collections::BTreeMap;

#[derive(Debug)]
pub struct HandleTable<T> {
    objects: BTreeMap<u32, T>,
    next: u32,
}

impl<T> Default for HandleTable<T> {
    fn default() -> Self {
        Self {
            objects: BTreeMap::new(),
            next: 0x100,
        }
    }
}

impl<T> HandleTable<T> {
    pub fn insert(&mut self, obj: T) -> u32 {
        let h = self.next;
        self.next += 4;
        self.objects.insert(h, obj);
        h
    }

    pub fn get(&self, h: u32) -> Option<&T> {
        self.objects.get(&h)
    }

    pub fn get_mut(&mut self, h: u32) -> Option<&mut T> {
        self.objects.get_mut(&h)
    }

    pub fn close(&mut self, h: u32) -> Option<T> {
        self.objects.remove(&h)
    }

    /// Open handles and their objects.
    pub fn iter(&self) -> impl Iterator<Item = (u32, &T)> {
        self.objects.iter().map(|(&h, o)| (h, o))
    }

    pub fn len(&self) -> usize {
        self.objects.len()
    }

    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
    }
}
