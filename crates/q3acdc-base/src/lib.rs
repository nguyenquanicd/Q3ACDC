//! Q3ACDC base utilities: bitsets, 128-bit fingerprints, a string interner, union-find,
//! deterministic parallel map and OS helpers. `std` only (P0-PRD-02).

pub mod bitset;
pub mod fastmap;
pub mod hash;
pub mod heapstat;
pub mod intern;
pub mod os;
pub mod par;
pub mod textfile;
pub mod uf;

pub use bitset::BitSet;
pub use fastmap::{FastMap, FastSet};
pub use hash::{Fingerprint, Hasher128};
pub use intern::{Interner, Names, Sym};
pub use uf::UnionFind;
