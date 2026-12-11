//! Object collections (0.4): `all_*`, `get_object_name`, `sizeof_collection`,
//! `foreach_in_collection`, `add_to_collection`, `remove_from_collection`,
//! `filter_collection`, `get_attribute`, the `-filter` and `-of_objects`
//! options of `get_*`, plus `set_units`.
//!
//! A collection is a value: an ordered list of design objects ([`Coll`]).
//! Its Tcl form is the list of encoded objects (`port:clk_a cell:u_core`) that
//! `get_*` has always returned, so collections pass through variables, procs
//! and every constraint command unchanged. Order is deterministic: the order of
//! the queries that built it (each query's results are sorted).

use super::*;

/// SDC commands handled here (a `proc` may not redefine them).
pub(super) const COLL_CMDS: &[&str] = &[
    "add_to_collection",
    "all_clocks",
    "all_inputs",
    "all_outputs",
    "all_registers",
    "filter_collection",
    "foreach_in_collection",
    "get_attribute",
    "get_object_name",
    "remove_from_collection",
    "set_units",
    "sizeof_collection",
];

/// A collection of design objects, in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Coll(pub Vec<Obj>);

impl Coll {
    fn render(&self) -> String {
        let v: Vec<String> = self.0.iter().map(Obj::encode).collect();
        list::join(&v)
    }
    fn push_unique(&mut self, o: Obj) {
        if !self.0.contains(&o) {
            self.0.push(o);
        }
    }
}

fn tf(b: bool) -> String {
    if b { "true" } else { "false" }.to_string()
}

// ------------------------------------------------------------ filter expressions

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Eq,
    Ne,
    Match,
    NoMatch,
    Lt,
    Le,
    Gt,
    Ge,
}

/// A `-filter` expression: `attr op value` terms (`==`, `!=`, `=~`, `!~`,
/// `<`, `<=`, `>`, `>=`), a bare attribute (true when its value is `true`
/// or `1`), `!`, `&&`, `||` and parentheses.
#[derive(Clone, Debug)]
enum Filter {
    And(Box<Filter>, Box<Filter>),
    Or(Box<Filter>, Box<Filter>),
    Not(Box<Filter>),
    Cmp(String, Op, String),
    Truthy(String),
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    LP,
    RP,
    Not,
    And,
    Or,
    Op(Op),
    Word(String),
}

fn lex_filter(s: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < c.len() {
        let ch = c[i];
        let two: String = c[i..c.len().min(i + 2)].iter().collect();
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        let op = match two.as_str() {
            "&&" => Some(Tok::And),
            "||" => Some(Tok::Or),
            "==" => Some(Tok::Op(Op::Eq)),
            "!=" => Some(Tok::Op(Op::Ne)),
            "=~" => Some(Tok::Op(Op::Match)),
            "!~" => Some(Tok::Op(Op::NoMatch)),
            "<=" => Some(Tok::Op(Op::Le)),
            ">=" => Some(Tok::Op(Op::Ge)),
            _ => None,
        };
        if let Some(t) = op {
            out.push(t);
            i += 2;
            continue;
        }
        match ch {
            '(' => out.push(Tok::LP),
            ')' => out.push(Tok::RP),
            '!' => out.push(Tok::Not),
            '<' => out.push(Tok::Op(Op::Lt)),
            '>' => out.push(Tok::Op(Op::Gt)),
            '"' | '{' => {
                let close = if ch == '"' { '"' } else { '}' };
                let st = i + 1;
                let end = c[st..]
                    .iter()
                    .position(|&x| x == close)
                    .ok_or_else(|| format!("unterminated {ch} in filter expression"))?;
                out.push(Tok::Word(c[st..st + end].iter().collect()));
                i = st + end + 1;
                continue;
            }
            _ => {
                let st = i;
                while i < c.len()
                    && !c[i].is_whitespace()
                    && !"()!<>=\"".contains(c[i])
                    && !(c[i] == '&' && c.get(i + 1) == Some(&'&'))
                    && !(c[i] == '|' && c.get(i + 1) == Some(&'|'))
                {
                    i += 1;
                }
                if i == st {
                    return Err(format!("unexpected '{ch}' in filter expression"));
                }
                out.push(Tok::Word(c[st..i].iter().collect()));
                continue;
            }
        }
        i += 1;
    }
    Ok(out)
}

struct FParser {
    t: Vec<Tok>,
    i: usize,
    depth: u32,
}

impl FParser {
    fn or(&mut self) -> Result<Filter, String> {
        let mut a = self.and()?;
        while self.t.get(self.i) == Some(&Tok::Or) {
            self.i += 1;
            a = Filter::Or(Box::new(a), Box::new(self.and()?));
        }
        Ok(a)
    }
    fn and(&mut self) -> Result<Filter, String> {
        let mut a = self.unary()?;
        while self.t.get(self.i) == Some(&Tok::And) {
            self.i += 1;
            a = Filter::And(Box::new(a), Box::new(self.unary()?));
        }
        Ok(a)
    }
    fn unary(&mut self) -> Result<Filter, String> {
        self.depth += 1;
        if self.depth > 100 {
            return Err("filter expression nested too deeply".into());
        }
        let r = match self.t.get(self.i).cloned() {
            Some(Tok::Not) => {
                self.i += 1;
                Filter::Not(Box::new(self.unary()?))
            }
            Some(Tok::LP) => {
                self.i += 1;
                let e = self.or()?;
                if self.t.get(self.i) != Some(&Tok::RP) {
                    return Err("missing ')' in filter expression".into());
                }
                self.i += 1;
                e
            }
            Some(Tok::Word(w)) => {
                self.i += 1;
                let attr = w.trim_start_matches('@').to_string();
                match self.t.get(self.i).cloned() {
                    Some(Tok::Op(op)) => {
                        self.i += 1;
                        match self.t.get(self.i).cloned() {
                            Some(Tok::Word(v)) => {
                                self.i += 1;
                                Filter::Cmp(attr, op, v)
                            }
                            _ => {
                                return Err(format!(
                                    "missing value after '{attr}' in filter expression"
                                ));
                            }
                        }
                    }
                    _ => Filter::Truthy(attr),
                }
            }
            Some(t) => return Err(format!("unexpected {t:?} in filter expression")),
            None => return Err("incomplete filter expression".into()),
        };
        self.depth -= 1;
        Ok(r)
    }
}

fn parse_filter(s: &str) -> Result<Filter, String> {
    let mut p = FParser {
        t: lex_filter(s)?,
        i: 0,
        depth: 0,
    };
    if p.t.is_empty() {
        return Err("empty filter expression".into());
    }
    let f = p.or()?;
    if p.i != p.t.len() {
        return Err(format!("syntax error in filter expression '{s}'"));
    }
    Ok(f)
}

fn as_bool(s: &str) -> Option<bool> {
    match s.to_ascii_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

fn num(s: &str) -> Option<f64> {
    match expr::parse_num(s)? {
        expr::Num::I(i) => Some(i as f64),
        expr::Num::F(f) => Some(f),
    }
}

fn compare(a: &str, op: Op, b: &str) -> bool {
    let eq = || {
        a == b
            || matches!((num(a), num(b)), (Some(x), Some(y)) if x == y)
            || matches!((as_bool(a), as_bool(b)), (Some(x), Some(y)) if x == y)
    };
    let ord = || match (num(a), num(b)) {
        (Some(x), Some(y)) => x.partial_cmp(&y),
        _ => Some(a.cmp(b)),
    };
    use std::cmp::Ordering::*;
    match op {
        Op::Eq => eq(),
        Op::Ne => !eq(),
        Op::Match => glob_match(b, a),
        Op::NoMatch => !glob_match(b, a),
        Op::Lt => ord() == Some(Less),
        Op::Le => matches!(ord(), Some(Less | Equal)),
        Op::Gt => ord() == Some(Greater),
        Op::Ge => matches!(ord(), Some(Greater | Equal)),
    }
}

/// Three-valued: `None` when an attribute the result depends on is missing.
fn eval_filter(
    f: &Filter,
    attr: &mut dyn FnMut(&str) -> Option<String>,
    missing: &mut Vec<String>,
) -> Option<bool> {
    let miss = |a: &str, missing: &mut Vec<String>| {
        if !missing.iter().any(|m| m == a) {
            missing.push(a.to_string());
        }
    };
    match f {
        Filter::And(a, b) => match eval_filter(a, attr, missing) {
            Some(false) => Some(false),
            x => match (x, eval_filter(b, attr, missing)) {
                (_, Some(false)) => Some(false),
                (Some(true), Some(true)) => Some(true),
                _ => None,
            },
        },
        Filter::Or(a, b) => match eval_filter(a, attr, missing) {
            Some(true) => Some(true),
            x => match (x, eval_filter(b, attr, missing)) {
                (_, Some(true)) => Some(true),
                (Some(false), Some(false)) => Some(false),
                _ => None,
            },
        },
        Filter::Not(a) => eval_filter(a, attr, missing).map(|v| !v),
        Filter::Cmp(a, op, v) => match attr(a) {
            Some(x) => Some(compare(&x, *op, v)),
            None => {
                miss(a, missing);
                None
            }
        },
        Filter::Truthy(a) => match attr(a) {
            Some(x) => Some(as_bool(&x) == Some(true)),
            None => {
                miss(a, missing);
                None
            }
        },
    }
}

impl Interp<'_> {
    /// A feature the design does not provide: SDC-W03 (lenient) or SDC-E02 (strict).
    fn not_available(&mut self, line: u32, msg: String) {
        let d = match self.mode {
            SdcMode::Strict => Diag::error("SDC-E02", self.loc(line), msg),
            SdcMode::Lenient => Diag::warning("SDC-W03", self.loc(line), msg),
        };
        self.diags.push(d);
    }

    /// An attribute of an object: clock attributes and `is_clock` come from the
    /// constraints, the others from the design.
    fn obj_attr(&self, o: &Obj, attr: &str) -> Option<String> {
        if attr == "object_class" {
            return Some(o.kind.prefix().to_string());
        }
        if o.kind == ObjKind::Clock {
            let c = self.cons.clock(&o.name)?;
            return match attr {
                "name" | "full_name" => Some(c.name.clone()),
                "period" => c
                    .period_ps
                    .map(|p| expr::Num::F(p as f64 / self.time_unit_ps).render()),
                "is_generated" => Some(tf(c.generated.is_some())),
                _ => None,
            };
        }
        if attr == "is_clock" {
            return Some(tf(self.cons.clocks.iter().any(|c| c.targets.contains(o))));
        }
        self.db.attribute(o, attr)
    }

    /// The SDC name of an object (its `full_name`, or its internal name).
    fn obj_name(&self, o: &Obj) -> String {
        self.obj_attr(o, "full_name")
            .unwrap_or_else(|| o.name.clone())
    }

    /// Parse a collection value. Elements that are not encoded objects are
    /// looked up as objects of kind `names_as` (or reported when `None`).
    fn coll_of(&mut self, v: &str, names_as: Option<ObjKind>, line: u32) -> Result<Coll, Flow> {
        let mut out = Coll::default();
        for e in list::split(v).map_err(|e| self.syntax(line, e))? {
            if let Some(o) = Obj::decode(&e) {
                out.0.push(o);
                continue;
            }
            match names_as {
                Some(ObjKind::Clock) => {
                    if self.cons.clock(&e).is_some() {
                        out.0.push(Obj {
                            kind: ObjKind::Clock,
                            name: e,
                        });
                    } else {
                        self.diags.push(
                            Diag::warning(
                                "SDC-W01",
                                self.loc(line),
                                format!("clock '{e}' not found"),
                            )
                            .with_objects(vec![e.clone()]),
                        );
                    }
                }
                Some(k) => {
                    let objs = self
                        .objects(std::slice::from_ref(&e), k, line)
                        .map_err(Flow::Error)?;
                    out.0.extend(objs);
                }
                None => {
                    return Err(self.syntax(line, format!("'{e}' is not a design object")));
                }
            }
        }
        Ok(out)
    }

    /// Keep the objects of `c` that satisfy `expr`. Missing attributes are
    /// reported once (SDC-W03 / SDC-E02) and the objects lacking them do not match.
    fn apply_filter(&mut self, c: Coll, expr: &str, cmd: &str, line: u32) -> Result<Coll, Flow> {
        let f = parse_filter(expr).map_err(|e| self.syntax(line, format!("{cmd}: {e}")))?;
        let mut missing = Vec::new();
        let mut out = Coll::default();
        for o in c.0 {
            let hit = eval_filter(&f, &mut |a| self.obj_attr(&o, a), &mut missing);
            if hit == Some(true) {
                out.0.push(o);
            }
        }
        for m in missing {
            self.not_available(
                line,
                format!("{cmd}: attribute '{m}' is not available for some objects in this design; they do not match the filter"),
            );
        }
        Ok(out)
    }

    /// `get_ports|get_pins|get_nets|get_cells|get_clocks` with `-filter` and
    /// `-of_objects`; without them, the original query.
    pub(super) fn cmd_get_ext(&mut self, name: &str, args: &[String], line: u32) -> TR {
        let mut filter = None;
        let mut of = None;
        let mut rest = Vec::new();
        let mut k = 0;
        while k < args.len() {
            match args[k].as_str() {
                o @ ("-filter" | "-of_objects" | "-of_object" | "-of") => {
                    let v = args.get(k + 1).cloned().ok_or_else(|| {
                        self.syntax(line, format!("{name}: option '{o}' needs a value"))
                    })?;
                    if o == "-filter" {
                        filter = Some(v);
                    } else {
                        of = Some(v);
                    }
                    k += 2;
                }
                _ => {
                    rest.push(args[k].clone());
                    k += 1;
                }
            }
        }
        if filter.is_none() && of.is_none() {
            return self.cmd_get(name, &rest, line);
        }
        let kind = match name {
            "get_ports" => ObjKind::Port,
            "get_pins" => ObjKind::Pin,
            "get_nets" => ObjKind::Net,
            "get_cells" => ObjKind::Cell,
            _ => ObjKind::Clock,
        };
        let has_pattern = rest.iter().any(|a| !a.starts_with('-'));
        let base = match of {
            Some(of) => {
                if has_pattern {
                    return Err(self.syntax(
                        line,
                        format!("{name}: patterns and -of_objects are mutually exclusive"),
                    ));
                }
                let names_as = match kind {
                    ObjKind::Pin | ObjKind::Net => ObjKind::Cell,
                    ObjKind::Cell => ObjKind::Pin,
                    _ => ObjKind::Port,
                };
                let src = self.coll_of(&of, Some(names_as), line)?;
                self.related(&src, kind, name, line)
            }
            None => {
                if !has_pattern {
                    rest.push("*".into());
                }
                let r = self.cmd_get(name, &rest, line)?;
                self.coll_of(&r, None, line)?
            }
        };
        let out = match filter {
            Some(f) => self.apply_filter(base, &f, name, line)?,
            None => base,
        };
        Ok(out.render())
    }

    /// `-of_objects`: the objects of kind `to` connected to each object of `src`.
    fn related(&mut self, src: &Coll, to: ObjKind, cmd: &str, line: u32) -> Coll {
        let mut out = Coll::default();
        let mut unavailable: Vec<ObjKind> = Vec::new();
        for o in &src.0 {
            let names: Option<Vec<String>> = match (o.kind, to) {
                (k, ObjKind::Clock) if k != ObjKind::Clock => Some(
                    self.cons
                        .clocks
                        .iter()
                        .filter(|c| c.targets.contains(o))
                        .map(|c| c.name.clone())
                        .collect(),
                ),
                (ObjKind::Clock, k) if k != ObjKind::Clock => self.cons.clock(&o.name).map(|c| {
                    c.targets
                        .iter()
                        .filter(|t| t.kind == k)
                        .map(|t| t.name.clone())
                        .collect()
                }),
                (a, b) if a == b => None,
                _ => self.db.of_objects(o, to),
            };
            match names {
                Some(v) => {
                    for n in v {
                        out.push_unique(Obj { kind: to, name: n });
                    }
                }
                None => {
                    if !unavailable.contains(&o.kind) {
                        unavailable.push(o.kind);
                    }
                }
            }
        }
        for k in unavailable {
            self.not_available(
                line,
                format!(
                    "{cmd} -of_objects: {}s of a {} are not available",
                    to.prefix(),
                    k.prefix()
                ),
            );
        }
        out
    }

    /// `set_case_analysis rising|falling`: the final value, with SDC-I02.
    pub(super) fn case_transition(&mut self, v: &str, line: u32) -> bool {
        let one = v == "rising";
        self.diags.push(Diag::info(
            "SDC-I02",
            self.loc(line),
            format!(
                "set_case_analysis {v}: treated as the constant {} for CDC",
                u8::from(one)
            ),
        ));
        one
    }

    /// `set_units -time <unit>` (fs, ps, ns, us, ms, with an optional scale such
    /// as `10ps`); the other quantities are accepted and ignored.
    fn cmd_set_units(&mut self, args: &[String], line: u32) -> Result<(), Diag> {
        let (o, pos) = self.opts(
            "set_units",
            args,
            &[],
            &[
                "-time",
                "-capacitance",
                "-resistance",
                "-voltage",
                "-current",
                "-power",
            ],
            &[],
            line,
        )?;
        if let Some(p) = pos.first() {
            return Err(Diag::error(
                "SDC-E03",
                self.loc(line),
                format!("set_units: unexpected argument '{p}'"),
            ));
        }
        if let Some(t) = o.get("-time").and_then(|v| v.last()) {
            let l = t.trim().to_ascii_lowercase();
            let unit = [
                ("fs", 0.001),
                ("ps", 1.0),
                ("ns", 1000.0),
                ("us", 1e6),
                ("ms", 1e9),
            ]
            .iter()
            .find(|(s, _)| l.ends_with(s));
            let scale = unit.and_then(|(s, u)| {
                let n = &l[..l.len() - s.len()];
                let k = if n.is_empty() {
                    Some(1.0)
                } else {
                    n.parse::<f64>().ok()
                };
                k.filter(|k| k.is_finite() && *k > 0.0).map(|k| k * u)
            });
            match scale {
                Some(s) => self.time_unit_ps = s,
                None => {
                    return Err(Diag::error(
                        "SDC-E03",
                        self.loc(line),
                        format!(
                            "set_units: time unit '{t}' not supported (use fs, ps, ns, us or ms, with an optional scale such as 10ps)"
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    fn port_dirs(&mut self, cmd: &str, want: &[&str], line: u32) -> Coll {
        let mut out = Coll::default();
        let mut missing = false;
        for p in self.db.ports("*") {
            let o = Obj {
                kind: ObjKind::Port,
                name: p,
            };
            match self.db.attribute(&o, "direction") {
                Some(d) if want.contains(&d.as_str()) => out.0.push(o),
                Some(_) => {}
                None => missing = true,
            }
        }
        if missing {
            self.not_available(
                line,
                format!("{cmd}: port directions are not available in this design"),
            );
        }
        out
    }

    fn cmd_all_registers(&mut self, args: &[String], line: u32) -> Result<Coll, Diag> {
        let (o, pos) = self.opts(
            "all_registers",
            args,
            &[
                "-edge_triggered",
                "-level_sensitive",
                "-cells",
                "-clock_pins",
                "-data_pins",
                "-output_pins",
                "-no_hierarchy",
            ],
            &[],
            &["-clock", "-rise_clock", "-fall_clock"],
            line,
        )?;
        if let Some(p) = pos.first() {
            return Err(Diag::error(
                "SDC-E03",
                self.loc(line),
                format!("all_registers: unexpected argument '{p}'"),
            ));
        }
        let Some(regs) = self.db.registers() else {
            self.not_available(
                line,
                "all_registers: registers are not available in this design".into(),
            );
            return Ok(Coll::default());
        };
        let clocks: Vec<String> = ["-clock", "-rise_clock", "-fall_clock"]
            .iter()
            .filter_map(|k| o.get(*k))
            .flatten()
            .cloned()
            .collect();
        let keep: Option<Vec<String>> = if clocks.is_empty() {
            None
        } else {
            let names = self.clock_names(&clocks, line)?;
            let mut set = Vec::new();
            for n in names {
                let Some(c) = self.cons.clock(&n) else {
                    continue;
                };
                let targets = c.targets.clone();
                let stops: Vec<Obj> = self
                    .cons
                    .clocks
                    .iter()
                    .filter(|o| o.name != n)
                    .flat_map(|o| o.targets.iter().cloned())
                    .collect();
                match self.db.registers_clocked_by(&targets, &stops) {
                    Some(v) => set.extend(v),
                    None => {
                        self.not_available(
                            line,
                            "all_registers -clock: clock connectivity is not available in this design".into(),
                        );
                        return Ok(Coll::default());
                    }
                }
            }
            Some(set)
        };
        let (edge, level) = (
            o.contains_key("-edge_triggered"),
            o.contains_key("-level_sensitive"),
        );
        let (cp, dp, op) = (
            o.contains_key("-clock_pins"),
            o.contains_key("-data_pins"),
            o.contains_key("-output_pins"),
        );
        let mut out = Coll::default();
        for r in regs {
            if (edge && !r.edge) || (level && r.edge) {
                continue;
            }
            if keep.as_ref().is_some_and(|k| !k.contains(&r.name)) {
                continue;
            }
            if cp || dp || op {
                let pins = [
                    (cp, &r.clock_pins),
                    (dp, &r.data_pins),
                    (op, &r.output_pins),
                ];
                for (on, list) in pins {
                    if on {
                        for p in list {
                            out.push_unique(Obj {
                                kind: ObjKind::Pin,
                                name: p.clone(),
                            });
                        }
                    }
                }
            } else {
                out.0.push(Obj {
                    kind: ObjKind::Cell,
                    name: r.name,
                });
            }
        }
        Ok(out)
    }

    pub(super) fn coll_command(
        &mut self,
        name: &str,
        args: &[String],
        lines: &[u32],
        line: u32,
    ) -> TR {
        let wrong =
            |s: &Self, usage: &str| s.syntax(line, format!("wrong # args: should be \"{usage}\""));
        match name {
            "set_units" => self.guard(line, |s| s.cmd_set_units(args, line)),
            "all_inputs" | "all_outputs" => {
                let r = self.opts(name, args, &["-no_clocks"], &[], &["-clock"], line);
                let (o, pos) = match r {
                    Ok(x) => x,
                    Err(d) => {
                        self.diags.push(d);
                        return Ok(String::new());
                    }
                };
                if let Some(p) = pos.first() {
                    return Err(self.syntax(line, format!("{name}: unexpected argument '{p}'")));
                }
                let want: &[&str] = if name == "all_inputs" {
                    &["in", "inout"]
                } else {
                    &["out", "inout"]
                };
                let mut c = self.port_dirs(name, want, line);
                if o.contains_key("-no_clocks") {
                    let clocks = &self.cons.clocks;
                    c.0.retain(|p| !clocks.iter().any(|k| k.targets.contains(p)));
                }
                if let Some(cl) = o.get("-clock") {
                    let names = match self.clock_names(cl, line) {
                        Ok(n) => n,
                        Err(d) => {
                            self.diags.push(d);
                            return Ok(String::new());
                        }
                    };
                    if name == "all_outputs" {
                        let doms = &self.cons.output_domains;
                        c.0.retain(|p| {
                            doms.iter()
                                .any(|d| d.from_delay && &d.obj == p && names.contains(&d.clock))
                        });
                    } else {
                        let doms = &self.cons.input_domains;
                        c.0.retain(|p| {
                            doms.iter()
                                .any(|d| d.from_delay && &d.obj == p && names.contains(&d.clock))
                        });
                    }
                }
                Ok(c.render())
            }
            "all_clocks" => {
                if !args.is_empty() {
                    return Err(wrong(self, "all_clocks"));
                }
                let c = Coll(
                    self.cons
                        .clocks
                        .iter()
                        .map(|c| Obj {
                            kind: ObjKind::Clock,
                            name: c.name.clone(),
                        })
                        .collect(),
                );
                Ok(c.render())
            }
            "all_registers" => match self.cmd_all_registers(args, line) {
                Ok(c) => Ok(c.render()),
                Err(d) => {
                    self.diags.push(d);
                    Ok(String::new())
                }
            },
            "get_object_name" => {
                if args.len() != 1 {
                    return Err(wrong(self, "get_object_name collection"));
                }
                let mut names = Vec::new();
                for e in list::split(&args[0]).map_err(|e| self.syntax(line, e))? {
                    names.push(match Obj::decode(&e) {
                        Some(o) => self.obj_name(&o),
                        None => e,
                    });
                }
                // one object: its plain name (as `get_object_name` returns it in other tools)
                Ok(if names.len() == 1 {
                    names.remove(0)
                } else {
                    list::join(&names)
                })
            }
            "sizeof_collection" => {
                if args.len() != 1 {
                    return Err(wrong(self, "sizeof_collection collection"));
                }
                let n = list::split(&args[0])
                    .map_err(|e| self.syntax(line, e))?
                    .len();
                Ok(n.to_string())
            }
            "foreach_in_collection" => {
                if args.len() != 3 {
                    return Err(wrong(self, "foreach_in_collection var collection body"));
                }
                let items = list::split(&args[1]).map_err(|e| self.syntax(line, e))?;
                for it in items {
                    self.tick(line)?;
                    self.set_var(&args[0], it);
                    match self.eval(&args[2], lines[2]) {
                        Ok(_) | Err(Flow::Continue(_)) => {}
                        Err(Flow::Break(_)) => break,
                        Err(e) => return Err(e),
                    }
                }
                Ok(String::new())
            }
            "add_to_collection" | "remove_from_collection" => {
                let opt = if name == "add_to_collection" {
                    "-unique"
                } else {
                    "-intersect"
                };
                let mut flagged = false;
                let mut pos = Vec::new();
                for a in args {
                    if a == opt {
                        flagged = true;
                    } else {
                        pos.push(a);
                    }
                }
                if pos.len() != 2 {
                    return Err(wrong(self, &format!("{name} ?{opt}? collection1 objects")));
                }
                let c1 = self.coll_of(pos[0], None, line)?;
                let kind = c1.0.first().map_or(ObjKind::Port, |o| o.kind);
                let c2 = self.coll_of(pos[1], Some(kind), line)?;
                let out = if name == "add_to_collection" {
                    let mut out = Coll::default();
                    for o in c1.0.into_iter().chain(c2.0) {
                        if flagged {
                            out.push_unique(o);
                        } else {
                            out.0.push(o);
                        }
                    }
                    out
                } else {
                    Coll(
                        c1.0.into_iter()
                            .filter(|o| c2.0.contains(o) == flagged)
                            .collect(),
                    )
                };
                Ok(out.render())
            }
            "filter_collection" => {
                let pos: Vec<&String> = args
                    .iter()
                    .filter(|a| *a != "-regexp" && *a != "-nocase")
                    .collect();
                if pos.len() != 2 {
                    return Err(wrong(self, "filter_collection collection expression"));
                }
                if pos.len() != args.len() {
                    self.not_available(
                        line,
                        "filter_collection: -regexp and -nocase are ignored".into(),
                    );
                }
                let c = self.coll_of(pos[0], None, line)?;
                Ok(self.apply_filter(c, pos[1], name, line)?.render())
            }
            "get_attribute" => {
                let quiet = args.iter().any(|a| a == "-quiet");
                let pos: Vec<&String> = args.iter().filter(|a| *a != "-quiet").collect();
                if pos.len() != 2 {
                    return Err(wrong(self, "get_attribute ?-quiet? object attribute"));
                }
                let c = self.coll_of(pos[0], None, line)?;
                let mut vals = Vec::new();
                let mut missing = false;
                for o in &c.0 {
                    match self.obj_attr(o, pos[1]) {
                        Some(v) => vals.push(v),
                        None => missing = true,
                    }
                }
                if missing && !quiet {
                    self.not_available(
                        line,
                        format!("get_attribute: attribute '{}' is not available for some objects in this design", pos[1]),
                    );
                }
                Ok(if vals.len() == 1 {
                    vals.remove(0)
                } else {
                    list::join(&vals)
                })
            }
            _ => Err(self.syntax(line, format!("internal: no handler for '{name}'"))),
        }
    }
}

#[cfg(test)]
pub(super) mod tests_support {
    use super::*;

    /// A small design: ports, a hierarchy `u_core` with two flops, a
    /// synchronizer cell, a clock buffer, nets and pins.
    pub struct Db;

    const PORTS: &[(&str, &str)] = &[
        ("clk_a", "in"),
        ("clk_b", "in"),
        ("din", "in"),
        ("rst_n", "in"),
        ("dout", "out"),
        ("bidir", "inout"),
    ];
    /// (cell, ref, hierarchical)
    const CELLS: &[(&str, &str, bool)] = &[
        ("u_core", "core", true),
        ("u_core.r0", "q3_dff", false),
        ("u_core.r1", "q3_dff", false),
        ("u_sync", "SYNC2X1", false),
        ("u_buf", "BUFX2", false),
    ];
    /// (pin, net, direction)
    const PINS: &[(&str, &str, &str)] = &[
        ("u_core/clk", "clk_a", "in"),
        ("u_core/q", "core_q", "out"),
        ("u_core.r0/CK", "clk_a", "in"),
        ("u_core.r0/D", "din", "in"),
        ("u_core.r0/Q", "r0_q", "out"),
        ("u_core.r1/CK", "clk_a", "in"),
        ("u_core.r1/D", "r0_q", "in"),
        ("u_core.r1/Q", "core_q", "out"),
        ("u_sync/CK", "clkb_buf", "in"),
        ("u_sync/D", "core_q", "in"),
        ("u_sync/Q", "dout", "out"),
        ("u_buf/A", "clk_b", "in"),
        ("u_buf/Y", "clkb_buf", "out"),
    ];

    fn sdc(n: &str) -> String {
        n.replace('.', "/")
    }

    impl ObjectDb for Db {
        fn ports(&self, p: &str) -> Vec<String> {
            let mut v: Vec<String> = PORTS
                .iter()
                .filter(|x| glob_match(p, x.0))
                .map(|x| x.0.to_string())
                .collect();
            v.sort();
            v
        }
        fn cells(&self, p: &str, hier: bool) -> Vec<String> {
            let mut v: Vec<String> = CELLS
                .iter()
                .filter(|c| {
                    let s = sdc(c.0);
                    glob_match(p, &s) || (hier && glob_match(p, s.rsplit('/').next().unwrap_or(&s)))
                })
                .filter(|c| hier || !c.0.contains('.') || p.contains('/'))
                .map(|c| c.0.to_string())
                .collect();
            v.sort();
            v
        }
        fn pins(&self, p: &str, _: bool) -> Vec<String> {
            let mut v: Vec<String> = PINS
                .iter()
                .filter(|x| glob_match(p, &sdc(x.0)))
                .map(|x| x.0.to_string())
                .collect();
            v.sort();
            v
        }
        fn nets(&self, p: &str, _: bool) -> Vec<String> {
            let mut v: Vec<String> = PINS
                .iter()
                .map(|x| x.1.to_string())
                .filter(|n| glob_match(p, n))
                .collect();
            v.sort();
            v.dedup();
            v
        }
        fn attribute(&self, o: &Obj, a: &str) -> Option<String> {
            let leaf = |s: &str| sdc(s).rsplit('/').next().unwrap_or("").to_string();
            match o.kind {
                ObjKind::Port => {
                    let d = PORTS.iter().find(|x| x.0 == o.name)?;
                    match a {
                        "name" | "full_name" => Some(o.name.clone()),
                        "direction" => Some(d.1.to_string()),
                        _ => None,
                    }
                }
                ObjKind::Cell => {
                    let c = CELLS.iter().find(|x| x.0 == o.name)?;
                    match a {
                        "full_name" => Some(sdc(c.0)),
                        "name" => Some(leaf(c.0)),
                        "ref_name" => Some(c.1.to_string()),
                        "is_hierarchical" => Some(tf(c.2)),
                        _ => None,
                    }
                }
                ObjKind::Pin => {
                    let p = PINS.iter().find(|x| x.0 == o.name)?;
                    match a {
                        "full_name" => Some(sdc(p.0)),
                        "name" => Some(leaf(p.0)),
                        "direction" => Some(p.2.to_string()),
                        _ => None,
                    }
                }
                ObjKind::Net => match a {
                    "full_name" | "name" => Some(o.name.clone()),
                    _ => None,
                },
                ObjKind::Clock => None,
            }
        }
        fn of_objects(&self, o: &Obj, to: ObjKind) -> Option<Vec<String>> {
            let mut v: Vec<String> = match (o.kind, to) {
                (ObjKind::Cell, ObjKind::Pin) => PINS
                    .iter()
                    .filter(|p| p.0.rsplit_once('/').map(|x| x.0) == Some(o.name.as_str()))
                    .map(|p| p.0.to_string())
                    .collect(),
                (ObjKind::Pin, ObjKind::Cell) => vec![o.name.rsplit_once('/')?.0.to_string()],
                (ObjKind::Pin, ObjKind::Net) => {
                    vec![PINS.iter().find(|p| p.0 == o.name)?.1.to_string()]
                }
                (ObjKind::Net, ObjKind::Pin) => PINS
                    .iter()
                    .filter(|p| p.1 == o.name)
                    .map(|p| p.0.to_string())
                    .collect(),
                _ => return None,
            };
            v.sort();
            v.dedup();
            Some(v)
        }
        fn registers(&self) -> Option<Vec<Register>> {
            let r = |n: &str| Register {
                name: n.into(),
                edge: true,
                clock_pins: vec![format!("{n}/CK")],
                data_pins: vec![format!("{n}/D")],
                output_pins: vec![format!("{n}/Q")],
            };
            Some(vec![r("u_core.r0"), r("u_core.r1"), r("u_sync")])
        }
        fn registers_clocked_by(&self, targets: &[Obj], _stops: &[Obj]) -> Option<Vec<String>> {
            let mut v = Vec::new();
            for t in targets {
                match t.name.as_str() {
                    "clk_a" => v.extend(["u_core.r0".to_string(), "u_core.r1".into()]),
                    "clk_b" => v.push("u_sync".into()),
                    _ => {}
                }
            }
            Some(v)
        }
    }

    pub fn run_mode(src: &str, mode: SdcMode) -> Interp<'static> {
        static DB: Db = Db;
        let mut it = Interp::new(&DB, mode);
        it.run_file(&Arc::from("t.sdc"), src);
        it
    }

    pub fn run(src: &str) -> Interp<'static> {
        run_mode(src, SdcMode::Strict)
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::{run, run_mode};
    use super::*;

    fn v(it: &Interp, n: &str) -> String {
        it.get_var(n).unwrap_or_else(|| panic!("no variable {n}"))
    }

    fn rules(it: &Interp) -> Vec<(&'static str, u32)> {
        it.diags.iter().map(|d| (d.rule, d.loc.line)).collect()
    }

    #[test]
    fn all_queries() {
        let it = run(r#"
create_clock -name ca -period 10 [get_ports clk_a]
create_clock -name cb -period 4 [get_ports clk_b]
set_input_delay -clock ca 1 [get_ports din]
set i [get_object_name [all_inputs]]
set inc [get_object_name [all_inputs -no_clocks]]
set ica [get_object_name [all_inputs -clock ca]]
set o [get_object_name [all_outputs]]
set c [get_object_name [all_clocks]]
set r [get_object_name [all_registers]]
set rca [get_object_name [all_registers -clock ca]]
set rcb [sizeof_collection [all_registers -clock cb -edge_triggered]]
set lv [sizeof_collection [all_registers -level_sensitive]]
set cp [get_object_name [all_registers -clock cb -clock_pins]]
set dp [get_object_name [all_registers -clock ca -data_pins -output_pins]]
"#);
        assert_eq!(rules(&it), vec![]);
        assert_eq!(v(&it, "i"), "bidir clk_a clk_b din rst_n");
        assert_eq!(v(&it, "inc"), "bidir din rst_n");
        assert_eq!(v(&it, "ica"), "din");
        assert_eq!(v(&it, "o"), "bidir dout");
        assert_eq!(v(&it, "c"), "ca cb");
        assert_eq!(v(&it, "r"), "u_core/r0 u_core/r1 u_sync");
        assert_eq!(v(&it, "rca"), "u_core/r0 u_core/r1");
        assert_eq!(v(&it, "rcb"), "1");
        assert_eq!(v(&it, "lv"), "0");
        assert_eq!(v(&it, "cp"), "u_sync/CK");
        assert_eq!(
            v(&it, "dp"),
            "u_core/r0/D u_core/r0/Q u_core/r1/D u_core/r1/Q"
        );
        // undefined clock: SDC-E03, evaluation goes on
        let it = run("set x [all_registers -clock nope]\nset y 1\n");
        assert_eq!(rules(&it), vec![("SDC-E03", 1)]);
        assert_eq!(v(&it, "y"), "1");
        let it = run("all_clocks extra\n");
        assert_eq!(rules(&it), vec![("SDC-E01", 1)]);
    }

    #[test]
    fn all_outputs_by_clock() {
        let it = run(r#"
create_clock -name ca -period 10 [get_ports clk_a]
create_clock -name cb -period 4 [get_ports clk_b]
set_units -time ps
set_output_delay -clock cb -max 1500 [get_ports dout]
set_output_delay -clock ca -add_delay 200 [get_ports bidir]
q3_cdc_output_domain -clock ca [get_ports dout]
set ob [get_object_name [all_outputs -clock cb]]
set oa [get_object_name [all_outputs -clock ca]]
set oab [get_object_name [all_outputs -clock {ca cb}]]
"#);
        assert_eq!(rules(&it), vec![]);
        // q3_cdc_output_domain is not an output delay: dout stays in cb
        assert_eq!(v(&it, "ob"), "dout");
        assert_eq!(v(&it, "oa"), "bidir");
        assert_eq!(v(&it, "oab"), "bidir dout");
        let d = &it.cons.output_domains;
        assert_eq!(d.len(), 3);
        assert_eq!((d[0].clock.as_str(), d[0].delay_ps), ("cb", Some(1500)));
        assert_eq!((d[1].clock.as_str(), d[1].delay_ps), ("ca", Some(200)));
        assert!(d[0].from_delay && !d[2].from_delay && d[2].delay_ps.is_none());
    }

    #[test]
    fn collection_commands() {
        let it = run(r#"
set p [get_ports {clk_a din}]
set n [sizeof_collection $p]
set e [sizeof_collection {}]
set a [get_object_name [add_to_collection $p [get_ports {din dout}]]]
set au [get_object_name [add_to_collection -unique $p {din dout}]]
set rm [get_object_name [remove_from_collection [all_inputs] $p]]
set ix [get_object_name [remove_from_collection -intersect [all_inputs] {din clk_b}]]
set f [get_object_name [filter_collection [get_cells -hier *] "ref_name =~ SYNC* || is_hierarchical"]]
set names {}
foreach_in_collection port [all_outputs] {
  if {[get_object_name $port] eq "bidir"} { continue }
  lappend names [get_object_name $port]
}
foreach_in_collection port [all_inputs] { set first [get_object_name $port]; break }
set dir [get_attribute [get_ports dout] direction]
set refs [get_attribute [get_cells -hier r*] ref_name]
set per [get_attribute [get_clocks] period]
"#);
        assert_eq!(rules(&it), vec![]);
        assert_eq!(v(&it, "n"), "2");
        assert_eq!(v(&it, "e"), "0");
        assert_eq!(v(&it, "a"), "clk_a din din dout");
        assert_eq!(v(&it, "au"), "clk_a din dout");
        assert_eq!(v(&it, "rm"), "bidir clk_b rst_n");
        assert_eq!(v(&it, "ix"), "clk_b din");
        assert_eq!(v(&it, "f"), "u_core u_sync");
        assert_eq!(v(&it, "names"), "dout");
        assert_eq!(v(&it, "first"), "bidir");
        assert_eq!(v(&it, "dir"), "out");
        assert_eq!(v(&it, "refs"), "q3_dff q3_dff");
        assert_eq!(v(&it, "per"), "");
        for src in [
            "sizeof_collection\n",
            "add_to_collection a\n",
            "filter_collection {port:din} {direction ==}\n",
            "filter_collection {port:din} {(direction == in}\n",
            "filter_collection {notanobject} {direction == in}\n",
            "get_object_name\n",
            "foreach_in_collection x {}\n",
        ] {
            let it = run(src);
            assert_eq!(rules(&it), vec![("SDC-E01", 1)], "{src}");
        }
    }

    #[test]
    fn get_filter_and_of_objects() {
        let it = run(r#"
create_clock -name ca -period 10 [get_ports clk_a]
set in [get_object_name [get_ports -filter "direction == in && !is_clock"]]
set io [get_object_name [get_ports * -filter {direction != in}]]
set hc [get_object_name [get_cells -hier -filter "is_hierarchical == true"]]
set sy [get_object_name [get_cells -hierarchical -filter {ref_name =~ *SYNC*}]]
set ns [get_object_name [get_cells -hier -filter {!(ref_name =~ q3_*) && name !~ u_b*}]]
set pins [get_object_name [get_pins -of_objects [get_cells u_sync]]]
set ipins [get_object_name [get_pins -of_objects u_sync -filter "direction == in"]]
set cell [get_object_name [get_cells -of_objects [get_pins u_sync/Q]]]
set net [get_object_name [get_nets -of_objects [get_pins u_sync/D]]]
set loads [get_object_name [get_pins -of_objects [get_nets core_q] -filter {direction == in}]]
set clk [get_object_name [get_clocks -of_objects [get_ports clk_a]]]
set src [get_object_name [get_ports -of_objects [get_clocks ca]]]
set fast [get_object_name [get_clocks -filter {period < 20}]]
set none [sizeof_collection [get_ports -filter {direction == bogus}]]
"#);
        assert_eq!(rules(&it), vec![]);
        assert_eq!(v(&it, "in"), "clk_b din rst_n");
        assert_eq!(v(&it, "io"), "bidir dout");
        assert_eq!(v(&it, "hc"), "u_core");
        assert_eq!(v(&it, "sy"), "u_sync");
        assert_eq!(v(&it, "ns"), "u_core u_sync");
        assert_eq!(v(&it, "pins"), "u_sync/CK u_sync/D u_sync/Q");
        assert_eq!(v(&it, "ipins"), "u_sync/CK u_sync/D");
        assert_eq!(v(&it, "cell"), "u_sync");
        assert_eq!(v(&it, "net"), "core_q");
        assert_eq!(v(&it, "loads"), "u_sync/D");
        assert_eq!(v(&it, "clk"), "ca");
        assert_eq!(v(&it, "src"), "clk_a");
        assert_eq!(v(&it, "fast"), "ca");
        assert_eq!(v(&it, "none"), "0");
        // unavailable attribute / relation: SDC-E02 strict, SDC-W03 lenient
        let src = "set a [sizeof_collection [get_ports -filter {voltage > 1}]]\nset b [get_nets -of_objects [get_ports din]]\n";
        let it = run(src);
        assert_eq!(rules(&it), vec![("SDC-E02", 1), ("SDC-E02", 2)]);
        assert!(it.diags[0].message.contains("attribute 'voltage'"));
        assert_eq!(v(&it, "a"), "0");
        let it = run_mode(src, SdcMode::Lenient);
        assert_eq!(rules(&it), vec![("SDC-W03", 1), ("SDC-W03", 2)]);
        // option errors
        for src in ["get_ports -filter\n", "get_pins u* -of_objects u_sync\n"] {
            let it = run(src);
            assert_eq!(rules(&it), vec![("SDC-E01", 1)], "{src}");
        }
    }

    #[test]
    fn units_and_case_transitions() {
        let it = run(r#"
create_clock -name a -period 10 [get_ports clk_a]
set_units -time ps -capacitance pF
create_clock -name b -period 2500 [get_ports clk_b]
set_units -time 10ps
create_clock -name c -period 3 [get_ports din]
set_units -time us
create_clock -name d -period 0.001
set pa [get_attribute [get_clocks a] period]
set_case_analysis rising [get_ports rst_n]
set_case_analysis falling din
"#);
        assert_eq!(rules(&it), vec![("SDC-I02", 10), ("SDC-I02", 11)]);
        let p: Vec<_> = it.cons.clocks.iter().map(|c| c.period_ps).collect();
        assert_eq!(p, vec![Some(10_000), Some(2_500), Some(30), Some(1_000)]);
        assert_eq!(v(&it, "pa"), "0.01");
        let ca: Vec<_> = it
            .cons
            .case_analysis
            .iter()
            .map(|c| (c.obj.name.as_str(), c.value))
            .collect();
        assert_eq!(ca, vec![("rst_n", true), ("din", false)]);
        for src in [
            "set_units -time hours\n",
            "set_units -time -5ns\n",
            "set_units ns\n",
        ] {
            let it = run(src);
            assert_eq!(rules(&it), vec![("SDC-E03", 1)], "{src}");
        }
        assert_eq!(rules(&run("set_units -time\n")), vec![("SDC-E01", 1)]);
    }

    #[test]
    fn filter_parser() {
        assert!(parse_filter("a == b && (c != d || !e)").is_ok());
        assert!(parse_filter("@ref_name=~*SYNC*").is_ok());
        for bad in [
            "",
            "a ==",
            "(a",
            "a b",
            "&& a",
            "a == \"b",
            &"(".repeat(500),
        ] {
            assert!(parse_filter(bad).is_err(), "{bad}");
        }
        assert!(compare("10", Op::Eq, "10.0"));
        assert!(compare("true", Op::Eq, "1"));
        assert!(compare("u_sync", Op::Match, "*sync*"));
        assert!(compare("2.5", Op::Lt, "10"));
    }
}
