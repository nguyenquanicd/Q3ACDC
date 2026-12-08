//! Verilog lexer with an integrated token-level preprocessor
//! (`define` with arguments, `undef`, `ifdef`/`ifndef`/`elsif`/`else`/`endif`,
//! `include`). Every token keeps the location of the text it came from;
//! tokens produced by a macro carry the location of the macro use.

use q3acdc_text::{Diag, Loc};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Ident(String),
    /// `$name`
    Sys(String),
    /// Unsigned decimal digits (size or plain number), underscores removed.
    Dec(String),
    /// Based literal after `'`: (signed, base char lowercase, digits lowercase without `_`).
    Based(bool, char, String),
    /// SV fill literal `'0`, `'1`, `'x`, `'z`.
    Fill(char),
    Str(String),
    Op(&'static str),
    Eof,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub loc: Loc,
}

/// Resolves `include` names: (current file display name, include name) ->
/// (display name, text).
pub type IncludeResolver<'a> = dyn Fn(&str, &str) -> Option<(String, String)> + 'a;

#[derive(Clone, Debug)]
struct Macro {
    params: Option<Vec<(String, Option<String>)>>,
    body: String,
}

struct Src {
    file: q3acdc_text::FileName,
    text: Vec<char>,
    pos: usize,
    line: u32,
    col: u32,
    /// When set, all tokens get this location (macro expansion).
    fixed_loc: Option<Loc>,
    /// Name of the macro being expanded (recursion guard).
    macro_name: Option<String>,
}

const OPS: &[&str] = &[
    "<<<=", ">>>=", "<<<", ">>>", "===", "!==", "<<=", ">>=", "+=", "-=", "*=", "/=", "%=", "&=",
    "|=", "^=", "<=", ">=", "==", "!=", "&&", "||", "<<", ">>", "~&", "~|", "~^", "^~", "+:", "-:",
    "**", "->", "::", "++", "--", ".*", "+", "-", "*", "/", "%", "<", ">", "!", "~", "&", "|", "^",
    "?", ":", ";", ",", ".", "(", ")", "[", "]", "{", "}", "#", "@", "=",
];

pub struct Lexer<'a> {
    stack: Vec<Src>,
    macros: BTreeMap<String, Macro>,
    /// ifdef stack: (this branch active, some branch taken, parent active)
    conds: Vec<(bool, bool, bool)>,
    resolver: &'a IncludeResolver<'a>,
    pub diags: Vec<Diag>,
    depth_guard: usize,
}

fn is_id_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}
fn is_id_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$'
}

impl<'a> Lexer<'a> {
    pub fn new(
        file: &str,
        text: &str,
        defines: &[(String, String)],
        resolver: &'a IncludeResolver<'a>,
    ) -> Self {
        let mut macros = BTreeMap::new();
        for (k, v) in defines {
            macros.insert(
                k.clone(),
                Macro {
                    params: None,
                    body: v.clone(),
                },
            );
        }
        Lexer {
            stack: vec![Src {
                file: q3acdc_text::FileName::intern(file),
                text: text.chars().collect(),
                pos: 0,
                line: 1,
                col: 1,
                fixed_loc: None,
                macro_name: None,
            }],
            macros,
            conds: Vec::new(),
            resolver,
            diags: Vec::new(),
            depth_guard: 0,
        }
    }

    fn active(&self) -> bool {
        self.conds.last().map(|c| c.0 && c.2).unwrap_or(true)
    }

    fn src(&mut self) -> &mut Src {
        self.stack.last_mut().unwrap()
    }
    fn peek(&self, k: usize) -> Option<char> {
        let s = self.stack.last()?;
        s.text.get(s.pos + k).copied()
    }
    fn bump(&mut self) -> Option<char> {
        let s = self.src();
        let c = *s.text.get(s.pos)?;
        s.pos += 1;
        if c == '\n' {
            s.line += 1;
            s.col = 1;
        } else {
            s.col += 1;
        }
        Some(c)
    }
    fn loc(&self) -> Loc {
        let s = self.stack.last().unwrap();
        s.fixed_loc
            .unwrap_or_else(|| Loc::new(s.file, s.line, s.col))
    }
    fn err(&mut self, loc: Loc, msg: impl Into<String>) {
        self.diags.push(Diag::error("HDL-E01", loc, msg));
    }

    fn rest_of_line(&mut self) -> String {
        // with backslash-newline continuation; `//` comments end the line content
        let mut s = String::new();
        while let Some(c) = self.peek(0) {
            if c == '\\' && self.peek(1) == Some('\n') {
                self.bump();
                self.bump();
                s.push('\n');
                continue;
            }
            if c == '\\' && self.peek(1) == Some('\r') && self.peek(2) == Some('\n') {
                self.bump();
                self.bump();
                self.bump();
                s.push('\n');
                continue;
            }
            if c == '\n' {
                break;
            }
            if c == '/' && self.peek(1) == Some('/') {
                while let Some(c) = self.peek(0) {
                    if c == '\n' {
                        break;
                    }
                    self.bump();
                }
                break;
            }
            s.push(c);
            self.bump();
        }
        s
    }

    fn skip_ws(&mut self) {
        while let Some(c) = self.peek(0) {
            if c.is_whitespace() {
                self.bump();
            } else if c == '/' && self.peek(1) == Some('/') {
                while let Some(c) = self.peek(0) {
                    if c == '\n' {
                        break;
                    }
                    self.bump();
                }
            } else if c == '/' && self.peek(1) == Some('*') {
                let l = self.loc();
                self.bump();
                self.bump();
                loop {
                    match self.peek(0) {
                        None => {
                            self.err(l, "unterminated block comment");
                            return;
                        }
                        Some('*') if self.peek(1) == Some('/') => {
                            self.bump();
                            self.bump();
                            break;
                        }
                        _ => {
                            self.bump();
                        }
                    }
                }
            } else {
                break;
            }
        }
    }

    fn ident(&mut self) -> String {
        let mut s = String::new();
        while let Some(c) = self.peek(0) {
            if is_id_char(c) {
                s.push(c);
                self.bump();
            } else {
                break;
            }
        }
        s
    }

    fn directive(&mut self, loc: Loc) {
        let name = self.ident();
        match name.as_str() {
            "ifdef" | "ifndef" | "elsif" => {
                self.skip_inline_ws();
                let m = self.ident();
                let defined = self.macros.contains_key(&m);
                let want = if name == "ifndef" { !defined } else { defined };
                match name.as_str() {
                    "elsif" => match self.conds.last_mut() {
                        Some(c) => {
                            let take = !c.1 && want;
                            c.0 = take;
                            c.1 |= take;
                        }
                        None => self.err(loc, "`elsif without `ifdef"),
                    },
                    _ => {
                        let parent = self.active();
                        self.conds.push((want, want, parent));
                    }
                }
            }
            "else" => match self.conds.last_mut() {
                Some(c) => {
                    c.0 = !c.1;
                    c.1 = true;
                }
                None => self.err(loc, "`else without `ifdef"),
            },
            "endif" => {
                if self.conds.pop().is_none() {
                    self.err(loc, "`endif without `ifdef");
                }
            }
            _ if !self.active() => {}
            "define" => {
                self.skip_inline_ws();
                let m = self.ident();
                if m.is_empty() {
                    self.err(loc, "`define needs a name");
                    self.rest_of_line();
                    return;
                }
                let mut params = None;
                if self.peek(0) == Some('(') {
                    self.bump();
                    let mut ps = Vec::new();
                    let mut cur = String::new();
                    let mut depth = 0;
                    while let Some(c) = self.bump() {
                        match c {
                            '(' => {
                                depth += 1;
                                cur.push(c);
                            }
                            ')' if depth == 0 => break,
                            ')' => {
                                depth -= 1;
                                cur.push(c);
                            }
                            ',' if depth == 0 => {
                                ps.push(cur.clone());
                                cur.clear();
                            }
                            _ => cur.push(c),
                        }
                    }
                    if !cur.trim().is_empty() {
                        ps.push(cur);
                    }
                    params = Some(
                        ps.iter()
                            .map(|p| match p.split_once('=') {
                                Some((n, d)) => (n.trim().to_string(), Some(d.trim().to_string())),
                                None => (p.trim().to_string(), None),
                            })
                            .collect(),
                    );
                }
                let body = self.rest_of_line();
                self.macros.insert(
                    m,
                    Macro {
                        params,
                        body: body.trim().to_string(),
                    },
                );
            }
            "undef" => {
                self.skip_inline_ws();
                let m = self.ident();
                self.macros.remove(&m);
            }
            "include" => {
                self.skip_inline_ws();
                let line = self.rest_of_line();
                let t = line.trim();
                let inc = t
                    .trim_start_matches(['"', '<'])
                    .trim_end_matches(['"', '>'])
                    .to_string();
                let cur = self.stack.last().unwrap().file.to_string();
                if self.stack.len() > 64 {
                    self.err(loc, "`include nesting too deep");
                    return;
                }
                match (self.resolver)(&cur, &inc) {
                    Some((disp, text)) => self.stack.push(Src {
                        file: q3acdc_text::FileName::intern(&disp),
                        text: text.chars().collect(),
                        pos: 0,
                        line: 1,
                        col: 1,
                        fixed_loc: None,
                        macro_name: None,
                    }),
                    None => self.diags.push(
                        Diag::error("HDL-E03", loc, format!("cannot find include file '{inc}'"))
                            .with_objects(vec![inc]),
                    ),
                }
            }
            "timescale"
            | "default_nettype"
            | "resetall"
            | "celldefine"
            | "endcelldefine"
            | "pragma"
            | "line"
            | "nounconnected_drive"
            | "unconnected_drive"
            | "begin_keywords"
            | "end_keywords"
            | "protect"
            | "endprotect" => {
                self.rest_of_line();
            }
            "__FILE__" | "__LINE__" => {}
            _ => {
                // macro use
                match self.macros.get(&name).cloned() {
                    Some(m) => self.expand(&name, m, loc),
                    None => self.diags.push(
                        Diag::error("HDL-E04", loc, format!("macro '`{name}' is not defined"))
                            .with_objects(vec![name]),
                    ),
                }
            }
        }
    }

    fn skip_inline_ws(&mut self) {
        while let Some(c) = self.peek(0) {
            if c == ' ' || c == '\t' {
                self.bump();
            } else {
                break;
            }
        }
    }

    fn expand(&mut self, name: &str, m: Macro, loc: Loc) {
        if self
            .stack
            .iter()
            .any(|s| s.macro_name.as_deref() == Some(name))
            || self.depth_guard > 10_000
        {
            self.err(loc, format!("recursive expansion of macro '`{name}'"));
            return;
        }
        self.depth_guard += 1;
        let mut body = m.body.clone();
        if let Some(params) = &m.params {
            // read actual arguments
            let save = self.loc();
            let mut j = 0;
            while matches!(self.peek(j), Some(' ' | '\t' | '\n' | '\r')) {
                j += 1;
            }
            if self.peek(j) != Some('(') {
                self.err(save, format!("macro '`{name}' needs arguments"));
                return;
            }
            for _ in 0..=j {
                self.bump();
            }
            let mut args = Vec::new();
            let mut cur = String::new();
            let mut depth = 0;
            loop {
                let Some(c) = self.bump() else {
                    self.err(loc, format!("unterminated arguments of macro '`{name}'"));
                    return;
                };
                match c {
                    '(' | '[' | '{' => {
                        depth += 1;
                        cur.push(c);
                    }
                    ')' if depth == 0 => {
                        args.push(cur.trim().to_string());
                        break;
                    }
                    ')' | ']' | '}' => {
                        depth -= 1;
                        cur.push(c);
                    }
                    ',' if depth == 0 => {
                        args.push(cur.trim().to_string());
                        cur.clear();
                    }
                    _ => cur.push(c),
                }
            }
            if args.len() == 1 && args[0].is_empty() && params.is_empty() {
                args.clear();
            }
            // substitute parameter names (whole identifiers only)
            let mut out = String::new();
            let chars: Vec<char> = body.chars().collect();
            let mut i = 0;
            while i < chars.len() {
                if is_id_start(chars[i]) {
                    let st = i;
                    while i < chars.len() && is_id_char(chars[i]) {
                        i += 1;
                    }
                    let w: String = chars[st..i].iter().collect();
                    match params.iter().position(|p| p.0 == w) {
                        Some(k) => {
                            let a = args
                                .get(k)
                                .filter(|a| !a.is_empty())
                                .cloned()
                                .or_else(|| params[k].1.clone())
                                .unwrap_or_default();
                            out.push_str(&a);
                        }
                        None => out.push_str(&w),
                    }
                } else if chars[i] == '`' && chars.get(i + 1) == Some(&'`') {
                    i += 2; // token pasting
                } else {
                    out.push(chars[i]);
                    i += 1;
                }
            }
            body = out;
        }
        let file = self.stack.last().unwrap().file;
        self.stack.push(Src {
            file,
            text: body.chars().collect(),
            pos: 0,
            line: 1,
            col: 1,
            fixed_loc: Some(loc),
            macro_name: Some(name.to_string()),
        });
    }

    fn number_digits(&mut self) -> String {
        let mut s = String::new();
        while let Some(c) = self.peek(0) {
            if c.is_ascii_alphanumeric() || c == '_' || c == '?' {
                if c != '_' {
                    s.push(c.to_ascii_lowercase());
                }
                self.bump();
            } else {
                break;
            }
        }
        s
    }

    /// Next token, or `None` at the end of all input.
    pub fn next_token(&mut self) -> Token {
        loop {
            self.skip_ws();
            if self.peek(0).is_none() {
                if self.stack.len() > 1 {
                    self.stack.pop();
                    continue;
                }
                if !self.conds.is_empty() {
                    let l = self.loc();
                    self.err(l, "missing `endif");
                    self.conds.clear();
                }
                return Token {
                    tok: Tok::Eof,
                    loc: self.loc(),
                };
            }
            let loc = self.loc();
            let c = self.peek(0).unwrap();
            if c == '`' {
                self.bump();
                self.directive(loc);
                continue;
            }
            if !self.active() {
                // skip everything except directives
                if c == '"' {
                    self.bump();
                    while let Some(c) = self.bump() {
                        if c == '"' || c == '\n' {
                            break;
                        }
                    }
                } else {
                    self.bump();
                }
                continue;
            }
            let tok = if is_id_start(c) {
                Tok::Ident(self.ident())
            } else if c == '\\' {
                self.bump();
                let mut s = String::new();
                while let Some(c) = self.peek(0) {
                    if c.is_whitespace() {
                        break;
                    }
                    s.push(c);
                    self.bump();
                }
                if s.is_empty() {
                    self.err(loc, "empty escaped identifier");
                    continue;
                }
                Tok::Ident(s)
            } else if c == '$' && self.peek(1).is_some_and(is_id_start) {
                self.bump();
                Tok::Sys(self.ident())
            } else if c.is_ascii_digit() {
                let mut s = String::new();
                let mut real = false;
                while let Some(c) = self.peek(0) {
                    if c.is_ascii_digit() || c == '_' {
                        if c != '_' {
                            s.push(c);
                        }
                        self.bump();
                    } else if c == '.' && self.peek(1).is_some_and(|d| d.is_ascii_digit()) {
                        real = true;
                        s.push(c);
                        self.bump();
                    } else if (c == 'e' || c == 'E') && real {
                        s.push(c);
                        self.bump();
                        if let Some(sg @ ('+' | '-')) = self.peek(0) {
                            s.push(sg);
                            self.bump();
                        }
                    } else {
                        break;
                    }
                }
                if real {
                    // reals only appear in delays / timescales we ignore: keep integer part
                    Tok::Dec(s.split('.').next().unwrap_or("0").to_string())
                } else {
                    Tok::Dec(s)
                }
            } else if c == '\'' {
                self.bump();
                match self.peek(0) {
                    Some(b @ ('0' | '1' | 'x' | 'X' | 'z' | 'Z'))
                        if !self.peek(1).is_some_and(|d| d.is_ascii_alphanumeric()) =>
                    {
                        self.bump();
                        Tok::Fill(b.to_ascii_lowercase())
                    }
                    _ => {
                        let mut signed = false;
                        if matches!(self.peek(0), Some('s' | 'S')) {
                            signed = true;
                            self.bump();
                        }
                        match self.peek(0) {
                            Some(b @ ('b' | 'B' | 'o' | 'O' | 'd' | 'D' | 'h' | 'H')) => {
                                self.bump();
                                self.skip_inline_ws();
                                let d = self.number_digits();
                                Tok::Based(signed, b.to_ascii_lowercase(), d)
                            }
                            _ => Tok::Op("'"),
                        }
                    }
                }
            } else if c == '"' {
                self.bump();
                let mut s = String::new();
                loop {
                    match self.bump() {
                        None | Some('\n') => {
                            self.err(loc, "unterminated string");
                            break;
                        }
                        Some('"') => break,
                        Some('\\') => {
                            if let Some(e) = self.bump() {
                                s.push(match e {
                                    'n' => '\n',
                                    't' => '\t',
                                    o => o,
                                });
                            }
                        }
                        Some(o) => s.push(o),
                    }
                }
                Tok::Str(s)
            } else {
                let rest: String = (0..4).filter_map(|k| self.peek(k)).collect();
                match OPS.iter().find(|o| rest.starts_with(**o)) {
                    Some(op) => {
                        for _ in 0..op.len() {
                            self.bump();
                        }
                        Tok::Op(op)
                    }
                    None => {
                        self.bump();
                        self.err(loc, format!("unexpected character '{c}'"));
                        continue;
                    }
                }
            };
            return Token { tok, loc };
        }
    }
}

/// Lex a whole file (with preprocessing) into a token vector ending in `Eof`.
pub fn lex_file(
    file: &str,
    text: &str,
    defines: &[(String, String)],
    resolver: &IncludeResolver,
) -> (Vec<Token>, Vec<Diag>) {
    let mut lx = Lexer::new(file, text, defines, resolver);
    let mut out = Vec::new();
    loop {
        let t = lx.next_token();
        let eof = t.tok == Tok::Eof;
        out.push(t);
        if eof {
            break;
        }
    }
    (out, lx.diags)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(src: &str) -> Vec<Tok> {
        let r = |_: &str, n: &str| {
            if n == "inc.vh" {
                Some(("inc.vh".to_string(), "`define W 4\n".to_string()))
            } else {
                None
            }
        };
        let (t, d) = lex_file("t.v", src, &[], &r);
        assert!(d.is_empty(), "{d:?}");
        t.into_iter().map(|t| t.tok).collect()
    }

    #[test]
    fn basic_tokens() {
        let t = toks("module m; assign a = 8'hF_f + 'b1 <= \\esc[0] ; endmodule");
        assert!(t.contains(&Tok::Based(false, 'h', "ff".into())));
        assert!(t.contains(&Tok::Ident("esc[0]".into())));
        assert!(t.contains(&Tok::Op("<=")));
    }

    #[test]
    fn macros_and_conditionals() {
        let t = toks(
            "`include \"inc.vh\"\n`define ADD(a,b) (a+b)\n`ifdef W x = `W; `else y; `endif z = `ADD(1, 2);",
        );
        let s: Vec<String> = t.iter().map(|t| format!("{t:?}")).collect();
        let joined = s.join(" ");
        assert!(joined.contains("Ident(\"x\")"));
        assert!(!joined.contains("Ident(\"y\")"));
        assert!(joined.contains("Dec(\"4\")"));
        assert!(joined.contains("Op(\"+\")"));
    }
}
