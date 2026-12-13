//! The FS selector of each guest thread, found on every crossing.
//!
//! `Machine::native_resume` needs the selector of the thread it resumes, keyed by its TEB
//! address, once per guest-to-host crossing (about 10,000 a frame in play). A hash lookup with
//! the standard randomised hasher cost about 1% of the game thread's samples there, and one guest
//! thread resumes thousands of times in a row, so the last answer is kept and checked first.

use std::collections::HashMap;

/// FS selector per guest thread, keyed by TEB address.
#[derive(Debug, Default)]
pub(crate) struct FsSels {
    map: HashMap<u32, u16>,
    /// The TEB and selector of the last lookup.
    last: Option<(u32, u16)>,
    /// Lookups that went to the map (tests read it).
    #[cfg(test)]
    probes: u64,
}

impl FsSels {
    pub(crate) fn new(first: (u32, u16)) -> Self {
        Self {
            map: HashMap::from([first]),
            last: Some(first),
            #[cfg(test)]
            probes: 0,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }

    /// The selector for `teb`; a thread seen for the first time gets `add(entry)`'s, where
    /// `entry` is the next free LDT entry number.
    pub(crate) fn get_or_add(
        &mut self,
        teb: u32,
        add: impl FnOnce(u32) -> Result<u16, crate::ExecError>,
    ) -> Result<u16, crate::ExecError> {
        if let Some((t, sel)) = self.last
            && t == teb
        {
            return Ok(sel);
        }
        #[cfg(test)]
        {
            self.probes += 1;
        }
        let sel = match self.map.get(&teb) {
            Some(&sel) => sel,
            None => {
                let sel = add(self.map.len() as u32)?;
                self.map.insert(teb, sel);
                sel
            }
        };
        self.last = Some((teb, sel));
        Ok(sel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_resuming_over_and_over_never_hits_the_map() {
        let mut s = FsSels::new((0x7ffd_0000, 7));
        for _ in 0..1000 {
            assert_eq!(s.get_or_add(0x7ffd_0000, |_| panic!("known thread")).unwrap(), 7);
        }
        assert_eq!(s.probes, 0, "the repeat lookups come from the last-answer cache");
    }

    #[test]
    fn new_threads_get_the_next_entry_and_are_remembered() {
        let mut s = FsSels::new((0x1000, 7));
        let a = s.get_or_add(0x2000, |entry| Ok(((entry << 3) | 7) as u16)).unwrap();
        assert_eq!(a, (1 << 3) | 7);
        let b = s.get_or_add(0x3000, |entry| Ok(((entry << 3) | 7) as u16)).unwrap();
        assert_eq!(b, (2 << 3) | 7);
        // Alternating between threads still answers from the right entry.
        for _ in 0..10 {
            assert_eq!(s.get_or_add(0x1000, |_| panic!()).unwrap(), 7);
            assert_eq!(s.get_or_add(0x3000, |_| panic!()).unwrap(), b);
            assert_eq!(s.get_or_add(0x2000, |_| panic!()).unwrap(), a);
        }
        assert_eq!(s.len(), 3);
    }
}
