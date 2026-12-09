//! A text file read in pieces, with the normalisation of [`crate::os::read_text`]
//! (lossy UTF-8, no BOM, CRLF as LF), so a multi-gigabyte netlist never has
//! to be held whole. Pieces end just after a newline, where neither a CRLF
//! pair nor a UTF-8 sequence can be split, so the pieces join into exactly
//! the text `read_text` gives. [`RangeReader`] reads a span back later by
//! its raw byte offsets.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;

/// One normalised piece of a [`TextPieces`] read.
pub struct Piece {
    /// Normalised offset of the piece's first byte in the whole text.
    pub start: u64,
    pub text: String,
    raw_start: u64,
    /// Where the raw-to-text offset changes inside the piece: (text offset
    /// relative to the piece, raw offset). Empty for plain LF UTF-8 text.
    marks: Vec<(usize, u64)>,
}

impl Piece {
    /// Raw file offset of the text offset `p` (relative to the piece start).
    /// `p` must fall on a character boundary that is not inside a dropped
    /// `\r` or a replacement character (any offset just after an ASCII byte).
    pub fn raw_of(&self, p: usize) -> u64 {
        let k = self.marks.partition_point(|m| m.0 < p);
        match k {
            0 => self.raw_start + p as u64,
            _ => {
                let (t, r) = self.marks[k - 1];
                r + (p - t) as u64
            }
        }
    }
}

/// Sequential reader of normalised pieces of a file.
pub struct TextPieces {
    f: File,
    raw_pos: u64,
    text_pos: u64,
    carry: Vec<u8>,
    eof: bool,
    block: usize,
}

impl TextPieces {
    /// `block`: raw bytes read at a time (a piece is about this size, longer
    /// only when a line is longer).
    pub fn open(path: &Path, block: usize) -> std::io::Result<TextPieces> {
        Ok(TextPieces {
            f: File::open(path)?,
            raw_pos: 0,
            text_pos: 0,
            carry: Vec::new(),
            eof: false,
            block: block.max(1),
        })
    }

    /// The next piece, or None at the end.
    pub fn next_piece(&mut self) -> std::io::Result<Option<Piece>> {
        loop {
            if let Some(cut) = self.carry.iter().rposition(|&b| b == b'\n') {
                let rest = self.carry.split_off(cut + 1);
                let raw = std::mem::replace(&mut self.carry, rest);
                return Ok(Some(self.normalise(raw)));
            }
            if self.eof {
                if self.carry.is_empty() {
                    return Ok(None);
                }
                let raw = std::mem::take(&mut self.carry);
                return Ok(Some(self.normalise(raw)));
            }
            let old = self.carry.len();
            self.carry.resize(old + self.block, 0);
            let n = read_full(&mut self.f, &mut self.carry[old..])?;
            self.carry.truncate(old + n);
            if n == 0 {
                self.eof = true;
            }
        }
    }

    fn normalise(&mut self, raw: Vec<u8>) -> Piece {
        let raw_start = self.raw_pos;
        self.raw_pos += raw.len() as u64;
        let (text, marks) = normalise(&raw, raw_start);
        let start = self.text_pos;
        self.text_pos += text.len() as u64;
        Piece {
            start,
            text,
            raw_start,
            marks,
        }
    }
}

fn read_full(f: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// `read_text`'s normalisation of raw bytes starting at file offset
/// `raw_start`, with the offset marks of [`Piece`].
fn normalise(raw: &[u8], raw_start: u64) -> (String, Vec<(usize, u64)>) {
    let mut text = String::with_capacity(raw.len());
    let mut marks = Vec::new();
    let mut r = 0usize; // raw offset relative to raw_start
    let bom = raw_start == 0 && raw.starts_with(&[0xEF, 0xBB, 0xBF]);
    if bom {
        r = 3;
        marks.push((0, raw_start + 3));
    }
    for ch in raw[r..].utf8_chunks() {
        let v = ch.valid();
        let mut rest = v;
        while let Some(i) = rest.find("\r\n") {
            text.push_str(&rest[..i]);
            r += i + 1; // the '\r' is dropped
            marks.push((text.len(), raw_start + r as u64));
            rest = &rest[i + 1..];
        }
        text.push_str(rest);
        r += rest.len();
        let bad = ch.invalid();
        if !bad.is_empty() {
            text.push('\u{FFFD}');
            r += bad.len();
            marks.push((text.len(), raw_start + r as u64));
        }
    }
    (text, marks)
}

/// Reads spans of a file back by raw offsets (any thread).
pub struct RangeReader {
    f: Mutex<File>,
}

impl RangeReader {
    pub fn open(path: &Path) -> std::io::Result<RangeReader> {
        Ok(RangeReader {
            f: Mutex::new(File::open(path)?),
        })
    }

    /// The normalised text of raw bytes `[st, end)`. The span must start and
    /// end just after an ASCII byte (or at the ends of the file).
    pub fn read(&self, st: u64, end: u64) -> std::io::Result<String> {
        let mut buf = vec![0u8; (end - st) as usize];
        {
            let mut f = self.f.lock().unwrap_or_else(|e| e.into_inner());
            f.seek(SeekFrom::Start(st))?;
            let n = read_full(&mut f, &mut buf)?;
            if n != buf.len() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "file changed while it was read",
                ));
            }
        }
        Ok(normalise(&buf, st).0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("q3acdc_textfile_{}_{name}", std::process::id()));
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn pieces_join_into_read_text() {
        let mut seed = 12345u64;
        let mut rnd = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let parts: &[&[u8]] = &[
            b"ab;",
            b"\n",
            b"\r\n",
            b"\r",
            b"\xEF\xBB\xBF",
            b"\xC3\xA9",
            b"\xC3",
            b"\xFF",
            b"x",
            b";",
            b"\xE2\x82",
            b" ",
        ];
        for t in 0..400 {
            let mut raw = Vec::new();
            if t % 3 == 0 {
                raw.extend_from_slice(b"\xEF\xBB\xBF");
            }
            for _ in 0..rnd(120) {
                raw.extend_from_slice(parts[rnd(parts.len())]);
            }
            let p = tmp("j", &raw);
            let want = crate::os::read_text(&p).unwrap();
            let mut tp = TextPieces::open(&p, 1 + rnd(16)).unwrap();
            let mut got = String::new();
            let rr = RangeReader::open(&p).unwrap();
            while let Some(pc) = tp.next_piece().unwrap() {
                assert_eq!(pc.start as usize, got.len());
                // every offset just after an ASCII byte maps back to raw
                // offsets whose span reads back the same text
                let b = pc.text.as_bytes();
                for i in 0..b.len() {
                    if b[i].is_ascii() && b[i] != b'\r' {
                        let r0 = pc.raw_of(0);
                        let r1 = pc.raw_of(i + 1);
                        let s = rr.read(r0, r1).unwrap();
                        assert_eq!(s, pc.text[..i + 1], "raw {raw:?}");
                    }
                }
                got.push_str(&pc.text);
            }
            assert_eq!(got, want, "raw {raw:?}");
            std::fs::remove_file(&p).ok();
        }
    }
}
