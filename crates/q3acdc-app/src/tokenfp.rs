//! Token-level fingerprint of an input file (P0-INC-03): comments removed,
//! whitespace runs collapsed to one space, trailing whitespace dropped. It is
//! computed over the text in pieces, so a netlist read piece by piece gets
//! the same fingerprint as one read whole.

use q3acdc_base::{Fingerprint, Hasher128};

/// Streaming token fingerprint. Feed the text in pieces (any split), then
/// [`TokenFp::finish`].
pub struct TokenFp {
    /// `//` and `/* */` comments (netlist, RTL, Liberty); otherwise `#`.
    slash: bool,
    in_str: bool,
    esc: bool,
    line_comment: bool,
    block: bool,
    block_star: bool,
    pend_slash: bool,
    h: Hasher128,
    /// Bytes not handed to the hasher yet: it is given whole 8-byte words
    /// until the end (a short write after a partial word would be lost).
    pend: Vec<u8>,
    /// Trailing whitespace characters not hashed yet (dropped at the end).
    hold: String,
    any: bool,
    last_space: bool,
}

impl TokenFp {
    pub fn new(slash: bool) -> TokenFp {
        TokenFp {
            slash,
            in_str: false,
            esc: false,
            line_comment: false,
            block: false,
            block_star: false,
            pend_slash: false,
            h: Hasher128::new(),
            pend: Vec::new(),
            hold: String::new(),
            any: false,
            last_space: false,
        }
    }

    fn emit(&mut self, t: &str) {
        if t.is_empty() {
            return;
        }
        self.any = true;
        self.last_space = t.ends_with(' ');
        let k = t.trim_end();
        if k.is_empty() {
            self.hold.push_str(t);
        } else {
            if !self.hold.is_empty() {
                // keep the buffer (no allocation per token)
                let mut hold = std::mem::take(&mut self.hold);
                self.write(hold.as_bytes());
                hold.clear();
                self.hold = hold;
            }
            self.write(k.as_bytes());
            self.hold.push_str(&t[k.len()..]);
        }
    }

    fn write(&mut self, b: &[u8]) {
        self.pend.extend_from_slice(b);
        if self.pend.len() >= 1 << 16 {
            let n = self.pend.len() / 8 * 8;
            self.h.write(&self.pend[..n]);
            self.pend.drain(..n);
        }
    }

    /// A byte of a string literal, copied as the char of that code (as the
    /// original byte-to-char copy did).
    fn emit_byte(&mut self, c: u8) {
        let mut buf = [0u8; 4];
        let s = (c as char).encode_utf8(&mut buf);
        self.emit(s);
    }

    pub fn feed(&mut self, s: &str) {
        let b = s.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if self.pend_slash {
                self.pend_slash = false;
                match b[i] {
                    b'/' => {
                        self.line_comment = true;
                        i += 1;
                        continue;
                    }
                    b'*' => {
                        self.block = true;
                        self.block_star = false;
                        i += 1;
                        continue;
                    }
                    _ => self.emit("/"),
                }
            }
            if self.line_comment {
                match b[i..].iter().position(|&c| c == b'\n') {
                    Some(j) => {
                        i += j;
                        self.line_comment = false;
                    }
                    None => i = b.len(),
                }
                continue;
            }
            if self.block {
                while i < b.len() {
                    let c = b[i];
                    i += 1;
                    if self.block_star && c == b'/' {
                        self.block = false;
                        break;
                    }
                    self.block_star = c == b'*';
                }
                continue;
            }
            let c = b[i];
            if self.in_str {
                self.emit_byte(c);
                if self.esc {
                    self.esc = false;
                } else if c == b'\\' {
                    self.esc = true;
                } else if c == b'"' {
                    self.in_str = false;
                }
                i += 1;
                continue;
            }
            match c {
                b'"' => {
                    self.in_str = true;
                    self.emit("\"");
                    i += 1;
                }
                b'/' if self.slash => {
                    self.pend_slash = true;
                    i += 1;
                }
                b'#' if !self.slash => {
                    self.line_comment = true;
                    i += 1;
                }
                c if c.is_ascii_whitespace() => {
                    if !self.last_space && self.any {
                        self.emit(" ");
                    }
                    i += 1;
                }
                _ => {
                    let st = i;
                    i += 1;
                    while i < b.len()
                        && !matches!(b[i], b'"' | b'/' | b'#')
                        && !b[i].is_ascii_whitespace()
                    {
                        i += 1;
                    }
                    // the run stops only at ASCII bytes: never inside a UTF-8 sequence
                    self.emit(&s[st..i]);
                }
            }
        }
    }

    pub fn finish(mut self) -> Fingerprint {
        if self.pend_slash {
            self.emit("/");
        }
        self.h.write(&self.pend);
        self.h.finish()
    }
}
