//! Per-thread visit marks of a cone walk, sized to the cone instead of the
//! design: an open-addressing table of (net, epoch | flags). A new walk only
//! bumps the epoch, so slots of earlier walks read as empty and are reused.
//! Memory follows the largest cone a thread has walked, not the net count
//! times the thread count.

pub const DONE: u8 = 1;
pub const HAS_X: u8 = 2;

const FLAG_BITS: u32 = 2;
const MAX_EPOCH: u32 = u32::MAX >> FLAG_BITS;

#[derive(Clone, Copy, Default)]
struct Slot {
    key: u32,
    /// epoch << 2 | flags; epoch 0 never occurs in a walk, so 0 is empty.
    tag: u32,
}

pub struct ConeMarks {
    slots: Vec<Slot>,
    len: usize,
    epoch: u32,
}

impl Default for ConeMarks {
    fn default() -> Self {
        ConeMarks::new()
    }
}

impl ConeMarks {
    pub fn new() -> ConeMarks {
        ConeMarks {
            slots: vec![Slot::default(); 256],
            len: 0,
            epoch: 0,
        }
    }

    /// Start a new walk: every net is unvisited.
    pub fn begin(&mut self) {
        self.len = 0;
        if self.epoch == MAX_EPOCH {
            self.slots.iter_mut().for_each(|s| *s = Slot::default());
            self.epoch = 0;
        }
        self.epoch += 1;
    }

    fn mask(&self) -> usize {
        self.slots.len() - 1
    }

    #[inline]
    fn home(&self, key: u32) -> usize {
        (key.wrapping_mul(0x9E37_79B1) as usize ^ (key as usize >> 7)) & self.mask()
    }

    #[inline]
    fn live(&self, s: &Slot) -> bool {
        s.tag >> FLAG_BITS == self.epoch
    }

    /// Flags of `key` if it was visited in this walk.
    #[inline]
    pub fn get(&self, key: u32) -> Option<u8> {
        let mut i = self.home(key);
        loop {
            let s = &self.slots[i];
            if !self.live(s) {
                return None;
            }
            if s.key == key {
                return Some((s.tag & ((1 << FLAG_BITS) - 1)) as u8);
            }
            i = (i + 1) & self.mask();
        }
    }

    /// Mark `key` visited with `flags` (inserting it, or replacing its flags).
    #[inline]
    pub fn set(&mut self, key: u32, flags: u8) {
        let tag = self.epoch << FLAG_BITS | flags as u32;
        let mut i = self.home(key);
        loop {
            let live = self.live(&self.slots[i]);
            let s = &mut self.slots[i];
            if !live {
                *s = Slot { key, tag };
                self.len += 1;
                if self.len * 2 > self.slots.len() {
                    self.grow();
                }
                return;
            }
            if s.key == key {
                s.tag = tag;
                return;
            }
            i = (i + 1) & self.mask();
        }
    }

    fn grow(&mut self) {
        let cap = self.slots.len() * 2;
        let old = std::mem::replace(&mut self.slots, vec![Slot::default(); cap]);
        let epoch = self.epoch;
        for s in old.into_iter().filter(|s| s.tag >> FLAG_BITS == epoch) {
            let mut i = self.home(s.key);
            while self.live(&self.slots[i]) {
                i = (i + 1) & self.mask();
            }
            self.slots[i] = s;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_are_independent_and_grow() {
        let mut m = ConeMarks::new();
        m.begin();
        for k in 0..10_000u32 {
            assert_eq!(m.get(k * 7), None);
            m.set(k * 7, 0);
        }
        for k in 0..10_000u32 {
            assert_eq!(m.get(k * 7), Some(0));
            m.set(k * 7, if k % 2 == 0 { DONE } else { DONE | HAS_X });
        }
        assert_eq!(m.get(14), Some(DONE));
        assert_eq!(m.get(7), Some(DONE | HAS_X));
        assert_eq!(m.get(8), None);
        m.begin();
        assert_eq!(m.get(14), None);
        m.set(14, HAS_X);
        assert_eq!(m.get(14), Some(HAS_X));
        assert_eq!(m.get(7), None);
    }

    #[test]
    fn epoch_wrap_clears() {
        let mut m = ConeMarks::new();
        m.epoch = MAX_EPOCH - 1;
        m.begin();
        m.set(3, DONE);
        m.begin();
        assert_eq!(m.get(3), None);
        assert_eq!(m.epoch, 1);
        m.set(5, DONE);
        assert_eq!(m.get(5), Some(DONE));
        assert_eq!(m.get(3), None);
    }
}
