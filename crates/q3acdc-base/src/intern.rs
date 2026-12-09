//! Compact name storage: a string arena and an interner over it.
//!
//! - [`Names`]: an append-only arena. All names live in one string buffer
//!   with one offset each, instead of one heap `String` per name.
//! - [`Interner`]: each distinct name stored once (in a [`Names`] arena) and
//!   named by a 4-byte [`Sym`], numbered in order of first interning, so the
//!   numbering depends only on the order of the calls (never on hashing).
//!   The lookup table holds 8-byte slots (an id and 32 hash bits) and
//!   compares against the arena, so a name is never stored twice.

use crate::fastmap::FastHasher;
use std::hash::Hasher;

/// Names in one buffer: name `i` is `buf[end(i - 1)..end(i)]`. Ends are
/// stored as `u32`; a buffer past 4 GiB records in `wraps` the names whose
/// end crossed each further multiple of 2^32 (empty in practice).
#[derive(Clone, Debug, Default)]
pub struct Names {
    buf: String,
    ends: Vec<u32>,
    wraps: Vec<u32>,
}

impl Names {
    pub fn with_capacity(names: usize, bytes: usize) -> Names {
        Names {
            buf: String::with_capacity(bytes),
            ends: Vec::with_capacity(names),
            wraps: Vec::new(),
        }
    }
    /// Append a name; returns its index.
    pub fn push(&mut self, s: &str) -> u32 {
        self.push_cat(s, "")
    }
    /// Append the name `a` followed by `b` (no temporary string); returns
    /// its index.
    pub fn push_cat(&mut self, a: &str, b: &str) -> u32 {
        let i = self.ends.len() as u32;
        self.buf.push_str(a);
        self.buf.push_str(b);
        let len = self.buf.len() as u64;
        while (self.wraps.len() as u64) < len >> 32 {
            self.wraps.push(i);
        }
        self.ends.push(len as u32);
        i
    }
    fn end(&self, i: u32) -> usize {
        let lo = self.ends[i as usize] as usize;
        if self.wraps.is_empty() {
            return lo;
        }
        let hi = self.wraps.partition_point(|&w| w <= i) as u64;
        ((hi << 32) | lo as u64) as usize
    }
    pub fn get(&self, i: u32) -> &str {
        let start = if i == 0 { 0 } else { self.end(i - 1) };
        &self.buf[start..self.end(i)]
    }
    /// The last name, if any.
    pub fn last(&self) -> Option<&str> {
        self.ends.len().checked_sub(1).map(|l| self.get(l as u32))
    }
    pub fn len(&self) -> usize {
        self.ends.len()
    }
    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = &str> + '_ {
        (0..self.ends.len() as u32).map(|i| self.get(i))
    }
    pub fn shrink_to_fit(&mut self) {
        self.buf.shrink_to_fit();
        self.ends.shrink_to_fit();
    }
    /// Text bytes in use.
    pub fn byte_len(&self) -> usize {
        self.buf.len()
    }
    /// Room for `names` more names of `bytes` more text bytes, exactly.
    pub fn reserve_exact(&mut self, names: usize, bytes: usize) {
        self.buf.reserve_exact(bytes);
        self.ends.reserve_exact(names);
    }
    /// Heap bytes in use (diagnostics).
    pub fn heap_bytes(&self) -> usize {
        self.buf.capacity() + self.ends.capacity() * 4 + self.wraps.capacity() * 4
    }
}

/// An interned name: read it with [`Interner::get`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Sym(u32);

impl Sym {
    /// The id: names are numbered 0, 1, 2… in order of first interning.
    pub fn raw(self) -> u32 {
        self.0
    }
    pub fn from_raw(r: u32) -> Sym {
        Sym(r)
    }
}

/// Hash of a name for in-memory tables (never written out).
pub fn hash_name(s: &str) -> u64 {
    let mut h = FastHasher::default();
    h.write(s.as_bytes());
    h.finish()
}

const EMPTY: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
struct Slot {
    tag: u32,
    id: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Interner {
    names: Names,
    /// Open addressing, linear probing; a power of two, at most half full.
    slots: Vec<Slot>,
}

impl Interner {
    /// Room for `n` names of about `bytes` bytes in all.
    pub fn with_capacity(n: usize, bytes: usize) -> Interner {
        let mut i = Interner {
            names: Names::with_capacity(n, bytes),
            slots: Vec::new(),
        };
        i.grow_to((n * 2).next_power_of_two().max(16));
        i
    }

    fn grow_to(&mut self, cap: usize) {
        let mut slots = vec![Slot { tag: 0, id: EMPTY }; cap];
        let mask = cap - 1;
        for id in 0..self.names.len() as u32 {
            let h = hash_name(self.names.get(id));
            let mut i = h as usize & mask;
            while slots[i].id != EMPTY {
                i = (i + 1) & mask;
            }
            slots[i] = Slot {
                tag: (h >> 32) as u32,
                id,
            };
        }
        self.slots = slots;
    }

    /// The slot of `s`: its id, or the empty slot where it would go.
    fn probe(&self, s: &str, h: u64) -> (usize, u32) {
        let mask = self.slots.len() - 1;
        let tag = (h >> 32) as u32;
        let mut i = h as usize & mask;
        loop {
            let sl = self.slots[i];
            if sl.id == EMPTY || (sl.tag == tag && self.names.get(sl.id) == s) {
                return (i, sl.id);
            }
            i = (i + 1) & mask;
        }
    }

    pub fn intern(&mut self, s: &str) -> Sym {
        if self.slots.len() < (self.names.len() + 1) * 2 {
            self.grow_to((self.slots.len() * 2).max(16));
        }
        let h = hash_name(s);
        let (i, id) = self.probe(s, h);
        if id != EMPTY {
            return Sym(id);
        }
        let id = self.names.push(s);
        self.slots[i] = Slot {
            tag: (h >> 32) as u32,
            id,
        };
        Sym(id)
    }

    /// The symbol of `s`, if it was interned.
    pub fn find(&self, s: &str) -> Option<Sym> {
        if self.slots.is_empty() {
            return None;
        }
        let (_, id) = self.probe(s, hash_name(s));
        (id != EMPTY).then_some(Sym(id))
    }
    pub fn get(&self, y: Sym) -> &str {
        self.names.get(y.0)
    }
    pub fn len(&self) -> usize {
        self.names.len()
    }
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
    /// Heap bytes in use (diagnostics).
    pub fn heap_bytes(&self) -> usize {
        self.names.heap_bytes() + self.slots.capacity() * 8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arena_and_interner() {
        let mut n = Names::default();
        assert_eq!(n.push("ab"), 0);
        assert_eq!(n.push(""), 1);
        assert_eq!(n.push_cat("c", "d"), 2);
        assert_eq!((n.get(0), n.get(1), n.get(2)), ("ab", "", "cd"));
        assert_eq!(n.iter().collect::<Vec<_>>(), ["ab", "", "cd"]);
        assert_eq!(n.last(), Some("cd"));
        let mut i = Interner::default();
        assert_eq!(i.find("A"), None);
        let a = i.intern("A");
        assert_eq!(i.intern("B"), Sym(1));
        assert_eq!(i.intern("A"), a);
        assert_eq!(i.get(a), "A");
        assert_eq!(i.find("B"), Some(Sym(1)));
        assert_eq!(i.find("Z"), None);
    }

    #[test]
    fn interner_grows_and_numbers_in_order() {
        let mut i = Interner::with_capacity(4, 16);
        for k in 0..10_000u32 {
            assert_eq!(i.intern(&format!("n_{k}")).raw(), k);
        }
        for k in (0..10_000u32).rev() {
            assert_eq!(i.intern(&format!("n_{k}")).raw(), k);
            assert_eq!(i.find(&format!("n_{k}")), Some(Sym(k)));
        }
        assert_eq!(i.len(), 10_000);
        assert_eq!(i.get(Sym(42)), "n_42");
    }
}
