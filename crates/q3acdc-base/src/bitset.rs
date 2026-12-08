//! Fixed-width bitset backed by `u64` words.

#[derive(Clone, Debug, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub struct BitSet {
    words: Vec<u64>,
}

impl BitSet {
    pub fn new(bits: usize) -> Self {
        BitSet {
            words: vec![0; bits.div_ceil(64)],
        }
    }

    pub fn words_for(bits: usize) -> usize {
        bits.div_ceil(64)
    }

    pub fn from_words(words: Vec<u64>) -> Self {
        BitSet { words }
    }

    pub fn words(&self) -> &[u64] {
        &self.words
    }

    pub fn insert(&mut self, i: usize) -> bool {
        let (w, b) = (i / 64, i % 64);
        if w >= self.words.len() {
            self.words.resize(w + 1, 0);
        }
        let old = self.words[w];
        self.words[w] |= 1 << b;
        old != self.words[w]
    }

    pub fn contains(&self, i: usize) -> bool {
        let (w, b) = (i / 64, i % 64);
        w < self.words.len() && (self.words[w] >> b) & 1 == 1
    }

    /// OR `other` into `self`; returns true when `self` changed.
    pub fn union_with(&mut self, other: &BitSet) -> bool {
        if other.words.len() > self.words.len() {
            self.words.resize(other.words.len(), 0);
        }
        let mut changed = false;
        for (a, b) in self.words.iter_mut().zip(other.words.iter()) {
            let n = *a | *b;
            changed |= n != *a;
            *a = n;
        }
        changed
    }

    pub fn intersects(&self, other: &BitSet) -> bool {
        self.words
            .iter()
            .zip(other.words.iter())
            .any(|(a, b)| a & b != 0)
    }

    pub fn is_empty(&self) -> bool {
        self.words.iter().all(|w| *w == 0)
    }

    pub fn count(&self) -> usize {
        self.words.iter().map(|w| w.count_ones() as usize).sum()
    }

    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.words.iter().enumerate().flat_map(|(wi, &w)| {
            let mut w = w;
            std::iter::from_fn(move || {
                if w == 0 {
                    None
                } else {
                    let t = w.trailing_zeros() as usize;
                    w &= w - 1;
                    Some(wi * 64 + t)
                }
            })
        })
    }
}

/// Flat table of equally sized bitsets (one per row), stored contiguously.
#[derive(Clone, Debug)]
pub struct BitTable {
    stride: usize,
    data: Vec<u64>,
}

impl BitTable {
    pub fn new(rows: usize, bits: usize) -> Self {
        let stride = bits.div_ceil(64).max(1);
        BitTable {
            stride,
            data: vec![0; rows * stride],
        }
    }

    pub fn row(&self, r: usize) -> &[u64] {
        &self.data[r * self.stride..(r + 1) * self.stride]
    }

    pub fn set(&mut self, r: usize, bit: usize) -> bool {
        let w = &mut self.data[r * self.stride + bit / 64];
        let old = *w;
        *w |= 1 << (bit % 64);
        old != *w
    }

    /// OR row `src` into row `dst`; returns true when `dst` changed.
    pub fn or_row(&mut self, dst: usize, src: usize) -> bool {
        if dst == src {
            return false;
        }
        let mut changed = false;
        for i in 0..self.stride {
            let s = self.data[src * self.stride + i];
            let d = &mut self.data[dst * self.stride + i];
            let n = *d | s;
            changed |= n != *d;
            *d = n;
        }
        changed
    }

    pub fn row_set(&self, r: usize) -> BitSet {
        BitSet::from_words(self.row(r).to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn basic() {
        let mut a = BitSet::new(130);
        assert!(a.insert(3));
        assert!(!a.insert(3));
        a.insert(129);
        assert_eq!(a.iter().collect::<Vec<_>>(), vec![3, 129]);
        let mut b = BitSet::new(10);
        b.insert(129);
        assert!(a.intersects(&b));
        assert_eq!(a.count(), 2);
    }
}
