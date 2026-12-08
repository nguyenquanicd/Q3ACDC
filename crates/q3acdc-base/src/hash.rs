//! Q3H128: an in-house, non-cryptographic 128-bit fingerprint.
//!
//! Two 64-bit lanes absorb little-endian 8-byte words with multiply/rotate
//! mixing; the length and a final avalanche (SplitMix64-style finaliser, a
//! public construction re-implemented here) close the state. Used for stable
//! ids and input fingerprints (P0-INC-03). Not for security.

use std::fmt;

const P1: u64 = 0x9E37_79B9_7F4A_7C15;
const P2: u64 = 0xC2B2_AE3D_27D4_EB4F;
const P3: u64 = 0x1656_67B1_9E37_79F9;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Fingerprint(pub u64, pub u64);

impl Fingerprint {
    pub fn to_hex(&self) -> String {
        format!("{:016x}{:016x}", self.0, self.1)
    }
    pub fn of_str(s: &str) -> Fingerprint {
        let mut h = Hasher128::new();
        h.write_str(s);
        h.finish()
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

#[derive(Clone)]
pub struct Hasher128 {
    a: u64,
    b: u64,
    buf: [u8; 8],
    buf_len: usize,
    total: u64,
}

impl Default for Hasher128 {
    fn default() -> Self {
        Self::new()
    }
}

fn avalanche(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl Hasher128 {
    pub fn new() -> Self {
        Hasher128 {
            a: 0x243F_6A88_85A3_08D3,
            b: 0x1319_8A2E_0370_7344,
            buf: [0; 8],
            buf_len: 0,
            total: 0,
        }
    }

    #[inline]
    fn absorb(&mut self, w: u64) {
        self.a = (self.a ^ w).wrapping_mul(P1).rotate_left(31);
        self.b = (self.b ^ w.rotate_left(23))
            .wrapping_mul(P2)
            .rotate_left(29)
            ^ self.a;
    }

    pub fn write(&mut self, bytes: &[u8]) {
        self.total = self.total.wrapping_add(bytes.len() as u64);
        let mut rest = bytes;
        if self.buf_len > 0 {
            let take = (8 - self.buf_len).min(rest.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&rest[..take]);
            self.buf_len += take;
            rest = &rest[take..];
            if self.buf_len == 8 {
                let w = u64::from_le_bytes(self.buf);
                self.absorb(w);
                self.buf_len = 0;
            }
        }
        let (words, r) = rest.as_chunks::<8>();
        for c in words {
            self.absorb(u64::from_le_bytes(*c));
        }
        self.buf[..r.len()].copy_from_slice(r);
        self.buf_len = r.len();
    }

    /// Length-prefixed string, so that ("ab","c") != ("a","bc").
    pub fn write_str(&mut self, s: &str) {
        self.write_u64(s.len() as u64);
        self.write(s.as_bytes());
    }

    pub fn write_u64(&mut self, v: u64) {
        self.write(&v.to_le_bytes());
    }

    pub fn finish(&self) -> Fingerprint {
        let mut s = self.clone();
        if s.buf_len > 0 {
            let mut tail = [0u8; 8];
            tail[..s.buf_len].copy_from_slice(&s.buf[..s.buf_len]);
            let w = u64::from_le_bytes(tail) ^ ((s.buf_len as u64) << 56);
            s.absorb(w);
        }
        let a = avalanche(s.a ^ s.total.wrapping_mul(P3));
        let b = avalanche(s.b ^ a ^ s.total);
        Fingerprint(a, avalanche(b ^ a.rotate_left(17)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_and_distinct() {
        let x = Fingerprint::of_str("u_a.data_q[3]");
        assert_eq!(x, Fingerprint::of_str("u_a.data_q[3]"));
        assert_ne!(x, Fingerprint::of_str("u_a.data_q[2]"));
        let mut h1 = Hasher128::new();
        h1.write(b"hello world, this is long");
        let mut h2 = Hasher128::new();
        h2.write(b"hello ");
        h2.write(b"world, this is long");
        assert_eq!(h1.finish(), h2.finish());
    }
}
