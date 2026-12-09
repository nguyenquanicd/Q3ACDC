//! Zero-copy streaming lexer for the structural Verilog subset: tokens borrow
//! their text from the source and are produced on demand, so a large netlist
//! never needs a token array in memory.

use q3acdc_text::{Diag, Loc};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tok<'a> {
    /// Identifier text borrowed from the source (escaped: without the backslash).
    Ident(&'a str),
    /// Raw number text (e.g. `4'b1010`, `12`).
    Num(&'a str),
    Sym(char),
    Eof,
}

#[derive(Clone, Copy, Debug)]
pub struct Token<'a> {
    pub tok: Tok<'a>,
    pub line: u32,
    pub col: u32,
}

pub struct Lexer<'a> {
    file: q3acdc_text::FileName,
    src: &'a str,
    i: usize,
    line: u32,
    col: u32,
}

impl<'a> Lexer<'a> {
    pub fn new(file: &Arc<str>, src: &'a str) -> Lexer<'a> {
        Lexer::new_at(file, src, 1, 1)
    }
    /// Lex `src` whose first byte sits at (`line`, `col`) of the file.
    pub fn new_at(file: &Arc<str>, src: &'a str, line: u32, col: u32) -> Lexer<'a> {
        Lexer {
            file: file.into(),
            src,
            i: 0,
            line,
            col,
        }
    }

    fn adv(&mut self) {
        if self.src.as_bytes()[self.i] == b'\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        self.i += 1;
    }

    fn err(&self, line: u32, col: u32, msg: impl Into<String>) -> Diag {
        Diag::error("NET-E01", Loc::new(self.file, line, col), msg.into())
    }

    /// The next token; `Eof` (repeatedly) at the end of the source.
    pub fn next_token(&mut self) -> Result<Token<'a>, Diag> {
        let src = self.src;
        let b = src.as_bytes();
        while self.i < b.len() {
            let c = b[self.i];
            if c.is_ascii_whitespace() {
                self.adv();
                continue;
            }
            if c == b'/' && self.i + 1 < b.len() && b[self.i + 1] == b'/' {
                while self.i < b.len() && b[self.i] != b'\n' {
                    self.adv();
                }
                continue;
            }
            if c == b'/' && self.i + 1 < b.len() && b[self.i + 1] == b'*' {
                let (sl, sc) = (self.line, self.col);
                self.adv();
                self.adv();
                loop {
                    if self.i + 1 >= b.len() {
                        return Err(self.err(sl, sc, "unterminated block comment"));
                    }
                    if b[self.i] == b'*' && b[self.i + 1] == b'/' {
                        self.adv();
                        self.adv();
                        break;
                    }
                    self.adv();
                }
                continue;
            }
            let (tl, tc) = (self.line, self.col);
            let tok = |t: Tok<'a>| Token {
                tok: t,
                line: tl,
                col: tc,
            };
            if c == b'`' {
                let st = self.i + 1;
                self.adv();
                while self.i < b.len() && (b[self.i].is_ascii_alphanumeric() || b[self.i] == b'_') {
                    self.adv();
                }
                let name = &src[st..self.i];
                match name {
                    "timescale" | "celldefine" | "endcelldefine" | "default_nettype" => {
                        while self.i < b.len() && b[self.i] != b'\n' {
                            self.adv();
                        }
                    }
                    _ => {
                        return Err(self.err(
                            tl,
                            tc,
                            format!("compiler directive `{name} is not supported in P0 netlists"),
                        ));
                    }
                }
                continue;
            }
            if c == b'\\' {
                // escaped identifier: up to whitespace; keep text after backslash verbatim
                let st = self.i + 1;
                self.adv();
                while self.i < b.len() && !b[self.i].is_ascii_whitespace() {
                    self.adv();
                }
                if self.i == st {
                    return Err(self.err(tl, tc, "empty escaped identifier"));
                }
                return Ok(tok(Tok::Ident(&src[st..self.i])));
            }
            if c.is_ascii_alphabetic() || c == b'_' {
                // identifiers never contain a newline: advance the column directly
                let st = self.i;
                let mut j = st;
                while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_' || b[j] == b'$')
                {
                    j += 1;
                }
                self.col += (j - st) as u32;
                self.i = j;
                return Ok(tok(Tok::Ident(&src[st..j])));
            }
            if c.is_ascii_digit() || c == b'\'' {
                let st = self.i;
                while self.i < b.len() && (b[self.i].is_ascii_digit() || b[self.i] == b'_') {
                    self.adv();
                }
                if self.i < b.len() && b[self.i] == b'\'' {
                    self.adv();
                    if self.i < b.len() && (b[self.i] == b's' || b[self.i] == b'S') {
                        self.adv();
                    }
                    if self.i < b.len() && b"bBhHdDoO".contains(&b[self.i]) {
                        self.adv();
                    } else {
                        return Err(self.err(tl, tc, "malformed based number"));
                    }
                    while self.i < b.len()
                        && (b[self.i].is_ascii_alphanumeric()
                            || b[self.i] == b'_'
                            || b[self.i] == b'?')
                    {
                        self.adv();
                    }
                }
                return Ok(tok(Tok::Num(&src[st..self.i])));
            }
            return match c {
                b'(' | b')' | b'[' | b']' | b'{' | b'}' | b',' | b';' | b':' | b'.' | b'#'
                | b'=' => {
                    self.adv();
                    Ok(tok(Tok::Sym(c as char)))
                }
                _ => {
                    let ch = src[self.i..].chars().next().unwrap_or('?');
                    Err(self.err(tl, tc, format!("unexpected character '{ch}'")))
                }
            };
        }
        Ok(Token {
            tok: Tok::Eof,
            line: self.line,
            col: self.col,
        })
    }
}

/// Offsets (with line and column) just after statement-ending `;` tokens,
/// about every `chunk` bytes: each starts a run of whole module items. Skips
/// `;` inside comments, escaped identifiers and directive lines the lexer
/// ignores. The first entry is the start of the file.
pub fn statement_cuts(src: &str, chunk: usize) -> Vec<(usize, u32, u32)> {
    let mut sc = CutScanner::new(chunk);
    sc.feed(src.as_bytes());
    sc.finish()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CutState {
    Normal,
    /// A `/` was seen; the next byte decides.
    Slash,
    LineComment,
    /// Inside `/* */`; the flag: the previous byte was `*`.
    BlockComment(bool),
    /// Inside an escaped identifier (until whitespace).
    Escaped,
    /// After a backtick: the directive name so far.
    Backtick,
    /// A directive line the lexer ignores (until newline).
    DirectiveLine,
}

/// Bytes that matter to [`CutScanner`] in its normal state.
const SPECIAL: [bool; 256] = {
    let mut t = [false; 256];
    t[b'\n' as usize] = true;
    t[b';' as usize] = true;
    t[b'/' as usize] = true;
    t[b'\\' as usize] = true;
    t[b'`' as usize] = true;
    t
};

/// [`statement_cuts`] over a text given in pieces, so a file never has to be
/// held whole: feed the pieces in order, then [`CutScanner::finish`]. The
/// cuts equal those of `statement_cuts` over the concatenation, wherever the
/// pieces split it.
pub struct CutScanner {
    chunk: usize,
    cuts: Vec<(usize, u32, u32)>,
    /// Bytes consumed so far (absolute offset of the next byte).
    pos: usize,
    line: u32,
    line_start: usize,
    next: usize,
    state: CutState,
    name: [u8; 16],
    name_len: usize,
    /// A cut after a `;`, kept until a byte follows it (no cut at the end).
    pending: Option<(usize, u32, u32)>,
}

impl CutScanner {
    pub fn new(chunk: usize) -> CutScanner {
        CutScanner {
            chunk,
            cuts: vec![(0, 1, 1)],
            pos: 0,
            line: 1,
            line_start: 0,
            next: chunk,
            state: CutState::Normal,
            name: [0; 16],
            name_len: 0,
            pending: None,
        }
    }

    /// The cuts found so far, all final (a pending cut is not included).
    pub fn cuts(&self) -> &[(usize, u32, u32)] {
        &self.cuts
    }

    pub fn feed(&mut self, b: &[u8]) {
        let mut i = 0;
        while i < b.len() {
            if let Some(p) = self.pending.take() {
                self.cuts.push(p);
            }
            // runs of bytes that cannot change the state, skipped at once
            let skip = match self.state {
                CutState::Normal => b[i..].iter().position(|&c| SPECIAL[c as usize]),
                CutState::LineComment | CutState::DirectiveLine => {
                    b[i..].iter().position(|&c| c == b'\n')
                }
                _ => Some(0),
            };
            let j = skip.map_or(b.len(), |k| i + k);
            self.pos += j - i;
            i = j;
            if i == b.len() {
                break;
            }
            self.byte(b[i]);
            self.pos += 1;
            i += 1;
        }
    }

    fn newline(&mut self) {
        self.line += 1;
        self.line_start = self.pos + 1;
    }

    fn byte(&mut self, c: u8) {
        use CutState::*;
        match self.state {
            Slash => match c {
                b'/' => self.state = LineComment,
                b'*' => self.state = BlockComment(false),
                _ => {
                    self.state = Normal;
                    self.normal(c);
                }
            },
            LineComment | DirectiveLine => {
                if c == b'\n' {
                    self.state = Normal;
                    self.newline();
                }
            }
            BlockComment(star) => {
                if star && c == b'/' {
                    self.state = Normal;
                    return;
                }
                if c == b'\n' {
                    self.newline();
                }
                self.state = BlockComment(c == b'*');
            }
            Escaped => {
                if c.is_ascii_whitespace() {
                    self.state = Normal;
                    self.normal(c);
                }
            }
            Backtick => {
                if c.is_ascii_alphanumeric() || c == b'_' {
                    if self.name_len < self.name.len() {
                        self.name[self.name_len] = c;
                    }
                    self.name_len += 1;
                    return;
                }
                let n = &self.name[..self.name_len.min(self.name.len())];
                let ignored = self.name_len <= self.name.len()
                    && matches!(
                        n,
                        b"timescale" | b"celldefine" | b"endcelldefine" | b"default_nettype"
                    );
                if ignored {
                    self.state = DirectiveLine;
                    self.byte(c);
                } else {
                    self.state = Normal;
                    self.normal(c);
                }
            }
            Normal => self.normal(c),
        }
    }

    fn normal(&mut self, c: u8) {
        match c {
            b'\n' => self.newline(),
            b';' => {
                let i = self.pos + 1;
                if i >= self.next {
                    self.pending = Some((i, self.line, (i - self.line_start) as u32 + 1));
                    self.next = i + self.chunk;
                }
            }
            b'/' => self.state = CutState::Slash,
            b'\\' => self.state = CutState::Escaped,
            b'`' => {
                self.state = CutState::Backtick;
                self.name_len = 0;
            }
            _ => {}
        }
    }

    /// All cuts (an unterminated block comment simply runs to the end, as in
    /// the whole-text scan).
    pub fn finish(self) -> Vec<(usize, u32, u32)> {
        self.cuts
    }
}

#[cfg(test)]
/// Reference whole-text scan (the original), for the equivalence test.
/// Offsets (with line and column) just after statement-ending `;` tokens,
/// about every `chunk` bytes: each starts a run of whole module items. Skips
/// `;` inside comments, escaped identifiers and directive lines the lexer
/// ignores. The first entry is the start of the file.
pub(crate) fn statement_cuts_ref(src: &str, chunk: usize) -> Vec<(usize, u32, u32)> {
    let b = src.as_bytes();
    let mut cuts = vec![(0usize, 1u32, 1u32)];
    let (mut i, mut line, mut line_start) = (0usize, 1u32, 0usize);
    let mut next = chunk;
    while i < b.len() {
        match b[i] {
            b'\n' => {
                line += 1;
                i += 1;
                line_start = i;
            }
            b';' => {
                i += 1;
                if i >= next && i < b.len() {
                    cuts.push((i, line, (i - line_start) as u32 + 1));
                    next = i + chunk;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < b.len() && !(b[i] == b'*' && b.get(i + 1) == Some(&b'/')) {
                    if b[i] == b'\n' {
                        line += 1;
                        line_start = i + 1;
                    }
                    i += 1;
                }
                if i >= b.len() {
                    break;
                }
                i += 2;
            }
            b'\\' => {
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
            }
            b'`' => {
                let st = i + 1;
                i += 1;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                if matches!(
                    &b[st..i],
                    b"timescale" | b"celldefine" | b"endcelldefine" | b"default_nettype"
                ) {
                    while i < b.len() && b[i] != b'\n' {
                        i += 1;
                    }
                }
            }
            _ => i += 1,
        }
    }
    cuts
}

/// Lex the whole source (used by tests and small inputs).
pub fn lex<'a>(file: &Arc<str>, src: &'a str) -> Result<Vec<Token<'a>>, Diag> {
    let mut lx = Lexer::new(file, src);
    let mut out = Vec::new();
    loop {
        let t = lx.next_token()?;
        out.push(t);
        if t.tok == Tok::Eof {
            return Ok(out);
        }
    }
}

#[cfg(test)]
mod cut_tests {
    use super::*;

    /// Random texts rich in the bytes the scan treats specially, cut at
    /// random places: the piecewise scan must equal the whole-text scan.
    #[test]
    fn piecewise_cuts_equal_whole_text_cuts() {
        let alphabet: &[&[u8]] = &[
            b";",
            b";",
            b";",
            b"\n",
            b" ",
            b"a",
            b"/",
            b"*",
            b"//",
            b"/*",
            b"*/",
            b"\\",
            b"`",
            b"`timescale 1ns",
            b"`celldefine",
            b"`define X",
            b"`default_nettype none",
            b"x_9",
            b"\t",
            b"\r\n",
        ];
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut rnd = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for _ in 0..3000 {
            let len = rnd(200);
            let mut t = Vec::new();
            for _ in 0..len {
                t.extend_from_slice(alphabet[rnd(alphabet.len())]);
            }
            let src = String::from_utf8(t).unwrap();
            let chunk = 1 + rnd(20);
            let whole = statement_cuts_ref(&src, chunk);
            let mut sc = CutScanner::new(chunk);
            let b = src.as_bytes();
            let mut i = 0;
            while i < b.len() {
                let j = (i + 1 + rnd(9)).min(b.len());
                sc.feed(&b[i..j]);
                i = j;
            }
            assert_eq!(sc.finish(), whole, "chunk {chunk} src {src:?}");
            assert_eq!(statement_cuts(&src, chunk), whole);
        }
    }
}
