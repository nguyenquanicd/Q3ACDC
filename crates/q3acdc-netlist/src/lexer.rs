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
