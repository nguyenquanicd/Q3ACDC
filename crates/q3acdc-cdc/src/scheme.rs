//! Synchronizer schemes as rules, matched by a bottom-up tree automaton
//! (brainstorm §3.3).
//!
//! The rules (`schemes.q3rules`) are tree patterns over a small labelled view
//! of a destination cell. They compile to a deterministic bottom-up tree
//! automaton: the state of a node is the set of pattern sub-terms that match
//! it, computed from the node's label and its children's states only. The
//! transition table is filled lazily, one entry per new (label, child states)
//! combination, so a run is linear in the tree size and never backtracks. The
//! first rule whose root is in the state of the cell wins; a top-down pass
//! over that one rule then reads its `@` bindings.
//!
//! Adding a scheme is adding a rule (and, for a new scheme name, its action
//! in the analysis).

use q3acdc_domain::Domains;
use q3acdc_sir::{CellKind, CombOp, NONE, Role, Sir};
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum Label {
    Flop,
    Latch,
    Sync,
    Other,
    Mux2,
    Sig,
    None,
    Active,
    Inactive,
    Live,
    Const,
    SelfQ,
}

impl Label {
    fn parse(s: &str) -> Option<Label> {
        Some(match s {
            "FLOP" => Label::Flop,
            "LATCH" => Label::Latch,
            "SYNC" => Label::Sync,
            "OTHER" => Label::Other,
            "MUX2" => Label::Mux2,
            "SIG" => Label::Sig,
            "NONE" => Label::None,
            "ACTIVE" => Label::Active,
            "INACTIVE" => Label::Inactive,
            "LIVE" => Label::Live,
            "CONST" => Label::Const,
            "SELF" => Label::SelfQ,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum Pin {
    D,
    E,
    S,
    A,
    B,
}

impl Pin {
    fn parse(s: &str) -> Option<Pin> {
        Some(match s {
            "D" => Pin::D,
            "E" => Pin::E,
            "S" => Pin::S,
            "A" => Pin::A,
            "B" => Pin::B,
            _ => return None,
        })
    }
}

/// Scheme names the analysis knows how to act on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scheme {
    /// data-hold capture qualified by a control (binding `ctl`)
    Hold,
    Latch,
    LibSync,
    Nff,
    None,
}

impl Scheme {
    fn parse(s: &str) -> Option<Scheme> {
        Some(match s {
            "hold" => Scheme::Hold,
            "latch" => Scheme::Latch,
            "lib_sync" => Scheme::LibSync,
            "nff" => Scheme::Nff,
            "none" => Scheme::None,
            _ => return None,
        })
    }
}

/// One pattern sub-term.
#[derive(Debug)]
struct Sub {
    /// `None`: wildcard.
    label: Option<Label>,
    args: Vec<(Pin, usize)>,
    bind: Option<String>,
}

/// Compiled rule set.
#[derive(Debug)]
pub struct Rules {
    subs: Vec<Sub>,
    /// (scheme, root sub-term), in priority order.
    rules: Vec<(Scheme, usize)>,
    /// Text of each rule, whitespace-normalised (what a template hash covers).
    texts: Vec<String>,
}

struct P<'a> {
    s: &'a [u8],
    i: usize,
}

impl P<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn word(&mut self) -> String {
        self.ws();
        let st = self.i;
        while self.i < self.s.len()
            && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'_')
        {
            self.i += 1;
        }
        String::from_utf8_lossy(&self.s[st..self.i]).into_owned()
    }
    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        if self.s.get(self.i) == Some(&c) {
            self.i += 1;
            true
        } else {
            false
        }
    }
}

impl Rules {
    /// Parse and compile a rule file.
    pub fn parse(text: &str) -> Result<Rules, String> {
        let mut r = Rules {
            subs: Vec::new(),
            rules: Vec::new(),
            texts: Vec::new(),
        };
        for (ln, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let at = |m: String| format!("schemes line {}: {m}", ln + 1);
            let mut p = P {
                s: line.as_bytes(),
                i: 0,
            };
            if p.word() != "scheme" {
                return Err(at("expected 'scheme <name> <pattern>'".into()));
            }
            let name = p.word();
            let scheme =
                Scheme::parse(&name).ok_or_else(|| at(format!("unknown scheme '{name}'")))?;
            let root = r.pattern(&mut p).map_err(at)?;
            p.ws();
            if p.i != p.s.len() {
                return Err(at(format!(
                    "unexpected text '{}'",
                    String::from_utf8_lossy(&p.s[p.i..])
                )));
            }
            r.rules.push((scheme, root));
            r.texts
                .push(line.split_whitespace().collect::<Vec<_>>().join(" "));
        }
        if r.rules.is_empty() {
            return Err("schemes: no rule".into());
        }
        Ok(r)
    }

    /// Rules, in priority order.
    pub fn len(&self) -> usize {
        self.rules.len()
    }
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }
    pub fn scheme(&self, i: usize) -> Scheme {
        self.rules[i].0
    }
    pub fn text(&self, i: usize) -> &str {
        &self.texts[i]
    }

    /// The template of rule `i` as a gate netlist (module `tpl`), for its
    /// one-time proof: the root flop is `h` (output net `q`, clock port `ck`),
    /// every `@` name is an input port of that name, and every part the
    /// pattern leaves open (an unmentioned pin, `_`, `SIG`, `LIVE`, `CONST`)
    /// is a free input port. Free inputs over-approximate any instance that
    /// matches, so what holds for the template holds for every instance.
    /// `None` when the root is not a flop.
    pub fn template_netlist(&self, i: usize) -> Option<String> {
        let root = &self.subs[self.rules[i].1];
        if root.label != Some(Label::Flop) {
            return None;
        }
        let mut ports: Vec<String> = vec!["ck".into()];
        let mut cells: Vec<String> = Vec::new();
        let mut free = 0;
        let mut port = |sub: &Sub, ports: &mut Vec<String>| -> String {
            let name = match &sub.bind {
                Some(b) => b.clone(),
                None => {
                    free += 1;
                    format!("x{free}")
                }
            };
            if !ports.contains(&name) {
                ports.push(name.clone());
            }
            name
        };
        let open = Sub {
            label: None,
            args: Vec::new(),
            bind: None,
        };
        let arg = |s: &Sub, pin: Pin| -> Option<usize> {
            s.args.iter().find(|a| a.0 == pin).map(|a| a.1)
        };
        // E: tied inactive (pattern INACTIVE) or a port
        let e = match arg(root, Pin::E).map(|k| &self.subs[k]) {
            Some(s) if s.label == Some(Label::Inactive) => None,
            Some(s) => Some(port(s, &mut ports)),
            None => Some(port(&open, &mut ports)),
        };
        // D: a mux of the pattern, SELF, or a port
        let d = match arg(root, Pin::D).map(|k| &self.subs[k]) {
            Some(s) if s.label == Some(Label::SelfQ) => "q".to_string(),
            Some(s) if s.label == Some(Label::Mux2) => {
                let mut pins = Vec::new();
                for pin in [Pin::A, Pin::B, Pin::S] {
                    let net = match arg(s, pin).map(|k| &self.subs[k]) {
                        Some(x) if x.label == Some(Label::SelfQ) => "q".to_string(),
                        Some(x) => port(x, &mut ports),
                        None => port(&open, &mut ports),
                    };
                    pins.push(format!(".{pin:?}({net})"));
                }
                let m = s
                    .bind
                    .clone()
                    .map(|b| format!("{b}_m"))
                    .unwrap_or("m".into());
                cells.push(format!("q3_mux2 {m} ({}, .Y(dmux));", pins.join(", ")));
                "dmux".to_string()
            }
            Some(s) => port(s, &mut ports),
            None => port(&open, &mut ports),
        };
        match e {
            Some(e) => cells.push(format!("q3_dffe h (.CK(ck), .D({d}), .E({e}), .Q(q));")),
            None => cells.push(format!("q3_dff h (.CK(ck), .D({d}), .Q(q));")),
        }
        let mut v = format!(
            "module tpl ({}, q);\n  input {};\n  output q;\n",
            ports.join(", "),
            ports.join(", ")
        );
        for c in cells {
            v.push_str("  ");
            v.push_str(&c);
            v.push('\n');
        }
        v.push_str("endmodule\n");
        Some(v)
    }

    fn pattern(&mut self, p: &mut P) -> Result<usize, String> {
        let label = if p.eat(b'_') {
            None
        } else {
            let w = p.word();
            Some(Label::parse(&w).ok_or_else(|| format!("unknown label '{w}'"))?)
        };
        let mut args = Vec::new();
        if p.eat(b'(') {
            loop {
                let w = p.word();
                let pin = Pin::parse(&w).ok_or_else(|| format!("unknown pin '{w}'"))?;
                if !p.eat(b'=') {
                    return Err(format!("expected '=' after pin {w}"));
                }
                if args.iter().any(|(q, _)| *q == pin) {
                    return Err(format!("pin {w} given twice"));
                }
                let sub = self.pattern(p)?;
                args.push((pin, sub));
                if p.eat(b')') {
                    break;
                }
                if !p.eat(b',') {
                    return Err("expected ',' or ')'".into());
                }
            }
        }
        let bind = if p.eat(b'@') {
            let v = p.word();
            if v.is_empty() {
                return Err("expected a name after '@'".into());
            }
            Some(v)
        } else {
            None
        };
        self.subs.push(Sub { label, args, bind });
        Ok(self.subs.len() - 1)
    }
}

/// The built-in rules (`schemes.q3rules`).
pub fn builtin() -> &'static Rules {
    static R: OnceLock<Rules> = OnceLock::new();
    R.get_or_init(|| Rules::parse(include_str!("schemes.q3rules")).expect("schemes.q3rules"))
}

/// A node of the labelled view; `net` is what a binding returns.
#[derive(Clone, Debug)]
pub struct Node {
    pub label: Label,
    pub net: u32,
    pub kids: Vec<(Pin, Node)>,
}

impl Node {
    fn leaf(label: Label, net: u32) -> Node {
        Node {
            label,
            net,
            kids: Vec::new(),
        }
    }
    fn kid(&self, pin: Pin) -> Option<&Node> {
        self.kids.iter().find(|k| k.0 == pin).map(|k| &k.1)
    }
}

/// The automaton: interned states and the lazily filled transition table.
/// One per thread; results do not depend on the fill order.
pub struct Matcher {
    rules: &'static Rules,
    words: usize,
    states: Vec<Vec<u64>>,
    ids: HashMap<Vec<u64>, u32>,
    delta: HashMap<(Label, Vec<(Pin, u32)>), u32>,
}

impl Matcher {
    pub fn new(rules: &'static Rules) -> Matcher {
        Matcher {
            rules,
            words: rules.subs.len().div_ceil(64),
            states: Vec::new(),
            ids: HashMap::new(),
            delta: HashMap::new(),
        }
    }

    fn has(&self, st: u32, sub: usize) -> bool {
        self.states[st as usize][sub / 64] >> (sub % 64) & 1 == 1
    }

    /// State of `n` (children first).
    fn run(&mut self, n: &Node) -> u32 {
        let mut key: Vec<(Pin, u32)> = n.kids.iter().map(|(p, k)| (*p, self.run(k))).collect();
        key.sort();
        if let Some(&s) = self.delta.get(&(n.label, key.clone())) {
            return s;
        }
        let mut set = vec![0u64; self.words];
        // sub-terms are stored children first, so one pass suffices
        for (i, sub) in self.rules.subs.iter().enumerate() {
            let ok = sub.label.is_none_or(|l| l == n.label)
                && sub.args.iter().all(|&(pin, q)| {
                    key.iter()
                        .find(|k| k.0 == pin)
                        .is_some_and(|&(_, ks)| self.has(ks, q))
                });
            if ok {
                set[i / 64] |= 1 << (i % 64);
            }
        }
        let id = match self.ids.get(&set) {
            Some(&id) => id,
            None => {
                let id = self.states.len() as u32;
                self.states.push(set.clone());
                self.ids.insert(set, id);
                id
            }
        };
        self.delta.insert((n.label, key), id);
        id
    }

    /// Scheme of the tree and the nets its `@` names bind.
    pub fn classify(&mut self, n: &Node) -> (Scheme, Vec<(String, u32)>) {
        let (s, _, b) = self.classify_rule(n);
        (s, b)
    }

    /// Like `classify`, with the index of the rule that matched (`usize::MAX`
    /// when none did).
    pub fn classify_rule(&mut self, n: &Node) -> (Scheme, usize, Vec<(String, u32)>) {
        let st = self.run(n);
        let rules = self.rules;
        for (i, &(scheme, root)) in rules.rules.iter().enumerate() {
            if self.has(st, root) {
                let mut binds = Vec::new();
                collect(rules, root, n, &mut binds);
                return (scheme, i, binds);
            }
        }
        (Scheme::None, usize::MAX, Vec::new())
    }

    /// Distinct states and transitions built so far.
    pub fn size(&self) -> (usize, usize) {
        (self.states.len(), self.delta.len())
    }
}

fn collect(r: &Rules, sub: usize, n: &Node, out: &mut Vec<(String, u32)>) {
    let s = &r.subs[sub];
    if let Some(b) = &s.bind {
        out.push((b.clone(), n.net));
    }
    for &(pin, q) in &s.args {
        if let Some(k) = n.kid(pin) {
            collect(r, q, k, out);
        }
    }
}

/// Follow buffers backwards to the net that really drives `n`.
pub(crate) fn through_bufs(sir: &Sir, mut n: u32) -> u32 {
    for _ in 0..64 {
        match sir.driver_cell(n) {
            Some(c) if { sir.cells[c as usize].kind } == CellKind::Comb(CombOp::Buf) => {
                let i = sir.net_of(c, Role::In);
                if i == NONE {
                    break;
                }
                n = i;
            }
            _ => break,
        }
    }
    n
}

/// The labelled view of destination cell `c` (see `schemes.q3rules`).
pub fn tree_of(sir: &Sir, d: &Domains, c: u32) -> Node {
    let kind = sir.cells[c as usize].kind;
    let label = match kind {
        CellKind::Flop { .. } => Label::Flop,
        CellKind::Latch { .. } => Label::Latch,
        CellKind::Sync { .. } => Label::Sync,
        _ => Label::Other,
    };
    let mut root = Node::leaf(label, NONE);
    if label != Label::Flop {
        return root;
    }
    let en = sir.net_of(c, Role::En);
    let e = if en != NONE && d.consts[en as usize] != Some(true) {
        Node::leaf(Label::Active, en)
    } else {
        Node::leaf(Label::Inactive, en)
    };
    let q = sir.net_of(c, Role::Q);
    let dn = sir.net_of(c, Role::D);
    let dk = if q == NONE || dn == NONE {
        Node::leaf(Label::None, dn)
    } else {
        let src = through_bufs(sir, dn);
        match sir.driver_cell(src) {
            Some(m) if { sir.cells[m as usize].kind } == CellKind::Comb(CombOp::Mux2) => {
                let s = sir.net_of(m, Role::Sel);
                let sel = if s == NONE {
                    Node::leaf(Label::None, s)
                } else if d.consts[s as usize].is_some() {
                    Node::leaf(Label::Const, s)
                } else {
                    Node::leaf(Label::Live, s)
                };
                let mut mux = Node::leaf(Label::Mux2, src);
                mux.kids.push((Pin::S, sel));
                let ins = sir
                    .cell_pins(m)
                    .filter(|&p| sir.pins[p].role() == Role::In)
                    .map(|p| sir.pins[p].net);
                for (pin, n) in [Pin::A, Pin::B].into_iter().zip(ins) {
                    let l = if n != NONE && through_bufs(sir, n) == q {
                        Label::SelfQ
                    } else {
                        Label::Sig
                    };
                    mux.kids.push((pin, Node::leaf(l, n)));
                }
                mux
            }
            _ => Node::leaf(Label::Sig, src),
        }
    };
    root.kids.push((Pin::E, e));
    root.kids.push((Pin::D, dk));
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flop(e: Label, d: Node) -> Node {
        Node {
            label: Label::Flop,
            net: NONE,
            kids: vec![(Pin::E, Node::leaf(e, 7)), (Pin::D, d)],
        }
    }

    fn mux(s: Label, a: Label, b: Label) -> Node {
        Node {
            label: Label::Mux2,
            net: 1,
            kids: vec![
                (Pin::S, Node::leaf(s, 9)),
                (Pin::A, Node::leaf(a, 2)),
                (Pin::B, Node::leaf(b, 3)),
            ],
        }
    }

    #[test]
    fn builtin_rules_classify() {
        let mut m = Matcher::new(builtin());
        let c = |m: &mut Matcher, n: &Node| m.classify(n);
        assert_eq!(
            c(&mut m, &flop(Label::Active, Node::leaf(Label::Sig, 1))),
            (Scheme::Hold, vec![("ctl".into(), 7)])
        );
        assert_eq!(
            c(
                &mut m,
                &flop(Label::Inactive, mux(Label::Live, Label::Sig, Label::SelfQ))
            ),
            (Scheme::Hold, vec![("ctl".into(), 9)])
        );
        assert_eq!(
            c(
                &mut m,
                &flop(Label::Inactive, mux(Label::Const, Label::Sig, Label::SelfQ))
            )
            .0,
            Scheme::Nff
        );
        assert_eq!(
            c(&mut m, &flop(Label::Inactive, Node::leaf(Label::Sig, 1))).0,
            Scheme::Nff
        );
        assert_eq!(c(&mut m, &Node::leaf(Label::Latch, NONE)).0, Scheme::Latch);
        assert_eq!(c(&mut m, &Node::leaf(Label::Sync, NONE)).0, Scheme::LibSync);
        assert_eq!(c(&mut m, &Node::leaf(Label::Other, NONE)).0, Scheme::None);
        // the table is reused: a repeated tree adds no transition
        let before = m.size();
        c(&mut m, &flop(Label::Inactive, Node::leaf(Label::Sig, 5)));
        assert_eq!(m.size(), before);
    }

    #[test]
    fn rule_errors_name_the_line() {
        for (text, want) in [
            ("scheme bogus FLOP", "unknown scheme"),
            ("scheme nff FLIP", "unknown label"),
            ("scheme nff FLOP(Q=SIG)", "unknown pin"),
            ("scheme nff FLOP(D=SIG", "expected ',' or ')'"),
            ("scheme nff FLOP(D=SIG, D=SIG)", "given twice"),
            ("\nscheme nff FLOP extra", "line 2"),
            ("# nothing", "no rule"),
        ] {
            let e = Rules::parse(text).unwrap_err();
            assert!(e.contains(want), "{text:?}: {e}");
        }
    }
}
