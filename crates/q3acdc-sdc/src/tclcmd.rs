//! Tcl commands of the production subset (0.4): loops and loop control,
//! variables and arrays, list and string commands, `format`, `regexp` and
//! `regsub` (see [`crate::regex`] for the pattern subset), `catch`, `switch`
//! and `eval`. Every loop iteration counts against the command budget, and
//! regular-expression steps do too.

use super::*;
use crate::regex::{Captures, Regex};

/// Tcl commands handled here (a `proc` may not redefine them).
pub(super) const TCL_CMDS_B: &[&str] = &[
    "append", "array", "break", "catch", "continue", "eval", "for", "format", "incr", "join",
    "lappend", "lrange", "lsearch", "lsort", "regexp", "regsub", "split", "string", "switch",
    "while",
];

/// Longest string the growing commands (`append`, `lappend`, `string repeat`,
/// `format`, `regsub`, `string map`) may build.
const MAX_VALUE: usize = 16 << 20;
/// Steps one regular-expression command may take.
const REGEX_STEPS: u64 = 2_000_000;

/// Split an array element name `a(key)` into `("a", "key")`.
pub(super) fn split_element(name: &str) -> Option<(&str, &str)> {
    if !name.ends_with(')') {
        return None;
    }
    let p = name.find('(')?;
    (p > 0).then(|| (&name[..p], &name[p + 1..name.len() - 1]))
}

fn flag(b: bool) -> String {
    if b { "1" } else { "0" }.to_string()
}

/// Split a Tcl list like `list::split`, with the line of each element
/// (`base` is the line of the list's first character).
fn split_lines(s: &str, base: u32) -> Result<Vec<(String, u32)>, String> {
    let items = list::split(s)?;
    // find each element's start to count the newlines before it
    let c: Vec<char> = s.chars().collect();
    let mut out = Vec::with_capacity(items.len());
    let (mut i, mut line) = (0usize, base);
    for it in items {
        while i < c.len() && c[i].is_whitespace() {
            if c[i] == '\n' {
                line += 1;
            }
            i += 1;
        }
        let start_line = line;
        // skip the element's text
        if i < c.len() && c[i] == '{' {
            let mut depth = 0;
            while i < c.len() {
                match c[i] {
                    '\\' => i += 1,
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            i += 1;
                            break;
                        }
                    }
                    '\n' => line += 1,
                    _ => {}
                }
                i += 1;
            }
        } else if i < c.len() && c[i] == '"' {
            i += 1;
            while i < c.len() && c[i] != '"' {
                if c[i] == '\\' {
                    i += 1;
                } else if c[i] == '\n' {
                    line += 1;
                }
                i += 1;
            }
            i += 1;
        } else {
            while i < c.len() && !c[i].is_whitespace() {
                if c[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
        }
        out.push((it, start_line));
    }
    Ok(out)
}

/// Compare two strings as `lsort -dictionary` does: digit runs by value,
/// other characters case-insensitively, then case-sensitively.
fn dict_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (x, y): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (mut i, mut j) = (0, 0);
    while i < x.len() && j < y.len() {
        if x[i].is_ascii_digit() && y[j].is_ascii_digit() {
            let si = i;
            while i < x.len() && x[i].is_ascii_digit() {
                i += 1;
            }
            let sj = j;
            while j < y.len() && y[j].is_ascii_digit() {
                j += 1;
            }
            let na: String = x[si..i].iter().collect::<String>();
            let nb: String = y[sj..j].iter().collect::<String>();
            let (na, nb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
            let o = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb));
            if o != Ordering::Equal {
                return o;
            }
            continue;
        }
        let (ca, cb) = (x[i].to_ascii_lowercase(), y[j].to_ascii_lowercase());
        if ca != cb {
            return ca.cmp(&cb);
        }
        i += 1;
        j += 1;
    }
    (x.len() - i).cmp(&(y.len() - j)).then_with(|| a.cmp(b))
}

/// `format` with `%d %i %u %x %X %o %c %s %f %e %E %g %G %%`, flags `- + 0 #`
/// and space, width and precision (or `*`).
pub(crate) fn tcl_format(fmt: &str, args: &[String]) -> Result<String, String> {
    let c: Vec<char> = fmt.chars().collect();
    let mut out = String::new();
    let mut k = 0usize;
    let mut i = 0usize;
    let next_arg = |k: &mut usize| -> Result<String, String> {
        let a = args
            .get(*k)
            .cloned()
            .ok_or_else(|| "not enough arguments for all format specifiers".to_string())?;
        *k += 1;
        Ok(a)
    };
    let int_of = |s: &str| -> Result<i64, String> {
        match expr::parse_num(s) {
            Some(expr::Num::I(v)) => Ok(v),
            _ => parse_tcl_int(s).ok_or_else(|| format!("expected integer but got \"{s}\"")),
        }
    };
    while i < c.len() {
        if c[i] != '%' {
            out.push(c[i]);
            i += 1;
            continue;
        }
        i += 1;
        if i < c.len() && c[i] == '%' {
            out.push('%');
            i += 1;
            continue;
        }
        let (mut left, mut plus, mut zero, mut space, mut alt) =
            (false, false, false, false, false);
        while i < c.len() && "-+0 #".contains(c[i]) {
            match c[i] {
                '-' => left = true,
                '+' => plus = true,
                '0' => zero = true,
                ' ' => space = true,
                _ => alt = true,
            }
            i += 1;
        }
        let mut width = 0usize;
        if i < c.len() && c[i] == '*' {
            let w = int_of(&next_arg(&mut k)?)?;
            if w < 0 {
                left = true;
            }
            width = w.unsigned_abs() as usize;
            i += 1;
        } else {
            while i < c.len() && c[i].is_ascii_digit() {
                width = width
                    .saturating_mul(10)
                    .saturating_add(c[i] as usize - '0' as usize);
                i += 1;
            }
        }
        let mut prec: Option<usize> = None;
        if i < c.len() && c[i] == '.' {
            i += 1;
            let mut p = 0usize;
            if i < c.len() && c[i] == '*' {
                p = int_of(&next_arg(&mut k)?)?.max(0) as usize;
                i += 1;
            } else {
                while i < c.len() && c[i].is_ascii_digit() {
                    p = p
                        .saturating_mul(10)
                        .saturating_add(c[i] as usize - '0' as usize);
                    i += 1;
                }
            }
            prec = Some(p);
        }
        if width > MAX_VALUE || prec.is_some_and(|p| p > 1000) {
            return Err("format: field width or precision too large".into());
        }
        while i < c.len() && matches!(c[i], 'l' | 'h' | 'L' | 'q' | 'j' | 'z' | 't') {
            i += 1;
        }
        let Some(&conv) = c.get(i) else {
            return Err("format string ended in middle of field specifier".into());
        };
        i += 1;
        let sign = |neg: bool| {
            if neg {
                "-"
            } else if plus {
                "+"
            } else if space {
                " "
            } else {
                ""
            }
        };
        let (body, numeric, sgn): (String, bool, &str) = match conv {
            'd' | 'i' | 'u' => {
                let v = int_of(&next_arg(&mut k)?)?;
                let mut d = v.unsigned_abs().to_string();
                if let Some(p) = prec {
                    while d.len() < p {
                        d.insert(0, '0');
                    }
                }
                (d, true, sign(v < 0))
            }
            'x' | 'X' | 'o' | 'b' => {
                let v = int_of(&next_arg(&mut k)?)?;
                let mut d = match conv {
                    'x' => format!("{v:x}"),
                    'X' => format!("{v:X}"),
                    'o' => format!("{v:o}"),
                    _ => format!("{v:b}"),
                };
                if alt && v != 0 {
                    d.insert_str(
                        0,
                        match conv {
                            'x' => "0x",
                            'X' => "0X",
                            'o' => "0",
                            _ => "0b",
                        },
                    );
                }
                (d, true, "")
            }
            'c' => {
                let v = int_of(&next_arg(&mut k)?)?;
                let ch = u32::try_from(v)
                    .ok()
                    .and_then(char::from_u32)
                    .unwrap_or('\u{FFFD}');
                (ch.to_string(), false, "")
            }
            's' => {
                let mut s = next_arg(&mut k)?;
                if let Some(p) = prec {
                    s = s.chars().take(p).collect();
                }
                (s, false, "")
            }
            'f' | 'e' | 'E' | 'g' | 'G' => {
                let a = next_arg(&mut k)?;
                let v = match expr::parse_num(&a) {
                    Some(n) => match n {
                        expr::Num::I(x) => x as f64,
                        expr::Num::F(x) => x,
                    },
                    None => return Err(format!("expected floating-point number but got \"{a}\"")),
                };
                let p = prec.unwrap_or(6);
                let d = match conv {
                    'f' => format!("{:.*}", p, v.abs()),
                    'e' | 'E' => exp_form(v.abs(), p, conv == 'E'),
                    _ => g_form(v.abs(), p, alt, conv == 'G'),
                };
                (d, true, sign(v < 0.0 || (v == 0.0 && v.is_sign_negative())))
            }
            other => return Err(format!("bad field specifier \"{other}\"")),
        };
        let len = body.chars().count() + sgn.len();
        let pad = width.saturating_sub(len);
        if left {
            out.push_str(sgn);
            out.push_str(&body);
            out.extend(std::iter::repeat_n(' ', pad));
        } else if zero && numeric {
            out.push_str(sgn);
            out.extend(std::iter::repeat_n('0', pad));
            out.push_str(&body);
        } else {
            out.extend(std::iter::repeat_n(' ', pad));
            out.push_str(sgn);
            out.push_str(&body);
        }
        if out.len() > MAX_VALUE {
            return Err("format: result too long".into());
        }
    }
    Ok(out)
}

/// `%e`: mantissa with `p` decimals, exponent with a sign and at least two digits.
fn exp_form(v: f64, p: usize, upper: bool) -> String {
    let s = format!("{:.*e}", p, v);
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    let ev: i32 = e.parse().unwrap_or(0);
    let r = format!(
        "{m}e{}{:02}",
        if ev < 0 { '-' } else { '+' },
        ev.unsigned_abs()
    );
    if upper { r.to_uppercase() } else { r }
}

/// `%g`: `%e` or `%f` by the exponent, trailing zeros removed unless `#`.
fn g_form(v: f64, p: usize, alt: bool, upper: bool) -> String {
    let p = p.max(1);
    if v == 0.0 {
        return "0".into();
    }
    let x = v.abs().log10().floor() as i32;
    let strip = |s: String| -> String {
        if alt || !s.contains('.') {
            return s;
        }
        let (m, rest) = match s.find(['e', 'E']) {
            Some(k) => (s[..k].to_string(), s[k..].to_string()),
            None => (s.clone(), String::new()),
        };
        let m = m.trim_end_matches('0').trim_end_matches('.').to_string();
        m + &rest
    };
    if x < -4 || x >= p as i32 {
        strip(exp_form(v, p - 1, upper))
    } else {
        strip(format!("{:.*}", (p as i32 - 1 - x).max(0) as usize, v))
    }
}

/// An integer in Tcl syntax: decimal, `0x` hex, `0o`/`0b`, with a sign.
fn parse_tcl_int(s: &str) -> Option<i64> {
    let t = s.trim();
    let (neg, t) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let v = if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        i64::from_str_radix(h, 16).ok()?
    } else if let Some(o) = t.strip_prefix("0o") {
        i64::from_str_radix(o, 8).ok()?
    } else if let Some(b) = t.strip_prefix("0b") {
        i64::from_str_radix(b, 2).ok()?
    } else {
        t.parse::<i64>().ok()?
    };
    Some(if neg { v.wrapping_neg() } else { v })
}

/// A Tcl index (`N`, `end`, `end-N`, `end+N`, `N+M`, `N-M`) into a sequence of `len`.
fn parse_index(s: &str, len: usize) -> Result<i64, String> {
    let bad = || format!("bad index \"{s}\": must be integer?[+-]integer? or end?[+-]integer?");
    let t = s.trim();
    let (base, rest) = match t.strip_prefix("end") {
        Some(r) => (len as i64 - 1, r),
        None => {
            // N, or N+M / N-M (the operator after the first character)
            let k = t
                .char_indices()
                .skip(1)
                .find(|&(_, c)| c == '+' || c == '-')
                .map(|x| x.0);
            match k {
                Some(k) => (parse_tcl_int(&t[..k]).ok_or_else(bad)?, &t[k..]),
                None => return parse_tcl_int(t).ok_or_else(bad),
            }
        }
    };
    if rest.is_empty() {
        return Ok(base);
    }
    let (neg, n) = match rest.as_bytes()[0] {
        b'+' => (false, &rest[1..]),
        b'-' => (true, &rest[1..]),
        _ => return Err(bad()),
    };
    if n.starts_with(['+', '-']) {
        return Err(bad());
    }
    let n = parse_tcl_int(n).ok_or_else(bad)?;
    Ok(if neg {
        base.saturating_sub(n)
    } else {
        base.saturating_add(n)
    })
}

impl Interp<'_> {
    fn wrong(&self, line: u32, usage: &str) -> Flow {
        self.syntax(line, format!("wrong # args: should be \"{usage}\""))
    }

    /// The Tcl error for a `break` or `continue` that left every loop.
    pub(super) fn loop_control_error(&self, f: Flow) -> Diag {
        let (w, l) = match f {
            Flow::Continue(l) => ("continue", l),
            Flow::Break(l) => ("break", l),
            _ => ("break", 1),
        };
        Diag::error(
            "SDC-E01",
            self.loc(l),
            format!("invoked \"{w}\" outside of a loop"),
        )
    }

    /// After `$name` in a word: an array index `(key)` (with `$` and `[]`
    /// substitution in the key) makes the variable `name(key)`.
    pub(super) fn element_name(
        &mut self,
        name: String,
        c: &[char],
        i: &mut usize,
        line: &mut u32,
    ) -> TR {
        if name.is_empty() || *i >= c.len() || c[*i] != '(' {
            return Ok(name);
        }
        let st = *i + 1;
        let mut depth = 1;
        let mut j = st;
        while j < c.len() {
            match c[j] {
                '\\' => j += 1,
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            j += 1;
        }
        if j >= c.len() {
            return Ok(name); // no closing parenthesis: not an element
        }
        let raw: String = c[st..j].iter().collect();
        let key = self.subst(&raw, *line)?;
        *line += raw.matches('\n').count() as u32;
        *i = j + 1;
        Ok(format!("{name}({key})"))
    }

    /// Remove every element of array `n` in frame `f`.
    pub(super) fn unset_array(&mut self, f: usize, n: &str) {
        for k in self.array_keys_in(f, n) {
            self.frames[f].remove(&format!("{n}({k})"));
        }
    }

    /// Keys of array `n` in frame `f`, sorted.
    fn array_keys_in(&self, f: usize, n: &str) -> Vec<String> {
        let prefix = format!("{n}(");
        self.frames[f]
            .range(prefix.clone()..)
            .take_while(|(k, _)| k.starts_with(&prefix))
            .filter(|(k, v)| k.ends_with(')') && matches!(v, Var::Val(_)))
            .map(|(k, _)| k[prefix.len()..k.len() - 1].to_string())
            .collect()
    }

    fn array_keys(&self, name: &str) -> (usize, String, Vec<String>) {
        let (f, n) = self.resolve_in(self.top(), name);
        let keys = self.array_keys_in(f, &n);
        (f, n, keys)
    }

    /// Count one step of a loop against the command budget.
    pub(super) fn tick(&mut self, line: u32) -> Result<(), Flow> {
        self.steps += 1;
        // drop exact repeats of diagnostics (the report removes them anyway),
        // so an endless loop around a failing command cannot pile them up
        if self.diags.len() > self.diag_mark {
            let new = self.diags.split_off(self.diag_mark);
            for d in new {
                let key = (d.rule, d.objects.clone(), d.loc, d.message.clone());
                if self.diag_seen.insert(key) {
                    self.diags.push(d);
                }
            }
            self.diag_mark = self.diags.len();
        }
        if self.steps > MAX_STEPS {
            return Err(self.syntax(
                line,
                format!("evaluation limit exceeded ({MAX_STEPS} commands)"),
            ));
        }
        Ok(())
    }

    fn truth(&mut self, cond: &str, line: u32) -> Result<bool, Flow> {
        let s = self.subst(cond, line)?;
        let v = expr::eval(&s).map_err(|e| self.syntax(line, e))?;
        Ok(v != expr::Num::I(0) && v != expr::Num::F(0.0))
    }

    /// Run a loop body: `Ok(true)` to go on, `Ok(false)` after `break`.
    fn body(&mut self, body: &str, line: u32) -> Result<bool, Flow> {
        match self.eval(body, line) {
            Ok(_) | Err(Flow::Continue(_)) => Ok(true),
            Err(Flow::Break(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Charge the command budget for building a string of `bytes` (one step
    /// per 16 bytes), so loops that keep growing a value stay bounded in
    /// time, not only in iterations.
    fn charge(&mut self, line: u32, bytes: usize) -> Result<(), Flow> {
        self.steps += (bytes / 16) as u64;
        self.tick(line)
    }

    fn too_long(&self, line: u32, len: usize) -> Result<(), Flow> {
        if len > MAX_VALUE {
            return Err(self.syntax(line, format!("string too long (limit {MAX_VALUE} bytes)")));
        }
        Ok(())
    }

    fn int_arg(&self, s: &str, line: u32) -> Result<i64, Flow> {
        parse_tcl_int(s)
            .ok_or_else(|| self.syntax(line, format!("expected integer but got \"{s}\"")))
    }

    fn index_arg(&self, s: &str, len: usize, line: u32) -> Result<i64, Flow> {
        parse_index(s, len).map_err(|e| self.syntax(line, e))
    }

    fn list_arg(&self, s: &str, line: u32) -> Result<Vec<String>, Flow> {
        list::split(s).map_err(|e| self.syntax(line, e))
    }

    /// Run `f` with a regular-expression step budget; the steps used count
    /// against the command budget.
    fn with_regex<T>(
        &mut self,
        line: u32,
        f: impl FnOnce(&mut u64) -> Result<T, String>,
    ) -> Result<T, Flow> {
        let start = REGEX_STEPS.min(MAX_STEPS.saturating_sub(self.steps)).max(1);
        let mut budget = start;
        let r = f(&mut budget);
        self.steps += start - budget;
        r.map_err(|e| self.syntax(line, e))
    }

    fn regex(&self, pat: &str, nocase: bool, line: u32) -> Result<Regex, Flow> {
        Regex::new(pat, nocase).map_err(|e| {
            self.syntax(
                line,
                format!("couldn't compile regular expression pattern: {e}"),
            )
        })
    }

    /// `foreach varList list ?varList list ...? body`.
    pub(super) fn cmd_foreach(&mut self, args: &[String], lines: &[u32], line: u32) -> TR {
        let n = args.len();
        if n < 3 || n.is_multiple_of(2) {
            return Err(self.wrong(line, "foreach varList list ?varList list ...? command"));
        }
        let mut groups = Vec::new();
        let mut iters = 0usize;
        for pair in args[..n - 1].chunks(2) {
            let vars = self.list_arg(&pair[0], line)?;
            if vars.is_empty() {
                return Err(self.syntax(line, "foreach varlist is empty"));
            }
            let items = self.list_arg(&pair[1], line)?;
            iters = iters.max(items.len().div_ceil(vars.len()));
            groups.push((vars, items));
        }
        for k in 0..iters {
            self.tick(line)?;
            for (vars, items) in &groups {
                for (j, v) in vars.iter().enumerate() {
                    let val = items.get(k * vars.len() + j).cloned().unwrap_or_default();
                    self.set_var(v, val);
                }
            }
            if !self.body(&args[n - 1], lines[n - 1])? {
                break;
            }
        }
        Ok(String::new())
    }

    pub(super) fn tcl_command(
        &mut self,
        name: &str,
        args: &[String],
        lines: &[u32],
        line: u32,
    ) -> TR {
        match name {
            "for" => {
                if args.len() != 4 {
                    return Err(self.wrong(line, "for start test next command"));
                }
                self.eval(&args[0], lines[0])?;
                loop {
                    self.tick(line)?;
                    if !self.truth(&args[1], lines[1])? || !self.body(&args[3], lines[3])? {
                        break;
                    }
                    match self.eval(&args[2], lines[2]) {
                        Ok(_) | Err(Flow::Continue(_)) => {}
                        Err(Flow::Break(_)) => break,
                        Err(e) => return Err(e),
                    }
                }
                Ok(String::new())
            }
            "while" => {
                if args.len() != 2 {
                    return Err(self.wrong(line, "while test command"));
                }
                loop {
                    self.tick(line)?;
                    if !self.truth(&args[0], lines[0])? || !self.body(&args[1], lines[1])? {
                        break;
                    }
                }
                Ok(String::new())
            }
            "break" | "continue" => {
                if !args.is_empty() {
                    return Err(self.wrong(line, name));
                }
                Err(if name == "break" {
                    Flow::Break(line)
                } else {
                    Flow::Continue(line)
                })
            }
            "incr" => {
                if args.is_empty() || args.len() > 2 {
                    return Err(self.wrong(line, "incr varName ?increment?"));
                }
                let inc = match args.get(1) {
                    Some(s) => self.int_arg(s, line)?,
                    None => 1,
                };
                let cur = match self.get_var(&args[0]) {
                    Some(v) => self.int_arg(&v, line)?,
                    None => 0,
                };
                let v = cur.wrapping_add(inc).to_string();
                self.set_var(&args[0], v.clone());
                Ok(v)
            }
            "append" => {
                if args.is_empty() {
                    return Err(self.wrong(line, "append varName ?value ...?"));
                }
                let mut cur = self.get_var(&args[0]).unwrap_or_default();
                for a in &args[1..] {
                    self.too_long(line, cur.len() + a.len())?;
                    cur.push_str(a);
                }
                self.charge(line, cur.len())?;
                self.set_var(&args[0], cur.clone());
                Ok(cur)
            }
            "lappend" => {
                if args.is_empty() {
                    return Err(self.wrong(line, "lappend varName ?value ...?"));
                }
                let mut cur = self.get_var(&args[0]).unwrap_or_default();
                for a in &args[1..] {
                    let q = list::quote(a);
                    self.too_long(line, cur.len() + q.len() + 1)?;
                    if !cur.is_empty() && !cur.ends_with(char::is_whitespace) {
                        cur.push(' ');
                    }
                    cur.push_str(&q);
                }
                self.charge(line, cur.len())?;
                self.set_var(&args[0], cur.clone());
                Ok(cur)
            }
            "lsort" => self.cmd_lsort(args, line),
            "lsearch" => self.cmd_lsearch(args, line),
            "lrange" => {
                if args.len() != 3 {
                    return Err(self.wrong(line, "lrange list first last"));
                }
                let l = self.list_arg(&args[0], line)?;
                let first = self.index_arg(&args[1], l.len(), line)?.max(0);
                let last = self
                    .index_arg(&args[2], l.len(), line)?
                    .min(l.len() as i64 - 1);
                if first > last {
                    return Ok(String::new());
                }
                Ok(list::join(&l[first as usize..=last as usize]))
            }
            "join" => {
                if args.is_empty() || args.len() > 2 {
                    return Err(self.wrong(line, "join list ?joinString?"));
                }
                let l = self.list_arg(&args[0], line)?;
                let sep = args.get(1).map_or(" ", |s| s.as_str());
                let total: usize = l.iter().map(|e| e.len() + sep.len()).sum();
                self.too_long(line, total)?;
                self.charge(line, total)?;
                Ok(l.join(sep))
            }
            "split" => {
                if args.is_empty() || args.len() > 2 {
                    return Err(self.wrong(line, "split string ?splitChars?"));
                }
                let seps: Vec<char> = args
                    .get(1)
                    .map_or(" \t\n\r".chars().collect(), |s| s.chars().collect());
                let parts: Vec<String> = if seps.is_empty() {
                    args[0].chars().map(String::from).collect()
                } else {
                    args[0]
                        .split(|c| seps.contains(&c))
                        .map(String::from)
                        .collect()
                };
                Ok(list::join(&parts))
            }
            "format" => {
                if args.is_empty() {
                    return Err(self.wrong(line, "format formatString ?arg ...?"));
                }
                let r = tcl_format(&args[0], &args[1..]).map_err(|e| self.syntax(line, e))?;
                self.charge(line, r.len())?;
                Ok(r)
            }
            "string" => self.cmd_string(args, line),
            "regexp" => self.cmd_regexp(args, line),
            "regsub" => self.cmd_regsub(args, line),
            "catch" => {
                if args.is_empty() || args.len() > 2 {
                    return Err(self.wrong(line, "catch script ?resultVarName?"));
                }
                let r = self.eval(&args[0], lines[0]);
                // the command budget cannot be caught: the run must stop
                if self.steps > MAX_STEPS
                    && let Err(e) = r
                {
                    return Err(e);
                }
                let (code, val) = match r {
                    Ok(v) => (0, v),
                    Err(Flow::Error(d)) => (1, d.message),
                    Err(Flow::Return(v)) => (2, v),
                    Err(Flow::Break(_)) => (3, String::new()),
                    Err(Flow::Continue(_)) => (4, String::new()),
                };
                if let Some(v) = args.get(1) {
                    self.set_var(v, val);
                }
                Ok(code.to_string())
            }
            "array" => self.cmd_array(args, line),
            "switch" => self.cmd_switch(args, lines, line),
            "eval" => {
                if args.is_empty() {
                    return Err(self.wrong(line, "eval arg ?arg ...?"));
                }
                let script = args
                    .iter()
                    .map(|a| a.trim())
                    .filter(|a| !a.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                self.eval(&script, lines[0])
            }
            _ => Err(self.syntax(line, format!("internal: no handler for '{name}'"))),
        }
    }

    fn cmd_lsort(&mut self, args: &[String], line: u32) -> TR {
        use std::cmp::Ordering;
        let usage = "lsort ?-ascii|-dictionary|-integer|-real? ?-increasing|-decreasing? ?-unique? ?-nocase? list";
        let Some((l, opts)) = args.split_last() else {
            return Err(self.wrong(line, usage));
        };
        let (mut mode, mut dec, mut unique, mut nocase) = ("ascii", false, false, false);
        for o in opts {
            match o.as_str() {
                "-ascii" => mode = "ascii",
                "-dictionary" => mode = "dictionary",
                "-integer" => mode = "integer",
                "-real" => mode = "real",
                "-increasing" => dec = false,
                "-decreasing" => dec = true,
                "-unique" => unique = true,
                "-nocase" => nocase = true,
                other => {
                    return Err(self.syntax(
                        line,
                        format!("lsort: bad option \"{other}\" (supported: -ascii -dictionary -integer -real -increasing -decreasing -unique -nocase)"),
                    ));
                }
            }
        }
        let items = self.list_arg(l, line)?;
        let mut keyed: Vec<(String, f64, i64)> = Vec::with_capacity(items.len());
        for it in items {
            let (f, i) = match mode {
                "integer" => (0.0, self.int_arg(&it, line)?),
                "real" => match expr::parse_num(&it) {
                    Some(expr::Num::I(v)) => (v as f64, 0),
                    Some(expr::Num::F(v)) => (v, 0),
                    None => {
                        return Err(self.syntax(
                            line,
                            format!("expected floating-point number but got \"{it}\""),
                        ));
                    }
                },
                _ => (0.0, 0),
            };
            keyed.push((it, f, i));
        }
        let cmp = |a: &(String, f64, i64), b: &(String, f64, i64)| -> Ordering {
            let o = match mode {
                "integer" => a.2.cmp(&b.2),
                "real" => a.1.partial_cmp(&b.1).unwrap_or(Ordering::Equal),
                "dictionary" => dict_cmp(&a.0, &b.0),
                _ if nocase => a.0.to_lowercase().cmp(&b.0.to_lowercase()),
                _ => a.0.cmp(&b.0),
            };
            if dec { o.reverse() } else { o }
        };
        keyed.sort_by(cmp);
        if unique {
            // keep the last of each run of equal elements, as Tcl does
            let mut out: Vec<(String, f64, i64)> = Vec::with_capacity(keyed.len());
            for k in keyed {
                if let Some(last) = out.last_mut()
                    && cmp(last, &k) == Ordering::Equal
                {
                    *last = k;
                    continue;
                }
                out.push(k);
            }
            keyed = out;
        }
        let v: Vec<String> = keyed.into_iter().map(|k| k.0).collect();
        Ok(list::join(&v))
    }

    fn cmd_lsearch(&mut self, args: &[String], line: u32) -> TR {
        let usage = "lsearch ?-exact|-glob|-regexp? ?-all? ?-inline? ?-not? ?-nocase? list pattern";
        if args.len() < 2 {
            return Err(self.wrong(line, usage));
        }
        let (opts, rest) = args.split_at(args.len() - 2);
        let (mut mode, mut all, mut inline, mut not, mut nocase) =
            ("glob", false, false, false, false);
        for o in opts {
            match o.as_str() {
                "-exact" => mode = "exact",
                "-glob" => mode = "glob",
                "-regexp" => mode = "regexp",
                "-all" => all = true,
                "-inline" => inline = true,
                "-not" => not = true,
                "-nocase" => nocase = true,
                "--" => {}
                other => {
                    return Err(self.syntax(
                        line,
                        format!("lsearch: bad option \"{other}\" (supported: -exact -glob -regexp -all -inline -not -nocase)"),
                    ));
                }
            }
        }
        let items = self.list_arg(&rest[0], line)?;
        let pat = &rest[1];
        let re = if mode == "regexp" {
            Some(self.regex(pat, nocase, line)?)
        } else {
            None
        };
        let lpat = pat.to_lowercase();
        let mut found = Vec::new();
        for (k, it) in items.iter().enumerate() {
            let hit = match &re {
                Some(r) => {
                    let t: Vec<char> = it.chars().collect();
                    self.with_regex(line, |b| r.find_at(&t, 0, b))?.is_some()
                }
                None if mode == "exact" => {
                    if nocase {
                        it.to_lowercase() == lpat
                    } else {
                        it == pat
                    }
                }
                None => {
                    if nocase {
                        glob_match(&lpat, &it.to_lowercase())
                    } else {
                        glob_match(pat, it)
                    }
                }
            };
            if hit != not {
                found.push(if inline { it.clone() } else { k.to_string() });
                if !all {
                    break;
                }
            }
        }
        Ok(if all {
            list::join(&found)
        } else {
            found
                .pop()
                .unwrap_or_else(|| if inline { String::new() } else { "-1".into() })
        })
    }

    fn cmd_string(&mut self, args: &[String], line: u32) -> TR {
        const SUBS: &str = "cat, compare, equal, first, index, is, last, length, map, match, range, repeat, reverse, tolower, toupper, trim, trimleft or trimright";
        let Some(sub) = args.first() else {
            return Err(self.wrong(line, "string subcommand ?arg ...?"));
        };
        let a = &args[1..];
        // leading options of match / equal / compare / map
        let mut nocase = false;
        let mut length: Option<i64> = None;
        let mut k = 0;
        if matches!(sub.as_str(), "match" | "equal" | "compare" | "map") {
            while a.len() - k > 2 {
                match a[k].as_str() {
                    "-nocase" => nocase = true,
                    "-length" if sub != "match" && sub != "map" && k + 1 < a.len() => {
                        k += 1;
                        length = Some(self.int_arg(&a[k], line)?);
                    }
                    _ => break,
                }
                k += 1;
            }
        }
        let a = &a[k..];
        let need = |n: std::ops::RangeInclusive<usize>, usage: &str| -> Result<(), Flow> {
            if n.contains(&a.len()) {
                Ok(())
            } else {
                Err(self.wrong(line, usage))
            }
        };
        let chars = |s: &str| -> Vec<char> { s.chars().collect() };
        Ok(match sub.as_str() {
            "length" => {
                need(1..=1, "string length string")?;
                a[0].chars().count().to_string()
            }
            "match" => {
                need(2..=2, "string match ?-nocase? pattern string")?;
                flag(if nocase {
                    glob_match(&a[0].to_lowercase(), &a[1].to_lowercase())
                } else {
                    glob_match(&a[0], &a[1])
                })
            }
            "equal" | "compare" => {
                need(
                    2..=2,
                    &format!("string {sub} ?-nocase? ?-length int? string1 string2"),
                )?;
                let prep = |s: &str| -> String {
                    let s = if nocase {
                        s.to_lowercase()
                    } else {
                        s.to_string()
                    };
                    match length {
                        Some(n) if n >= 0 => s.chars().take(n as usize).collect(),
                        _ => s,
                    }
                };
                let (x, y) = (prep(&a[0]), prep(&a[1]));
                if sub == "equal" {
                    flag(x == y)
                } else {
                    match x.cmp(&y) {
                        std::cmp::Ordering::Less => "-1",
                        std::cmp::Ordering::Equal => "0",
                        std::cmp::Ordering::Greater => "1",
                    }
                    .to_string()
                }
            }
            "map" => {
                need(2..=2, "string map ?-nocase? charMap string")?;
                let m = self.list_arg(&a[0], line)?;
                if !m.len().is_multiple_of(2) {
                    return Err(self.syntax(line, "char map list unbalanced"));
                }
                let pairs: Vec<(Vec<char>, &str)> = m
                    .chunks(2)
                    .filter(|p| !p[0].is_empty())
                    .map(|p| {
                        let key = if nocase {
                            p[0].to_lowercase()
                        } else {
                            p[0].clone()
                        };
                        (chars(&key), p[1].as_str())
                    })
                    .collect();
                let src = chars(&a[1]);
                let cmp_src: Vec<char> = if nocase {
                    src.iter()
                        .map(|c| c.to_lowercase().next().unwrap_or(*c))
                        .collect()
                } else {
                    src.clone()
                };
                let mut out = String::new();
                let mut i = 0;
                while i < src.len() {
                    match pairs.iter().find(|(key, _)| cmp_src[i..].starts_with(key)) {
                        Some((key, rep)) => {
                            out.push_str(rep);
                            i += key.len();
                        }
                        None => {
                            out.push(src[i]);
                            i += 1;
                        }
                    }
                    self.too_long(line, out.len())?;
                }
                out
            }
            "range" => {
                need(3..=3, "string range string first last")?;
                let c = chars(&a[0]);
                let first = self.index_arg(&a[1], c.len(), line)?.max(0);
                let last = self
                    .index_arg(&a[2], c.len(), line)?
                    .min(c.len() as i64 - 1);
                if first > last {
                    String::new()
                } else {
                    c[first as usize..=last as usize].iter().collect()
                }
            }
            "index" => {
                need(2..=2, "string index string charIndex")?;
                let c = chars(&a[0]);
                let i = self.index_arg(&a[1], c.len(), line)?;
                if i >= 0 && (i as usize) < c.len() {
                    c[i as usize].to_string()
                } else {
                    String::new()
                }
            }
            "first" | "last" => {
                need(
                    2..=3,
                    &format!("string {sub} needleString haystackString ?startIndex?"),
                )?;
                let (n, h) = (chars(&a[0]), chars(&a[1]));
                let at = |i: usize| h[i..].starts_with(&n);
                if n.is_empty() || n.len() > h.len() {
                    "-1".into()
                } else if sub == "first" {
                    let start = match a.get(2) {
                        Some(s) => self.index_arg(s, h.len(), line)?.max(0) as usize,
                        None => 0,
                    };
                    (start..=h.len() - n.len())
                        .find(|&i| at(i))
                        .map_or("-1".into(), |i| i.to_string())
                } else {
                    let hi = match a.get(2) {
                        Some(s) => self.index_arg(s, h.len(), line)?,
                        None => h.len() as i64,
                    };
                    let top = (h.len() - n.len()) as i64;
                    let top = top.min(hi - n.len() as i64 + 1);
                    if top < 0 {
                        "-1".into()
                    } else {
                        (0..=top as usize)
                            .rev()
                            .find(|&i| at(i))
                            .map_or("-1".into(), |i| i.to_string())
                    }
                }
            }
            "tolower" | "toupper" => {
                need(1..=3, &format!("string {sub} string ?first? ?last?"))?;
                let c = chars(&a[0]);
                let first = match a.get(1) {
                    Some(s) => self.index_arg(s, c.len(), line)?.max(0) as usize,
                    None => 0,
                };
                let last = match a.get(2) {
                    Some(s) => self.index_arg(s, c.len(), line)?,
                    None if a.len() == 2 => first as i64,
                    None => c.len() as i64 - 1,
                };
                c.iter()
                    .enumerate()
                    .map(|(i, ch)| {
                        if i >= first && (i as i64) <= last {
                            if sub == "tolower" {
                                ch.to_lowercase().collect::<String>()
                            } else {
                                ch.to_uppercase().collect::<String>()
                            }
                        } else {
                            ch.to_string()
                        }
                    })
                    .collect()
            }
            "trim" | "trimleft" | "trimright" => {
                need(1..=2, &format!("string {sub} string ?chars?"))?;
                let set: Vec<char> = a
                    .get(1)
                    .map_or(" \t\n\r\0".chars().collect(), |s| s.chars().collect());
                let s = a[0].as_str();
                match sub.as_str() {
                    "trim" => s.trim_matches(|c| set.contains(&c)),
                    "trimleft" => s.trim_start_matches(|c| set.contains(&c)),
                    _ => s.trim_end_matches(|c| set.contains(&c)),
                }
                .to_string()
            }
            "repeat" => {
                need(2..=2, "string repeat string count")?;
                let n = self.int_arg(&a[1], line)?.max(0) as usize;
                self.too_long(line, a[0].len().saturating_mul(n))?;
                self.charge(line, a[0].len() * n)?;
                a[0].repeat(n)
            }
            "reverse" => {
                need(1..=1, "string reverse string")?;
                a[0].chars().rev().collect()
            }
            "cat" => {
                let total: usize = a.iter().map(|s| s.len()).sum();
                self.too_long(line, total)?;
                a.concat()
            }
            "is" => {
                // string is class ?-strict? string
                let (class, strict, s) = match a {
                    [c, s] => (c.as_str(), false, s.as_str()),
                    [c, o, s] if o == "-strict" => (c.as_str(), true, s.as_str()),
                    _ => return Err(self.wrong(line, "string is class ?-strict? string")),
                };
                if s.is_empty() {
                    return Ok(flag(!strict));
                }
                let all = |f: fn(char) -> bool| s.chars().all(f);
                flag(match class {
                    "integer" | "entier" | "wideinteger" => parse_tcl_int(s).is_some(),
                    "double" => expr::parse_num(s).is_some(),
                    "boolean" | "true" | "false" => {
                        let l = s.to_lowercase();
                        let t = matches!(l.as_str(), "1" | "true" | "yes" | "on");
                        let f = matches!(l.as_str(), "0" | "false" | "no" | "off");
                        match class {
                            "true" => t,
                            "false" => f,
                            _ => t || f,
                        }
                    }
                    "digit" => all(|c| c.is_ascii_digit()),
                    "alpha" => all(char::is_alphabetic),
                    "alnum" => all(char::is_alphanumeric),
                    "space" => all(char::is_whitespace),
                    "upper" => all(char::is_uppercase),
                    "lower" => all(char::is_lowercase),
                    "wordchar" => all(|c| c.is_alphanumeric() || c == '_'),
                    "xdigit" => all(|c| c.is_ascii_hexdigit()),
                    other => {
                        return Err(self.syntax(
                            line,
                            format!("string is: class \"{other}\" is not supported"),
                        ));
                    }
                })
            }
            other => {
                return Err(self.syntax(
                    line,
                    format!("unknown or ambiguous subcommand \"{other}\": must be {SUBS}"),
                ));
            }
        })
    }

    /// Leading options of `regexp`/`regsub`; returns the options and the rest.
    fn regex_opts<'s>(
        &self,
        cmd: &str,
        args: &'s [String],
        allowed: &[&str],
        line: u32,
    ) -> Result<(Vec<&'s str>, &'s [String]), Flow> {
        let mut k = 0;
        let mut opts = Vec::new();
        while k < args.len() && args[k].starts_with('-') {
            let o = args[k].as_str();
            k += 1;
            if o == "--" {
                break;
            }
            if !allowed.contains(&o) {
                return Err(self.syntax(
                    line,
                    format!(
                        "{cmd}: bad option \"{o}\" (supported: {})",
                        allowed.join(" ")
                    ),
                ));
            }
            opts.push(o);
        }
        Ok((opts, &args[k..]))
    }

    /// `regexp ?-nocase? ?-all? ?-inline? ?-indices? ?--? exp string ?matchVar? ?subMatchVar ...?`
    fn cmd_regexp(&mut self, args: &[String], line: u32) -> TR {
        let (opts, rest) = self.regex_opts(
            "regexp",
            args,
            &["-nocase", "-all", "-inline", "-indices"],
            line,
        )?;
        if rest.len() < 2 {
            return Err(self.wrong(
                line,
                "regexp ?-option ...? exp string ?matchVar? ?subMatchVar ...?",
            ));
        }
        let has = |o: &str| opts.contains(&o);
        let (all, inline, indices) = (has("-all"), has("-inline"), has("-indices"));
        if inline && rest.len() > 2 {
            return Err(self.syntax(line, "regexp: -inline is incompatible with match variables"));
        }
        let re = self.regex(&rest[0], has("-nocase"), line)?;
        let text: Vec<char> = rest[1].chars().collect();
        let render = |caps: &Captures, g: usize| -> String {
            match caps.get(g).copied().flatten() {
                Some((a, b)) if indices => format!("{a} {}", b as i64 - 1),
                Some((a, b)) => text[a..b].iter().collect(),
                None if indices => "-1 -1".into(),
                None => String::new(),
            }
        };
        let mut from = 0usize;
        let mut count = 0usize;
        let mut last: Option<Captures> = None;
        let mut inl: Vec<String> = Vec::new();
        loop {
            let found = self.with_regex(line, |b| re.find_at(&text, from, b))?;
            let Some(caps) = found else { break };
            count += 1;
            if inline {
                for g in 0..=re.groups() {
                    inl.push(render(&caps, g));
                }
                self.too_long(line, inl.iter().map(|s| s.len() + 1).sum())?;
            }
            let (s, e) = caps[0].unwrap_or((from, from));
            last = Some(caps);
            if !all {
                break;
            }
            from = if e == s { e + 1 } else { e };
            if from > text.len() {
                break;
            }
            self.tick(line)?;
        }
        if let Some(caps) = &last {
            for (g, var) in rest[2..].iter().enumerate() {
                let v = render(caps, g);
                self.set_var(var, v);
            }
        }
        Ok(if inline {
            list::join(&inl)
        } else if all {
            count.to_string()
        } else {
            flag(count > 0)
        })
    }

    /// `regsub ?-nocase? ?-all? ?--? exp string subSpec ?varName?`
    fn cmd_regsub(&mut self, args: &[String], line: u32) -> TR {
        let (opts, rest) = self.regex_opts("regsub", args, &["-nocase", "-all"], line)?;
        if rest.len() < 3 || rest.len() > 4 {
            return Err(self.wrong(line, "regsub ?-option ...? exp string subSpec ?varName?"));
        }
        let all = opts.contains(&"-all");
        let re = self.regex(&rest[0], opts.contains(&"-nocase"), line)?;
        let text: Vec<char> = rest[1].chars().collect();
        let spec: Vec<char> = rest[2].chars().collect();
        let mut out = String::new();
        let mut from = 0usize;
        let mut copied = 0usize;
        let mut count = 0usize;
        while from <= text.len() {
            let found = self.with_regex(line, |b| re.find_at(&text, from, b))?;
            let Some(caps) = found else { break };
            let (s, e) = caps[0].unwrap_or((from, from));
            out.extend(&text[copied..s]);
            let grp = |g: usize| -> String {
                caps.get(g)
                    .copied()
                    .flatten()
                    .map_or(String::new(), |(a, b)| text[a..b].iter().collect())
            };
            let mut i = 0;
            while i < spec.len() {
                match spec[i] {
                    '&' => out.push_str(&grp(0)),
                    '\\' if i + 1 < spec.len() => {
                        i += 1;
                        match spec[i] {
                            d @ '0'..='9' => out.push_str(&grp(d as usize - '0' as usize)),
                            c => out.push(c),
                        }
                    }
                    c => out.push(c),
                }
                i += 1;
            }
            self.too_long(line, out.len())?;
            count += 1;
            copied = e;
            if !all {
                break;
            }
            if e == s {
                // an empty match: copy one character and move on
                if e < text.len() {
                    out.push(text[e]);
                }
                copied = e + 1;
                from = e + 1;
            } else {
                from = e;
            }
            self.tick(line)?;
        }
        if copied < text.len() {
            out.extend(&text[copied..]);
        }
        self.charge(line, out.len())?;
        match rest.get(3) {
            Some(var) => {
                self.set_var(var, out);
                Ok(count.to_string())
            }
            None => Ok(out),
        }
    }

    fn cmd_array(&mut self, args: &[String], line: u32) -> TR {
        let usage = "array set|get|names|exists|size|unset arrayName ?arg ...?";
        if args.len() < 2 {
            return Err(self.wrong(line, usage));
        }
        let name = &args[1];
        let pat = args.get(2).map(|s| s.as_str());
        match args[0].as_str() {
            "set" => {
                if args.len() != 3 {
                    return Err(self.wrong(line, "array set arrayName list"));
                }
                let l = self.list_arg(&args[2], line)?;
                if !l.len().is_multiple_of(2) {
                    return Err(self.syntax(line, "list must have an even number of elements"));
                }
                for kv in l.chunks(2) {
                    self.set_var(&format!("{name}({})", kv[0]), kv[1].clone());
                }
                Ok(String::new())
            }
            "get" => {
                let (f, n, keys) = self.array_keys(name);
                let mut out = Vec::new();
                for k in keys {
                    if pat.is_none_or(|p| glob_match(p, &k)) {
                        let v = match self.frames[f].get(&format!("{n}({k})")) {
                            Some(Var::Val(v)) => v.clone(),
                            _ => String::new(),
                        };
                        out.push(k);
                        out.push(v);
                    }
                }
                Ok(list::join(&out))
            }
            "names" => {
                let (_, _, keys) = self.array_keys(name);
                let (mode, p) = match &args[2..] {
                    [] => ("-glob", None),
                    [p] => ("-glob", Some(p.as_str())),
                    [m, p] => (m.as_str(), Some(p.as_str())),
                    _ => return Err(self.wrong(line, "array names arrayName ?mode? ?pattern?")),
                };
                let re = match (mode, p) {
                    ("-regexp", Some(p)) => Some(self.regex(p, false, line)?),
                    ("-glob" | "-exact" | "-regexp", _) => None,
                    (m, _) => return Err(self.syntax(line, format!("array names: bad mode \"{m}\""))),
                };
                let mut out = Vec::new();
                for k in keys {
                    let hit = match (mode, p, &re) {
                        (_, None, _) => true,
                        ("-exact", Some(p), _) => k == p,
                        (_, Some(_), Some(r)) => {
                            let t: Vec<char> = k.chars().collect();
                            self.with_regex(line, |b| r.find_at(&t, 0, b))?.is_some()
                        }
                        (_, Some(p), None) => glob_match(p, &k),
                    };
                    if hit {
                        out.push(k);
                    }
                }
                Ok(list::join(&out))
            }
            "exists" => Ok(flag(!self.array_keys(name).2.is_empty())),
            "size" => Ok(self.array_keys(name).2.len().to_string()),
            "unset" => {
                let (f, n, keys) = self.array_keys(name);
                for k in keys {
                    if pat.is_none_or(|p| glob_match(p, &k)) {
                        self.frames[f].remove(&format!("{n}({k})"));
                    }
                }
                Ok(String::new())
            }
            other => Err(self.syntax(
                line,
                format!("array: subcommand \"{other}\" is not supported (set, get, names, exists, size, unset)"),
            )),
        }
    }

    /// `switch ?-exact|-glob|-regexp? ?-nocase? ?--? string pattern body ... ?default body?`
    /// (the pairs as separate words or in one list); a body `-` falls through.
    fn cmd_switch(&mut self, args: &[String], lines: &[u32], line: u32) -> TR {
        let usage = "switch ?-option ...? string ?pattern body ...? ?default body?";
        let (mut mode, mut nocase) = ("exact", false);
        let mut k = 0;
        while k < args.len() && args[k].starts_with('-') && args.len() - k > 2 {
            match args[k].as_str() {
                "-exact" => mode = "exact",
                "-glob" => mode = "glob",
                "-regexp" => mode = "regexp",
                "-nocase" => nocase = true,
                "--" => {
                    k += 1;
                    break;
                }
                other => {
                    return Err(self.syntax(
                        line,
                        format!("switch: bad option \"{other}\" (supported: -exact -glob -regexp -nocase --)"),
                    ));
                }
            }
            k += 1;
        }
        if k + 1 >= args.len() {
            return Err(self.wrong(line, usage));
        }
        let subject = args[k].clone();
        let pairs: Vec<(String, u32)> = if args.len() - k == 2 {
            split_lines(&args[k + 1], lines[k + 1]).map_err(|e| self.syntax(line, e))?
        } else {
            args[k + 1..]
                .iter()
                .cloned()
                .zip(lines[k + 1..].iter().copied())
                .collect()
        };
        if pairs.is_empty() || !pairs.len().is_multiple_of(2) {
            return Err(self.syntax(line, "extra switch pattern with no body"));
        }
        let lsubj = subject.to_lowercase();
        let tsubj: Vec<char> = subject.chars().collect();
        let mut chosen = None;
        for i in (0..pairs.len()).step_by(2) {
            let pat = &pairs[i].0;
            let hit = if pat == "default" && i + 2 == pairs.len() {
                true
            } else {
                match mode {
                    "glob" if nocase => glob_match(&pat.to_lowercase(), &lsubj),
                    "glob" => glob_match(pat, &subject),
                    "regexp" => {
                        let re = self.regex(pat, nocase, line)?;
                        self.with_regex(line, |b| re.find_at(&tsubj, 0, b))?
                            .is_some()
                    }
                    _ if nocase => pat.to_lowercase() == lsubj,
                    _ => *pat == subject,
                }
            };
            if hit {
                chosen = Some(i + 1);
                break;
            }
        }
        let Some(mut j) = chosen else {
            return Ok(String::new());
        };
        while pairs[j].0 == "-" {
            j += 2;
            if j >= pairs.len() {
                return Err(self.syntax(
                    line,
                    format!("no body specified for pattern \"{}\"", pairs[j - 3].0),
                ));
            }
        }
        let (body, bl) = pairs[j].clone();
        self.eval(&body, bl)
    }
}

#[cfg(test)]
mod tests {
    use super::super::coll::tests_support::run;
    use super::*;

    fn v(it: &Interp, n: &str) -> String {
        it.get_var(n).unwrap_or_else(|| panic!("no variable {n}"))
    }

    fn rules(it: &Interp) -> Vec<(&'static str, u32)> {
        it.diags.iter().map(|d| (d.rule, d.loc.line)).collect()
    }

    #[test]
    fn loops_and_control() {
        let it = run(r#"
set s 0
for {set i 0} {$i < 10} {incr i} {
  if {$i == 2} { continue }
  if {$i == 6} { break }
  incr s $i
}
set n 0
while {$n < 5} { incr n 2 }
set w {}
foreach {a b} {1 2 3 4 5} { lappend w "$a-$b" }
foreach x {a b} y {1 2 3} { append z $x$y, }
foreach x {1 2 3} { if {$x == 2} break; set last $x }
"#);
        assert_eq!(rules(&it), vec![]);
        assert_eq!(v(&it, "s"), "13");
        assert_eq!(v(&it, "i"), "6");
        assert_eq!(v(&it, "n"), "6");
        assert_eq!(v(&it, "w"), "1-2 3-4 5-");
        assert_eq!(v(&it, "z"), "a1,b2,3,");
        assert_eq!(v(&it, "last"), "1");
    }

    #[test]
    fn loop_errors_and_limits() {
        // break / continue outside a loop: a Tcl error at the command
        let it = run("set a 1\nbreak\nset b 2\n");
        assert_eq!(rules(&it), vec![("SDC-E01", 2)]);
        assert!(
            it.diags[0]
                .message
                .contains("invoked \"break\" outside of a loop")
        );
        let it = run("proc p {} {\n  continue\n}\np\n");
        assert_eq!(rules(&it), vec![("SDC-E01", 2)]);
        // an empty endless loop stops on the command budget
        let it = run("while 1 {}\n");
        assert_eq!(rules(&it), vec![("SDC-E01", 1)]);
        assert!(it.diags[0].message.contains("evaluation limit exceeded"));
        // the budget cannot be caught
        let it = run("catch { while 1 {} }\nset after 1\n");
        assert_eq!(rules(&it), vec![("SDC-E01", 1)]);
        assert_eq!(it.get_var("after"), None);
        // wrong # args and bad conditions
        for src in [
            "for {} {1} {}\n",
            "while 1\n",
            "incr\n",
            "incr x y\n",
            "while {$nope} {}\n",
        ] {
            let it = run(src);
            assert_eq!(rules(&it), vec![("SDC-E01", 1)], "{src}");
        }
    }

    #[test]
    fn variables_and_lists() {
        let it = run(r#"
incr c
incr c 4
append s a b c
lappend l x {y z}
lappend l w
set srt [lsort {b10 a B2 b2}]
set dic [lsort -dictionary {b10 a B2 b2}]
set num [lsort -integer -decreasing {3 10 2 10}]
set uni [lsort -unique {c a b a c}]
set real [lsort -real {2.5 1 -3e1}]
set i1 [lsearch {a b c b} b]
set i2 [lsearch -exact {a* b} a*]
set i3 [lsearch -all -glob {clk_a din clk_b} clk_*]
set i4 [lsearch -inline -regexp {x1 y22 z333} {^.\d{2}$}]
set i5 [lsearch -not {a a b} a]
set i6 [lsearch {a b} q]
set r1 [lrange {a b c d e} 1 end-1]
set r2 [lrange {a b c} 2 10]
set r3 [lrange {a b c} 2 1]
set j [join {a b {c d}} ,]
set sp [split "a,b,,c" ,]
set sp2 [split "ab" {}]
set ev [eval list a {b c}]
"#);
        assert_eq!(rules(&it), vec![]);
        assert_eq!(v(&it, "c"), "5");
        assert_eq!(v(&it, "s"), "abc");
        assert_eq!(v(&it, "l"), "x {y z} w");
        assert_eq!(v(&it, "srt"), "B2 a b10 b2");
        assert_eq!(v(&it, "dic"), "a B2 b2 b10");
        assert_eq!(v(&it, "num"), "10 10 3 2");
        assert_eq!(v(&it, "uni"), "a b c");
        assert_eq!(v(&it, "real"), "-3e1 1 2.5");
        assert_eq!(v(&it, "i1"), "1");
        assert_eq!(v(&it, "i2"), "0");
        assert_eq!(v(&it, "i3"), "0 2");
        assert_eq!(v(&it, "i4"), "y22");
        assert_eq!(v(&it, "i5"), "2");
        assert_eq!(v(&it, "i6"), "-1");
        assert_eq!(v(&it, "r1"), "b c d");
        assert_eq!(v(&it, "r2"), "c");
        assert_eq!(v(&it, "r3"), "");
        assert_eq!(v(&it, "j"), "a,b,c d");
        assert_eq!(v(&it, "sp"), "a b {} c");
        assert_eq!(v(&it, "sp2"), "a b");
        assert_eq!(v(&it, "ev"), "a b c");
        for src in [
            "lsort -integer {1 x}\n",
            "lsort -bogus {1}\n",
            "lsearch {a}\n",
            "lrange {a b} x 1\n",
            "join\n",
            "lsearch -regexp {a} {(}\n",
            "set x 1.5\nincr x\n",
        ] {
            let it = run(src);
            assert_eq!(it.diags.len(), 1, "{src}");
            assert_eq!(it.diags[0].rule, "SDC-E01", "{src}");
        }
    }

    #[test]
    fn format_command() {
        let f = |fmt: &str, a: &[&str]| {
            tcl_format(fmt, &a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
        };
        assert_eq!(
            f("%d|%5d|%-5d|%05d|%+d", &["7", "7", "7", "-7", "7"]).unwrap(),
            "7|    7|7    |-0007|+7"
        );
        assert_eq!(
            f("%s=%x/%X/%#x/%o", &["v", "255", "255", "255", "8"]).unwrap(),
            "v=ff/FF/0xff/10"
        );
        assert_eq!(
            f("%.3f|%8.2f|%f", &["3.14159", "2.5", "1"]).unwrap(),
            "3.142|    2.50|1.000000"
        );
        assert_eq!(
            f("%e|%.2E", &["12345.678", "0.00012"]).unwrap(),
            "1.234568e+04|1.20E-04"
        );
        assert_eq!(
            f("%g|%g|%g", &["100000", "1e-5", "0.5"]).unwrap(),
            "100000|1e-05|0.5"
        );
        assert_eq!(
            f("%.2s|%%|%c|%*d", &["abc", "65", "4", "1"]).unwrap(),
            "ab|%|A|   1"
        );
        assert!(f("%d", &[]).is_err());
        assert!(f("%d", &["x"]).is_err());
        assert!(f("%q", &["1"]).is_err());
        assert!(f("%", &["1"]).is_err());
        assert!(f("%999999999d", &["1"]).is_err());
        let it = run("set p [format \"clk_%02d\" 3]\n");
        assert_eq!(v(&it, "p"), "clk_03");
    }

    #[test]
    fn string_command() {
        let it = run(r#"
set a [string match -nocase CLK* clk_core]
set b [string equal -length 3 abcX abcY]
set c [string compare b a]
set d [string map {/ _ u_ U_} u_top/u_core]
set e [string length "héllo"]
set f [string range abcdef 1 end-1]
set g [string index abc end]
set h [string first b abcb]
set h2 [string first b abcb 2]
set i [string last b abcb]
set j [string tolower ABC][string toupper abc]
set k [string trim "  x  "]|[string trimleft xxaxx x]|[string trimright xxaxx x]
set l [string repeat ab 3]
set m [string is integer -strict 0x1F][string is integer {}][string is integer -strict {}]
set n [string reverse abc]
"#);
        assert_eq!(rules(&it), vec![]);
        assert_eq!(v(&it, "a"), "1");
        assert_eq!(v(&it, "b"), "1");
        assert_eq!(v(&it, "c"), "1");
        assert_eq!(v(&it, "d"), "U_top_U_core");
        assert_eq!(v(&it, "e"), "5");
        assert_eq!(v(&it, "f"), "bcde");
        assert_eq!(v(&it, "g"), "c");
        assert_eq!(v(&it, "h"), "1");
        assert_eq!(v(&it, "h2"), "3");
        assert_eq!(v(&it, "i"), "3");
        assert_eq!(v(&it, "j"), "abcABC");
        assert_eq!(v(&it, "k"), "x|axx|xxa");
        assert_eq!(v(&it, "l"), "ababab");
        assert_eq!(v(&it, "m"), "110");
        assert_eq!(v(&it, "n"), "cba");
        for src in [
            "string\n",
            "string bogus x\n",
            "string length\n",
            "string map {a} b\n",
            "string repeat x 99999999999\n",
            "string range abc x 1\n",
        ] {
            let it = run(src);
            assert_eq!(rules(&it), vec![("SDC-E01", 1)], "{src}");
        }
    }

    #[test]
    fn regexp_and_regsub() {
        let it = run(r#"
set m [regexp {u_(\w+)/(sync)_[0-9]+} top/u_core/sync_12 all inst kind]
set n [regexp -nocase {^CLK} clk_a]
set o [regexp {^x} clk_a nomatch]
set cnt [regexp -all {a} banana]
set inl [regexp -inline {(\d+)-(\d+)} "r 10-20"]
regexp -indices {b+} abbbc idx
set s1 [regsub {_\d+$} sync_12 {}]
set s2 [regsub -all {a} banana {<&>}]
set s3 [regsub -all {(\w+)/(\w+)} "a/b c/d" {\2.\1}]
set k [regsub -all {x*} abc - out]
"#);
        assert_eq!(rules(&it), vec![]);
        assert_eq!(v(&it, "m"), "1");
        assert_eq!(v(&it, "all"), "u_core/sync_12");
        assert_eq!(v(&it, "inst"), "core");
        assert_eq!(v(&it, "kind"), "sync");
        assert_eq!(v(&it, "n"), "1");
        assert_eq!(v(&it, "o"), "0");
        assert_eq!(it.get_var("nomatch"), None);
        assert_eq!(v(&it, "cnt"), "3");
        assert_eq!(v(&it, "inl"), "10-20 10 20");
        assert_eq!(v(&it, "idx"), "1 3");
        assert_eq!(v(&it, "s1"), "sync");
        assert_eq!(v(&it, "s2"), "b<a>n<a>n<a>");
        assert_eq!(v(&it, "s3"), "b.a d.c");
        assert_eq!(v(&it, "out"), "-a-b-c-");
        assert_eq!(v(&it, "k"), "4");
        // bad patterns and runaway patterns are Tcl errors, not hangs
        for src in [
            "regexp {(} x\n",
            "regexp -bogus a b\n",
            "regsub a b\n",
            "regexp {(a|a)*(a|a)*(a|a)*(a|a)*c} aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n",
        ] {
            let it = run(src);
            assert_eq!(rules(&it), vec![("SDC-E01", 1)], "{src}");
        }
    }

    #[test]
    fn catch_arrays_switch() {
        let it = run(r#"
set r1 [catch {error "boom"} msg1]
set r2 [catch {set ok 5} msg2]
set r3 [catch {nosuchvar_read $zz} msg3]
proc p {} { return 7 }
set r4 [catch {return 3} msg4]
array set per {clk_a 10 clk_b 4}
set per(clk_c) 2.5
set k clk_b
set x $per($k)
set y $per([string tolower CLK_A])
set names [array names per]
set sz [array size per]
set ex [array exists per][array exists nope]
set got [array get per clk_c]
array unset per clk_a
set names2 [array names per]
set s1 [switch -glob -- u_sync_3 { u_core* {set z core} u_sync* - u_meta* {set z sync} default {set z other} }]
set s2 [switch abc x {set z 1} default {set z dflt}]
set s3 [switch -regexp clk_12 {^clk_\d+$} {set z re}]
set s4 [switch nothing a {set z 1}]
proc fill {arr} { upvar $arr a; set a(one) 1; return [array size a] }
set fsz [fill tbl]
set t1 $tbl(one)
"#);
        assert_eq!(rules(&it), vec![]);
        assert_eq!(v(&it, "r1"), "1");
        assert_eq!(v(&it, "msg1"), "boom");
        assert_eq!(v(&it, "r2"), "0");
        assert_eq!(v(&it, "msg2"), "5");
        assert_eq!(v(&it, "r3"), "1");
        assert!(v(&it, "msg3").contains("no such variable"));
        assert_eq!(v(&it, "r4"), "2");
        assert_eq!(v(&it, "x"), "4");
        assert_eq!(v(&it, "y"), "10");
        assert_eq!(v(&it, "names"), "clk_a clk_b clk_c");
        assert_eq!(v(&it, "sz"), "3");
        assert_eq!(v(&it, "ex"), "10");
        assert_eq!(v(&it, "got"), "clk_c 2.5");
        assert_eq!(v(&it, "names2"), "clk_b clk_c");
        assert_eq!(v(&it, "s1"), "sync");
        assert_eq!(v(&it, "s2"), "dflt");
        assert_eq!(v(&it, "s3"), "re");
        assert_eq!(v(&it, "s4"), "");
        assert_eq!(v(&it, "fsz"), "1");
        assert_eq!(v(&it, "t1"), "1");
        // errors
        for (src, line) in [
            ("array set a {1 2 3}\n", 1),
            ("array bogus a\n", 1),
            ("switch x\n", 1),
            ("switch x {a}\n", 1),
            ("switch a a - b -\n", 1),
            ("set a(1) 2\nputs $a(2)\n", 2),
            ("catch\n", 1),
        ] {
            let it = run(src);
            assert_eq!(rules(&it), vec![("SDC-E01", line)], "{src}");
        }
        // an error in a switch body is located at its own line
        let it = run("switch a {\n  a {\n    error bad\n  }\n}\n");
        assert_eq!(rules(&it), vec![("SDC-E03", 3)]);
        // unset of an array removes its elements
        let it = run("set a(1) x\nunset a\nset e [array exists a]\n");
        assert_eq!(v(&it, "e"), "0");
    }

    #[test]
    fn escaped_newlines_count_lines() {
        let it = run("set a [list 1 \\\n 2]\nset b {x \\\n y}\nerror here\n");
        assert_eq!(rules(&it), vec![("SDC-E03", 5)]);
    }

    #[test]
    fn new_commands_are_builtins() {
        let it = run("proc for {a} {}\nproc foreach_in_collection {a} {}\nproc lsort {a} {}\n");
        assert_eq!(
            rules(&it),
            vec![("SDC-W04", 1), ("SDC-W04", 2), ("SDC-W04", 3)]
        );
        let it = run("set c [info commands regsu*]\n");
        assert_eq!(v(&it, "c"), "regsub");
    }
}
