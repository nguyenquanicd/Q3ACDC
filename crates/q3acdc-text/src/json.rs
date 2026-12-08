//! Minimal JSON value, deterministic writer (RFC 8259 escaping, `\n`, fixed
//! key order as inserted) and a small reader for test fixtures.

use std::collections::BTreeMap;
use std::fmt::Write as _;

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Int(i64),
    /// Number already formatted by the caller (fixed decimals keep output deterministic).
    Num(String),
    Str(String),
    Arr(Vec<Json>),
    /// Ordered object: keys keep insertion order.
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn obj() -> Json {
        Json::Obj(Vec::new())
    }
    pub fn push(&mut self, k: &str, v: impl Into<Json>) -> &mut Json {
        if let Json::Obj(v0) = self {
            v0.push((k.to_string(), v.into()));
        }
        self
    }
    pub fn with(mut self, k: &str, v: impl Into<Json>) -> Json {
        self.push(k, v);
        self
    }
    pub fn get(&self, k: &str) -> Option<&Json> {
        match self {
            Json::Obj(v) => v.iter().find(|(kk, _)| kk == k).map(|(_, v)| v),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_arr(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(a) => Some(a),
            _ => None,
        }
    }
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Json::Int(i) => Some(*i),
            _ => None,
        }
    }

    pub fn to_pretty(&self) -> String {
        let mut s = String::new();
        write_value(&mut s, self, 0);
        s.push('\n');
        s
    }
}

impl From<&str> for Json {
    fn from(s: &str) -> Json {
        Json::Str(s.to_string())
    }
}
impl From<String> for Json {
    fn from(s: String) -> Json {
        Json::Str(s)
    }
}
impl From<&String> for Json {
    fn from(s: &String) -> Json {
        Json::Str(s.clone())
    }
}
impl From<bool> for Json {
    fn from(b: bool) -> Json {
        Json::Bool(b)
    }
}
impl From<i64> for Json {
    fn from(i: i64) -> Json {
        Json::Int(i)
    }
}
impl From<u64> for Json {
    fn from(i: u64) -> Json {
        Json::Int(i as i64)
    }
}
impl From<usize> for Json {
    fn from(i: usize) -> Json {
        Json::Int(i as i64)
    }
}
impl From<u32> for Json {
    fn from(i: u32) -> Json {
        Json::Int(i as i64)
    }
}
impl From<Vec<Json>> for Json {
    fn from(v: Vec<Json>) -> Json {
        Json::Arr(v)
    }
}
impl From<Vec<String>> for Json {
    fn from(v: Vec<String>) -> Json {
        Json::Arr(v.into_iter().map(Json::Str).collect())
    }
}
impl From<BTreeMap<String, Json>> for Json {
    fn from(m: BTreeMap<String, Json>) -> Json {
        Json::Obj(m.into_iter().collect())
    }
}

pub fn escape(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn indent(out: &mut String, n: usize) {
    for _ in 0..n {
        out.push_str("  ");
    }
}

fn is_scalar_array(a: &[Json]) -> bool {
    a.iter().all(|v| !matches!(v, Json::Arr(_) | Json::Obj(_)))
}

fn write_value(out: &mut String, v: &Json, lvl: usize) {
    match v {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Int(i) => {
            let _ = write!(out, "{i}");
        }
        Json::Num(s) => out.push_str(s),
        Json::Str(s) => escape(out, s),
        Json::Arr(a) => {
            if a.is_empty() {
                out.push_str("[]");
            } else if is_scalar_array(a) {
                out.push('[');
                for (i, x) in a.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    write_value(out, x, lvl);
                }
                out.push(']');
            } else {
                out.push_str("[\n");
                for (i, x) in a.iter().enumerate() {
                    indent(out, lvl + 1);
                    write_value(out, x, lvl + 1);
                    if i + 1 < a.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                indent(out, lvl);
                out.push(']');
            }
        }
        Json::Obj(o) => {
            if o.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{\n");
            for (i, (k, x)) in o.iter().enumerate() {
                indent(out, lvl + 1);
                escape(out, k);
                out.push_str(": ");
                write_value(out, x, lvl + 1);
                if i + 1 < o.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            indent(out, lvl);
            out.push('}');
        }
    }
}

/// Parse a JSON document. Integers become `Int`; numbers with a fraction or an
/// exponent become `Num` holding their text as written.
pub fn parse(src: &str) -> Result<Json, String> {
    let mut p = Parser {
        s: src.as_bytes(),
        i: 0,
    };
    let v = p.value()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(format!("trailing data at byte {}", p.i));
    }
    Ok(v)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\n' | b'\r' | b'\t') {
            self.i += 1;
        }
    }
    fn err<T>(&self, m: &str) -> Result<T, String> {
        Err(format!("{m} at byte {}", self.i))
    }
    fn lit(&mut self, l: &str, v: Json) -> Result<Json, String> {
        if self.s[self.i..].starts_with(l.as_bytes()) {
            self.i += l.len();
            Ok(v)
        } else {
            self.err("bad literal")
        }
    }
    fn value(&mut self) -> Result<Json, String> {
        self.ws();
        if self.i >= self.s.len() {
            return self.err("unexpected end");
        }
        match self.s[self.i] {
            b'{' => {
                self.i += 1;
                let mut o = Vec::new();
                self.ws();
                if self.i < self.s.len() && self.s[self.i] == b'}' {
                    self.i += 1;
                    return Ok(Json::Obj(o));
                }
                loop {
                    self.ws();
                    let k = self.string()?;
                    self.ws();
                    if self.i >= self.s.len() || self.s[self.i] != b':' {
                        return self.err("expected ':'");
                    }
                    self.i += 1;
                    let v = self.value()?;
                    o.push((k, v));
                    self.ws();
                    match self.s.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(Json::Obj(o));
                        }
                        _ => return self.err("expected ',' or '}'"),
                    }
                }
            }
            b'[' => {
                self.i += 1;
                let mut a = Vec::new();
                self.ws();
                if self.i < self.s.len() && self.s[self.i] == b']' {
                    self.i += 1;
                    return Ok(Json::Arr(a));
                }
                loop {
                    a.push(self.value()?);
                    self.ws();
                    match self.s.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return Ok(Json::Arr(a));
                        }
                        _ => return self.err("expected ',' or ']'"),
                    }
                }
            }
            b'"' => Ok(Json::Str(self.string()?)),
            b't' => self.lit("true", Json::Bool(true)),
            b'f' => self.lit("false", Json::Bool(false)),
            b'n' => self.lit("null", Json::Null),
            b'-' | b'0'..=b'9' => {
                let st = self.i;
                self.i += 1;
                let digits = |p: &mut Self| {
                    let s0 = p.i;
                    while p.i < p.s.len() && p.s[p.i].is_ascii_digit() {
                        p.i += 1;
                    }
                    p.i > s0
                };
                let int_digits = digits(self) || self.s[st].is_ascii_digit();
                if !int_digits {
                    return self.err("bad number");
                }
                let mut real = false;
                if self.s.get(self.i) == Some(&b'.') {
                    self.i += 1;
                    real = true;
                    if !digits(self) {
                        return self.err("bad number");
                    }
                }
                if matches!(self.s.get(self.i), Some(b'e' | b'E')) {
                    self.i += 1;
                    real = true;
                    if matches!(self.s.get(self.i), Some(b'+' | b'-')) {
                        self.i += 1;
                    }
                    if !digits(self) {
                        return self.err("bad number");
                    }
                }
                let t = std::str::from_utf8(&self.s[st..self.i]).unwrap();
                if real {
                    // kept as written, like the writer's fixed-decimal numbers
                    return Ok(Json::Num(t.to_string()));
                }
                t.parse::<i64>().map(Json::Int).map_err(|e| e.to_string())
            }
            _ => self.err("unexpected character"),
        }
    }
    fn string(&mut self) -> Result<String, String> {
        if self.s.get(self.i) != Some(&b'"') {
            return self.err("expected string");
        }
        self.i += 1;
        let mut out = String::new();
        loop {
            let Some(&c) = self.s.get(self.i) else {
                return self.err("unterminated string");
            };
            self.i += 1;
            match c {
                b'"' => return Ok(out),
                b'\\' => {
                    let Some(&e) = self.s.get(self.i) else {
                        return self.err("bad escape");
                    };
                    self.i += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let h = std::str::from_utf8(&self.s[self.i..self.i + 4])
                                .map_err(|e| e.to_string())?;
                            let cp = u32::from_str_radix(h, 16).map_err(|e| e.to_string())?;
                            self.i += 4;
                            out.push(char::from_u32(cp).unwrap_or('?'));
                        }
                        _ => return self.err("bad escape"),
                    }
                }
                _ => {
                    // copy raw UTF-8 bytes
                    let st = self.i - 1;
                    let mut en = self.i;
                    while en < self.s.len() && self.s[en] != b'"' && self.s[en] != b'\\' {
                        en += 1;
                    }
                    out.push_str(std::str::from_utf8(&self.s[st..en]).map_err(|e| e.to_string())?);
                    self.i = en;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numbers() {
        let j = parse(r#"[0, -12, 139.35, -0.5, 1e9, 2.5E-3]"#).unwrap();
        let a = j.as_arr().unwrap();
        assert_eq!(a[0].as_i64(), Some(0));
        assert_eq!(a[1].as_i64(), Some(-12));
        assert_eq!(a[2], Json::Num("139.35".into()));
        assert_eq!(a[3], Json::Num("-0.5".into()));
        assert_eq!(a[4], Json::Num("1e9".into()));
        assert_eq!(a[5], Json::Num("2.5E-3".into()));
        for bad in ["-", "1.", "1e", "1e+", "-.5"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
    #[test]
    fn roundtrip() {
        let v = Json::obj()
            .with("a", "x\"y")
            .with("b", vec![Json::Int(1), Json::Int(2)])
            .with("c", Json::obj());
        let s = v.to_pretty();
        assert_eq!(parse(&s).unwrap(), v);
    }
}
