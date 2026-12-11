//! The Tcl-subset interpreter and SDC / q3_cdc command handlers.

use crate::cons::*;
use crate::expr;
use crate::list;
use q3acdc_text::glob::{glob_match, obj_match};
use q3acdc_text::{Diag, Loc};
use std::collections::BTreeMap;

/// Parsed command options: option name -> values.
type Opts = BTreeMap<String, Vec<String>>;
use std::sync::Arc;

#[path = "coll.rs"]
mod coll;
#[path = "exc.rs"]
mod exc;
#[path = "tclcmd.rs"]
mod tclcmd;

/// Design object lookup. Patterns use SDC form (`/` hierarchy separator).
/// Implementations return internal names (see [`Obj`]) in a deterministic order.
pub trait ObjectDb {
    fn ports(&self, pattern: &str) -> Vec<String>;
    fn cells(&self, pattern: &str, hierarchical: bool) -> Vec<String>;
    fn pins(&self, pattern: &str, hierarchical: bool) -> Vec<String>;
    fn nets(&self, pattern: &str, hierarchical: bool) -> Vec<String>;
    /// Attribute `attr` of design object `obj` (internal name) as text, for
    /// `-filter`, `filter_collection` and `get_attribute`. `None`: the design
    /// does not provide this attribute for this object.
    fn attribute(&self, _obj: &Obj, _attr: &str) -> Option<String> {
        None
    }
    /// `-of_objects`: internal names of the objects of kind `to` connected to
    /// `obj`, in a deterministic order. `None`: the relation is not available.
    fn of_objects(&self, _obj: &Obj, _to: ObjKind) -> Option<Vec<String>> {
        None
    }
    /// Every sequential element (`all_registers`), in a deterministic order.
    /// `None`: not available.
    fn registers(&self) -> Option<Vec<Register>> {
        None
    }
    /// Registers (internal cell names) whose clock pin is reached backwards
    /// from one of `targets` through buffers, inverters, gates, muxes and clock
    /// gates, without passing through one of `stops` (the other clocks'
    /// sources). `None`: not available.
    fn registers_clocked_by(&self, _targets: &[Obj], _stops: &[Obj]) -> Option<Vec<String>> {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SdcMode {
    Strict,
    Lenient,
}

/// Commands accepted but irrelevant for CDC in P0 (SDC-I01).
const IGNORED: &[&str] = &[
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

/// Tcl commands built into the interpreter (a `proc` may not redefine them).
const TCL_CMDS: &[&str] = &[
    "concat", "error", "expr", "foreach", "global", "if", "info", "lindex", "list", "llength",
    "proc", "puts", "return", "set", "unset", "upvar",
];

/// SDC and `q3_cdc_*` commands with a handler (a `proc` may not redefine them).
const SDC_CMDS: &[&str] = &[
    "get_ports",
    "get_pins",
    "get_nets",
    "get_cells",
    "get_clocks",
    "create_clock",
    "create_generated_clock",
    "set_clock_groups",
    "set_case_analysis",
    "q3_cdc_static",
    "q3_cdc_input_domain",
    "set_input_delay",
    "q3_cdc_output_domain",
    "set_output_delay",
    "q3_cdc_sync_cell",
    "q3_cdc_min_sync_stages",
    "q3_cdc_waive",
];

fn is_builtin(name: &str) -> bool {
    TCL_CMDS.contains(&name)
        || SDC_CMDS.contains(&name)
        || IGNORED.contains(&name)
        || exc::EXC_CMDS.contains(&name)
        || tclcmd::TCL_CMDS_B.contains(&name)
        || coll::COLL_CMDS.contains(&name)
}

/// Maximum number of commands evaluated by one interpreter (all files together).
/// Guards against runaway recursion fan-out and nested loops; exceeding it is SDC-E01.
const MAX_STEPS: u64 = 20_000_000;

/// Abnormal completion of a script: a Tcl error (stops the current file) or `return`.
enum Flow {
    /// A Tcl error. It unwinds every enclosing command and proc call and stops the file.
    Error(Diag),
    /// `return ?value?`: ends the innermost proc call (or, at file level, the file).
    Return(String),
    /// `break` at this line: ends the innermost loop.
    Break(u32),
    /// `continue` at this line: ends this iteration of the innermost loop.
    Continue(u32),
}

type TR = Result<String, Flow>;

/// A variable slot in a call frame: a value, or an `upvar`/`global` link to
/// variable `name` in frame `frame`.
#[derive(Clone, Debug)]
enum Var {
    Val(String),
    Link(usize, String),
}

/// A user-defined `proc`.
struct Proc {
    /// Parameters in order, with an optional default value. A last parameter
    /// named `args` collects the remaining arguments as a list.
    params: Vec<(String, Option<String>)>,
    body: String,
    file: q3acdc_text::FileName,
    line: u32,
}

pub struct Interp<'a> {
    pub cons: Constraints,
    pub diags: Vec<Diag>,
    /// Call frames; frame 0 holds the global variables, one more per active proc call.
    frames: Vec<BTreeMap<String, Var>>,
    procs: BTreeMap<String, Arc<Proc>>,
    db: &'a dyn ObjectDb,
    mode: SdcMode,
    file: q3acdc_text::FileName,
    depth: u32,
    steps: u64,
    /// Picoseconds per time unit of periods and delays (`set_units -time`; ns by default).
    time_unit_ps: f64,
    /// Diagnostics already seen, and how many of `diags` were checked: a
    /// loop repeating a diagnostic records it once (see `tclcmd::tick`).
    diag_seen: std::collections::HashSet<(&'static str, Vec<String>, Loc, String)>,
    diag_mark: usize,
}

impl<'a> Interp<'a> {
    pub fn new(db: &'a dyn ObjectDb, mode: SdcMode) -> Self {
        Interp {
            cons: Constraints::default(),
            diags: Vec::new(),
            frames: vec![BTreeMap::new()],
            procs: BTreeMap::new(),
            db,
            mode,
            file: Default::default(),
            depth: 0,
            steps: 0,
            time_unit_ps: 1000.0,
            diag_seen: Default::default(),
            diag_mark: 0,
        }
    }

    /// Evaluate one file. Tcl errors stop the file: syntax and runtime errors
    /// (SDC-E01) and a script's own `error` command (SDC-E03). Semantic errors of
    /// constraint commands are recorded and evaluation continues. A `return` at
    /// file level ends the file quietly. Variables and procs carry over to later files.
    pub fn run_file(&mut self, file: &Arc<str>, src: &str) {
        self.file = file.into();
        self.frames.truncate(1);
        match self.eval(src, 1) {
            Err(Flow::Error(d)) => self.diags.push(d),
            Err(f @ (Flow::Break(_) | Flow::Continue(_))) => {
                let d = self.loop_control_error(f);
                self.diags.push(d);
            }
            Ok(_) | Err(Flow::Return(_)) => {}
        }
        self.frames.truncate(1);
    }

    fn loc(&self, line: u32) -> Loc {
        Loc::new(self.file, line, 1)
    }

    fn syntax(&self, line: u32, m: impl Into<String>) -> Flow {
        Flow::Error(Diag::error("SDC-E01", self.loc(line), m))
    }

    // ------------------------------------------------------------ variables

    /// Follow `upvar`/`global` links from variable `name` in frame `frame` to the
    /// slot that holds (or would hold) its value. `::name` is the global `name`.
    fn resolve_in(&self, frame: usize, name: &str) -> (usize, String) {
        // an array element `a(key)`: resolve the array name, keep the key
        if let Some((base, key)) = tclcmd::split_element(name) {
            let (f, n) = self.resolve_in(frame, base);
            return (f, format!("{n}({key})"));
        }
        let (mut f, mut n) = match name.strip_prefix("::") {
            Some(g) => (0, g.to_string()),
            None => (frame, name.to_string()),
        };
        // Links always point to a terminal slot when created; the bound is a safety net.
        for _ in 0..64 {
            match self.frames[f].get(&n) {
                Some(Var::Link(f2, n2)) => {
                    f = *f2;
                    n = n2.clone();
                }
                _ => break,
            }
        }
        (f, n)
    }

    fn top(&self) -> usize {
        self.frames.len() - 1
    }

    fn get_var(&self, name: &str) -> Option<String> {
        let (f, n) = self.resolve_in(self.top(), name);
        match self.frames[f].get(&n) {
            Some(Var::Val(v)) => Some(v.clone()),
            _ => None,
        }
    }

    fn set_var(&mut self, name: &str, value: String) {
        let (f, n) = self.resolve_in(self.top(), name);
        self.frames[f].insert(n, Var::Val(value));
    }

    /// Unset the value a name refers to; an `upvar` link itself is kept, as in Tcl.
    fn unset_var(&mut self, name: &str) {
        let (f, n) = self.resolve_in(self.top(), name);
        if let Some(Var::Val(_)) = self.frames[f].get(&n) {
            self.frames[f].remove(&n);
        } else {
            self.unset_array(f, &n);
        }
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
                    '\\' => {
                        // an escaped newline still ends a line
                        if c.get(*i + 1) == Some(&'\n') {
                            *line += 1;
                        }
                        *i += 1
                    }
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
                        let n: String = c[st..*i].iter().collect();
                        self.element_name(n, c, i, line)?
                    };
                    if name.is_empty() {
                        out.push('$');
                    } else {
                        match self.get_var(&name) {
                            Some(v) => out.push_str(&v),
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
                            '\\' => {
                                if c.get(*i + 1) == Some(&'\n') {
                                    *line += 1;
                                }
                                *i += 1
                            }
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
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return Err(self.syntax(
                line,
                format!("evaluation limit exceeded ({MAX_STEPS} commands)"),
            ));
        }
        let name = w[0].0.clone();
        let args: Vec<String> = w[1..].iter().map(|x| x.0.clone()).collect();
        let arg_lines: Vec<u32> = w[1..].iter().map(|x| x.1).collect();
        match name.as_str() {
            "set" => match args.len() {
                1 => self
                    .get_var(&args[0])
                    .ok_or_else(|| self.syntax(line, format!("can't read \"{}\"", args[0]))),
                2 => {
                    self.set_var(&args[0], args[1].clone());
                    Ok(args[1].clone())
                }
                _ => Err(self.syntax(line, "wrong # args: should be \"set varName ?newValue?\"")),
            },
            "unset" => {
                for a in &args {
                    self.unset_var(a);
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
            "foreach" => self.cmd_foreach(&args, &arg_lines, line),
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
            "proc" => self.cmd_proc(&args, &arg_lines, line),
            "return" => match args.len() {
                0 => Err(Flow::Return(String::new())),
                1 => Err(Flow::Return(args[0].clone())),
                _ => Err(self.syntax(line, "return: options are not supported")),
            },
            "upvar" => self.cmd_upvar(&args, line),
            "global" => {
                if self.top() > 0 {
                    for a in &args {
                        let local = a.rsplit("::").next().unwrap_or(a);
                        let other = a.trim_start_matches("::");
                        self.link_var(0, other, local, line)?;
                    }
                }
                Ok(String::new())
            }
            "info" => self.cmd_info(&args, line),
            "error" => match args.first() {
                Some(m) => Err(Flow::Error(Diag::error(
                    "SDC-E03",
                    self.loc(line),
                    m.clone(),
                ))),
                None => Err(self.syntax(
                    line,
                    "wrong # args: should be \"error message ?errorInfo? ?errorCode?\"",
                )),
            },
            "get_ports" | "get_pins" | "get_nets" | "get_cells" | "get_clocks" => {
                self.cmd_get_ext(&name, &args, line)
            }
            n if tclcmd::TCL_CMDS_B.contains(&n) => self.tcl_command(n, &args, &arg_lines, line),
            n if coll::COLL_CMDS.contains(&n) => self.coll_command(n, &args, &arg_lines, line),
            "create_clock" => self.guard(line, |s| s.cmd_create_clock(&args, line)),
            "create_generated_clock" => self.guard(line, |s| s.cmd_generated_clock(&args, line)),
            "set_clock_groups" => self.guard(line, |s| s.cmd_clock_groups(&args, line)),
            "set_case_analysis" => self.guard(line, |s| s.cmd_case(&args, line)),
            "q3_cdc_static" => self.guard(line, |s| s.cmd_static(&args, line)),
            "q3_cdc_input_domain" => self.guard(line, |s| s.cmd_input_domain(&args, line)),
            "set_input_delay" => self.guard(line, |s| s.cmd_input_delay(&args, line)),
            "q3_cdc_output_domain" => self.guard(line, |s| s.cmd_output_domain(&args, line)),
            "set_output_delay" => self.guard(line, |s| s.cmd_output_delay(&args, line)),
            "q3_cdc_sync_cell" => self.guard(line, |s| s.cmd_sync_cell(&args, line)),
            "q3_cdc_min_sync_stages" => self.guard(line, |s| s.cmd_min_stages(&args, line)),
            "q3_cdc_waive" => self.guard(line, |s| s.cmd_waive(&args, line)),
            "q3_cdc_fifo" => self.guard(line, |s| s.cmd_fifo(&args, line)),
            n if exc::EXC_CMDS.contains(&n) => {
                self.guard(line, |s| s.cmd_exception(n, &args, line))
            }
            n if IGNORED.contains(&n) => {
                self.diags.push(Diag::info(
                    "SDC-I01",
                    self.loc(line),
                    format!("'{n}' ignored (no effect on CDC in P0)"),
                ));
                Ok(String::new())
            }
            _ => match self.procs.get(&name).cloned() {
                Some(p) => self.call_proc(&name, &p, &args, line),
                None => {
                    self.unsupported(&name, line);
                    Ok(String::new())
                }
            },
        }
    }

    /// `proc name params body`. Redefining a user proc replaces it (as in Tcl).
    /// Redefining a built-in Tcl or SDC command is refused with SDC-W04 and the
    /// built-in stays in effect, so a script cannot silently change what a
    /// constraint command means.
    fn cmd_proc(&mut self, args: &[String], lines: &[u32], line: u32) -> TR {
        if args.len() != 3 {
            return Err(self.syntax(line, "wrong # args: should be \"proc name args body\""));
        }
        let name = args[0].trim_start_matches("::").to_string();
        let mut params = Vec::new();
        for spec in list::split(&args[1]).map_err(|e| self.syntax(line, e))? {
            let f = list::split(&spec).map_err(|e| self.syntax(line, e))?;
            match f.as_slice() {
                [n] if !n.is_empty() => params.push((n.clone(), None)),
                [n, d] if !n.is_empty() => params.push((n.clone(), Some(d.clone()))),
                [] | [_] | [_, _] => {
                    return Err(self.syntax(line, format!("proc '{name}': argument with no name")));
                }
                _ => {
                    return Err(self.syntax(
                        line,
                        format!("proc '{name}': too many fields in argument specifier \"{spec}\""),
                    ));
                }
            }
        }
        if is_builtin(&name) {
            self.diags.push(
                Diag::warning(
                    "SDC-W04",
                    self.loc(line),
                    format!(
                        "proc '{name}' redefines a built-in command; the definition is ignored"
                    ),
                )
                .with_objects(vec![name]),
            );
            return Ok(String::new());
        }
        self.procs.insert(
            name,
            Arc::new(Proc {
                params,
                body: args[2].clone(),
                file: self.file,
                line: lines[2],
            }),
        );
        Ok(String::new())
    }

    /// Call a user proc in a new frame. Errors inside the body are located in
    /// the file that defined the proc.
    #[inline(never)]
    fn call_proc(&mut self, name: &str, p: &Proc, args: &[String], line: u32) -> TR {
        let mut frame = BTreeMap::new();
        let mut k = 0;
        let n = p.params.len();
        let mut wrong = false;
        for (i, (pn, def)) in p.params.iter().enumerate() {
            let v = if pn == "args" && i + 1 == n {
                let rest = args.get(k..).unwrap_or(&[]);
                k = args.len();
                list::join(rest)
            } else if let Some(a) = args.get(k) {
                k += 1;
                a.clone()
            } else if let Some(d) = def {
                d.clone()
            } else {
                wrong = true;
                break;
            };
            frame.insert(pn.clone(), Var::Val(v));
        }
        if wrong || k < args.len() {
            let mut usage = name.to_string();
            for (i, (pn, def)) in p.params.iter().enumerate() {
                if pn == "args" && i + 1 == n {
                    usage.push_str(" ?arg ...?");
                } else if def.is_some() {
                    usage.push_str(&format!(" ?{pn}?"));
                } else {
                    usage.push_str(&format!(" {pn}"));
                }
            }
            return Err(self.syntax(line, format!("wrong # args: should be \"{usage}\"")));
        }
        self.frames.push(frame);
        let caller_file = std::mem::replace(&mut self.file, p.file);
        let r = match self.eval(&p.body, p.line) {
            Err(f @ (Flow::Break(_) | Flow::Continue(_))) => {
                Err(Flow::Error(self.loop_control_error(f)))
            }
            other => other,
        };
        self.file = caller_file;
        self.frames.pop();
        match r {
            Err(Flow::Return(v)) => Ok(v),
            other => other,
        }
    }

    /// `upvar ?level? otherVar myVar ?otherVar myVar ...?`; level is `#N`
    /// (absolute frame, `#0` = global) or `N` (frames up, default 1).
    fn cmd_upvar(&mut self, args: &[String], line: u32) -> TR {
        let looks_like_level = |s: &str| {
            let d = s.strip_prefix('#').unwrap_or(s);
            !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())
        };
        let (level, rest) = match args.first() {
            Some(a) if looks_like_level(a) => (a.as_str(), &args[1..]),
            _ => ("1", args),
        };
        if rest.is_empty() || rest.len() % 2 != 0 {
            return Err(self.syntax(
                line,
                "wrong # args: should be \"upvar ?level? otherVar localVar ?otherVar localVar ...?\"",
            ));
        }
        let top = self.top();
        let target = match level.strip_prefix('#') {
            Some(abs) => abs.parse::<usize>().ok().filter(|&f| f <= top),
            None => level
                .parse::<usize>()
                .ok()
                .and_then(|up| top.checked_sub(up)),
        }
        .ok_or_else(|| self.syntax(line, format!("bad level \"{level}\"")))?;
        for pair in rest.chunks(2) {
            self.link_var(target, &pair[0], &pair[1], line)?;
        }
        Ok(String::new())
    }

    /// Make `local` in the current frame refer to `other` in frame `target`.
    fn link_var(&mut self, target: usize, other: &str, local: &str, line: u32) -> Result<(), Flow> {
        let top = self.top();
        let (f, n) = self.resolve_in(target, other);
        if f == top && n == local {
            return Err(self.syntax(line, "can't upvar from variable to itself"));
        }
        if let Some(Var::Val(_)) = self.frames[top].get(local) {
            return Err(self.syntax(line, format!("variable \"{local}\" already exists")));
        }
        self.frames[top].insert(local.to_string(), Var::Link(f, n));
        Ok(())
    }

    /// `info exists varName`, `info procs ?pattern?`, `info commands ?pattern?`.
    fn cmd_info(&mut self, args: &[String], line: u32) -> TR {
        let pat = |k: usize| args.get(k).map(|s| s.as_str()).unwrap_or("*");
        match args.first().map(|s| s.as_str()) {
            Some("exists") if args.len() == 2 => Ok(if self.get_var(&args[1]).is_some() {
                "1"
            } else {
                "0"
            }
            .to_string()),
            Some("procs") if args.len() <= 2 => {
                let p = pat(1);
                let names: Vec<String> = self
                    .procs
                    .keys()
                    .filter(|n| glob_match(p, n))
                    .cloned()
                    .collect();
                Ok(list::join(&names))
            }
            Some("commands") if args.len() <= 2 => {
                let p = pat(1);
                let mut names: Vec<String> = TCL_CMDS
                    .iter()
                    .chain(SDC_CMDS)
                    .chain(IGNORED)
                    .chain(exc::EXC_CMDS)
                    .chain(tclcmd::TCL_CMDS_B)
                    .chain(coll::COLL_CMDS)
                    .map(|s| s.to_string())
                    .chain(self.procs.keys().cloned())
                    .filter(|n| glob_match(p, n))
                    .collect();
                names.sort();
                names.dedup();
                Ok(list::join(&names))
            }
            Some(s @ ("exists" | "procs" | "commands")) => {
                Err(self.syntax(line, format!("wrong # args to 'info {s}'")))
            }
            Some(s) => Err(self.syntax(line, format!("info: subcommand '{s}' is not supported"))),
            None => Err(self.syntax(
                line,
                "wrong # args: should be \"info subcommand ?arg ...?\"",
            )),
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
                    .filter(|c| obj_match(p, &c.name))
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

    /// A constraint command whose object arguments resolve to nothing has no
    /// effect at all: SDC-E04 in strict mode, SDC-W05 in lenient mode, naming
    /// the command (each pattern that matched nothing also has its SDC-W01).
    fn no_target(&mut self, cmd: &str, items: &[String], found: usize, line: u32) {
        if found > 0 || items.is_empty() {
            return;
        }
        let msg = format!("{cmd} applies to no object; the constraint has no effect");
        let d = match self.mode {
            SdcMode::Strict => Diag::error("SDC-E04", self.loc(line), msg),
            SdcMode::Lenient => Diag::warning("SDC-W05", self.loc(line), msg),
        };
        self.diags.push(d.with_objects(vec![cmd.to_string()]));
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
        if !pos.is_empty() {
            self.no_target("create_clock", &pos, targets.len(), line);
        }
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
            period_ps: Some((p * self.time_unit_ps).round() as i64),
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
        self.no_target("create_generated_clock", &pos, targets.len(), line);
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
            v @ ("rising" | "falling") => self.case_transition(v, line),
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
        self.no_target("set_case_analysis", &args[1..], objs.len(), line);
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
        self.no_target("q3_cdc_static", args, objs.len(), line);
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
        self.no_target("q3_cdc_input_domain", &pos, objs.len(), line);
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
        self.no_target("set_input_delay", &pos[1..], objs.len(), line);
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

    /// `q3_cdc_output_domain -clock C <ports>`: the output ports are captured
    /// in clock C's domain outside the design.
    fn cmd_output_domain(&mut self, args: &[String], line: u32) -> Result<(), Diag> {
        let (o, pos) = self
            .opts("q3_cdc_output_domain", args, &[], &["-clock"], &[], line)
            .map_err(con)?;
        let clk = o.get("-clock").and_then(|v| v.first()).ok_or_else(|| {
            Diag::error(
                "CON-E01",
                self.loc(line),
                "q3_cdc_output_domain: -clock is required",
            )
        })?;
        let clock = self
            .clock_names(std::slice::from_ref(clk), line)
            .map_err(con)?
            .remove(0);
        if pos.is_empty() {
            return Err(Diag::error(
                "CON-E01",
                self.loc(line),
                "q3_cdc_output_domain: needs output ports",
            ));
        }
        let objs = self.objects(&pos, ObjKind::Port, line)?;
        self.no_target("q3_cdc_output_domain", &pos, objs.len(), line);
        for obj in objs {
            if obj.kind != ObjKind::Port {
                return Err(Diag::error(
                    "CON-E01",
                    self.loc(line),
                    format!("q3_cdc_output_domain: '{}' is not a port", obj.name),
                ));
            }
            self.cons.output_domains.push(OutputDomain {
                clock: clock.clone(),
                obj,
                loc: self.loc(line),
                from_delay: false,
                delay_ps: None,
            });
        }
        Ok(())
    }

    /// `set_output_delay -clock C <delay> <ports>`: the ports are captured in
    /// clock C's domain outside the design. Without `-clock` (or on non-port
    /// objects) the command has no CDC effect.
    fn cmd_output_delay(&mut self, args: &[String], line: u32) -> Result<(), Diag> {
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
            "set_output_delay",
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
                "'set_output_delay' without -clock ignored for CDC",
            ));
            return Ok(());
        };
        if pos.len() < 2 {
            return Err(Diag::error(
                "SDC-E02",
                self.loc(line),
                "set_output_delay: expected a delay value and a port list",
            ));
        }
        let clock = self.clock_names(std::slice::from_ref(clk), line)?.remove(0);
        let delay = self.num(&pos[0], "set_output_delay", line)?;
        let delay_ps = (delay * self.time_unit_ps).round() as i64;
        let objs = self.objects(&pos[1..], ObjKind::Port, line)?;
        self.no_target("set_output_delay", &pos[1..], objs.len(), line);
        for obj in objs {
            if obj.kind != ObjKind::Port {
                continue;
            }
            self.cons.output_domains.push(OutputDomain {
                clock: clock.clone(),
                obj,
                loc: self.loc(line),
                from_delay: true,
                delay_ps: Some(delay_ps),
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
set_output_delay 1 x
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

    #[test]
    fn output_domains() {
        let it = run(r#"
create_clock -name clk_a -period 10 [get_ports clk_a]
set_output_delay -clock clk_a -max -clock_fall 2.5 [get_ports din*]
set_output_delay -clock clk_a 1 [get_clocks clk_a]
set_output_delay 1 [get_ports din0]
q3_cdc_output_domain -clock clk_a [get_ports din1]
"#);
        let d = &it.cons.output_domains;
        assert_eq!(d.len(), 3, "{d:?}");
        assert!(
            d.iter()
                .take(2)
                .all(|x| x.from_delay && x.delay_ps == Some(2500))
        );
        assert_eq!(d[2].obj.name, "din1");
        assert!(!d[2].from_delay);
        let rules: Vec<_> = it.diags.iter().map(|d| (d.rule, d.loc.line)).collect();
        assert_eq!(rules, vec![("SDC-I01", 5)]);
        for (src, rule) in [
            ("q3_cdc_output_domain [get_ports din1]\n", "CON-E01"),
            (
                "q3_cdc_output_domain -clock nope [get_ports din1]\n",
                "CON-E01",
            ),
            ("q3_cdc_output_domain -clock clk_a\n", "CON-E01"),
            (
                "q3_cdc_output_domain -clock clk_a -bogus [get_ports din1]\n",
                "CON-E01",
            ),
            (
                "set_output_delay -clock clk_a [get_ports din1]\n",
                "SDC-E02",
            ),
            (
                "set_output_delay -clock clk_a x [get_ports din1]\n",
                "SDC-E03",
            ),
        ] {
            let it = run(&format!(
                "create_clock -name clk_a -period 10 [get_ports clk_a]\n{src}"
            ));
            let rules: Vec<_> = it.diags.iter().map(|d| d.rule).collect();
            assert_eq!(rules, vec![rule], "{src}");
            assert!(it.cons.output_domains.is_empty(), "{src}");
        }
    }

    fn run(src: &str) -> Interp<'static> {
        static DB: Db = Db;
        let mut it = Interp::new(&DB, SdcMode::Strict);
        it.run_file(&Arc::from("p.sdc"), src);
        it
    }

    fn rules(it: &Interp) -> Vec<(&'static str, u32)> {
        it.diags.iter().map(|d| (d.rule, d.loc.line)).collect()
    }

    /// Issue S1: the report's SDC, with `upvar #0`, `info exists`, `!` and `error`.
    const S1: &str = r#"proc def_default {name value} {
  upvar #0 $name var
  if {![info exists var]} {
    set var $value
  }
}
def_default T_CLK  10.0
def_default N_SYNC 2
create_clock -name clk -period $T_CLK [get_ports clk_a]
if {$N_SYNC < 2} { error "N_SYNC must be 2 or more" }
"#;

    #[test]
    fn proc_defaults_upvar_global() {
        let it = run(S1);
        assert_eq!(rules(&it), vec![]);
        assert_eq!(it.cons.clocks.len(), 1);
        assert_eq!(it.cons.clocks[0].period_ps, Some(10_000));
        assert_eq!(it.get_var("N_SYNC").as_deref(), Some("2"));
        // proc locals do not leak into the global frame
        assert_eq!(it.get_var("var"), None);
        assert_eq!(it.get_var("name"), None);
        // a value set before the call is kept
        let it = run(&format!("set T_CLK 4\nset N_SYNC 3\n{S1}"));
        assert_eq!(rules(&it), vec![]);
        assert_eq!(it.cons.clocks[0].period_ps, Some(4_000));
    }

    #[test]
    fn error_command_is_reported_and_stops_the_file() {
        let it = run(&format!(
            "set N_SYNC 1\n{S1}create_clock -name late -period 5\n"
        ));
        assert_eq!(rules(&it), vec![("SDC-E03", 11)]);
        assert_eq!(it.diags[0].message, "N_SYNC must be 2 or more");
        // the clock before the error is kept; the command after it is not run
        assert_eq!(it.cons.clocks.len(), 1);
        assert_eq!(it.cons.clocks[0].name, "clk");
        // `error` inside a proc is located at the `error` command
        let it = run(
            "proc chk {n} {\n  if {$n < 2} {\n    error \"too few: $n\"\n  }\n}\nchk 3\nchk 1\n",
        );
        assert_eq!(rules(&it), vec![("SDC-E03", 3)]);
        assert_eq!(it.diags[0].message, "too few: 1");
    }

    #[test]
    fn proc_args_return_and_scope() {
        let src = r#"
proc add {a {b 5} args} { return [expr {$a + $b + [llength $args]}] }
set r1 [add 1]
set r2 [add 1 2]
set r3 [add 1 2 x y z]
proc early {x} { if {$x} { return yes }; return no }
set r4 [early 1]
set r5 [early 0]
proc last {} { set q 7 }
set r6 [last]
set g 1
proc see_global {} { global g; set g 2; return [info exists g] }
set r7 [see_global]
proc local_only {} { info exists g }
set r8 [local_only]
proc bump {vn} { upvar $vn v; set v [expr {$v + 1}] }
proc outer {} { set c 10; bump c; return $c }
set r9 [outer]
set ra [info procs b*]
set rb $::g
"#;
        let it = run(src);
        assert_eq!(rules(&it), vec![]);
        let v = |n: &str| it.get_var(n).unwrap();
        assert_eq!(v("r1"), "6");
        assert_eq!(v("r2"), "3");
        assert_eq!(v("r3"), "6");
        assert_eq!(v("r4"), "yes");
        assert_eq!(v("r5"), "no");
        assert_eq!(v("r6"), "7");
        assert_eq!(v("r7"), "1");
        assert_eq!(v("g"), "2");
        assert_eq!(v("r8"), "0");
        assert_eq!(v("r9"), "11");
        assert_eq!(v("ra"), "bump");
        assert_eq!(v("rb"), "2");
    }

    #[test]
    fn proc_errors() {
        // wrong # args is a Tcl error (SDC-E01) and stops the file
        let it = run("proc p {a b} {}\np 1\ncreate_clock -name c -period 1\n");
        assert_eq!(rules(&it), vec![("SDC-E01", 2)]);
        assert!(it.diags[0].message.contains("should be \"p a b\""));
        assert!(it.cons.clocks.is_empty());
        // a variable read in a proc does not see globals without upvar/global
        let it = run("set x 1\nproc p {} {\n  return $x\n}\np\n");
        assert_eq!(rules(&it), vec![("SDC-E01", 3)]);
        // upvar beyond the global frame
        let it = run("upvar 1 a b\n");
        assert_eq!(rules(&it), vec![("SDC-E01", 1)]);
        // runaway recursion hits the nesting limit, not the stack
        let it = run("proc f {n} { f [expr {$n + 1}] }\nf 0\n");
        assert_eq!(rules(&it), vec![("SDC-E01", 1)]);
        assert!(it.diags[0].message.contains("nesting too deep"));
        // `return` at file level ends the file quietly
        let it = run("return\ncreate_clock -name c -period 1\n");
        assert_eq!(rules(&it), vec![]);
        assert!(it.cons.clocks.is_empty());
    }

    #[test]
    fn proc_cannot_redefine_builtins() {
        let it = run(
            "proc create_clock {args} {}\nproc set {a b} {}\ncreate_clock -name c -period 2\nset y 3\n",
        );
        assert_eq!(rules(&it), vec![("SDC-W04", 1), ("SDC-W04", 2)]);
        assert_eq!(it.cons.clocks.len(), 1);
        assert_eq!(it.get_var("y").as_deref(), Some("3"));
        // a user proc may be redefined (Tcl semantics)
        let it = run("proc p {} { return 1 }\nproc p {} { return 2 }\nset r [p]\n");
        assert_eq!(rules(&it), vec![]);
        assert_eq!(it.get_var("r").as_deref(), Some("2"));
    }

    #[test]
    fn procs_and_globals_carry_over_files() {
        static DB: Db = Db;
        let mut it = Interp::new(&DB, SdcMode::Strict);
        it.run_file(
            &Arc::from("a.sdc"),
            "set P 8\nproc per {} {\n  global P\n  return $P\n}\n",
        );
        it.run_file(
            &Arc::from("b.sdc"),
            "create_clock -name c -period [per] [get_ports clk_a]\nproc bad {} {\n  error boom\n}\n",
        );
        it.run_file(&Arc::from("c.sdc"), "\nbad\n");
        assert_eq!(it.cons.clocks[0].period_ps, Some(8_000));
        // the error is located in the file and line that define the `error` command
        assert_eq!(it.diags.len(), 1);
        assert_eq!(it.diags[0].loc.to_string(), "b.sdc:3:1");
    }
}
