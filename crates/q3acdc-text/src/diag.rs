//! Source locations and diagnostics. Locations live in side tables and never
//! enter fingerprints (P0-INC-02).

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, OnceLock, RwLock};

/// A source file name, interned process-wide: 4 bytes and `Copy`, so a
/// [`Loc`] is 12 bytes. Names are compared and ordered by their text; the
/// numeric id never appears in output. The few distinct names are kept for
/// the life of the process.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct FileName(u32);

struct Registry {
    names: Vec<&'static str>,
    ids: HashMap<&'static str, u32>,
}

fn registry() -> &'static RwLock<Registry> {
    static REG: OnceLock<RwLock<Registry>> = OnceLock::new();
    REG.get_or_init(|| {
        let mut ids = HashMap::new();
        ids.insert("", 0);
        RwLock::new(Registry {
            names: vec![""],
            ids,
        })
    })
}

impl FileName {
    pub fn intern(name: &str) -> FileName {
        if let Some(&id) = registry().read().expect("file names").ids.get(name) {
            return FileName(id);
        }
        let mut r = registry().write().expect("file names");
        if let Some(&id) = r.ids.get(name) {
            return FileName(id);
        }
        let s: &'static str = Box::leak(name.to_string().into_boxed_str());
        let id = r.names.len() as u32;
        r.names.push(s);
        r.ids.insert(s, id);
        FileName(id)
    }
    pub fn as_str(&self) -> &'static str {
        registry().read().expect("file names").names[self.0 as usize]
    }
}

impl std::ops::Deref for FileName {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for FileName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Debug for FileName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl Ord for FileName {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        if self.0 == o.0 {
            std::cmp::Ordering::Equal
        } else {
            self.as_str().cmp(o.as_str())
        }
    }
}

impl PartialOrd for FileName {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

impl From<&FileName> for FileName {
    fn from(f: &FileName) -> FileName {
        *f
    }
}

impl From<&Arc<str>> for FileName {
    fn from(f: &Arc<str>) -> FileName {
        FileName::intern(f)
    }
}

impl From<&str> for FileName {
    fn from(f: &str) -> FileName {
        FileName::intern(f)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Loc {
    /// File path as displayed (relative to the manifest, `/` separators).
    pub file: FileName,
    pub line: u32,
    pub col: u32,
}

impl Loc {
    pub fn new(file: impl Into<FileName>, line: u32, col: u32) -> Loc {
        Loc {
            file: file.into(),
            line,
            col,
        }
    }
    pub fn none() -> Loc {
        Loc::default()
    }
    pub fn is_none(&self) -> bool {
        self.file.0 == 0
    }
}

/// A [`Loc`] in 8 bytes, for the S-IR's per-cell and per-net locations:
/// the line, then the file id (16 bits) and column (16 bits). A location
/// that does not fit (file id or column of 65535 or more) is kept whole in a
/// process-wide overflow table, and the line field holds its index. Read it
/// with [`PackedLoc::get`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct PackedLoc {
    line: u32,
    file_col: u32,
}

const PACK_ESC: u32 = 0xFFFF;

fn overflow() -> &'static RwLock<Vec<Loc>> {
    static OVF: OnceLock<RwLock<Vec<Loc>>> = OnceLock::new();
    OVF.get_or_init(|| RwLock::new(Vec::new()))
}

impl PackedLoc {
    pub fn new(l: Loc) -> PackedLoc {
        if l.file.0 < PACK_ESC && l.col <= 0xFFFF {
            return PackedLoc {
                line: l.line,
                file_col: (l.file.0 << 16) | l.col,
            };
        }
        let mut v = overflow().write().expect("locations");
        v.push(l);
        PackedLoc {
            line: (v.len() - 1) as u32,
            file_col: PACK_ESC << 16,
        }
    }
    pub fn get(self) -> Loc {
        let file = self.file_col >> 16;
        if file == PACK_ESC {
            return overflow().read().expect("locations")[self.line as usize];
        }
        Loc {
            file: FileName(file),
            line: self.line,
            col: self.file_col & 0xFFFF,
        }
    }
}

impl From<Loc> for PackedLoc {
    fn from(l: Loc) -> PackedLoc {
        PackedLoc::new(l)
    }
}

impl fmt::Debug for PackedLoc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.get(), f)
    }
}

impl fmt::Display for Loc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_none() {
            f.write_str("<builtin>")
        } else {
            write!(f, "{}:{}:{}", self.file, self.line, self.col)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

impl Severity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        }
    }
}

/// A diagnostic produced while reading inputs (rules INP/NET/LIB/SDC/CON).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Diag {
    pub rule: &'static str,
    pub severity: Severity,
    pub objects: Vec<String>,
    pub loc: Loc,
    pub message: String,
}

impl Diag {
    pub fn new(
        rule: &'static str,
        severity: Severity,
        loc: Loc,
        message: impl Into<String>,
    ) -> Diag {
        Diag {
            rule,
            severity,
            objects: Vec::new(),
            loc,
            message: message.into(),
        }
    }
    pub fn error(rule: &'static str, loc: Loc, message: impl Into<String>) -> Diag {
        Diag::new(rule, Severity::Error, loc, message)
    }
    pub fn warning(rule: &'static str, loc: Loc, message: impl Into<String>) -> Diag {
        Diag::new(rule, Severity::Warning, loc, message)
    }
    pub fn info(rule: &'static str, loc: Loc, message: impl Into<String>) -> Diag {
        Diag::new(rule, Severity::Info, loc, message)
    }
    pub fn with_objects(mut self, objs: Vec<String>) -> Diag {
        self.objects = objs;
        self
    }
}

impl fmt::Display for Diag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {} {}: {}",
            self.rule,
            self.severity.as_str(),
            self.loc,
            self.message
        )
    }
}

#[cfg(test)]
mod packed_tests {
    use super::*;

    #[test]
    fn packed_loc_round_trips() {
        for l in [
            Loc::none(),
            Loc::new("a.v", 1, 1),
            Loc::new("a.v", u32::MAX, 0xFFFF),
            Loc::new("b.v", 7, 0x1_0000),
            Loc::new("c.v", 3, u32::MAX),
        ] {
            assert_eq!(PackedLoc::new(l).get(), l);
        }
        assert_eq!(std::mem::size_of::<PackedLoc>(), 8);
    }
}

/// Locations of a long list (cells or nets), about 3 bytes each instead of
/// 8: entries come in blocks of 64 sharing a base location; an entry in the
/// base's file at most 65,534 lines below it with a column below 255 keeps
/// only its line offset and column, any other goes to a side map. Lists built
/// in source order (a netlist's cells and nets) almost never need the map.
#[derive(Clone, Debug, Default)]
pub struct LocTable {
    base: Vec<PackedLoc>,
    line_off: Vec<u16>,
    col: Vec<u8>,
    other: std::collections::HashMap<u32, PackedLoc>,
}

const LOC_BLOCK: usize = 64;
const LOC_FAR: u16 = u16::MAX;

impl LocTable {
    pub fn len(&self) -> usize {
        self.col.len()
    }
    pub fn is_empty(&self) -> bool {
        self.col.is_empty()
    }
    pub fn push(&mut self, l: Loc) {
        let i = self.col.len();
        if i.is_multiple_of(LOC_BLOCK) {
            self.base.push(PackedLoc::new(l));
        }
        let b = self.base[i / LOC_BLOCK].get();
        if l.file == b.file && l.line >= b.line && l.line - b.line < LOC_FAR as u32 && l.col < 255 {
            self.line_off.push((l.line - b.line) as u16);
            self.col.push(l.col as u8);
        } else {
            self.line_off.push(LOC_FAR);
            self.col.push(255);
            self.other.insert(i as u32, PackedLoc::new(l));
        }
    }
    pub fn get(&self, i: usize) -> Loc {
        let off = self.line_off[i];
        if off == LOC_FAR && self.col[i] == 255 {
            return self.other[&(i as u32)].get();
        }
        let b = self.base[i / LOC_BLOCK].get();
        Loc {
            file: b.file,
            line: b.line + off as u32,
            col: self.col[i] as u32,
        }
    }
    pub fn reserve_exact(&mut self, n: usize) {
        self.base.reserve_exact(n / LOC_BLOCK + 1);
        self.line_off.reserve_exact(n);
        self.col.reserve_exact(n);
    }
    pub fn shrink_to_fit(&mut self) {
        self.base.shrink_to_fit();
        self.line_off.shrink_to_fit();
        self.col.shrink_to_fit();
        self.other.shrink_to_fit();
    }
    /// Heap bytes in use (diagnostics).
    pub fn heap_bytes(&self) -> usize {
        self.base.capacity() * 8
            + self.line_off.capacity() * 2
            + self.col.capacity()
            + self.other.capacity() * 16
    }
}

#[cfg(test)]
mod loc_table_tests {
    use super::*;

    #[test]
    fn round_trip_near_and_far() {
        let a = FileName::from("a.v");
        let b = FileName::from("b.v");
        let mut t = LocTable::default();
        let mut want = Vec::new();
        for i in 0..1000u32 {
            let l = match i % 7 {
                0 => Loc {
                    file: b,
                    line: i,
                    col: 3,
                }, // other file
                1 => Loc {
                    file: a,
                    line: 1,
                    col: 1,
                }, // above the base
                2 => Loc {
                    file: a,
                    line: 10 * i,
                    col: 300,
                }, // wide column
                3 => Loc {
                    file: a,
                    line: 100_000 + i,
                    col: 2,
                }, // far below
                _ => Loc {
                    file: a,
                    line: 10 * i + 5,
                    col: i % 200,
                },
            };
            t.push(l);
            want.push(l);
        }
        t.push(Loc::none());
        want.push(Loc::none());
        for (i, w) in want.iter().enumerate() {
            assert_eq!(t.get(i), *w, "{i}");
        }
        assert_eq!(t.len(), want.len());
    }
}
