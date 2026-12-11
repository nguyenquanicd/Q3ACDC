//! A small backtracking regular-expression matcher for `regexp`, `regsub`,
//! `lsearch -regexp` and `switch -regexp` (std only).
//!
//! Supported subset: literal characters; `.` (any character); bracket
//! expressions `[abc]`, `[a-z]`, `[^...]` with the classes `[:alpha:]`,
//! `[:digit:]`, `[:alnum:]`, `[:upper:]`, `[:lower:]`, `[:space:]`,
//! `[:xdigit:]`, `[:punct:]`, `[:word:]`; the escapes `\d \D \w \W \s \S`,
//! `\n \t` and `\<char>` for a literal; anchors `^` and `$` (start and end of
//! the string); groups `( )` (capturing) and `(?: )`; alternation `|`; the
//! quantifiers `*`, `+`, `?`, `{m}`, `{m,}`, `{m,n}` (at most 255), each
//! greedy or, followed by `?`, lazy. Matching is leftmost, first alternative
//! first (Perl style). Back references, look-around and the other Tcl ARE
//! extensions are rejected with an error.
//!
//! Every executed instruction counts against a step budget, so a pathological
//! pattern stops with an error instead of running away.

const MAX_PROG: usize = 20_000;
const MAX_REP: u32 = 255;
const MAX_DEPTH: u32 = 100;
const MAX_STACK: usize = 500_000;
const UNSET: usize = usize::MAX;

#[derive(Clone, Debug)]
struct Class {
    ranges: Vec<(char, char)>,
    neg: bool,
}

impl Class {
    fn has(&self, c: char, nocase: bool) -> bool {
        let inr = |c: char| self.ranges.iter().any(|&(a, b)| a <= c && c <= b);
        let m = inr(c)
            || (nocase
                && (c.to_lowercase().next().is_some_and(inr)
                    || c.to_uppercase().next().is_some_and(inr)));
        m != self.neg
    }
}

#[derive(Clone, Debug)]
enum Ast {
    Lit(char),
    Any,
    Class(Class),
    Bol,
    Eol,
    Group(Box<Ast>, Option<usize>),
    Cat(Vec<Ast>),
    Alt(Vec<Ast>),
    Rep {
        node: Box<Ast>,
        min: u32,
        max: Option<u32>,
        greedy: bool,
    },
}

#[derive(Clone, Copy, Debug)]
enum Inst {
    Char(char),
    Any,
    Class(usize),
    Bol,
    Eol,
    /// Try the first target, backtrack to the second.
    Split(usize, usize),
    Jmp(usize),
    /// Record the position in a slot (captures and loop marks).
    Save(usize),
    /// Fail unless the position moved since the slot was saved (stops empty loops).
    Progress(usize),
    Match,
}

#[derive(Clone, Debug)]
pub struct Regex {
    prog: Vec<Inst>,
    classes: Vec<Class>,
    groups: usize,
    slots: usize,
    nocase: bool,
    /// The pattern starts with `^`: only position 0 can match.
    anchored: bool,
}

/// Capture positions of one match: group 0 is the whole match; each is a
/// half-open range of character indices, `None` when the group did not take part.
pub type Captures = Vec<Option<(usize, usize)>>;

struct Parser<'a> {
    c: &'a [char],
    i: usize,
    groups: usize,
    nocase: bool,
    depth: u32,
}

fn fold(c: char, nocase: bool) -> char {
    if nocase {
        c.to_lowercase().next().unwrap_or(c)
    } else {
        c
    }
}

fn named_class(name: &str) -> Option<Vec<(char, char)>> {
    Some(match name {
        "alpha" => vec![('a', 'z'), ('A', 'Z')],
        "digit" => vec![('0', '9')],
        "alnum" => vec![('a', 'z'), ('A', 'Z'), ('0', '9')],
        "upper" => vec![('A', 'Z')],
        "lower" => vec![('a', 'z')],
        "space" => vec![(' ', ' '), ('\t', '\r')],
        "xdigit" => vec![('0', '9'), ('a', 'f'), ('A', 'F')],
        "punct" => vec![('!', '/'), (':', '@'), ('[', '`'), ('{', '~')],
        "word" => vec![('a', 'z'), ('A', 'Z'), ('0', '9'), ('_', '_')],
        _ => return None,
    })
}

/// The class of `\d`, `\w`, `\s` (and whether the upper-case form negates it).
fn escape_class(e: char) -> Option<(Vec<(char, char)>, bool)> {
    let (n, neg) = match e {
        'd' => ("digit", false),
        'D' => ("digit", true),
        'w' => ("word", false),
        'W' => ("word", true),
        's' => ("space", false),
        'S' => ("space", true),
        _ => return None,
    };
    Some((named_class(n)?, neg))
}

fn escape_char(e: char) -> Result<char, String> {
    match e {
        'n' => Ok('\n'),
        't' => Ok('\t'),
        'r' => Ok('\r'),
        '0'..='9' => Err("back references are not supported in regular expressions".into()),
        c if c.is_ascii_alphabetic() => {
            Err(format!("unsupported escape '\\{c}' in regular expression"))
        }
        c => Ok(c),
    }
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    fn alt(&mut self) -> Result<Ast, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("regular expression nested too deeply".into());
        }
        let mut alts = vec![self.cat()?];
        while self.peek() == Some('|') {
            self.i += 1;
            alts.push(self.cat()?);
        }
        self.depth -= 1;
        Ok(if alts.len() == 1 {
            alts.pop().unwrap_or(Ast::Cat(vec![]))
        } else {
            Ast::Alt(alts)
        })
    }

    fn cat(&mut self) -> Result<Ast, String> {
        let mut items = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == '|' || ch == ')' {
                break;
            }
            let atom = self.atom()?;
            let atom = self.quant(atom)?;
            items.push(atom);
        }
        Ok(Ast::Cat(items))
    }

    fn atom(&mut self) -> Result<Ast, String> {
        let ch = self.c[self.i];
        self.i += 1;
        Ok(match ch {
            '(' => {
                let cap = if self.c[self.i..].starts_with(&['?', ':']) {
                    self.i += 2;
                    None
                } else if self.peek() == Some('?') {
                    return Err("unsupported (? group in regular expression".into());
                } else {
                    self.groups += 1;
                    Some(self.groups)
                };
                let inner = self.alt()?;
                if self.peek() != Some(')') {
                    return Err("parentheses () not balanced in regular expression".into());
                }
                self.i += 1;
                Ast::Group(Box::new(inner), cap)
            }
            '[' => Ast::Class(self.class()?),
            '.' => Ast::Any,
            '^' => Ast::Bol,
            '$' => Ast::Eol,
            '\\' => {
                let Some(e) = self.peek() else {
                    return Err("trailing backslash in regular expression".into());
                };
                self.i += 1;
                match escape_class(e) {
                    Some((ranges, neg)) => Ast::Class(Class { ranges, neg }),
                    None => Ast::Lit(fold(escape_char(e)?, self.nocase)),
                }
            }
            '*' | '+' | '?' => {
                return Err("quantifier operand invalid in regular expression".into());
            }
            '{' if self.counted_at(self.i - 1).is_some() => {
                return Err("quantifier operand invalid in regular expression".into());
            }
            c => Ast::Lit(fold(c, self.nocase)),
        })
    }

    /// A `{m}`, `{m,}` or `{m,n}` quantifier at position `at`: (min, max, length).
    fn counted_at(&self, at: usize) -> Option<(u32, Option<u32>, usize)> {
        let rest = &self.c[at..];
        if rest.first() != Some(&'{') {
            return None;
        }
        let end = rest.iter().position(|&c| c == '}')?;
        let body: String = rest[1..end].iter().collect();
        let num = |s: &str| -> Option<u32> {
            (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                .then(|| s.parse::<u32>().ok())
                .flatten()
        };
        let (min, max) = match body.split_once(',') {
            None => {
                let m = num(&body)?;
                (m, Some(m))
            }
            Some((a, "")) => (num(a)?, None),
            Some((a, b)) => (num(a)?, Some(num(b)?)),
        };
        Some((min, max, end + 1))
    }

    fn quant(&mut self, atom: Ast) -> Result<Ast, String> {
        let mut atom = atom;
        for round in 0..2 {
            let (min, max, len) = match self.peek() {
                Some('*') => (0, None, 1),
                Some('+') => (1, None, 1),
                Some('?') => (0, Some(1), 1),
                Some('{') => match self.counted_at(self.i) {
                    Some(q) => q,
                    None => return Ok(atom),
                },
                _ => return Ok(atom),
            };
            if round > 0 || matches!(atom, Ast::Bol | Ast::Eol) {
                return Err("quantifier operand invalid in regular expression".into());
            }
            if min > MAX_REP || max.is_some_and(|m| m > MAX_REP || m < min) {
                return Err("invalid repetition count in regular expression".into());
            }
            self.i += len;
            let greedy = if self.peek() == Some('?') {
                self.i += 1;
                false
            } else {
                true
            };
            atom = Ast::Rep {
                node: Box::new(atom),
                min,
                max,
                greedy,
            };
        }
        Ok(atom)
    }

    fn class(&mut self) -> Result<Class, String> {
        let unbalanced = || "brackets [] not balanced in regular expression".to_string();
        let mut cls = Class {
            ranges: Vec::new(),
            neg: false,
        };
        if self.peek() == Some('^') {
            cls.neg = true;
            self.i += 1;
        }
        let mut first = true;
        loop {
            let Some(ch) = self.peek() else {
                return Err(unbalanced());
            };
            if ch == ']' && !first {
                self.i += 1;
                break;
            }
            first = false;
            // [:name:]
            if ch == '[' && self.c.get(self.i + 1) == Some(&':') {
                let rest = &self.c[self.i + 2..];
                let end = rest
                    .windows(2)
                    .position(|w| w == [':', ']'])
                    .ok_or_else(unbalanced)?;
                let name: String = rest[..end].iter().collect();
                let r = named_class(&name)
                    .ok_or_else(|| format!("unknown character class '[:{name}:]'"))?;
                cls.ranges.extend(r);
                self.i += 2 + end + 2;
                continue;
            }
            let lo = if ch == '\\' {
                let e = *self.c.get(self.i + 1).ok_or_else(unbalanced)?;
                self.i += 2;
                if let Some((r, neg)) = escape_class(e) {
                    if neg {
                        return Err(format!("'\\{e}' is not supported inside brackets"));
                    }
                    cls.ranges.extend(r);
                    continue;
                }
                escape_char(e)?
            } else {
                self.i += 1;
                ch
            };
            let lo = fold(lo, self.nocase);
            if self.peek() == Some('-') && self.c.get(self.i + 1).is_some_and(|&c| c != ']') {
                let mut hi = self.c[self.i + 1];
                self.i += 2;
                if hi == '\\' {
                    let e = *self.c.get(self.i).ok_or_else(unbalanced)?;
                    self.i += 1;
                    hi = escape_char(e)?;
                }
                let hi = fold(hi, self.nocase);
                if hi < lo {
                    return Err("invalid character range in regular expression".into());
                }
                cls.ranges.push((lo, hi));
            } else {
                cls.ranges.push((lo, lo));
            }
        }
        Ok(cls)
    }
}

struct Compiler {
    prog: Vec<Inst>,
    classes: Vec<Class>,
    marks: usize,
    base: usize,
}

impl Compiler {
    fn emit(&mut self, i: Inst) -> Result<usize, String> {
        if self.prog.len() >= MAX_PROG {
            return Err("regular expression too large".into());
        }
        self.prog.push(i);
        Ok(self.prog.len() - 1)
    }

    fn node(&mut self, a: &Ast) -> Result<(), String> {
        match a {
            Ast::Lit(c) => {
                self.emit(Inst::Char(*c))?;
            }
            Ast::Any => {
                self.emit(Inst::Any)?;
            }
            Ast::Class(c) => {
                self.classes.push(c.clone());
                self.emit(Inst::Class(self.classes.len() - 1))?;
            }
            Ast::Bol => {
                self.emit(Inst::Bol)?;
            }
            Ast::Eol => {
                self.emit(Inst::Eol)?;
            }
            Ast::Group(inner, cap) => {
                if let Some(g) = cap {
                    self.emit(Inst::Save(2 * g))?;
                }
                self.node(inner)?;
                if let Some(g) = cap {
                    self.emit(Inst::Save(2 * g + 1))?;
                }
            }
            Ast::Cat(items) => {
                for it in items {
                    self.node(it)?;
                }
            }
            Ast::Alt(alts) => {
                let mut jumps = Vec::new();
                for (k, alt) in alts.iter().enumerate() {
                    if k + 1 < alts.len() {
                        let split = self.emit(Inst::Split(0, 0))?;
                        self.node(alt)?;
                        jumps.push(self.emit(Inst::Jmp(0))?);
                        let next = self.prog.len();
                        self.prog[split] = Inst::Split(split + 1, next);
                    } else {
                        self.node(alt)?;
                    }
                }
                let end = self.prog.len();
                for j in jumps {
                    self.prog[j] = Inst::Jmp(end);
                }
            }
            Ast::Rep {
                node,
                min,
                max,
                greedy,
            } => {
                for _ in 0..*min {
                    self.node(node)?;
                }
                let order = |a: usize, b: usize| {
                    if *greedy {
                        Inst::Split(a, b)
                    } else {
                        Inst::Split(b, a)
                    }
                };
                match max {
                    None => {
                        let mark = self.base + self.marks;
                        self.marks += 1;
                        let split = self.emit(Inst::Split(0, 0))?;
                        self.emit(Inst::Save(mark))?;
                        self.node(node)?;
                        self.emit(Inst::Progress(mark))?;
                        self.emit(Inst::Jmp(split))?;
                        let end = self.prog.len();
                        self.prog[split] = order(split + 1, end);
                    }
                    Some(m) => {
                        let mut splits = Vec::new();
                        for _ in *min..*m {
                            splits.push(self.emit(Inst::Split(0, 0))?);
                            self.node(node)?;
                        }
                        let end = self.prog.len();
                        for s in splits {
                            self.prog[s] = order(s + 1, end);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

impl Regex {
    pub fn new(pattern: &str, nocase: bool) -> Result<Regex, String> {
        let c: Vec<char> = pattern.chars().collect();
        let mut p = Parser {
            c: &c,
            i: 0,
            groups: 0,
            nocase,
            depth: 0,
        };
        let ast = p.alt()?;
        if p.i < c.len() {
            return Err("parentheses () not balanced in regular expression".into());
        }
        let anchored = match &ast {
            Ast::Cat(v) => matches!(v.first(), Some(Ast::Bol)),
            Ast::Bol => true,
            _ => false,
        };
        let mut cm = Compiler {
            prog: Vec::new(),
            classes: Vec::new(),
            marks: 0,
            base: 2 * (p.groups + 1),
        };
        cm.emit(Inst::Save(0))?;
        cm.node(&ast)?;
        cm.emit(Inst::Save(1))?;
        cm.emit(Inst::Match)?;
        Ok(Regex {
            slots: cm.base + cm.marks,
            prog: cm.prog,
            classes: cm.classes,
            groups: p.groups,
            nocase,
            anchored,
        })
    }

    /// Number of capturing groups (group 0 not counted).
    pub fn groups(&self) -> usize {
        self.groups
    }

    fn run_at(
        &self,
        t: &[char],
        start: usize,
        budget: &mut u64,
    ) -> Result<Option<Vec<usize>>, String> {
        let too_complex = || "regular expression too complex (step limit reached)".to_string();
        let mut stack: Vec<(usize, usize, Vec<usize>)> = vec![(0, start, vec![UNSET; self.slots])];
        while let Some((mut pc, mut pos, mut slots)) = stack.pop() {
            loop {
                if *budget == 0 {
                    return Err(too_complex());
                }
                *budget -= 1;
                match self.prog[pc] {
                    Inst::Char(c) => {
                        if pos < t.len() && fold(t[pos], self.nocase) == c {
                            pc += 1;
                            pos += 1;
                        } else {
                            break;
                        }
                    }
                    Inst::Any => {
                        if pos < t.len() {
                            pc += 1;
                            pos += 1;
                        } else {
                            break;
                        }
                    }
                    Inst::Class(k) => {
                        if pos < t.len() && self.classes[k].has(t[pos], self.nocase) {
                            pc += 1;
                            pos += 1;
                        } else {
                            break;
                        }
                    }
                    Inst::Bol => {
                        if pos == 0 {
                            pc += 1;
                        } else {
                            break;
                        }
                    }
                    Inst::Eol => {
                        if pos == t.len() {
                            pc += 1;
                        } else {
                            break;
                        }
                    }
                    Inst::Split(a, b) => {
                        if stack.len() >= MAX_STACK {
                            return Err(too_complex());
                        }
                        stack.push((b, pos, slots.clone()));
                        pc = a;
                    }
                    Inst::Jmp(a) => pc = a,
                    Inst::Save(k) => {
                        slots[k] = pos;
                        pc += 1;
                    }
                    Inst::Progress(k) => {
                        if slots[k] == pos {
                            break;
                        }
                        pc += 1;
                    }
                    Inst::Match => return Ok(Some(slots)),
                }
            }
        }
        Ok(None)
    }

    /// The first match starting at character index `from` or later.
    pub fn find_at(
        &self,
        text: &[char],
        from: usize,
        budget: &mut u64,
    ) -> Result<Option<Captures>, String> {
        if from > text.len() || (self.anchored && from > 0) {
            return Ok(None);
        }
        let last = if self.anchored { 0 } else { text.len() };
        for s in from..=last {
            if let Some(slots) = self.run_at(text, s, budget)? {
                let caps = (0..=self.groups)
                    .map(|g| {
                        let (a, b) = (slots[2 * g], slots[2 * g + 1]);
                        (a != UNSET && b != UNSET).then_some((a, b))
                    })
                    .collect();
                return Ok(Some(caps));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(p: &str, t: &str) -> Option<Vec<String>> {
        let r = Regex::new(p, false).unwrap();
        let tc: Vec<char> = t.chars().collect();
        let mut b = 1_000_000;
        r.find_at(&tc, 0, &mut b).unwrap().map(|caps| {
            caps.iter()
                .map(|c| c.map_or(String::new(), |(a, b)| tc[a..b].iter().collect()))
                .collect()
        })
    }

    #[test]
    fn subset() {
        assert_eq!(m("b+", "aabbbc").unwrap()[0], "bbb");
        assert_eq!(m("^a.c$", "abc").unwrap()[0], "abc");
        assert!(m("^a.c$", "abcd").is_none());
        assert!(m("^b", "ab").is_none());
        assert_eq!(
            m("(clk)_([a-z]+)", "u/clk_core/x").unwrap(),
            ["clk_core", "clk", "core"]
        );
        assert_eq!(m("x?y", "zy").unwrap()[0], "y");
        assert_eq!(m("[^0-9]+", "12ab3").unwrap()[0], "ab");
        assert_eq!(m("\\d{2,3}", "a1234").unwrap()[0], "123");
        assert_eq!(m("a{2}", "aaa").unwrap()[0], "aa");
        assert_eq!(m("cat|dog", "hotdog").unwrap()[0], "dog");
        assert_eq!(m("a.*?b", "aXbYb").unwrap()[0], "aXb");
        assert_eq!(m("a.*b", "aXbYb").unwrap()[0], "aXbYb");
        assert_eq!(m("(a)|(b)", "b").unwrap(), ["b", "", "b"]);
        assert_eq!(m("[[:upper:]]+", "abCDe").unwrap()[0], "CD");
        assert_eq!(m("\\.", "a.b").unwrap()[0], ".");
        assert_eq!(m("(a*)*b", "aab").unwrap()[0], "aab");
        assert!(m("(a*)*b", "aaaa").is_none());
        assert_eq!(m("", "abc").unwrap()[0], "");
        let r = Regex::new("ABC", true).unwrap();
        let t: Vec<char> = "xabcx".chars().collect();
        assert!(r.find_at(&t, 0, &mut 1000).unwrap().is_some());
    }

    #[test]
    fn errors_and_limits() {
        for bad in [
            "(a", "a)", "[a", "*a", "a**", "a+*", "a{3,1}", "\\1", "a{999}", "(?=a)", "\\q",
        ] {
            assert!(Regex::new(bad, false).is_err(), "{bad}");
        }
        // literal brace when not a quantifier
        assert_eq!(m("a{x", "a{x").unwrap()[0], "a{x");
        // exponential pattern: stops on the step budget
        let r = Regex::new("(a|a)*(a|a)*(a|a)*c", false).unwrap();
        let t: Vec<char> = "a".repeat(40).chars().collect();
        let mut b = 100_000;
        assert!(r.find_at(&t, 0, &mut b).is_err());
        // deep nesting is refused, not a stack overflow
        assert!(Regex::new(&"(".repeat(5000), false).is_err());
        // a long subject with .* does not recurse
        let t: Vec<char> = "x".repeat(100_000).chars().collect();
        let r = Regex::new("^.*y", false).unwrap();
        assert!(r.find_at(&t, 0, &mut 10_000_000).unwrap().is_none());
    }
}
