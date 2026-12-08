//! Name index: maps a name to a `u32` key without owning the names. Each
//! slot (8 bytes) holds a key and 32 bits of the name's hash; a lookup
//! compares strings only when the hash bits agree, against the name the S-IR
//! already stores. Building it clones no strings.

pub use q3acdc_base::intern::hash_name;

const EMPTY: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
struct Slot {
    tag: u32,
    id: u32,
}

#[derive(Clone, Debug, Default)]
pub struct NameIndex {
    slots: Vec<Slot>,
    len: usize,
}

impl NameIndex {
    /// Build from keys in order. `name(key)` gives the text of a key. With
    /// `last_wins` a repeated name maps to its last key, otherwise to its first.
    pub fn build<'s>(
        keys: impl Iterator<Item = u32> + Clone,
        name: impl Fn(u32) -> &'s str,
        last_wins: bool,
    ) -> NameIndex {
        let n = keys.clone().count();
        let cap = (n * 2).next_power_of_two().max(16);
        let mut ix = NameIndex {
            slots: vec![Slot { tag: 0, id: EMPTY }; cap],
            len: 0,
        };
        let mask = cap - 1;
        for id in keys {
            let key = name(id);
            let h = hash_name(key);
            let tag = (h >> 32) as u32;
            let mut i = h as usize & mask;
            loop {
                let s = &mut ix.slots[i];
                if s.id == EMPTY {
                    *s = Slot { tag, id };
                    ix.len += 1;
                    break;
                }
                if s.tag == tag && name(s.id) == key {
                    if last_wins {
                        *s = Slot { tag, id };
                    }
                    break;
                }
                i = (i + 1) & mask;
            }
        }
        ix
    }

    pub fn get<'s>(&self, key: &str, name: impl Fn(u32) -> &'s str) -> Option<u32> {
        if self.slots.is_empty() {
            return None;
        }
        let mask = self.slots.len() - 1;
        let h = hash_name(key);
        let tag = (h >> 32) as u32;
        let mut i = h as usize & mask;
        loop {
            let s = &self.slots[i];
            if s.id == EMPTY {
                return None;
            }
            if s.tag == tag && name(s.id) == key {
                return Some(s.id);
            }
            i = (i + 1) & mask;
        }
    }

    /// Number of distinct names.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

#[cfg(test)]
mod tests {
    use super::NameIndex;

    #[test]
    fn first_and_last_wins() {
        let names = ["a", "b", "a", "c"];
        let n = |id: u32| names[id as usize];
        let first = NameIndex::build(0..4, n, false);
        let last = NameIndex::build(0..4, n, true);
        assert_eq!(first.get("a", n), Some(0));
        assert_eq!(last.get("a", n), Some(2));
        assert_eq!(first.get("c", n), Some(3));
        assert_eq!(first.get("z", n), None);
        assert_eq!(first.len(), 3);
        assert_eq!(NameIndex::default().get("a", n), None);
    }
}
