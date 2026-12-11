//! Domain inference (spec §8.2–8.5): constants (SCCP-style, annotation only),
//! clock propagation, clock relations, input-port domains, quasi-static nets
//! and asynchronous reset domains (information only in P0).

use q3acdc_base::BitSet;
use q3acdc_sdc::{Constraints, GroupKind, Obj, ObjKind};
use q3acdc_sir::{CellKind, CombOp, NONE, Role, Sir};
use q3acdc_text::{Diag, Loc};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub mod compact;
mod excrel;
pub use compact::{ClockSet, ClockSets, Consts, SparseClocks};
use excrel::exception_relations;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefaultRel {
    Asynchronous,
    Synchronous,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputDefault {
    Asynchronous,
    None,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub default_rel: DefaultRel,
    pub input_default: InputDefault,
    pub min_sync_stages: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rel {
    Same,
    Synchronous,
    Asynchronous,
    Exclusive,
}

impl Rel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Rel::Same => "same",
            Rel::Synchronous => "synchronous",
            Rel::Asynchronous => "asynchronous",
            Rel::Exclusive => "exclusive",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ClockInfo {
    pub name: String,
    pub root: u32,
    /// Frequency ratio relative to the root clock: num/den.
    pub ratio: (u64, u64),
    pub period_ps: Option<i64>,
    pub loc: Loc,
    pub inferred: bool,
    /// Net where the clock is defined (NONE for virtual clocks).
    pub source_nets: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortDomain {
    Clock(u32),
    Async,
    None,
    /// The port carries a clock; it is not a data source.
    ClockPort,
}

#[derive(Clone, Debug)]
pub struct ResetDomain {
    pub source: String,
    pub active_low: bool,
    pub count: usize,
}

#[derive(Clone, Debug)]
pub struct Domains {
    /// Per net: Some(v) when constant.
    pub consts: Consts,
    pub clocks: Vec<ClockInfo>,
    /// Per net: clocks carried, with inversion flag.
    pub net_clocks: ClockSets,
    /// Per cell (sequential only): (clock, effective rising edge).
    pub seq_clocks: ClockSets,
    rel: Vec<Rel>,
    rel_reason: Vec<&'static str>,
    pub port_domain: BTreeMap<u32, PortDomain>,
    /// Output port cells with a declared domain (`set_output_delay -clock`,
    /// `q3_cdc_output_domain`): cell -> capturing clocks, sorted. An explicit
    /// `q3_cdc_output_domain` wins over output delays.
    pub out_domain: BTreeMap<u32, Vec<u32>>,
    pub static_nets: BitSet,
    pub static_locs: Vec<(String, Loc)>,
    pub reset_domains: Vec<ResetDomain>,
    pub min_stages: Vec<u32>,
    pub diags: Vec<Diag>,
    /// Nets driven by a blackbox output whose domain an IP abstraction
    /// declares (Accellera CDC `-associated_from_clocks`): net -> clocks.
    pub ip_src: BTreeMap<u32, Vec<u32>>,
    /// Nets driving the asynchronous reset pins of IP abstractions: reset
    /// roots of elements inside the IP (so their reset synchronizer is seen).
    pub ip_resets: Vec<u32>,
    /// `q3_cdc_fifo -memory` patterns: (glob, location).
    pub fifo_decls: Vec<(String, Loc)>,
}

impl Domains {
    pub fn rel(&self, a: u32, b: u32) -> Rel {
        self.rel[a as usize * self.clocks.len() + b as usize]
    }
    pub fn rel_reason(&self, a: u32, b: u32) -> &'static str {
        self.rel_reason[a as usize * self.clocks.len() + b as usize]
    }
    pub fn clock_id(&self, name: &str) -> Option<u32> {
        self.clocks
            .iter()
            .position(|c| c.name == name)
            .map(|i| i as u32)
    }
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a.max(1) } else { gcd(b, a % b) }
}

pub fn obj_net(sir: &Sir, o: &Obj) -> Option<u32> {
    match o.kind {
        ObjKind::Port => sir.port_net(&o.name),
        ObjKind::Pin => sir.pin_net_by_name(&o.name),
        ObjKind::Net => sir.net_by_name(&o.name),
        ObjKind::Cell => sir
            .cell_by_name(&o.name)
            .map(|c| sir.out_net(c))
            .filter(|&n| n != NONE),
        ObjKind::Clock => None,
    }
}

// ------------------------------------------------------------------ constants

fn eval_comb(op: CombOp, ins: &[u8], sel: u8) -> u8 {
    const X: u8 = 2;
    let all = |v: u8| ins.iter().all(|&x| x == v);
    let any = |v: u8| ins.contains(&v);
    let inv = |v: u8| if v == X { X } else { 1 - v };
    match op {
        CombOp::Tie0 => 0,
        CombOp::Tie1 => 1,
        CombOp::Buf => ins.first().copied().unwrap_or(X),
        CombOp::Inv => inv(ins.first().copied().unwrap_or(X)),
        CombOp::And | CombOp::Nand => {
            let v = if any(0) {
                0
            } else if all(1) && !ins.is_empty() {
                1
            } else {
                X
            };
            if op == CombOp::Nand { inv(v) } else { v }
        }
        CombOp::Or | CombOp::Nor => {
            let v = if any(1) {
                1
            } else if all(0) && !ins.is_empty() {
                0
            } else {
                X
            };
            if op == CombOp::Nor { inv(v) } else { v }
        }
        CombOp::Xor | CombOp::Xnor => {
            let v = if any(X) || ins.is_empty() {
                X
            } else {
                ins.iter().fold(0, |a, &b| a ^ b)
            };
            if op == CombOp::Xnor { inv(v) } else { v }
        }
        CombOp::Mux2 => {
            let (a, b) = (
                ins.first().copied().unwrap_or(X),
                ins.get(1).copied().unwrap_or(X),
            );
            match sel {
                0 => a,
                1 => b,
                _ => {
                    if a == b {
                        a
                    } else {
                        X
                    }
                }
            }
        }
    }
}

fn constants(sir: &Sir, cons: &Constraints, diags: &mut Vec<Diag>) -> Consts {
    const X: u8 = 2;
    let nn = sir.net_count();
    let mut val = vec![X; nn];
    let mut forced = vec![false; nn];
    for ca in &cons.case_analysis {
        match obj_net(sir, &ca.obj) {
            Some(n) => {
                val[n as usize] = ca.value as u8;
                forced[n as usize] = true;
            }
            None => diags.push(Diag::warning(
                "SDC-W01",
                ca.loc,
                format!("set_case_analysis object '{}' not found", ca.obj.name),
            )),
        }
    }
    let mut work: VecDeque<u32> = VecDeque::new();
    let eval_cell = |c: u32, val: &Vec<u8>| -> Option<u8> {
        let cell = &sir.cells[c as usize];
        let CellKind::Comb(op) = cell.kind else {
            if { cell.kind } == CellKind::Icg {
                let en = sir.net_of(c, Role::En);
                let te = sir.net_of(c, Role::Te);
                let g = |n: u32| {
                    if n == NONE {
                        if n == te { 0 } else { X }
                    } else {
                        val[n as usize]
                    }
                };
                let te_v = if te == NONE { 0 } else { g(te) };
                return Some(if g(en) == 0 && te_v == 0 { 0 } else { X });
            }
            return None;
        };
        let mut ins = Vec::new();
        let mut sel = X;
        for p in sir.cell_pins(c) {
            let pin = sir.pin(p);
            let v = if pin.net == NONE {
                X
            } else {
                val[pin.net as usize]
            };
            match pin.role() {
                Role::In => ins.push(v),
                Role::Sel => sel = v,
                _ => {}
            }
        }
        Some(eval_comb(op, &ins, sel))
    };
    for c in 0..sir.cells.len() as u32 {
        if let CellKind::Comb(CombOp::Tie0 | CombOp::Tie1) = sir.cells[c as usize].kind {
            work.push_back(c);
        }
    }
    for n in 0..nn as u32 {
        if forced[n as usize] {
            for &lp in sir.loads(n) {
                work.push_back(sir.pin_cell(lp));
            }
        }
    }
    while let Some(c) = work.pop_front() {
        let out = sir.out_net(c);
        if out == NONE || forced[out as usize] {
            continue;
        }
        if let Some(v) = eval_cell(c, &val)
            && v != X
            && val[out as usize] == X
        {
            val[out as usize] = v;
            for &lp in sir.loads(out) {
                work.push_back(sir.pin_cell(lp));
            }
        }
    }
    let mut out = Consts::new(nn);
    for (i, v) in val.into_iter().enumerate() {
        if v != X {
            out.set(i, Some(v == 1));
        }
    }
    out
}

// ------------------------------------------------------------------ clocks

struct ClockProp<'a> {
    sir: &'a Sir,
    consts: &'a Consts,
    net_clocks: SparseClocks,
    /// Nets where a generated clock is defined: propagation into them is blocked.
    blocked: Vec<bool>,
    derived_cells: BTreeSet<u32>,
}

impl ClockProp<'_> {
    fn add(&mut self, n: u32, e: (u32, bool), work: &mut VecDeque<u32>) {
        let v = self.net_clocks.entry(n);
        if let Err(pos) = v.binary_search(&e) {
            v.insert(pos, e);
            work.push_back(n);
        }
    }

    fn run(&mut self, mut work: VecDeque<u32>) {
        let sir = self.sir;
        while let Some(n) = work.pop_front() {
            let entries = self.net_clocks.get(n).to_vec();
            for &lp in sir.loads(n) {
                let pin = sir.pin(lp as usize);
                let c = sir.pin_cell(lp);
                let cell = &sir.cells[c as usize];
                let out = match cell.kind {
                    CellKind::Comb(_) | CellKind::Icg => sir.out_net(c),
                    _ => continue,
                };
                if out == NONE || self.blocked[out as usize] || self.consts[out as usize].is_some()
                {
                    continue;
                }
                let inv = match cell.kind {
                    CellKind::Icg => {
                        if pin.role() != Role::Clk {
                            continue;
                        }
                        false
                    }
                    CellKind::Comb(CombOp::Buf) => false,
                    CellKind::Comb(CombOp::Inv) => true,
                    CellKind::Comb(CombOp::Mux2) => {
                        if pin.role() == Role::Sel {
                            continue;
                        }
                        let s = sir.net_of(c, Role::Sel);
                        if s != NONE
                            && let Some(sv) = self.consts[s as usize]
                        {
                            let ins: Vec<usize> = sir
                                .cell_pins(c)
                                .filter(|&p| sir.pin(p).role() == Role::In)
                                .collect();
                            let chosen = ins[sv as usize];
                            if chosen != lp as usize {
                                continue;
                            }
                        }
                        false
                    }
                    CellKind::Comb(CombOp::Nand | CombOp::Nor | CombOp::Xnor) => {
                        self.derived_cells.insert(c);
                        true
                    }
                    CellKind::Comb(CombOp::Tie0 | CombOp::Tie1) => continue,
                    _ => {
                        self.derived_cells.insert(c);
                        false
                    }
                };
                for &(clk, i) in &entries {
                    self.add(out, (clk, i ^ inv), &mut work);
                }
            }
        }
    }
}

/// Backward trace from a net through combinational logic to its sources
/// (input ports, sequential outputs, blackbox outputs).
fn trace_sources(sir: &Sir, start: u32, consts: &Consts) -> Vec<u32> {
    let mut seen = BTreeSet::new();
    let mut leaves = BTreeSet::new();
    let mut stack = vec![start];
    while let Some(n) = stack.pop() {
        if n == NONE || !seen.insert(n) || consts[n as usize].is_some() {
            continue;
        }
        match sir.driver_cell(n) {
            None => {}
            Some(c) => match sir.cells[c as usize].kind {
                CellKind::Comb(_) | CellKind::Icg => {
                    for p in sir.cell_pins(c) {
                        let pin = sir.pin(p);
                        if matches!(pin.role(), Role::In | Role::Sel | Role::Clk) {
                            stack.push(pin.net);
                        }
                    }
                }
                _ => {
                    leaves.insert(n);
                }
            },
        }
    }
    leaves.into_iter().collect()
}

pub fn infer(sir: &Sir, cons: &Constraints, opt: &Options) -> Domains {
    let mut diags = Vec::new();
    let consts = constants(sir, cons, &mut diags);
    let nn = sir.net_count();
    let mut clocks: Vec<ClockInfo> = Vec::new();
    let mut prop = ClockProp {
        sir,
        consts: &consts,
        net_clocks: SparseClocks::default(),
        blocked: vec![false; nn],
        derived_cells: BTreeSet::new(),
    };

    // primary clocks
    let mut work = VecDeque::new();
    for cd in cons.clocks.iter().filter(|c| c.generated.is_none()) {
        let id = clocks.len() as u32;
        let mut nets = Vec::new();
        for t in &cd.targets {
            match obj_net(sir, t) {
                Some(n) => nets.push(n),
                None => diags.push(Diag::warning(
                    "SDC-W01",
                    cd.loc,
                    format!("clock '{}': source '{}' not found", cd.name, t.name),
                )),
            }
        }
        for &n in &nets {
            prop.add(n, (id, false), &mut work);
        }
        clocks.push(ClockInfo {
            name: cd.name.clone(),
            root: id,
            ratio: (1, 1),
            period_ps: cd.period_ps,
            loc: cd.loc,
            inferred: false,
            source_nets: nets,
        });
    }
    prop.run(work);

    // generated clocks, in definition order
    for cd in cons.clocks.iter().filter(|c| c.generated.is_some()) {
        let g = cd.generated.as_ref().unwrap();
        let id = clocks.len() as u32;
        let master = match &g.master {
            Some(m) => clocks.iter().position(|c| &c.name == m).map(|i| i as u32),
            None => {
                obj_net(sir, &g.source).and_then(|n| prop.net_clocks.get(n).first().map(|e| e.0))
            }
        };
        let (root, ratio, period) = match master {
            Some(m) => {
                let mc = &clocks[m as usize];
                let (num, den) = (mc.ratio.0 * g.multiply_by, mc.ratio.1 * g.divide_by);
                let k = gcd(num, den);
                (
                    mc.root,
                    (num / k, den / k),
                    mc.period_ps
                        .map(|p| p * g.divide_by as i64 / g.multiply_by as i64),
                )
            }
            None => {
                diags.push(
                    Diag::warning("CLK-W05", cd.loc, format!("generated clock '{}' has no resolvable master; treated as its own root", cd.name))
                        .with_objects(vec![cd.name.clone()]),
                );
                (id, (1, 1), None)
            }
        };
        let mut nets = Vec::new();
        let mut work = VecDeque::new();
        for t in &cd.targets {
            match obj_net(sir, t) {
                Some(n) => {
                    prop.net_clocks.clear(n);
                    prop.blocked[n as usize] = true;
                    nets.push(n);
                }
                None => diags.push(Diag::warning(
                    "SDC-W01",
                    cd.loc,
                    format!("clock '{}': target '{}' not found", cd.name, t.name),
                )),
            }
        }
        for &n in &nets {
            prop.add(n, (id, g.invert), &mut work);
        }
        clocks.push(ClockInfo {
            name: cd.name.clone(),
            root,
            ratio,
            period_ps: period,
            loc: cd.loc,
            inferred: false,
            source_nets: nets,
        });
        prop.run(work);
    }

    let clk_net = |c: u32| -> u32 {
        let k = sir.cells[c as usize].kind;
        match k {
            CellKind::Latch { .. } => sir.net_of(c, Role::Gate),
            _ => sir.net_of(c, Role::Clk),
        }
    };

    // inferred clocks for sequential cells without a clock
    let mut inferred_src: BTreeSet<u32> = BTreeSet::new();
    for c in sir.sequential_cells() {
        let n = clk_net(c);
        if n == NONE || !prop.net_clocks.get(n).is_empty() || consts[n as usize].is_some() {
            continue;
        }
        for leaf in trace_sources(sir, n, &consts) {
            if prop.net_clocks.get(leaf).is_empty() {
                inferred_src.insert(leaf);
            }
        }
    }
    let mut work = VecDeque::new();
    for leaf in inferred_src {
        let id = clocks.len() as u32;
        let name = format!("inferred:{}", sir.net_name(leaf));
        diags.push(
            Diag::warning(
                "CLK-W05",
                sir.net_loc(leaf),
                format!("clock '{name}' inferred (no create_clock reaches it)"),
            )
            .with_objects(vec![name.clone()]),
        );
        clocks.push(ClockInfo {
            name,
            root: id,
            ratio: (1, 1),
            period_ps: None,
            loc: sir.net_loc(leaf),
            inferred: true,
            source_nets: vec![leaf],
        });
        prop.add(leaf, (id, false), &mut work);
    }
    prop.run(work);

    for &c in &prop.derived_cells {
        let cell = &sir.cells[c as usize];
        diags.push(
            Diag::warning(
                "CLK-W02",
                sir.cell_loc(c),
                format!(
                    "clock passes through combinational cell '{}'",
                    sir.name_of(cell)
                ),
            )
            .with_objects(vec![sir.name_of(cell).to_string()]),
        );
    }

    // per-sequential clocks
    let mut seq_clocks = ClockSets::new(sir.cells.len());
    for c in sir.sequential_cells() {
        let cell = &sir.cells[c as usize];
        let n = clk_net(c);
        let base_rising = match cell.kind {
            CellKind::Flop { neg } => !neg,
            CellKind::Latch { active_low } => !active_low,
            _ => true,
        };
        let mut v: Vec<(u32, bool)> = if n == NONE {
            Vec::new()
        } else {
            prop.net_clocks
                .get(n)
                .iter()
                .map(|&(k, inv)| (k, base_rising ^ inv))
                .collect()
        };
        v.sort();
        v.dedup();
        if v.is_empty() {
            diags.push(
                Diag::error(
                    "CLK-E01",
                    sir.cell_loc(c),
                    format!("sequential element '{}' has no clock", sir.name_of(cell)),
                )
                .with_objects(vec![sir.name_of(cell).to_string()]),
            );
        } else {
            let distinct: BTreeSet<u32> = v.iter().map(|e| e.0).collect();
            if distinct.len() > 1 {
                let names: Vec<&str> = distinct
                    .iter()
                    .map(|&k| clocks[k as usize].name.as_str())
                    .collect();
                diags.push(
                    Diag::warning(
                        "CLK-W03",
                        sir.cell_loc(c),
                        format!(
                            "'{}' is clocked by {} clocks: {}",
                            sir.name_of(cell),
                            names.len(),
                            names.join(", ")
                        ),
                    )
                    .with_objects(vec![sir.name_of(cell).to_string()]),
                );
            }
        }
        // clock used as data
        let own_q = sir.net_of(c, Role::Q);
        for p in sir.cell_pins(c) {
            let pin = sir.pin(p);
            if matches!(pin.role(), Role::D | Role::En) && pin.net != NONE {
                let bad: Vec<u32> = prop
                    .net_clocks
                    .get(pin.net)
                    .iter()
                    .map(|e| e.0)
                    .filter(|&k| !clocks[k as usize].source_nets.contains(&own_q))
                    .collect();
                if !bad.is_empty() {
                    diags.push(
                        Diag::warning(
                            "CLK-W01",
                            sir.cell_loc(c),
                            format!(
                                "clock '{}' reaches data pin {} of '{}'",
                                clocks[bad[0] as usize].name,
                                sir.sym(pin.name()),
                                sir.name_of(cell)
                            ),
                        )
                        .with_objects(vec![sir.name_of(cell).to_string()]),
                    );
                }
            }
        }
        seq_clocks.set(c as usize, v);
    }

    // relations
    let nc = clocks.len();
    let mut rel = vec![Rel::Asynchronous; nc * nc];
    let mut rel_reason = vec!["default"; nc * nc];
    for a in 0..nc {
        for b in 0..nc {
            let (r, why) = if a == b {
                (Rel::Same, "same")
            } else if clocks[a].root == clocks[b].root {
                (Rel::Synchronous, "same_root")
            } else if clocks[a].inferred || clocks[b].inferred {
                (Rel::Asynchronous, "inferred")
            } else {
                (
                    if opt.default_rel == DefaultRel::Asynchronous {
                        Rel::Asynchronous
                    } else {
                        Rel::Synchronous
                    },
                    "default",
                )
            };
            rel[a * nc + b] = r;
            rel_reason[a * nc + b] = why;
        }
    }
    let idx = |n: &str| clocks.iter().position(|c| c.name == n);
    let mut set_by_group: BTreeMap<(usize, usize), Rel> = BTreeMap::new();
    for g in &cons.groups {
        let r = if g.kind == GroupKind::Asynchronous {
            Rel::Asynchronous
        } else {
            Rel::Exclusive
        };
        let groups: Vec<Vec<usize>> = g
            .groups
            .iter()
            .map(|v| v.iter().filter_map(|n| idx(n)).collect())
            .collect();
        let mut pairs = Vec::new();
        if groups.len() == 1 {
            for &a in &groups[0] {
                for b in 0..nc {
                    if !groups[0].contains(&b) {
                        pairs.push((a, b));
                    }
                }
            }
        } else {
            for (i, ga) in groups.iter().enumerate() {
                for gb in groups.iter().skip(i + 1) {
                    for &a in ga {
                        for &b in gb {
                            pairs.push((a, b));
                        }
                    }
                }
            }
        }
        for (a, b) in pairs {
            if a == b {
                continue;
            }
            let key = (a.min(b), a.max(b));
            if let Some(&old) = set_by_group.get(&key)
                && old != r
            {
                diags.push(
                    Diag::warning(
                        "SDC-W02",
                        g.loc,
                        format!(
                            "conflicting clock relation for '{}' and '{}'; last one wins",
                            clocks[a].name, clocks[b].name
                        ),
                    )
                    .with_objects(vec![clocks[key.0].name.clone(), clocks[key.1].name.clone()]),
                );
            }
            set_by_group.insert(key, r);
            rel[a * nc + b] = r;
            rel[b * nc + a] = r;
            rel_reason[a * nc + b] = "set_clock_groups";
            rel_reason[b * nc + a] = "set_clock_groups";
        }
    }
    exception_relations(
        cons,
        &clocks,
        &set_by_group,
        &mut rel,
        &mut rel_reason,
        &mut diags,
    );

    // input port domains
    let mut port_domain = BTreeMap::new();
    for (name, cell, net) in &sir.ports {
        if { sir.cells[*cell as usize].kind } != CellKind::InPort {
            continue;
        }
        let matches =
            |d: &&q3acdc_sdc::InputDomain| d.obj.kind == ObjKind::Port && &d.obj.name == name;
        let declared = cons
            .input_domains
            .iter()
            .filter(matches)
            .find(|d| !d.from_delay)
            .or_else(|| cons.input_domains.iter().find(matches));
        let dom = if let Some(d) = declared {
            match idx(&d.clock) {
                Some(k) => PortDomain::Clock(k as u32),
                None => PortDomain::Async,
            }
        } else if !prop.net_clocks.get(*net).is_empty() {
            PortDomain::ClockPort
        } else if opt.input_default == InputDefault::Asynchronous {
            PortDomain::Async
        } else {
            PortDomain::None
        };
        port_domain.insert(*cell, dom);
    }

    // output port domains
    let mut out_domain: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    if !cons.output_domains.is_empty() {
        for (name, cell, _) in &sir.ports {
            if { sir.cells[*cell as usize].kind } != CellKind::OutPort {
                continue;
            }
            let on_port =
                |d: &&q3acdc_sdc::OutputDomain| d.obj.kind == ObjKind::Port && &d.obj.name == name;
            let explicit = cons
                .output_domains
                .iter()
                .filter(on_port)
                .any(|d| !d.from_delay);
            let mut ks: Vec<u32> = cons
                .output_domains
                .iter()
                .filter(on_port)
                .filter(|d| d.from_delay != explicit)
                .filter_map(|d| idx(&d.clock).map(|k| k as u32))
                .collect();
            ks.sort();
            ks.dedup();
            if !ks.is_empty() {
                out_domain.insert(*cell, ks);
            }
        }
    }

    // quasi-static
    let mut static_nets = BitSet::new(nn);
    let mut static_locs = Vec::new();
    for s in &cons.statics {
        match obj_net(sir, &s.obj) {
            Some(n) => {
                static_nets.insert(n as usize);
                static_locs.push((sir.net_name(n).to_string(), s.loc));
            }
            None => diags.push(
                Diag::warning(
                    "SDC-W01",
                    s.loc,
                    format!("q3_cdc_static object '{}' not found", s.obj.name),
                )
                .with_objects(vec![s.obj.name.clone()]),
            ),
        }
    }

    // reset domains (information)
    let mut rmap: BTreeMap<(String, bool), usize> = BTreeMap::new();
    for c in sir.sequential_cells() {
        for p in sir.cell_pins(c) {
            let pin = sir.pin(p);
            let active_low = match pin.role() {
                Role::Rst { active_low } | Role::Set { active_low } => active_low,
                _ => continue,
            };
            if pin.net == NONE || consts[pin.net as usize].is_some() {
                continue;
            }
            // follow buffers/inverters back to the source
            let (mut n, mut low) = (pin.net, active_low);
            let mut guard = 0;
            while let Some(d) = sir.driver_cell(n) {
                guard += 1;
                match sir.cells[d as usize].kind {
                    CellKind::Comb(CombOp::Buf) if guard < 1000 => n = sir.net_of(d, Role::In),
                    CellKind::Comb(CombOp::Inv) if guard < 1000 => {
                        n = sir.net_of(d, Role::In);
                        low = !low;
                    }
                    _ => break,
                }
                if n == NONE {
                    break;
                }
            }
            if n != NONE {
                *rmap.entry((sir.net_name(n).to_string(), low)).or_insert(0) += 1;
            }
        }
    }
    let reset_domains: Vec<ResetDomain> = rmap
        .into_iter()
        .map(|((source, active_low), count)| ResetDomain {
            source,
            active_low,
            count,
        })
        .collect();
    for r in &reset_domains {
        diags.push(
            Diag::info(
                "RST-I01",
                Loc::none(),
                format!(
                    "reset domain '{}' (active {}) drives {} element(s)",
                    r.source,
                    if r.active_low { "low" } else { "high" },
                    r.count
                ),
            )
            .with_objects(vec![r.source.clone()]),
        );
    }
    seq_clocks.freeze();
    // elements per clock: count the cells of each distinct set once
    let mut per_set = vec![0usize; seq_clocks.sets().len()];
    for c in 0..seq_clocks.len() {
        per_set[seq_clocks.id(c) as usize] += 1;
    }
    for (i, c) in clocks.iter().enumerate() {
        let cnt: usize = seq_clocks
            .sets()
            .iter()
            .zip(&per_set)
            .filter(|(v, _)| v.iter().any(|e| e.0 == i as u32))
            .map(|(_, k)| k)
            .sum();
        diags.push(
            Diag::info(
                "CLK-I01",
                c.loc,
                format!(
                    "clock '{}' root '{}' ratio {}/{} drives {cnt} element(s)",
                    c.name, clocks[c.root as usize].name, c.ratio.0, c.ratio.1
                ),
            )
            .with_objects(vec![c.name.clone()]),
        );
    }

    let mut min_stages = vec![opt.min_sync_stages; nc];
    for m in &cons.min_stages {
        if let Some(k) = idx(&m.clock) {
            min_stages[k] = m.stages;
        }
    }

    let net_clocks = prop.net_clocks.into_sets(nn);
    Domains {
        consts,
        clocks,
        net_clocks,
        seq_clocks,
        rel,
        rel_reason,
        port_domain,
        out_domain,
        static_nets,
        static_locs,
        reset_domains,
        min_stages,
        diags,
        ip_src: BTreeMap::new(),
        ip_resets: Vec::new(),
        fifo_decls: cons
            .fifos
            .iter()
            .map(|f| (f.memory.clone(), f.loc))
            .collect(),
    }
}
