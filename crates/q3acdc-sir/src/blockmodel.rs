//! Block models (brainstorm §3.10): a block is analyzed once on its own, and
//! its **interface logic model** is reused wherever a parent instantiates it.
//!
//! The model is a slice of the block's S-IR, with cell kinds, pin roles, RTL
//! names and locations exactly as they were:
//! - the logic from each data input port forward to the first sequential
//!   elements, and the synchronizer chains behind them (up to
//!   [`CHAIN_DEPTH`] flops wired Q to D);
//! - the logic from each output port back to the sequential elements that
//!   drive it;
//! - for every kept gate, the logic driving its other inputs, back to
//!   sequential elements or ports;
//! - the complete fan-in of every clock, reset, set, gate and enable pin of
//!   a kept element, so clock and reset trees (dividers, gates, reset
//!   synchronizers) are kept whole.
//!
//! A kept sequential element whose data input comes from logic that was not
//! kept (a *boundary register*) has its data input tied to its own output:
//! it keeps its clock domain, adds no crossing and does not become a
//! constant. Nets whose other loads were dropped feed one input-only sink
//! cell, so no net looks unloaded. Everything else inside the block is left
//! out of the parent's analysis; it was analyzed in the block's own run,
//! whose finding counts the model records.
//!
//! Text format, version 1 (fields separated by tabs; `\\`, tab and newline
//! escaped in names):
//!
//! ```text
//! q3acdc-model 1
//! module  <name>
//! summary <errors> <warnings> <infos>
//! port    <name> <in|out|inout> <net ids, MSB first> [<clocks>]
//! net     <id> <file:line:col> <name> <sdc> [<alias> <sdc> ...]
//! cell    <kind> <name> <sdc> <type> <0|1 internal> <file:line:col> [<role>:<net|->:<pin>]...
//! end
//! ```
//!
//! `<sdc>` is the object's SDC-form name (`/` hierarchy), or `=` when it
//! equals the internal name. `<clocks>` (optional, space-separated) are the
//! clocks of the block's constraints that capture an output port outside the
//! block (`set_output_delay -clock`, `q3_cdc_output_domain`).

use crate::model::*;
use q3acdc_text::{Diag, Loc};
use std::collections::{BTreeSet, HashMap};

/// Flops wired Q to D kept behind a captured input (synchronizer chains).
pub const CHAIN_DEPTH: usize = 8;

pub const MAGIC: &str = "q3acdc-model 1";

#[derive(Clone, Debug, PartialEq)]
pub struct ModelPort {
    pub name: String,
    pub input: bool,
    pub output: bool,
    /// Model nets of the bits, MSB first.
    pub bits: Vec<u32>,
    /// Declared domain of an output port: the block's clocks that capture
    /// it outside the block, sorted (empty when undeclared).
    pub clocks: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModelNet {
    pub loc: Loc,
    /// (internal name, SDC-form name), primary first.
    pub names: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModelCell {
    pub kind: CellKind,
    pub name: String,
    /// SDC-form name (`/` hierarchy).
    pub sdc: String,
    pub type_name: String,
    pub internal: bool,
    pub loc: Loc,
    /// (role, pin name, model net or `NONE`).
    pub pins: Vec<(Role, String, u32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlockModel {
    pub module: String,
    /// Findings of the block's own run: errors, warnings, infos.
    pub summary: (usize, usize, usize),
    pub ports: Vec<ModelPort>,
    pub nets: Vec<ModelNet>,
    pub cells: Vec<ModelCell>,
}

/// Name of the sink cell holding the loads that the model left out.
pub const SINK: &str = "$model_sink";

/// Extract the interface logic model of `sir` (elaborated with the block as
/// its top module).
pub fn extract(sir: &Sir, summary: (usize, usize, usize)) -> BlockModel {
    let nc = sir.cells.len();
    let mut keep = vec![false; nc];
    // nets to trace backward: `full` also goes through sequential elements
    let mut back: Vec<(u32, bool)> = Vec::new();
    let is_port = |c: u32| {
        matches!(
            sir.cells[c as usize].kind,
            CellKind::InPort | CellKind::OutPort
        )
    };
    let is_data = |r: Role| matches!(r, Role::In | Role::Sel | Role::D | Role::BbIn);

    // 1. forward from data inputs to the first sequential elements (+ chains)
    let mut fwd: Vec<u32> = Vec::new();
    let mut seen_fwd = vec![false; sir.net_count()];
    let mut chain: Vec<(u32, usize)> = Vec::new();
    for c in 0..nc as u32 {
        if { sir.cells[c as usize].kind } == CellKind::InPort {
            let n = sir.out_net(c);
            if n != NONE && !seen_fwd[n as usize] {
                seen_fwd[n as usize] = true;
                fwd.push(n);
            }
        }
    }
    while let Some(n) = fwd.pop() {
        for &lp in sir.loads(n) {
            let pin = sir.pin(lp as usize);
            if !is_data(pin.role()) {
                continue; // clock and reset pins are reached from the elements
            }
            let c = sir.pin_cell(lp);
            if is_port(c) {
                continue;
            }
            let kind = sir.cells[c as usize].kind;
            if !keep[c as usize] {
                keep[c as usize] = true;
                if kind.is_sequential() {
                    chain.push((c, 1));
                }
            }
            if !kind.is_sequential() {
                // a gate: its other inputs must be driven, and it passes on
                for p in sir.cell_pins(c) {
                    let q = sir.pin(p);
                    if q.net == NONE {
                        continue;
                    }
                    if q.role().is_driver() {
                        if !seen_fwd[q.net as usize] {
                            seen_fwd[q.net as usize] = true;
                            fwd.push(q.net);
                        }
                    } else {
                        back.push((q.net, false));
                    }
                }
            }
        }
    }
    // synchronizer chains: flops whose D is the Q of a kept chain flop
    while let Some((c, depth)) = chain.pop() {
        if depth >= CHAIN_DEPTH {
            continue;
        }
        let q = sir.out_net(c);
        if q == NONE {
            continue;
        }
        for &lp in sir.loads(q) {
            let pin = sir.pin(lp as usize);
            let d = sir.pin_cell(lp);
            if pin.role() == Role::D
                && { sir.cells[d as usize].kind }.is_sequential()
                && !keep[d as usize]
            {
                keep[d as usize] = true;
                chain.push((d, depth + 1));
            }
        }
    }
    // 2. backward from outputs
    for c in 0..nc as u32 {
        if { sir.cells[c as usize].kind } == CellKind::OutPort {
            for p in sir.cell_pins(c) {
                let n = sir.pin_net(p);
                if n != NONE {
                    back.push((n, false));
                }
            }
        }
    }
    // 3. backward closure; clock/reset trees of every kept element in full
    let mut done_part = vec![false; sir.net_count()];
    let mut done_full = vec![false; sir.net_count()];
    let mut queued_ctl = vec![false; nc];
    loop {
        while let Some((n, full)) = back.pop() {
            let done = if full { &mut done_full } else { &mut done_part };
            if done[n as usize] {
                continue;
            }
            done[n as usize] = true;
            let Some(c) = sir.driver_cell(n) else {
                continue;
            };
            if is_port(c) {
                continue;
            }
            keep[c as usize] = true;
            let seq = { sir.cells[c as usize].kind }.is_sequential();
            if seq && !full {
                continue; // boundary register (its control pins come below)
            }
            for p in sir.cell_pins(c) {
                let q = sir.pin(p);
                if q.net != NONE && !q.role().is_driver() {
                    back.push((q.net, full || !is_data(q.role())));
                }
            }
        }
        // control pins of kept cells not yet traced
        let mut more = false;
        for c in 0..nc {
            if keep[c] && !queued_ctl[c] {
                queued_ctl[c] = true;
                for p in sir.cell_pins(c as u32) {
                    let q = sir.pin(p);
                    if q.net != NONE && !q.role().is_driver() && !is_data(q.role()) {
                        back.push((q.net, true));
                        more = true;
                    }
                }
            }
        }
        if !more && back.is_empty() {
            break;
        }
    }

    // 4. emit: nets in first-use order (ports first), cells in S-IR order
    let mut net_id: HashMap<u32, u32> = HashMap::new();
    let mut nets: Vec<ModelNet> = Vec::new();
    let mut mnet = |n: u32, nets: &mut Vec<ModelNet>| -> u32 {
        *net_id.entry(n).or_insert_with(|| {
            nets.push(ModelNet {
                loc: sir.net_loc(n),
                names: sir
                    .net_aliases(n)
                    .map(|a| {
                        let s = sir.sdc_nets.get(a).map_or(a, |s| s.as_str());
                        (a.to_string(), s.to_string())
                    })
                    .collect(),
            });
            (nets.len() - 1) as u32
        })
    };
    let mut ports: Vec<ModelPort> = Vec::new();
    for c in 0..nc as u32 {
        let kind = sir.cells[c as usize].kind;
        if !matches!(kind, CellKind::InPort | CellKind::OutPort) {
            continue;
        }
        let bit = sir.cell_name(c);
        let base = match (bit.ends_with(']'), bit.rfind('[')) {
            (true, Some(i)) => &bit[..i],
            _ => bit,
        };
        let n = sir
            .cell_pins(c)
            .map(|p| sir.pin_net(p))
            .next()
            .unwrap_or(NONE);
        let id = if n == NONE { NONE } else { mnet(n, &mut nets) };
        let idx = match ports.iter().position(|p| p.name == base) {
            Some(i) => i,
            None => {
                ports.push(ModelPort {
                    name: base.to_string(),
                    input: false,
                    output: false,
                    bits: Vec::new(),
                    clocks: Vec::new(),
                });
                ports.len() - 1
            }
        };
        let p = &mut ports[idx];
        if kind == CellKind::InPort {
            p.input = true;
        } else {
            p.output = true;
        }
        if !p.bits.contains(&id) {
            p.bits.push(id);
        }
    }
    let kept_driver = |n: u32| match sir.driver_cell(n) {
        None => true,
        Some(c) => keep[c as usize] || is_port(c),
    };
    let mut cells: Vec<ModelCell> = Vec::new();
    let mut sink_nets: BTreeSet<u32> = BTreeSet::new();
    for c in 0..nc as u32 {
        if !keep[c as usize] {
            continue;
        }
        let cell = &sir.cells[c as usize];
        let q = sir.out_net(c);
        let mut pins = Vec::new();
        for p in sir.cell_pins(c) {
            let pin = sir.pin(p);
            let mut n = pin.net;
            if n != NONE && !pin.role().is_driver() && !kept_driver(n) {
                // boundary register: data input tied to its own output
                n = if { cell.kind }.is_sequential() {
                    q
                } else {
                    NONE
                };
            }
            if n != NONE && pin.role().is_driver() {
                let dropped = sir.loads(n).iter().any(|&lp| {
                    let lc = sir.pin_cell(lp);
                    !keep[lc as usize] && !is_port(lc)
                });
                if dropped {
                    sink_nets.insert(n);
                }
            }
            let id = if n == NONE { NONE } else { mnet(n, &mut nets) };
            pins.push((pin.role(), sir.sym(pin.name()).to_string(), id));
        }
        let name = sir.cell_name(c);
        cells.push(ModelCell {
            kind: cell.kind,
            name: name.to_string(),
            sdc: sir
                .sdc_cells
                .get(name)
                .map_or(name, |s| s.as_str())
                .to_string(),
            type_name: sir.cell_type(c).to_string(),
            internal: cell.is_internal(),
            loc: sir.cell_loc(c),
            pins,
        });
    }
    if !sink_nets.is_empty() {
        let pins = sink_nets
            .iter()
            .enumerate()
            .map(|(i, &n)| (Role::BbIn, format!("I{i}"), net_id[&n]))
            .collect();
        cells.push(ModelCell {
            kind: CellKind::Blackbox,
            name: SINK.to_string(),
            sdc: SINK.to_string(),
            type_name: SINK.to_string(),
            internal: true,
            loc: Loc::none(),
            pins,
        });
    }
    BlockModel {
        module: sir.top.clone(),
        summary,
        ports,
        nets,
        cells,
    }
}

// ------------------------------------------------------------------ text

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
}

fn unesc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                // a space inside a space-separated list (clock names)
                Some('s') => out.push(' '),
                Some(o) => out.push(o),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn loc_str(l: &Loc) -> String {
    if l.is_none() {
        "-".into()
    } else {
        esc(&format!("{}:{}:{}", l.file, l.line, l.col))
    }
}

fn parse_loc(s: &str) -> Option<Loc> {
    if s == "-" {
        return Some(Loc::none());
    }
    let s = unesc(s);
    let (rest, col) = s.rsplit_once(':')?;
    let (file, line) = rest.rsplit_once(':')?;
    Some(Loc::new(file, line.parse().ok()?, col.parse().ok()?))
}

fn kind_str(k: CellKind) -> String {
    match k {
        CellKind::InPort => "inport".into(),
        CellKind::OutPort => "outport".into(),
        CellKind::Comb(op) => format!("comb:{op:?}"),
        CellKind::Flop { neg } => if neg { "flop:neg" } else { "flop:pos" }.into(),
        CellKind::Latch { active_low } => if active_low {
            "latch:low"
        } else {
            "latch:high"
        }
        .into(),
        CellKind::Icg => "icg".into(),
        CellKind::Sync { stages } => format!("sync:{stages}"),
        CellKind::Blackbox => "blackbox".into(),
    }
}

fn parse_kind(s: &str) -> Option<CellKind> {
    use CombOp::*;
    Some(match s {
        "flop:pos" => CellKind::Flop { neg: false },
        "flop:neg" => CellKind::Flop { neg: true },
        "latch:high" => CellKind::Latch { active_low: false },
        "latch:low" => CellKind::Latch { active_low: true },
        "icg" => CellKind::Icg,
        "blackbox" => CellKind::Blackbox,
        _ => {
            if let Some(n) = s.strip_prefix("sync:") {
                CellKind::Sync {
                    stages: n.parse().ok()?,
                }
            } else {
                let op = s.strip_prefix("comb:")?;
                CellKind::Comb(match op {
                    "Tie0" => Tie0,
                    "Tie1" => Tie1,
                    "Buf" => Buf,
                    "Inv" => Inv,
                    "And" => And,
                    "Or" => Or,
                    "Xor" => Xor,
                    "Nand" => Nand,
                    "Nor" => Nor,
                    "Xnor" => Xnor,
                    "Mux2" => Mux2,
                    _ => return None,
                })
            }
        }
    })
}

fn role_str(r: Role) -> &'static str {
    match r {
        Role::In => "in",
        Role::Sel => "sel",
        Role::Out => "out",
        Role::Clk => "clk",
        Role::D => "d",
        Role::En => "en",
        Role::Rst { active_low: true } => "rstn",
        Role::Rst { active_low: false } => "rst",
        Role::Set { active_low: true } => "setn",
        Role::Set { active_low: false } => "set",
        Role::Q => "q",
        Role::Gate => "gate",
        Role::Te => "te",
        Role::BbIn => "bbin",
        Role::BbOut => "bbout",
    }
}

fn parse_role(s: &str) -> Option<Role> {
    Some(match s {
        "in" => Role::In,
        "sel" => Role::Sel,
        "out" => Role::Out,
        "clk" => Role::Clk,
        "d" => Role::D,
        "en" => Role::En,
        "rstn" => Role::Rst { active_low: true },
        "rst" => Role::Rst { active_low: false },
        "setn" => Role::Set { active_low: true },
        "set" => Role::Set { active_low: false },
        "q" => Role::Q,
        "gate" => Role::Gate,
        "te" => Role::Te,
        "bbin" => Role::BbIn,
        "bbout" => Role::BbOut,
        _ => return None,
    })
}

fn net_str(n: u32) -> String {
    if n == NONE { "-".into() } else { n.to_string() }
}

impl BlockModel {
    /// Rewrite the file of every location (paths are relative to the model
    /// file on disk, and relative to the manifest once loaded).
    pub fn map_files(&mut self, f: impl Fn(&str) -> String) {
        let mut memo: HashMap<String, q3acdc_text::FileName> = HashMap::new();
        let mut map = |l: &mut Loc| {
            if l.is_none() {
                return;
            }
            let old = l.file.as_str();
            let new = *memo
                .entry(old.to_string())
                .or_insert_with(|| q3acdc_text::FileName::intern(&f(old)));
            l.file = new;
        };
        for n in &mut self.nets {
            map(&mut n.loc);
        }
        for c in &mut self.cells {
            map(&mut c.loc);
        }
    }

    pub fn to_text(&self) -> String {
        let mut s = format!("{MAGIC}\nmodule\t{}\n", esc(&self.module));
        let (e, w, i) = self.summary;
        s += &format!("summary\t{e}\t{w}\t{i}\n");
        for p in &self.ports {
            let dir = match (p.input, p.output) {
                (true, true) => "inout",
                (true, false) => "in",
                _ => "out",
            };
            let bits: Vec<String> = p.bits.iter().map(|&b| net_str(b)).collect();
            s += &format!("port\t{}\t{dir}\t{}", esc(&p.name), bits.join(" "));
            if !p.clocks.is_empty() {
                let ks: Vec<String> = p
                    .clocks
                    .iter()
                    .map(|k| esc(k).replace(' ', "\\s"))
                    .collect();
                s += &format!("\t{}", ks.join(" "));
            }
            s.push('\n');
        }
        for (i, n) in self.nets.iter().enumerate() {
            s += &format!("net\t{i}\t{}", loc_str(&n.loc));
            for (name, sdc) in &n.names {
                let sdc = if sdc == name { "=" } else { sdc };
                s += &format!("\t{}\t{}", esc(name), esc(sdc));
            }
            s.push('\n');
        }
        for c in &self.cells {
            s += &format!(
                "cell\t{}\t{}\t{}\t{}\t{}\t{}",
                kind_str(c.kind),
                esc(&c.name),
                esc(if c.sdc == c.name { "=" } else { &c.sdc }),
                esc(&c.type_name),
                c.internal as u8,
                loc_str(&c.loc)
            );
            for (r, pin, n) in &c.pins {
                s += &format!("\t{}:{}:{}", role_str(*r), net_str(*n), esc(pin));
            }
            s.push('\n');
        }
        s += "end\n";
        s
    }

    /// Parse a model file; `file` is the displayed path for diagnostics.
    pub fn parse(text: &str, file: &str) -> Result<BlockModel, Diag> {
        let mut lines = text.lines().enumerate();
        let err = |ln: usize, msg: String| {
            Diag::error("MODEL-E01", Loc::new(file, ln as u32 + 1, 1), msg)
        };
        match lines.next() {
            Some((_, l)) if l == MAGIC => {}
            _ => return Err(err(0, format!("not a block model (expected '{MAGIC}')"))),
        }
        let mut m = BlockModel {
            module: String::new(),
            summary: (0, 0, 0),
            ports: Vec::new(),
            nets: Vec::new(),
            cells: Vec::new(),
        };
        let mut ended = false;
        for (ln, line) in lines {
            if ended {
                return Err(err(ln, "text after 'end'".into()));
            }
            let f: Vec<&str> = line.split('\t').collect();
            let bad = || err(ln, format!("malformed '{}' line", f[0]));
            match f[0] {
                "module" if f.len() == 2 => m.module = unesc(f[1]),
                "summary" if f.len() == 4 => {
                    let n = |s: &str| s.parse::<usize>().map_err(|_| bad());
                    m.summary = (n(f[1])?, n(f[2])?, n(f[3])?);
                }
                "port" if f.len() == 4 || f.len() == 5 => {
                    let (input, output) = match f[2] {
                        "in" => (true, false),
                        "out" => (false, true),
                        "inout" => (true, true),
                        _ => return Err(bad()),
                    };
                    let mut bits = Vec::new();
                    for b in f[3].split(' ').filter(|b| !b.is_empty()) {
                        bits.push(if b == "-" {
                            NONE
                        } else {
                            b.parse().map_err(|_| bad())?
                        });
                    }
                    let clocks = match f.get(4) {
                        Some(ks) if !ks.is_empty() => ks.split(' ').map(unesc).collect(),
                        Some(_) => return Err(bad()),
                        None => Vec::new(),
                    };
                    m.ports.push(ModelPort {
                        name: unesc(f[1]),
                        input,
                        output,
                        bits,
                        clocks,
                    });
                }
                "net" if f.len() >= 5 && f.len() % 2 == 1 => {
                    if f[1].parse::<usize>().ok() != Some(m.nets.len()) {
                        return Err(bad());
                    }
                    let names = f[3..]
                        .chunks(2)
                        .map(|p| {
                            let n = unesc(p[0]);
                            let s = if p[1] == "=" { n.clone() } else { unesc(p[1]) };
                            (n, s)
                        })
                        .collect();
                    m.nets.push(ModelNet {
                        loc: parse_loc(f[2]).ok_or_else(bad)?,
                        names,
                    });
                }
                "cell" if f.len() >= 7 => {
                    let mut pins = Vec::new();
                    for p in &f[7..] {
                        let mut it = p.splitn(3, ':');
                        let (Some(r), Some(n), Some(name)) = (it.next(), it.next(), it.next())
                        else {
                            return Err(bad());
                        };
                        let net = if n == "-" {
                            NONE
                        } else {
                            n.parse().map_err(|_| bad())?
                        };
                        pins.push((parse_role(r).ok_or_else(bad)?, unesc(name), net));
                    }
                    let name = unesc(f[2]);
                    m.cells.push(ModelCell {
                        kind: parse_kind(f[1]).ok_or_else(bad)?,
                        sdc: if f[3] == "=" {
                            name.clone()
                        } else {
                            unesc(f[3])
                        },
                        name,
                        type_name: unesc(f[4]),
                        internal: match f[5] {
                            "0" => false,
                            "1" => true,
                            _ => return Err(bad()),
                        },
                        loc: parse_loc(f[6]).ok_or_else(bad)?,
                        pins,
                    });
                }
                "end" if f.len() == 1 => ended = true,
                _ => return Err(bad()),
            }
        }
        if !ended {
            return Err(err(0, "truncated block model (no 'end')".into()));
        }
        if m.module.is_empty() {
            return Err(err(0, "block model names no module".into()));
        }
        let nn = m.nets.len() as u32;
        let bad_net = |n: u32| n != NONE && n >= nn;
        if m.ports.iter().flat_map(|p| &p.bits).any(|&b| bad_net(b))
            || m.cells.iter().flat_map(|c| &c.pins).any(|p| bad_net(p.2))
        {
            return Err(err(
                0,
                "block model refers to a net it does not declare".into(),
            ));
        }
        Ok(m)
    }
}
