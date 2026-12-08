//! Liberty subset reader (spec §5): only what is needed to classify cells.

use crate::ast::Dir;
use q3acdc_text::{Diag, Loc};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum LExpr {
    Const(bool),
    Var(String),
    Not(Box<LExpr>),
    And(Vec<LExpr>),
    Or(Vec<LExpr>),
    Xor(Box<LExpr>, Box<LExpr>),
}

impl LExpr {
    /// `Some((name, inverted))` when the expression is a single (possibly negated) variable.
    pub fn as_literal(&self) -> Option<(&str, bool)> {
        match self {
            LExpr::Var(v) => Some((v, false)),
            LExpr::Not(e) => match &**e {
                LExpr::Var(v) => Some((v, true)),
                LExpr::Not(e2) => e2.as_literal(),
                _ => None,
            },
            _ => None,
        }
    }
    pub fn vars(&self, out: &mut Vec<String>) {
        match self {
            LExpr::Const(_) => {}
            LExpr::Var(v) => {
                if !out.contains(v) {
                    out.push(v.clone())
                }
            }
            LExpr::Not(e) => e.vars(out),
            LExpr::And(v) | LExpr::Or(v) => v.iter().for_each(|e| e.vars(out)),
            LExpr::Xor(a, b) => {
                a.vars(out);
                b.vars(out)
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct LibPin {
    pub name: String,
    pub dir: Dir,
    pub is_clock: bool,
    pub function: Option<LExpr>,
}

#[derive(Clone, Debug)]
pub enum LibKind {
    Comb,
    Ff {
        iq: String,
        iqn: String,
        clocked_on: LExpr,
        next_state: LExpr,
        clear: Option<LExpr>,
        preset: Option<LExpr>,
    },
    Latch {
        iq: String,
        iqn: String,
        enable: LExpr,
        data_in: LExpr,
        clear: Option<LExpr>,
        preset: Option<LExpr>,
    },
    Icg {
        ck: String,
        en: String,
        te: Option<String>,
        gck: String,
    },
    Blackbox(String),
}

#[derive(Clone, Debug)]
pub struct LibCell {
    pub name: String,
    pub pins: Vec<LibPin>,
    pub kind: LibKind,
    pub loc: Loc,
}

impl LibCell {
    pub fn pin(&self, n: &str) -> Option<&LibPin> {
        self.pins.iter().find(|p| p.name == n)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Library {
    pub cells: BTreeMap<String, LibCell>,
}

// ---------------------------------------------------------------- generic syntax

#[derive(Debug)]
struct Group {
    name: String,
    args: Vec<String>,
    attrs: Vec<(String, Vec<String>, Loc)>,
    groups: Vec<Group>,
    loc: Loc,
}

impl Group {
    fn attr(&self, k: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|a| a.0 == k)
            .and_then(|a| a.1.first())
            .map(|s| s.as_str())
    }
}

struct Lx<'a> {
    file: q3acdc_text::FileName,
    b: &'a [u8],
    s: &'a str,
    i: usize,
    line: u32,
    col: u32,
}

#[derive(Debug, Clone, PartialEq)]
enum LT {
    Word(String),
    Str(String),
    Sym(char),
    Eof,
}

impl<'a> Lx<'a> {
    fn loc(&self) -> Loc {
        Loc::new(self.file, self.line, self.col)
    }
    fn bump(&mut self) {
        if self.b[self.i] == b'\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        self.i += 1;
    }
    fn next(&mut self) -> Result<(LT, Loc), Diag> {
        loop {
            while self.i < self.b.len() && (self.b[self.i].is_ascii_whitespace()) {
                self.bump();
            }
            if self.i + 1 < self.b.len()
                && self.b[self.i] == b'\\'
                && (self.b[self.i + 1] == b'\n' || self.b[self.i + 1] == b'\r')
            {
                self.bump();
                continue;
            }
            if self.i + 1 < self.b.len() && self.b[self.i] == b'/' && self.b[self.i + 1] == b'*' {
                let l = self.loc();
                self.bump();
                self.bump();
                while !(self.i + 1 >= self.b.len()
                    || (self.b[self.i] == b'*' && self.b[self.i + 1] == b'/'))
                {
                    self.bump();
                }
                if self.i + 1 >= self.b.len() {
                    return Err(Diag::error("LIB-E01", l, "unterminated comment"));
                }
                self.bump();
                self.bump();
                continue;
            }
            if self.i + 1 < self.b.len() && self.b[self.i] == b'/' && self.b[self.i + 1] == b'/' {
                while self.i < self.b.len() && self.b[self.i] != b'\n' {
                    self.bump();
                }
                continue;
            }
            break;
        }
        let l = self.loc();
        if self.i >= self.b.len() {
            return Ok((LT::Eof, l));
        }
        let c = self.b[self.i];
        if c == b'"' {
            self.bump();
            let st = self.i;
            while self.i < self.b.len() && self.b[self.i] != b'"' {
                if self.b[self.i] == b'\\' && self.i + 1 < self.b.len() {
                    self.bump();
                }
                self.bump();
            }
            if self.i >= self.b.len() {
                return Err(Diag::error("LIB-E01", l, "unterminated string"));
            }
            let s = self.s[st..self.i].replace("\\\n", "").replace("\\\r\n", "");
            self.bump();
            return Ok((LT::Str(s), l));
        }
        if matches!(c, b'(' | b')' | b'{' | b'}' | b':' | b';' | b',') {
            self.bump();
            return Ok((LT::Sym(c as char), l));
        }
        let st = self.i;
        while self.i < self.b.len() {
            let c = self.b[self.i];
            if c.is_ascii_whitespace()
                || matches!(c, b'(' | b')' | b'{' | b'}' | b':' | b';' | b',' | b'"')
            {
                break;
            }
            self.bump();
        }
        if self.i == st {
            return Err(Diag::error(
                "LIB-E01",
                l,
                format!("unexpected character '{}'", c as char),
            ));
        }
        Ok((LT::Word(self.s[st..self.i].to_string()), l))
    }
}

struct LP<'a> {
    lx: Lx<'a>,
    cur: (LT, Loc),
}

impl<'a> LP<'a> {
    fn adv(&mut self) -> Result<(), Diag> {
        self.cur = self.lx.next()?;
        Ok(())
    }
    fn err<T>(&self, m: impl Into<String>) -> Result<T, Diag> {
        Err(Diag::error("LIB-E01", self.cur.1, m))
    }
    fn word(&mut self) -> Result<String, Diag> {
        match self.cur.0.clone() {
            LT::Word(w) | LT::Str(w) => {
                self.adv()?;
                Ok(w)
            }
            t => self.err(format!("expected name, found {t:?}")),
        }
    }
    /// statement := name ( '(' args ')' ( '{' body '}' | ';'? ) | ':' value ';'? )
    fn group_body(&mut self, g: &mut Group) -> Result<(), Diag> {
        loop {
            match &self.cur.0 {
                LT::Sym('}') => {
                    self.adv()?;
                    return Ok(());
                }
                LT::Eof => return self.err("unexpected end of file, missing '}'"),
                _ => {}
            }
            let loc = self.cur.1;
            let name = self.word()?;
            match &self.cur.0 {
                LT::Sym(':') => {
                    self.adv()?;
                    let mut vals = Vec::new();
                    while !matches!(self.cur.0, LT::Sym(';') | LT::Sym('}') | LT::Eof) {
                        vals.push(self.word()?);
                        // values on next line without ';' end the attribute
                        if matches!(self.cur.0, LT::Word(_)) && self.cur.1.line != loc.line {
                            break;
                        }
                    }
                    if matches!(self.cur.0, LT::Sym(';')) {
                        self.adv()?;
                    }
                    g.attrs.push((name, vec![vals.join(" ")], loc));
                }
                LT::Sym('(') => {
                    self.adv()?;
                    let mut args = Vec::new();
                    while !matches!(self.cur.0, LT::Sym(')')) {
                        if matches!(self.cur.0, LT::Eof) {
                            return self.err("missing ')'");
                        }
                        if matches!(self.cur.0, LT::Sym(',')) {
                            self.adv()?;
                            continue;
                        }
                        args.push(self.word()?);
                    }
                    self.adv()?;
                    if matches!(self.cur.0, LT::Sym('{')) {
                        self.adv()?;
                        let mut sub = Group {
                            name,
                            args,
                            attrs: Vec::new(),
                            groups: Vec::new(),
                            loc,
                        };
                        self.group_body(&mut sub)?;
                        g.groups.push(sub);
                    } else {
                        if matches!(self.cur.0, LT::Sym(';')) {
                            self.adv()?;
                        }
                        g.attrs.push((name, args, loc));
                    }
                }
                t => return self.err(format!("expected ':' or '(' after '{name}', found {t:?}")),
            }
        }
    }
}

fn parse_groups(file: &Arc<str>, src: &str) -> Result<Vec<Group>, Diag> {
    let lx = Lx {
        file: file.into(),
        b: src.as_bytes(),
        s: src,
        i: 0,
        line: 1,
        col: 1,
    };
    let mut p = LP {
        lx,
        cur: (LT::Eof, Loc::none()),
    };
    p.adv()?;
    let mut root = Group {
        name: String::new(),
        args: Vec::new(),
        attrs: Vec::new(),
        groups: Vec::new(),
        loc: Loc::none(),
    };
    loop {
        if matches!(p.cur.0, LT::Eof) {
            break;
        }
        // emulate body parse until EOF
        let loc = p.cur.1;
        let name = p.word()?;
        if !matches!(p.cur.0, LT::Sym('(')) {
            return p.err("expected '(' after top-level group name");
        }
        p.adv()?;
        let mut args = Vec::new();
        while !matches!(p.cur.0, LT::Sym(')')) {
            if matches!(p.cur.0, LT::Eof) {
                return p.err("missing ')'");
            }
            if matches!(p.cur.0, LT::Sym(',')) {
                p.adv()?;
                continue;
            }
            args.push(p.word()?);
        }
        p.adv()?;
        if !matches!(p.cur.0, LT::Sym('{')) {
            return p.err("expected '{'");
        }
        p.adv()?;
        let mut g = Group {
            name,
            args,
            attrs: Vec::new(),
            groups: Vec::new(),
            loc,
        };
        p.group_body(&mut g)?;
        root.groups.push(g);
    }
    Ok(root.groups)
}

// ---------------------------------------------------------------- function expressions

/// Parse a Liberty boolean function: `!`/`'` NOT, `&`/`*`/juxtaposition AND,
/// `|`/`+` OR, `^` XOR, parentheses, constants 0/1.
pub fn parse_function(s: &str) -> Result<LExpr, String> {
    let toks = tokenize_fn(s)?;
    let mut i = 0;
    let e = fn_or(&toks, &mut i)?;
    if i != toks.len() {
        return Err(format!("unexpected token in function '{s}'"));
    }
    Ok(e)
}

#[derive(Debug, Clone, PartialEq)]
enum FT {
    Id(String),
    Op(char),
}

fn tokenize_fn(s: &str) -> Result<Vec<FT>, String> {
    let mut out = Vec::new();
    let cs: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if "!'&*|+^()".contains(c) {
            out.push(FT::Op(c));
            i += 1;
            continue;
        }
        if c.is_alphanumeric() || c == '_' || c == '[' || c == ']' || c == '.' {
            let st = i;
            while i < cs.len() && (cs[i].is_alphanumeric() || "_[].".contains(cs[i])) {
                i += 1;
            }
            out.push(FT::Id(cs[st..i].iter().collect()));
            continue;
        }
        return Err(format!("bad character '{c}' in function"));
    }
    Ok(out)
}

fn fn_or(t: &[FT], i: &mut usize) -> Result<LExpr, String> {
    let mut v = vec![fn_xor(t, i)?];
    while *i < t.len() && (t[*i] == FT::Op('|') || t[*i] == FT::Op('+')) {
        *i += 1;
        v.push(fn_xor(t, i)?);
    }
    Ok(if v.len() == 1 {
        v.pop().unwrap()
    } else {
        LExpr::Or(v)
    })
}

fn fn_xor(t: &[FT], i: &mut usize) -> Result<LExpr, String> {
    let mut e = fn_and(t, i)?;
    while *i < t.len() && t[*i] == FT::Op('^') {
        *i += 1;
        let r = fn_and(t, i)?;
        e = LExpr::Xor(Box::new(e), Box::new(r));
    }
    Ok(e)
}

fn fn_and(t: &[FT], i: &mut usize) -> Result<LExpr, String> {
    let mut v = vec![fn_unary(t, i)?];
    loop {
        if *i < t.len() && (t[*i] == FT::Op('&') || t[*i] == FT::Op('*')) {
            *i += 1;
            v.push(fn_unary(t, i)?);
        } else if *i < t.len() && matches!(t[*i], FT::Id(_) | FT::Op('(') | FT::Op('!')) {
            v.push(fn_unary(t, i)?); // juxtaposition
        } else {
            break;
        }
    }
    Ok(if v.len() == 1 {
        v.pop().unwrap()
    } else {
        LExpr::And(v)
    })
}

fn fn_unary(t: &[FT], i: &mut usize) -> Result<LExpr, String> {
    if *i >= t.len() {
        return Err("unexpected end of function".into());
    }
    let mut e = match &t[*i] {
        FT::Op('!') => {
            *i += 1;
            LExpr::Not(Box::new(fn_unary(t, i)?))
        }
        FT::Op('(') => {
            *i += 1;
            let e = fn_or(t, i)?;
            if *i >= t.len() || t[*i] != FT::Op(')') {
                return Err("missing ')' in function".into());
            }
            *i += 1;
            e
        }
        FT::Id(s) => {
            *i += 1;
            match s.as_str() {
                "0" => LExpr::Const(false),
                "1" => LExpr::Const(true),
                _ => LExpr::Var(s.clone()),
            }
        }
        FT::Op(c) => return Err(format!("unexpected '{c}' in function")),
    };
    while *i < t.len() && t[*i] == FT::Op('\'') {
        *i += 1;
        e = LExpr::Not(Box::new(e));
    }
    Ok(e)
}

// ---------------------------------------------------------------- semantic extraction

pub fn parse_liberty(file: &Arc<str>, src: &str, lib: &mut Library) -> Vec<Diag> {
    let mut diags = Vec::new();
    let groups = match parse_groups(file, src) {
        Ok(g) => g,
        Err(d) => return vec![d],
    };
    for lg in groups.iter().filter(|g| g.name == "library") {
        for cg in lg.groups.iter().filter(|g| g.name == "cell") {
            let Some(name) = cg.args.first().cloned() else {
                continue;
            };
            match extract_cell(cg, &name) {
                Ok((cell, warn)) => {
                    if let Some(w) = warn {
                        diags.push(
                            Diag::warning("LIB-W02", cg.loc, w).with_objects(vec![name.clone()]),
                        );
                    }
                    match lib.cells.entry(name) {
                        std::collections::btree_map::Entry::Occupied(e) => {
                            let name = e.key();
                            diags.push(
                                Diag::warning(
                                    "LIB-W03",
                                    cg.loc,
                                    format!("cell '{name}' already defined; first definition kept"),
                                )
                                .with_objects(vec![name.clone()]),
                            );
                        }
                        std::collections::btree_map::Entry::Vacant(e) => {
                            e.insert(cell);
                        }
                    }
                }
                Err(d) => diags.push(d),
            }
        }
    }
    diags
}

fn extract_cell(cg: &Group, name: &str) -> Result<(LibCell, Option<String>), Diag> {
    let mut pins = Vec::new();
    let mut warn = None;
    let mut cg_roles: BTreeMap<String, String> = BTreeMap::new();
    for pg in &cg.groups {
        match pg.name.as_str() {
            "pin" => {
                for pname in &pg.args {
                    let dir = match pg.attr("direction") {
                        Some("input") => Dir::Input,
                        Some("output") => Dir::Output,
                        Some("inout") => Dir::Inout,
                        _ => Dir::Input,
                    };
                    let function = match pg.attr("function") {
                        Some(f) => {
                            Some(parse_function(f).map_err(|e| Diag::error("LIB-E01", pg.loc, e))?)
                        }
                        None => None,
                    };
                    for role in [
                        "clock_gate_enable_pin",
                        "clock_gate_test_pin",
                        "clock_gate_clock_pin",
                        "clock_gate_out_pin",
                    ] {
                        if pg.attr(role) == Some("true") {
                            cg_roles.insert(role.to_string(), pname.clone());
                        }
                    }
                    pins.push(LibPin {
                        name: pname.clone(),
                        dir,
                        is_clock: pg.attr("clock") == Some("true"),
                        function,
                    });
                }
            }
            "bus" | "bundle" => {
                warn = Some(format!(
                    "cell '{name}' uses bus/bundle pins, not supported in P0; treated as blackbox"
                ))
            }
            "statetable" => {
                warn = Some(format!(
                    "cell '{name}' uses statetable, not supported in P0; treated as blackbox"
                ))
            }
            _ => {}
        }
    }
    let f = |g: &Group, k: &str| -> Result<Option<LExpr>, Diag> {
        match g.attr(k) {
            Some(s) => parse_function(s)
                .map(Some)
                .map_err(|e| Diag::error("LIB-E01", g.loc, e)),
            None => Ok(None),
        }
    };
    let mut kind = LibKind::Comb;
    if let Some(w) = &warn {
        kind = LibKind::Blackbox(w.clone());
    } else if cg.attr("clock_gating_integrated_cell").is_some() {
        let get = |r: &str| cg_roles.get(r).cloned();
        match (
            get("clock_gate_clock_pin"),
            get("clock_gate_enable_pin"),
            get("clock_gate_out_pin"),
        ) {
            (Some(ck), Some(en), Some(gck)) => {
                kind = LibKind::Icg {
                    ck,
                    en,
                    te: get("clock_gate_test_pin"),
                    gck,
                }
            }
            _ => {
                warn = Some(format!(
                    "ICG cell '{name}' lacks clock_gate_* pin roles; treated as blackbox"
                ));
                kind = LibKind::Blackbox(warn.clone().unwrap());
            }
        }
    } else if let Some(ff) = cg
        .groups
        .iter()
        .find(|g| g.name == "ff" || g.name == "ff_bank")
    {
        let iq = ff.args.first().cloned().unwrap_or_else(|| "IQ".into());
        let iqn = ff.args.get(1).cloned().unwrap_or_else(|| "IQN".into());
        let (Some(clocked_on), Some(next_state)) = (f(ff, "clocked_on")?, f(ff, "next_state")?)
        else {
            return Err(Diag::error(
                "LIB-E01",
                ff.loc,
                format!("ff of cell '{name}' needs clocked_on and next_state"),
            ));
        };
        kind = LibKind::Ff {
            iq,
            iqn,
            clocked_on,
            next_state,
            clear: f(ff, "clear")?,
            preset: f(ff, "preset")?,
        };
    } else if let Some(la) = cg.groups.iter().find(|g| g.name == "latch") {
        let iq = la.args.first().cloned().unwrap_or_else(|| "IQ".into());
        let iqn = la.args.get(1).cloned().unwrap_or_else(|| "IQN".into());
        let (Some(enable), Some(data_in)) = (f(la, "enable")?, f(la, "data_in")?) else {
            return Err(Diag::error(
                "LIB-E01",
                la.loc,
                format!("latch of cell '{name}' needs enable and data_in"),
            ));
        };
        kind = LibKind::Latch {
            iq,
            iqn,
            enable,
            data_in,
            clear: f(la, "clear")?,
            preset: f(la, "preset")?,
        };
    }
    Ok((
        LibCell {
            name: name.to_string(),
            pins,
            kind,
            loc: cg.loc,
        },
        warn,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn functions() {
        assert_eq!(
            parse_function("!A").unwrap().as_literal(),
            Some(("A", true))
        );
        assert_eq!(
            parse_function("A'").unwrap().as_literal(),
            Some(("A", true))
        );
        assert!(matches!(parse_function("A B + C").unwrap(), LExpr::Or(_)));
    }
    #[test]
    fn cells() {
        let src = r#"
library(demo) {
  /* comment */
  cell(DFFRX1) {
    area : 5.0;
    ff(IQ, IQN) { clocked_on : "CK"; next_state : "D"; clear : "!RN"; }
    pin(CK) { direction : input; clock : true; }
    pin(D) { direction : input; }
    pin(RN) { direction : input; }
    pin(Q) { direction : output; function : "IQ"; }
  }
  cell(AND2X1) {
    pin(A) { direction : input; } pin(B) { direction : input; }
    pin(Y) { direction : output; function : "(A & B)"; }
  }
}
"#;
        let mut lib = Library::default();
        let d = parse_liberty(&Arc::from("l.lib"), src, &mut lib);
        assert!(d.is_empty(), "{d:?}");
        assert!(matches!(lib.cells["DFFRX1"].kind, LibKind::Ff { .. }));
        assert!(matches!(lib.cells["AND2X1"].kind, LibKind::Comb));
    }
}
