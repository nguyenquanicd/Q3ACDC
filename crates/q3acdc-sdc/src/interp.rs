//! The Tcl-subset interpreter and SDC / q3_cdc command handlers.

use crate::cons::*;
use crate::expr;
use crate::list;
use q3acdc_text::glob::glob_match;
use q3acdc_text::{Diag, Loc};
use std::collections::BTreeMap;

/// Parsed command options: option name -> values.
type Opts = BTreeMap<String, Vec<String>>;
use std::sync::Arc;

/// Design object lookup. Patterns use SDC form (`/` hierarchy separator).
/// Implementations return internal names (see [`Obj`]) in a deterministic order.
pub trait ObjectDb {
    fn ports(&self, pattern: &str) -> Vec<String>;
    fn cells(&self, pattern: &str, hierarchical: bool) -> Vec<String>;
    fn pins(&self, pattern: &str, hierarchical: bool) -> Vec<String>;
    fn nets(&self, pattern: &str, hierarchical: bool) -> Vec<String>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SdcMode {
    Strict,
    Lenient,
}

/// Commands accepted but irrelevant for CDC in P0 (SDC-I01).
const IGNORED: &[&str] = &[
    "set_false_path",
    "set_max_delay",
    "set_min_delay",
    "set_multicycle_path",
    "set_output_delay",
    "set_clock_uncertainty",
    "set_clock_latency",
    "set_clock_transition",
    "set_propagated_clock",
    "set_load",
    "set_driving_cell",
    "set_input_transition",
    "set_max_transition",
    "set_max_fanout",
    "set_max_capacitance",
    "set_units",
    "set_operating_conditions",
    "set_wire_load_model",
    "set_wire_load_mode",
    "set_timing_derate",
    "set_ideal_network",
    "set_dont_touch",
    "set_dont_touch_network",
    "set_disable_timing",
    "group_path",
    "current_design",
    "set_sdc_version",
];

struct Fatal(Diag);

type TR = Result<String, Fatal>;

pub struct Interp<'a> {
    pub cons: Constraints,
    pub diags: Vec<Diag>,
    vars: BTreeMap<String, String>,
    db: &'a dyn ObjectDb,
    mode: SdcMode,
    file: q3acdc_text::FileName,
    depth: u32,
}

impl<'a> Interp<'a> {
    pub fn new(db: &'a dyn ObjectDb, mode: SdcMode) -> Self {
        Interp {
            cons: Constraints::default(),
            diags: Vec::new(),
            vars: BTreeMap::new(),
            db,
            mode,
            file: Default::default(),
            depth: 0,
        }
    }

    /// Evaluate one file. Syntax errors stop the file (SDC-E01); command errors are recorded and evaluation continues.
    pub fn run_file(&mut self, file: &Arc<str>, src: &str) {
        self.file = file.into();
        if let Err(Fatal(d)) = self.eval(src, 1) {
            self.diags.push(d);
        }
    }

    fn loc(&self, line: u32) -> Loc {
        Loc::new(self.file, line, 1)
    }

    fn syntax(&self, line: u32, m: impl Into<String>) -> Fatal {
        Fatal(Diag::error("SDC-E01", self.loc(line), m))
    }

    // ------------------------------------------------------------ parsing

    fn eval(&mut self, script: &str, base_line: u32) -> TR {
        self.depth += 1;
        if self.depth > 200 {
            self.depth -= 1;
            return Err(self.syntax(base_line, "nesting too deep"));
        }
        let r = self.eval_inner(script, base_line);
        self.depth -= 1;
        r
    }

    fn eval_inner(&mut self, script: &str, base_line: u32) -> TR {
        let c: Vec<char> = script.chars().collect();
        let mut i = 0usize;
        let mut line = base_line;
        let mut result = String::new();
        loop {
            // skip whitespace, newlines, ';'
            while i < c.len() && (c[i].is_whitespace() || c[i] == ';') {
                if c[i] == '\n' {
                    line += 1;
                }
                i += 1;
            }
            if i >= c.len() {
                break;
            }
            if c[i] == '#' {
                while i < c.len() && c[i] != '\n' {
                    if c[i] == '\\' && i + 1 < c.len() && c[i + 1] == '\n' {
                        i += 1;
                        line += 1;
                    }
                    i += 1;
                }
                continue;
            }
            let cmd_line = line;
            let mut words: Vec<(String, u32)> = Vec::new();
            // parse words until end of command
            loop {
                while i < c.len() && (c[i] == ' ' || c[i] == '\t' || c[i] == '\r') {
                    i += 1;
                }
                if i + 1 < c.len() && c[i] == '\\' && c[i + 1] == '\n' {
                    i += 2;
                    line += 1;
                    continue;
                }
                if i >= c.len() || c[i] == '\n' || c[i] == ';' {
                    break;
                }
                let wline = line;
                let w = self.word(&c, &mut i, &mut line)?;
                words.push((w, wline));
            }
            if !words.is_empty() {
                result = self.command(words, cmd_line)?;
            }
        }
        Ok(result)
    }

    fn word(&mut self, c: &[char], i: &mut usize, line: &mut u32) -> TR {
        let start_line = *line;
        if c[*i] == '{' {
            let mut depth = 1;
            *i += 1;
            let st = *i;
            while *i < c.len() && depth > 0 {
                match c[*i] {
                    '\\' => *i += 1,
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    '\n' => *line += 1,
                    _ => {}
                }
                *i += 1;
            }
            if depth != 0 {
                return Err(self.syntax(start_line, "missing close-brace"));
            }
            let s: String = c[st..*i - 1].iter().collect();
            if *i < c.len() && !c[*i].is_whitespace() && c[*i] != ';' {
                return Err(self.syntax(*line, "extra characters after close-brace"));
            }
            return Ok(s);
        }
        let quoted = c[*i] == '"';
        if quoted {
            *i += 1;
        }
        let mut out = String::new();
        loop {
            if *i >= c.len() {
                if quoted {
                    return Err(self.syntax(start_line, "missing \""));
                }
                break;
            }
            let ch = c[*i];
            if quoted && ch == '"' {
                *i += 1;
                break;
            }
            if !quoted && (ch.is_whitespace() || ch == ';') {
                break;
            }
            match ch {
                '\\' if *i + 1 < c.len() => {
                    let n = c[*i + 1];
                    *i += 2;
                    match n {
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        '\n' => {
                            *line += 1;
                            out.push(' ')
                        }
                        o => out.push(o),
                    }
                }
                '$' => {
                    *i += 1;
                    let name = if *i < c.len() && c[*i] == '{' {
                        let st = *i + 1;
                        while *i < c.len() && c[*i] != '}' {
                            *i += 1;
                        }
                        let n: String = c[st..*i].iter().collect();
                        *i += 1;
                        n
                    } else {
                        let st = *i;
                        while *i < c.len()
                            && (c[*i].is_alphanumeric() || c[*i] == '_' || c[*i] == ':')
                        {
                            *i += 1;
                        }
                        c[st..*i].iter().collect()
                    };
                    if name.is_empty() {
                        out.push('$');
                    } else {
                        match self.vars.get(&name) {
                            Some(v) => out.push_str(v),
                            None => {
                                return Err(self.syntax(
                                    *line,
                                    format!("can't read \"{name}\": no such variable"),
                                ));
                            }
                        }
                    }
                }
                '[' => {
                    let mut depth = 1;
                    *i += 1;
                    let st = *i;
                    let cl = *line;
                    while *i < c.len() && depth > 0 {
                        match c[*i] {
                            '\\' => *i += 1,
                            '[' => depth += 1,
                            ']' => depth -= 1,
                            '\n' => *line += 1,
                            _ => {}
                        }
                        *i += 1;
                    }
                    if depth != 0 {
                        return Err(self.syntax(cl, "missing close-bracket"));
                    }
                    let inner: String = c[st..*i - 1].iter().collect();
                    let r = self.eval(&inner, cl)?;
                    out.push_str(&r);
                }
                '\n' => {
                    *line += 1;
                    out.push(ch);
                    *i += 1;
                }
                _ => {
                    out.push(ch);
                    *i += 1;
                }
            }
        }
        Ok(out)
    }

    /// Substitute `$var` and `[cmd]` inside a string (used for braced expr / conditions).
    fn subst(&mut self, s: &str, line: u32) -> TR {
        let c: Vec<char> = format!("\"{}\"", s.replace('"', "\\\"")).chars().collect();
        let mut i = 0;
        let mut l = line;
        self.word(&c, &mut i, &mut l)
    }

    // ------------------------------------------------------------ commands

    fn command(&mut self, w: Vec<(String, u32)>, line: u32) -> TR {
        let name = w[0].0.clone();
        let args: Vec<String> = w[1..].iter().map(|x| x.0.clone()).collect();
        let arg_lines: Vec<u32> = w[1..].iter().map(|x| x.1).collect();
        match name.as_str() {
            "set" => match args.len() {
                1 => self
                    .vars
                    .get(&args[0])
                    .cloned()
                    .ok_or_else(|| self.syntax(line, format!("can't read \"{}\"", args[0]))),
                2 => {
                    self.vars.insert(args[0].clone(), args[1].clone());
                    Ok(args[1].clone())
                }
                _ => Err(self.syntax(line, "wrong # args: should be \"set varName ?newValue?\"")),
            },
            "unset" => {
                for a in &args {
                    self.vars.remove(a);
                }
                Ok(String::new())
            }
            "expr" => {
                let joined = args.join(" ");
                let s = self.subst(&joined, line)?;
                expr::eval(&s)
                    .map(|n| n.render())
                    .map_err(|e| self.syntax(line, e))
            }
            "if" => self.cmd_if(&args, &arg_lines, line),
            "foreach" => {
                if args.len() != 3 {
                    return Err(self.syntax(
                        line,
                        "wrong # args: should be \"foreach varName list body\"",
                    ));
                }
                let items = list::split(&args[1]).map_err(|e| self.syntax(line, e))?;
                for it in items {
                    self.vars.insert(args[0].clone(), it);
                    self.eval(&args[2], arg_lines[2])?;
                }
                Ok(String::new())
            }
            "list" => Ok(list::join(&args)),
            "concat" => Ok(args
                .iter()
                .map(|a| a.trim())
                .filter(|a| !a.is_empty())
                .collect::<Vec<_>>()
                .join(" ")),
            "llength" => {
                let l = list::split(args.first().map(|s| s.as_str()).unwrap_or(""))
                    .map_err(|e| self.syntax(line, e))?;
                Ok(l.len().to_string())
            }
            "lindex" => {
                if args.len() != 2 {
                    return Err(self.syntax(line, "wrong # args: should be \"lindex list index\""));
                }
                let l = list::split(&args[0]).map_err(|e| self.syntax(line, e))?;
                let idx = if args[1] == "end" {
                    l.len().wrapping_sub(1)
                } else {
                    args[1].parse::<usize>().unwrap_or(usize::MAX)
                };
                Ok(l.get(idx).cloned().unwrap_or_default())
            }
            "puts" => Ok(String::new()),
            "proc" => {
                self.unsupported(&name, line);
                Ok(String::new())
            }
            "get_ports" | "get_pins" | "get_nets" | "get_cells" | "get_clocks" => {
                self.cmd_get(&name, &args, line)
            }
            "create_clock" => self.guard(line, |s| s.cmd_create_clock(&args, line)),
            "create_generated_clock" => self.guard(line, |s| s.cmd_generated_clock(&args, line)),
            "set_clock_groups" => self.guard(line, |s| s.cmd_clock_groups(&args, line)),
            "set_case_analysis" => self.guard(line, |s| s.cmd_case(&args, line)),
            "q3_cdc_static" => self.guard(line, |s| s.cmd_static(&args, line)),
            "q3_cdc_input_domain" => self.guard(line, |s| s.cmd_input_domain(&args, line)),
            "set_input_delay" => self.guard(line, |s| s.cmd_input_delay(&args, line)),
            "q3_cdc_sync_cell" => self.guard(line, |s| s.cmd_sync_cell(&args, line)),
            "q3_cdc_min_sync_stages" => self.guard(line, |s| s.cmd_min_stages(&args, line)),
            "q3_cdc_waive" => self.guard(line, |s| s.cmd_waive(&args, line)),
            "q3_cdc_fifo" => self.guard(line, |s| s.cmd_fifo(&args, line)),
            n if IGNORED.contains(&n) => {
                self.diags.push(Diag::info(
                    "SDC-I01",
                    self.loc(line),
                    format!("'{n}' ignored (no effect on CDC in P0)"),
                ));
                Ok(String::new())
            }
            _ => {
                self.unsupported(&name, line);
                Ok(String::new())
            }
        }
    }

    fn unsupported(&mut self, name: &str, line: u32) {
        let d = match self.mode {
            SdcMode::Strict => Diag::error(
                "SDC-E02",
                self.loc(line),
                format!("command '{name}' is not supported"),
            ),
            SdcMode::Lenient => Diag::warning(
                "SDC-W03",
                self.loc(line),
                format!("command '{name}' is not supported; ignored"),
            ),
        };
        self.diags.push(d);
    }

    /// Run a constraint command; a semantic error is recorded and evaluation continues.
    fn guard(&mut self, _line: u32, f: impl FnOnce(&mut Self) -> Result<(), Diag>) -> TR {
        if let Err(d) = f(self) {
            self.diags.push(d);
        }
        Ok(String::new())
    }

    fn cmd_if(&mut self, args: &[String], lines: &[u32], line: u32) -> TR {
        let mut k = 0;
        loop {
            if k >= args.len() {
                return Err(self.syntax(line, "wrong # args to 'if'"));
            }
            let cond = self.subst(&args[k], lines[k])?;
            let v = expr::eval(&cond).map_err(|e| self.syntax(lines[k], e))?;
            k += 1;
            if args.get(k).map(|s| s.as_str()) == Some("then") {
                k += 1;
            }
            let body = k;
            if body >= args.len() {
                return Err(self.syntax(line, "missing body in 'if'"));
            }
            if v != expr::Num::I(0) && v != expr::Num::F(0.0) {
                return self.eval(&args[body], lines[body]);
            }
            k = body + 1;
            match args.get(k).map(|s| s.as_str()) {
                None => return Ok(String::new()),
                Some("elseif") => {
                    k += 1;
                    continue;
                }
                Some("else") => {
                    let b = k + 1;
                    if b >= args.len() {
                        return Err(self.syntax(line, "missing else body"));
                    }
                    return self.eval(&args[b], lines[b]);
                }
                Some(_) => return Err(self.syntax(line, "expected 'elseif' or 'else'")),
            }
        }
    }

    fn cmd_get(&mut self, name: &str, args: &[String], line: u32) -> TR {
        let mut hier = false;
        let mut quiet = false;
        let mut pats = Vec::new();
        for a in args {
            match a.as_str() {
                "-hierarchical" | "-hier" => hier = true,
                "-quiet" => quiet = true,
                "-nocase" | "-regexp" => {
                    self.diags.push(Diag::warning(
                        "SDC-W03",
                        self.loc(line),
                        format!("option '{a}' of {name} is ignored"),
                    ));
                }
                s if s.starts_with('-') => {
                    return Err(self.syntax(line, format!("unknown option '{s}' for {name}")));
                }
                s => pats.extend(list::split(s).map_err(|e| self.syntax(line, e))?),
            }
        }
        let (kind, mut res) = (
            match name {
                "get_ports" => ObjKind::Port,
                "get_pins" => ObjKind::Pin,
                "get_nets" => ObjKind::Net,
                "get_cells" => ObjKind::Cell,
                _ => ObjKind::Clock,
            },
            Vec::new(),
        );
        for p in &pats {
            let found: Vec<String> = match kind {
                ObjKind::Port => self.db.ports(p),
                ObjKind::Pin => self.db.pins(p, hier),
                ObjKind::Net => self.db.nets(p, hier),
                ObjKind::Cell => self.db.cells(p, hier),
                ObjKind::Clock => self
                    .cons
                    .clocks
                    .iter()
                    .filter(|c| glob_match(p, &c.name))
                    .map(|c| c.name.clone())
                    .collect(),
            };
            if found.is_empty() && !quiet {
                self.diags.push(
                    Diag::warning(
                        "SDC-W01",
                        self.loc(line),
                        format!("{name} '{p}' matched no objects"),
                    )
                    .with_objects(vec![p.clone()]),
                );
            }
            for f in found {
                let e = Obj { kind, name: f }.encode();
                if !res.contains(&e) {
                    res.push(e);
                }
            }
        }
        Ok(list::join(&res))
    }

    // ------------------------------------------------------------ option parsing

    fn opts(
        &self,
        cmd: &str,
        args: &[String],
        flags: &[&str],
        valued: &[&str],
        multi: &[&str],
        line: u32,
    ) -> Result<(Opts, Vec<String>), Diag> {
        let mut o: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut pos = Vec::new();
        let mut k = 0;
        while k < args.len() {
            let a = &args[k];
            if a.starts_with('-') && expr::parse_num(a).is_none() {
                if flags.contains(&a.as_str()) {
                    o.entry(a.clone()).or_default().push(String::new());
                } else if valued.contains(&a.as_str()) || multi.contains(&a.as_str()) {
                    k += 1;
                    let v = args.get(k).ok_or_else(|| {
                        Diag::error(
                            "SDC-E01",
                            self.loc(line),
                            format!("{cmd}: option '{a}' needs a value"),
                        )
                    })?;
                    o.entry(a.clone()).or_default().push(v.clone());
                } else {
                    let d = match self.mode {
                        SdcMode::Strict => Diag::error(
                            "SDC-E02",
                            self.loc(line),
                            format!("{cmd}: option '{a}' is not supported"),
                        ),
                        SdcMode::Lenient => Diag::warning(
                            "SDC-W03",
                            self.loc(line),
                            format!("{cmd}: option '{a}' is not supported"),
                        ),
                    };
                    if self.mode == SdcMode::Strict {
                        return Err(d);
                    }
                }
            } else {
                pos.push(a.clone());
            }
            k += 1;
        }
        Ok((o, pos))
    }

    /// Resolve object arguments; bare names are looked up with `default`.
    fn objects(&mut self, items: &[String], default: ObjKind, line: u32) -> Result<Vec<Obj>, Diag> {
        let mut out = Vec::new();
        for it in items {
            for e in list::split(it).map_err(|e| Diag::error("SDC-E01", self.loc(line), e))? {
                if let Some(o) = Obj::decode(&e) {
                    out.push(o);
                    continue;
                }
                let names = match default {
                    ObjKind::Port => self.db.ports(&e),
                    ObjKind::Pin => self.db.pins(&e, false),
                    ObjKind::Net => self.db.nets(&e, false),
                    ObjKind::Cell => self.db.cells(&e, false),
                    ObjKind::Clock => vec![e.clone()],
                };
                if names.is_empty() {
                    self.diags.push(
                        Diag::warning("SDC-W01", self.loc(line), format!("object '{e}' not found"))
                            .with_objects(vec![e.clone()]),
                    );
                }
                out.extend(names.into_iter().map(|n| Obj {
                    kind: default,
                    name: n,
                }));
            }
        }
        Ok(out)
    }

    fn clock_names(&self, items: &[String], line: u32) -> Result<Vec<String>, Diag> {
        let mut out = Vec::new();
        for it in items {
            for e in list::split(it).map_err(|e| Diag::error("SDC-E01", self.loc(line), e))? {
                let n = match Obj::decode(&e) {
                    Some(Obj {
                        kind: ObjKind::Clock,
                        name,
                    }) => name,
                    Some(o) => {
                        return Err(Diag::error(
                            "SDC-E03",
                            self.loc(line),
                            format!("'{}' is not a clock", o.name),
                        ));
                    }
                    None => e,
                };
                if self.cons.clock(&n).is_none() {
                    return Err(Diag::error(
                        "SDC-E03",
                        self.loc(line),
                        format!("clock '{n}' is not defined"),
                    ));
                }
                out.push(n);
            }
        }
        Ok(out)
    }

    fn num(&self, s: &str, what: &str, line: u32) -> Result<f64, Diag> {
        match expr::parse_num(s) {
            Some(expr::Num::I(i)) => Ok(i as f64),
            Some(expr::Num::F(f)) => Ok(f),
            None => Err(Diag::error(
                "SDC-E03",
                self.loc(line),
                format!("{what}: '{s}' is not a number"),
            )),
        }
    }

    fn add_clock(&mut self, def: ClockDef) {
        if let Some(c) = self.cons.clocks.iter_mut().find(|c| c.name == def.name) {
            *c = def; // redefinition replaces
        } else {
            self.cons.clocks.push(def);
        }
    }

    fn cmd_create_clock(&mut self, args: &[String], line: u32) -> Result<(), Diag> {
        let (o, pos) = self.opts(
            "create_clock",
            args,
            &["-add"],
            &["-name", "-period", "-waveform", "-comment"],
            &[],
            line,
        )?;
        let period = o.get("-period").and_then(|v| v.first()).ok_or_else(|| {
            Diag::error(
                "SDC-E03",
                self.loc(line),
                "create_clock: -period is required",
            )
        })?;
        let p = self.num(period, "create_clock -period", line)?;
        if p <= 0.0 {
            return Err(Diag::error(
                "SDC-E03",
                self.loc(line),
                "create_clock: -period must be > 0",
            ));
        }
        let targets = self.objects(&pos, ObjKind::Port, line)?;
        let name = match o.get("-name").and_then(|v| v.first()) {
            Some(n) => n.clone(),
            None => match targets.first() {
                Some(t) => t.name.clone(),
                None => {
                    return Err(Diag::error(
                        "SDC-E03",
                        self.loc(line),
                        "create_clock: needs -name or a source object",
                    ));
                }
            },
        };
        self.add_clock(ClockDef {
            name,
            period_ps: Some((p * 1000.0).round() as i64),
            targets,
            generated: None,
            loc: self.loc(line),
        });
        Ok(())
    }

    fn cmd_generated_clock(&mut self, args: &[String], line: u32) -> Result<(), Diag> {
        let (o, pos) = self.opts(
            "create_generated_clock",
            args,
            &["-invert", "-combinational", "-add"],
            &[
                "-name",
                "-source",
                "-master_clock",
                "-divide_by",
                "-multiply_by",
                "-comment",
            ],
            &[],
            line,
        )?;
        let src = o
            .get("-source")
            .and_then(|v| v.first())
            .cloned()
            .ok_or_else(|| {
                Diag::error(
                    "SDC-E03",
                    self.loc(line),
                    "create_generated_clock: -source is required",
                )
            })?;
        let source = self
            .objects(std::slice::from_ref(&src), ObjKind::Port, line)?
            .into_iter()
            .next()
            .ok_or_else(|| {
                Diag::error(
                    "SDC-E03",
                    self.loc(line),
                    format!("create_generated_clock: source '{src}' not found"),
                )
            })?;
        let parse_ratio = |s: &Self, k: &str| -> Result<u64, Diag> {
            match o.get(k).and_then(|v| v.first()) {
                None => Ok(1),
                Some(v) => {
                    let n = s.num(v, k, line)?;
                    if n < 1.0 || n.fract() != 0.0 {
                        Err(Diag::error(
                            "SDC-E03",
                            s.loc(line),
                            format!("create_generated_clock: {k} must be an integer >= 1"),
                        ))
                    } else {
                        Ok(n as u64)
                    }
                }
            }
        };
        let divide_by = parse_ratio(self, "-divide_by")?;
        let multiply_by = parse_ratio(self, "-multiply_by")?;
        let master = match o.get("-master_clock").and_then(|v| v.first()) {
            Some(m) => Some(self.clock_names(std::slice::from_ref(m), line)?.remove(0)),
            None => None,
        };
        let targets = self.objects(&pos, ObjKind::Pin, line)?;
        if targets.is_empty() {
            return Err(Diag::error(
                "SDC-E03",
                self.loc(line),
                "create_generated_clock: needs a target object",
            ));
        }
        let name = o
            .get("-name")
            .and_then(|v| v.first())
            .cloned()
            .unwrap_or_else(|| targets[0].name.clone());
        self.add_clock(ClockDef {
            name,
            period_ps: None,
            targets,
            generated: Some(GenInfo {
                source,
                master,
                divide_by,
                multiply_by,
                invert: o.contains_key("-invert"),
            }),
            loc: self.loc(line),
        });
        Ok(())
    }

    fn cmd_clock_groups(&mut self, args: &[String], line: u32) -> Result<(), Diag> {
        let (o, _pos) = self.opts(
            "set_clock_groups",
            args,
            &[
                "-asynchronous",
                "-logically_exclusive",
                "-physically_exclusive",
                "-allow_paths",
            ],
            &["-name", "-comment"],
            &["-group"],
            line,
        )?;
        let kind = if o.contains_key("-asynchronous") {
            GroupKind::Asynchronous
        } else if o.contains_key("-logically_exclusive") || o.contains_key("-physically_exclusive")
        {
            GroupKind::Exclusive
        } else {
            return Err(Diag::error(
                "SDC-E03",
                self.loc(line),
                "set_clock_groups: needs -asynchronous or -*_exclusive",
            ));
        };
        let mut groups = Vec::new();
        for g in o.get("-group").cloned().unwrap_or_default() {
            groups.push(self.clock_names(&[g], line)?);
        }
        if groups.is_empty() {
            return Err(Diag::error(
                "SDC-E03",
                self.loc(line),
                "set_clock_groups: needs at least one -group",
            ));
        }
        self.cons.groups.push(ClockGroups {
            kind,
            groups,
            loc: self.loc(line),
        });
        Ok(())
    }

    fn cmd_case(&mut self, args: &[String], line: u32) -> Result<(), Diag> {
        if args.len() < 2 {
            return Err(Diag::error(
                "SDC-E01",
                self.loc(line),
                "set_case_analysis: needs value and objects",
            ));
        }
        let value = match args[0].as_str() {
            "0" | "zero" => false,
            "1" | "one" => true,
            v => {
                return Err(Diag::error(
                    "SDC-E03",
                    self.loc(line),
                    format!("set_case_analysis: value '{v}' not supported (use 0/1)"),
                ));
            }
        };
        let mut objs = Vec::new();
        for a in &args[1..] {
            for e in list::split(a).map_err(|e| Diag::error("SDC-E01", self.loc(line), e))? {
                let kind = if e.contains('/') {
                    ObjKind::Pin
                } else {
                    ObjKind::Port
                };
                objs.extend(self.objects(&[e], kind, line)?);
            }
        }
        for obj in objs {
            self.cons.case_analysis.push(CaseAnalysis {
                value,
                obj,
                loc: self.loc(line),
            });
        }
        Ok(())
    }

    fn cmd_static(&mut self, args: &[String], line: u32) -> Result<(), Diag> {
        if args.is_empty() {
            return Err(Diag::error(
                "CON-E01",
                self.loc(line),
                "q3_cdc_static: needs objects",
            ));
        }
        let objs = self.objects(args, ObjKind::Net, line)?;
        for obj in objs {
            self.cons.statics.push(StaticDecl {
                obj,
                loc: self.loc(line),
            });
        }
        Ok(())
    }

    fn cmd_input_domain(&mut self, args: &[String], line: u32) -> Result<(), Diag> {
        let (o, pos) = self
            .opts("q3_cdc_input_domain", args, &[], &["-clock"], &[], line)
            .map_err(con)?;
        let clk = o.get("-clock").and_then(|v| v.first()).ok_or_else(|| {
            Diag::error(
                "CON-E01",
                self.loc(line),
                "q3_cdc_input_domain: -clock is required",
            )
        })?;
        let clock = self
            .clock_names(std::slice::from_ref(clk), line)
            .map_err(con)?
            .remove(0);
        let objs = self.objects(&pos, ObjKind::Port, line)?;
        for obj in objs {
            if obj.kind != ObjKind::Port {
                return Err(Diag::error(
                    "CON-E01",
                    self.loc(line),
                    format!("q3_cdc_input_domain: '{}' is not a port", obj.name),
                ));
            }
            self.cons.input_domains.push(InputDomain {
                clock: clock.clone(),
                obj,
                loc: self.loc(line),
                from_delay: false,
            });
        }
        Ok(())
    }

    /// `set_input_delay -clock C <delay> <ports>`: the ports belong to clock C's domain.
    /// Without `-clock` (or on non-port objects) the command has no CDC effect.
    fn cmd_input_delay(&mut self, args: &[String], line: u32) -> Result<(), Diag> {
        let flags = [
            "-clock_fall",
            "-level_sensitive",
            "-rise",
            "-fall",
            "-max",
            "-min",
            "-add_delay",
            "-network_latency_included",
            "-source_latency_included",
        ];
        let (o, pos) = self.opts(
            "set_input_delay",
            args,
            &flags,
            &["-clock", "-reference_pin"],
            &[],
            line,
        )?;
        let Some(clk) = o.get("-clock").and_then(|v| v.first()) else {
            self.diags.push(Diag::info(
                "SDC-I01",
                self.loc(line),
                "'set_input_delay' without -clock ignored for CDC",
            ));
            return Ok(());
        };
        if pos.len() < 2 {
            return Err(Diag::error(
                "SDC-E02",
                self.loc(line),
                "set_input_delay: expected a delay value and a port list",
            ));
        }
        let clock = self.clock_names(std::slice::from_ref(clk), line)?.remove(0);
        let objs = self.objects(&pos[1..], ObjKind::Port, line)?;
        for obj in objs {
            if obj.kind != ObjKind::Port {
                continue;
            }
            self.cons.input_domains.push(InputDomain {
                clock: clock.clone(),
                obj,
                loc: self.loc(line),
                from_delay: true,
            });
        }
        Ok(())
    }

    /// `q3_cdc_fifo -memory <glob>`: the memory (register name without its
    /// indices) of an asynchronous FIFO.
    fn cmd_fifo(&mut self, args: &[String], line: u32) -> Result<(), Diag> {
        let (o, pos) = self
            .opts("q3_cdc_fifo", args, &[], &["-memory"], &[], line)
            .map_err(con)?;
        if !pos.is_empty() {
            return Err(Diag::error(
                "CON-E01",
                self.loc(line),
                format!("q3_cdc_fifo: unexpected argument '{}'", pos[0]),
            ));
        }
        let mems: Vec<String> = o.get("-memory").cloned().unwrap_or_default();
        if mems.is_empty() || mems.iter().any(|m| m.trim().is_empty()) {
            return Err(Diag::error(
                "CON-E01",
                self.loc(line),
                "q3_cdc_fifo: -memory <pattern> is required",
            ));
        }
        for m in mems {
            for e in list::split(&m).map_err(|e| Diag::error("CON-E01", self.loc(line), e))? {
                // a `cell:` object from get_cells names a memory bit: keep its register
                let name = Obj::decode(&e).map_or(e, |o| o.name);
                self.cons.fifos.push(FifoDecl {
                    memory: name,
                    loc: self.loc(line),
                });
            }
        }
        Ok(())
    }

    /// `q3_cdc_waive -rule <glob> [-from <glob>] [-to <glob>] [-objects <glob>] -reason <text>`
    fn cmd_waive(&mut self, args: &[String], line: u32) -> Result<(), Diag> {
        let (o, pos) = self
            .opts(
                "q3_cdc_waive",
                args,
                &[],
                &["-rule", "-from", "-to", "-objects", "-reason"],
                &[],
                line,
            )
            .map_err(con)?;
        if !pos.is_empty() {
            return Err(Diag::error(
                "CON-E01",
                self.loc(line),
                format!("q3_cdc_waive: unexpected argument '{}'", pos[0]),
            ));
        }
        let get = |k: &str| o.get(k).and_then(|v| v.first()).cloned();
        let (Some(rule), Some(reason)) = (get("-rule"), get("-reason")) else {
            return Err(Diag::error(
                "CON-E01",
                self.loc(line),
                "q3_cdc_waive: -rule and -reason are required",
            ));
        };
        if reason.trim().is_empty() {
            return Err(Diag::error(
                "CON-E01",
                self.loc(line),
                "q3_cdc_waive: -reason must not be empty",
            ));
        }
        self.cons.waivers.push(Waiver {
            rule,
            from: get("-from"),
            to: get("-to"),
            objects: get("-objects"),
            reason,
            loc: self.loc(line),
        });
        Ok(())
    }

    fn cmd_sync_cell(&mut self, args: &[String], line: u32) -> Result<(), Diag> {
        let (o, pos) = self
            .opts(
                "q3_cdc_sync_cell",
                args,
                &[],
                &["-stages", "-clock", "-data", "-output"],
                &[],
                line,
            )
            .map_err(con)?;
        let g = |k: &str| o.get(k).and_then(|v| v.first()).cloned();
        let (Some(st), Some(ck), Some(d), Some(q)) =
            (g("-stages"), g("-clock"), g("-data"), g("-output"))
        else {
            return Err(Diag::error(
                "CON-E01",
                self.loc(line),
                "q3_cdc_sync_cell: needs -stages -clock -data -output and a cell name",
            ));
        };
        let stages = st
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=8).contains(n))
            .ok_or_else(|| {
                Diag::error(
                    "CON-E01",
                    self.loc(line),
                    "q3_cdc_sync_cell: -stages must be 1..8",
                )
            })?;
        if pos.len() != 1 {
            return Err(Diag::error(
                "CON-E01",
                self.loc(line),
                "q3_cdc_sync_cell: exactly one library cell name expected",
            ));
        }
        self.cons.sync_cells.push(SyncCellDecl {
            cell: pos[0].clone(),
            stages,
            clock_pin: ck,
            data_pin: d,
            output_pin: q,
            loc: self.loc(line),
        });
        Ok(())
    }

    fn cmd_min_stages(&mut self, args: &[String], line: u32) -> Result<(), Diag> {
        let (o, pos) = self
            .opts("q3_cdc_min_sync_stages", args, &[], &["-to"], &[], line)
            .map_err(con)?;
        let to = o.get("-to").and_then(|v| v.first()).ok_or_else(|| {
            Diag::error(
                "CON-E01",
                self.loc(line),
                "q3_cdc_min_sync_stages: -to is required",
            )
        })?;
        let clock = self
            .clock_names(std::slice::from_ref(to), line)
            .map_err(con)?
            .remove(0);
        let n = pos
            .first()
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|n| (2..=8).contains(n))
            .ok_or_else(|| {
                Diag::error(
                    "CON-E01",
                    self.loc(line),
                    "q3_cdc_min_sync_stages: stage count 2..8 expected",
                )
            })?;
        self.cons.min_stages.push(MinStages {
            clock,
            stages: n,
            loc: self.loc(line),
        });
        Ok(())
    }
}

/// Re-label a diagnostic from a q3_cdc command as CON-E01.
fn con(mut d: Diag) -> Diag {
    if d.severity == q3acdc_text::Severity::Error {
        d.rule = "CON-E01";
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Db;
    impl ObjectDb for Db {
        fn ports(&self, p: &str) -> Vec<String> {
            ["clk_a", "clk_b", "din0", "din1"]
                .iter()
                .filter(|n| glob_match(p, n))
                .map(|s| s.to_string())
                .collect()
        }
        fn cells(&self, _: &str, _: bool) -> Vec<String> {
            vec![]
        }
        fn pins(&self, p: &str, _: bool) -> Vec<String> {
            ["u_div/Q"]
                .iter()
                .filter(|n| glob_match(p, n))
                .map(|s| s.to_string())
                .collect()
        }
        fn nets(&self, _: &str, _: bool) -> Vec<String> {
            vec![]
        }
    }
    #[test]
    fn sdc_basic() {
        let db = Db;
        let mut it = Interp::new(&db, SdcMode::Strict);
        let src = r#"
set per 10
foreach c {clk_a clk_b} {
  create_clock -name $c -period [expr $per / 2.0] [get_ports $c]
}
create_generated_clock -name div2 -source [get_ports clk_a] -divide_by 2 [get_pins u_div/Q]
set_clock_groups -asynchronous -group {clk_a div2} -group [get_clocks clk_b]
set_false_path -from x
q3_cdc_input_domain -clock clk_a [get_ports din*]
foo_bar 1
"#;
        it.run_file(&Arc::from("a.sdc"), src);
        assert_eq!(it.cons.clocks.len(), 3);
        assert_eq!(it.cons.clocks[0].period_ps, Some(5000));
        assert_eq!(
            it.cons.groups[0].groups,
            vec![
                vec!["clk_a".to_string(), "div2".into()],
                vec!["clk_b".into()]
            ]
        );
        assert_eq!(it.cons.input_domains.len(), 2);
        let rules: Vec<_> = it.diags.iter().map(|d| d.rule).collect();
        assert_eq!(rules, vec!["SDC-I01", "SDC-E02"]);
        assert_eq!(it.diags[1].loc.line, 10);
    }
}
