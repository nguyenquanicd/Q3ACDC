//! `IStr`: an immutable string that stores up to 22 bytes inline, so the
//! short names of a netlist (instances, pins, nets) need no heap allocation.
//! Same size as `String` (24 bytes); compares, hashes and orders as `str`.

use std::borrow::Borrow;
use std::fmt;
use std::hash::{Hash, Hasher};

const INLINE: usize = 22;

#[derive(Clone)]
pub enum IStr {
    Inline(u8, [u8; INLINE]),
    Heap(Box<str>),
}

impl IStr {
    pub fn new(s: &str) -> IStr {
        if s.len() <= INLINE {
            let mut b = [0u8; INLINE];
            b[..s.len()].copy_from_slice(s.as_bytes());
            IStr::Inline(s.len() as u8, b)
        } else {
            IStr::Heap(s.into())
        }
    }
    pub fn as_str(&self) -> &str {
        match self {
            // always a copy of a whole `str`, so valid UTF-8
            IStr::Inline(n, b) => std::str::from_utf8(&b[..*n as usize]).unwrap_or(""),
            IStr::Heap(s) => s,
        }
    }
}

impl Default for IStr {
    fn default() -> IStr {
        IStr::Inline(0, [0; INLINE])
    }
}

impl std::ops::Deref for IStr {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for IStr {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl Borrow<str> for IStr {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl From<&str> for IStr {
    fn from(s: &str) -> IStr {
        IStr::new(s)
    }
}

impl From<String> for IStr {
    fn from(s: String) -> IStr {
        if s.len() <= INLINE {
            IStr::new(&s)
        } else {
            IStr::Heap(s.into_boxed_str())
        }
    }
}

impl From<&String> for IStr {
    fn from(s: &String) -> IStr {
        IStr::new(s)
    }
}

impl From<IStr> for String {
    fn from(s: IStr) -> String {
        s.as_str().to_string()
    }
}

impl PartialEq for IStr {
    fn eq(&self, o: &IStr) -> bool {
        self.as_str() == o.as_str()
    }
}
impl Eq for IStr {}

impl PartialEq<str> for IStr {
    fn eq(&self, o: &str) -> bool {
        self.as_str() == o
    }
}
impl PartialEq<&str> for IStr {
    fn eq(&self, o: &&str) -> bool {
        self.as_str() == *o
    }
}
impl PartialEq<String> for IStr {
    fn eq(&self, o: &String) -> bool {
        self.as_str() == o.as_str()
    }
}
impl PartialEq<IStr> for str {
    fn eq(&self, o: &IStr) -> bool {
        self == o.as_str()
    }
}
impl PartialEq<IStr> for &str {
    fn eq(&self, o: &IStr) -> bool {
        *self == o.as_str()
    }
}
impl PartialEq<IStr> for String {
    fn eq(&self, o: &IStr) -> bool {
        self.as_str() == o.as_str()
    }
}

impl Hash for IStr {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.as_str().hash(h)
    }
}

impl Ord for IStr {
    fn cmp(&self, o: &IStr) -> std::cmp::Ordering {
        self.as_str().cmp(o.as_str())
    }
}
impl PartialOrd for IStr {
    fn partial_cmp(&self, o: &IStr) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

impl fmt::Display for IStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
impl fmt::Debug for IStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

#[cfg(test)]
mod tests {
    use super::IStr;

    #[test]
    fn inline_and_heap() {
        assert_eq!(std::mem::size_of::<IStr>(), 24);
        let a = IStr::from("q_0_62499");
        assert!(matches!(a, IStr::Inline(..)));
        assert_eq!(a, "q_0_62499");
        let long = "u_core.u_fifo.gen[3].mem_reg[12]";
        let b = IStr::from(long.to_string());
        assert!(matches!(b, IStr::Heap(_)));
        assert_eq!(&*b, long);
        let e = IStr::from("é∂");
        assert_eq!(e.as_str(), "é∂");
        assert_eq!(
            IStr::from("a").cmp(&IStr::from("b")),
            std::cmp::Ordering::Less
        );
        assert_eq!(IStr::default(), "");
    }
}
