//! Compact per-net and per-cell tables of the domain results.
//!
//! At 100M cells a `Vec<Vec<_>>` per net and per cell costs 24 bytes each
//! even when empty, plus a heap block for every flop. These tables keep the
//! indexing syntax of the old vectors (`d.consts[n]`, `d.seq_clocks[c]`) at
//! 0.25 and 2–4 bytes per entry.

use std::collections::HashMap;
use std::ops::Index;

/// Constant value of every net, two bits per net.
#[derive(Clone, Debug, Default)]
pub struct Consts {
    words: Vec<u64>,
    len: usize,
}

const C_NONE: u64 = 0;
const C_FALSE: u64 = 2;
const C_TRUE: u64 = 3;

impl Consts {
    pub fn new(len: usize) -> Consts {
        Consts {
            words: vec![0; len.div_ceil(32)],
            len,
        }
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn set(&mut self, i: usize, v: Option<bool>) {
        assert!(i < self.len);
        let code = match v {
            None => C_NONE,
            Some(false) => C_FALSE,
            Some(true) => C_TRUE,
        };
        let (w, s) = (i / 32, (i % 32) * 2);
        self.words[w] = (self.words[w] & !(3 << s)) | (code << s);
    }
    pub fn get(&self, i: usize) -> Option<&Option<bool>> {
        (i < self.len).then(|| &self[i])
    }
}

impl Index<usize> for Consts {
    type Output = Option<bool>;
    fn index(&self, i: usize) -> &Option<bool> {
        assert!(i < self.len, "net {i} out of range");
        match (self.words[i / 32] >> ((i % 32) * 2)) & 3 {
            C_FALSE => &Some(false),
            C_TRUE => &Some(true),
            _ => &None,
        }
    }
}

impl FromIterator<Option<bool>> for Consts {
    fn from_iter<I: IntoIterator<Item = Option<bool>>>(it: I) -> Consts {
        let v: Vec<Option<bool>> = it.into_iter().collect();
        let mut c = Consts::new(v.len());
        for (i, x) in v.into_iter().enumerate() {
            if x.is_some() {
                c.set(i, x);
            }
        }
        c
    }
}

/// A clock set: (clock id, flag) pairs, sorted and without duplicates.
pub type ClockSet = [(u32, bool)];

#[derive(Clone, Debug)]
enum Ids {
    U16(Vec<u16>),
    U32(Vec<u32>),
}

/// One clock set per entry, interned: every distinct set is stored once and
/// each entry holds its id (2 bytes, 4 past 65,535 distinct sets). Entry 0 of
/// the set table is the empty set, so an entry without clocks costs only its id.
#[derive(Clone, Debug)]
pub struct ClockSets {
    ids: Ids,
    sets: Vec<Vec<(u32, bool)>>,
    lookup: HashMap<Vec<(u32, bool)>, u32>,
}

impl Default for ClockSets {
    fn default() -> Self {
        ClockSets::new(0)
    }
}

impl ClockSets {
    pub fn new(len: usize) -> ClockSets {
        let mut lookup = HashMap::new();
        lookup.insert(Vec::new(), 0);
        ClockSets {
            ids: Ids::U16(vec![0; len]),
            sets: vec![Vec::new()],
            lookup,
        }
    }
    pub fn len(&self) -> usize {
        match &self.ids {
            Ids::U16(v) => v.len(),
            Ids::U32(v) => v.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Id of entry `i`'s set: two entries have equal sets iff equal ids.
    pub fn id(&self, i: usize) -> u32 {
        match &self.ids {
            Ids::U16(v) => v[i] as u32,
            Ids::U32(v) => v[i],
        }
    }
    /// Set entry `i` (the set must be sorted and deduplicated).
    pub fn set(&mut self, i: usize, v: Vec<(u32, bool)>) {
        let id = match self.lookup.get(&v) {
            Some(&id) => id,
            None => {
                let id = self.sets.len() as u32;
                self.sets.push(v.clone());
                self.lookup.insert(v, id);
                id
            }
        };
        if id > u16::MAX as u32
            && let Ids::U16(v) = &self.ids
        {
            self.ids = Ids::U32(v.iter().map(|&x| x as u32).collect());
        }
        match &mut self.ids {
            Ids::U16(v) => v[i] = id as u16,
            Ids::U32(v) => v[i] = id,
        }
    }
    /// The distinct sets, by id (id 0 is the empty set).
    pub fn sets(&self) -> &[Vec<(u32, bool)>] {
        &self.sets
    }
    /// Drop the lookup table once the entries are final.
    pub fn freeze(&mut self) {
        self.lookup = HashMap::new();
    }
    pub fn iter(&self) -> impl Iterator<Item = &ClockSet> + '_ {
        (0..self.len()).map(move |i| &self[i])
    }
}

impl Index<usize> for ClockSets {
    type Output = ClockSet;
    fn index(&self, i: usize) -> &ClockSet {
        &self.sets[self.id(i) as usize]
    }
}

/// Clocks per net while they propagate: only nets of the clock network have
/// an entry, so a design of any size pays for its clock tree only.
#[derive(Clone, Debug, Default)]
pub struct SparseClocks {
    map: HashMap<u32, Vec<(u32, bool)>>,
}

impl SparseClocks {
    pub fn get(&self, n: u32) -> &ClockSet {
        self.map.get(&n).map(Vec::as_slice).unwrap_or(&[])
    }
    pub fn entry(&mut self, n: u32) -> &mut Vec<(u32, bool)> {
        self.map.entry(n).or_default()
    }
    pub fn clear(&mut self, n: u32) {
        self.map.remove(&n);
    }
    /// The final per-net table.
    pub fn into_sets(self, len: usize) -> ClockSets {
        let mut keys: Vec<u32> = self.map.keys().copied().collect();
        keys.sort_unstable();
        let mut map = self.map;
        let mut s = ClockSets::new(len);
        for n in keys {
            let v = map.remove(&n).unwrap();
            if !v.is_empty() {
                s.set(n as usize, v);
            }
        }
        s.freeze();
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consts_round_trip() {
        let v = [None, Some(true), Some(false), None, Some(true)];
        let mut c: Consts = v.iter().copied().collect();
        for (i, x) in v.iter().enumerate() {
            assert_eq!(c[i], *x);
        }
        c.set(1, None);
        c.set(3, Some(false));
        assert_eq!(c[1], None);
        assert_eq!(c[3], Some(false));
        assert_eq!(c.get(5), None);
        assert_eq!(c.get(4), Some(&Some(true)));
        let big: Consts = (0..100)
            .map(|i| (i % 3 == 0).then_some(i % 2 == 0))
            .collect();
        for i in 0..100 {
            assert_eq!(big[i], (i % 3 == 0).then_some(i % 2 == 0));
        }
    }

    #[test]
    fn clock_sets_intern_and_widen() {
        let mut s = ClockSets::new(4);
        s.set(1, vec![(0, true)]);
        s.set(3, vec![(0, true)]);
        s.set(2, vec![(0, true), (1, false)]);
        assert!(s[0].is_empty());
        assert_eq!(&s[1], &[(0, true)][..]);
        assert_eq!(s.id(1), s.id(3));
        assert_ne!(s.id(1), s.id(2));
        assert_eq!(s.sets().len(), 3);
        let n = 70_000;
        let mut w = ClockSets::new(n);
        for i in 0..n {
            w.set(i, vec![(i as u32, false)]);
        }
        assert!(matches!(w.ids, Ids::U32(_)));
        assert_eq!(&w[69_999], &[(69_999, false)][..]);
        assert_eq!(&w[5], &[(5, false)][..]);
    }

    #[test]
    fn sparse_clocks() {
        let mut p = SparseClocks::default();
        p.entry(7).push((0, false));
        assert_eq!(p.get(7), &[(0, false)][..]);
        assert!(p.get(3).is_empty());
        p.clear(7);
        assert!(p.get(7).is_empty());
        p.entry(2).push((1, true));
        let s = p.into_sets(10);
        assert_eq!(&s[2], &[(1, true)][..]);
        assert!(s[7].is_empty());
    }
}
