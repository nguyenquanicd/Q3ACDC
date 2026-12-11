//! SDC constraint validation (SDC-V01..SDC-V06): the timing exceptions and
//! clock groups of the SDC compared with the crossings found.
//!
//! A timing exception never makes a crossing safe and never changes a
//! verdict: this pass only reports.
//!
//! **When it runs.** Only when the constraints declare timing intent for
//! crossings: at least one timing exception or one `set_clock_groups
//! -asynchronous`. A design constrained for CDC only (clocks, input delays,
//! `q3_cdc_*`) gets no SDC-V finding, and the pass costs nothing.
//!
//! **Paths.** A timing path starts at a startpoint (a flop, latch or
//! synchronizer cell, or an input port) and ends at an endpoint (a data,
//! enable, reset or set pin of a sequential cell, or an output port), going
//! through combinational cells only (constant mux selects respected).
//! `-from`/`-to` objects: a clock stands for every startpoint/endpoint it
//! clocks (an input port with `set_input_delay -clock` and an output port
//! with `set_output_delay -clock` or `q3_cdc_output_domain` included;
//! crossings into such an output port are checked like any other), a cell or a
//! pin of a sequential cell for that cell, a hierarchical cell for every
//! sequential cell inside it, a port for its port cell, and a net or a pin of
//! a combinational cell for that net (the path passes through it). `-through`
//! is an ordered list of net sets: the path must pass one net of each set,
//! in order.
//!
//! **Cost.** Matching is a forward closure over the combinational network
//! from the startpoints (staged through each `-through` set), so its cost is
//! bounded by the logic an exception reaches, never by the number of paths.
//! Exceptions without `-through` whose `-from` names clocks only (or nothing)
//! use the per-net clock table of phase 1 instead: one lookup per candidate
//! endpoint. Crossings are checked against exceptions by membership; only
//! exceptions with `-through` or net objects walk logic.
//!
//! **Rules.**
//! * SDC-V01: an asynchronous crossing between two SDC clocks with no
//!   `set_false_path` (setup), no `set_max_delay -datapath_only` and no
//!   `set_clock_groups -asynchronous` covering it: STA times it as a
//!   synchronous path. A clock-to-clock false path covers its own direction
//!   only. Crossings from inputs without a clock, blackboxes and inferred
//!   clocks are not timed by STA and are skipped. One finding per crossing
//!   group (bus bits together).
//! * SDC-V02: a false path or multicycle path matching a synchronous path
//!   that is not a crossing: a startpoint clocked by k and an endpoint whose
//!   clocks are all the same as or synchronous to k (not asynchronous, not
//!   exclusive); hold-only multicycle paths are not checked. Clock-to-clock false paths declare their clocks
//!   asynchronous (A2), so they never match a synchronous path.
//! * SDC-V03: a false path, multicycle (setup) or max delay matching a path
//!   that starts at a stage of a recognised synchronizer (nff chain or
//!   library synchronizer): stage to stage, or last stage to its loads. The
//!   crossing into the first stage is not inside the synchronizer.
//!   `set_min_delay` and hold-only multicycle paths do not remove setup
//!   timing and are not checked.
//! * SDC-V04: a gray-coded bus (CDC-S06, FIFO pointers included) or a
//!   multi-bit data-hold bus (CDC-S05) with a bit not covered by an
//!   effective `set_max_delay -datapath_only`. It is not effective when a
//!   false path or an asynchronous clock group covers the same bit (both
//!   take precedence over a max delay in STA).
//! * SDC-V05: a multicycle (setup) path on a data-hold crossing whose
//!   multiplier is larger than the synchronizer latency of the capture's
//!   qualifier (flops from the first stage to the qualifier). The data is
//!   launched before the request and captured `latency` destination cycles
//!   after the request reaches the first stage, so a larger multiplier lets
//!   STA accept a data path longer than the time the data is really held.
//! * SDC-V06: an exception that matches no path.

use super::{
    BitRows, CdcResult, Chain0, Ctx, Finding, Layout, base_name, comb_inputs, fanout_terminals,
};
use q3acdc_domain::{Domains, PortDomain, Rel};
use q3acdc_sdc::{Constraints, ExcKind, Exception, GroupKind, Obj, ObjKind};
use q3acdc_sir::{CellKind, NONE, Role, Sir};
use q3acdc_text::Diag;
use std::collections::{BTreeMap, BTreeSet};

/// Whether the constraints declare timing intent for crossings (see the
/// module documentation): the pass runs only then.
pub fn active(cons: &Constraints) -> bool {
    !cons.exceptions.is_empty()
        || cons
            .groups
            .iter()
            .any(|g| g.kind == GroupKind::Asynchronous)
}

/// One side of an exception (`-from` or `-to`) resolved on the S-IR.
#[derive(Default)]
struct End {
    /// The option was not given: any startpoint / endpoint.
    any: bool,
    clocks: Vec<u32>,
    /// Startpoint / endpoint cells (sequential cells, port cells).
    cells: BTreeSet<u32>,
    /// Nets the path must pass (start) or reach (end).
    nets: Vec<u32>,
}

impl End {
    /// Only clocks (or nothing): the phase-1 clock table answers.
    fn clocks_only(&self) -> bool {
        self.cells.is_empty() && self.nets.is_empty()
    }
    /// Startpoint / endpoint `c` with clocks `ks` is named by membership.
    fn names(&self, c: u32, ks: &[u32]) -> bool {
        self.any || self.cells.contains(&c) || ks.iter().any(|k| self.clocks.contains(k))
    }
}

/// An exception resolved on the S-IR.
struct Rx<'a> {
    x: &'a Exception,
    from: End,
    through: Vec<Vec<u32>>,
    to: End,
}

impl Rx<'_> {
    fn plain(&self) -> bool {
        self.through.is_empty() && self.from.nets.is_empty() && self.to.nets.is_empty()
    }
}

/// A startpoint: its net, cell (`NONE` for a net object) and clocks.
#[derive(Clone)]
struct Start {
    net: u32,
    cell: u32,
    clocks: Vec<u32>,
}

/// Forward closures over the combinational network, with epoch marks.
struct Reach<'a> {
    sir: &'a Sir,
    d: &'a Domains,
    mark: Vec<u32>,
    epoch: u32,
    /// Nets visited by the last closure.
    list: Vec<u32>,
    ins: Vec<u32>,
}

impl<'a> Reach<'a> {
    fn new(sir: &'a Sir, d: &'a Domains) -> Reach<'a> {
        Reach {
            sir,
            d,
            mark: vec![0; sir.net_count()],
            epoch: 0,
            list: Vec::new(),
            ins: Vec::new(),
        }
    }

    fn seen(&self, n: u32) -> bool {
        n != NONE && self.mark[n as usize] == self.epoch
    }

    /// Forward closure of `starts` (the starts included).
    fn run(&mut self, starts: &[u32]) {
        self.epoch += 1;
        self.list.clear();
        let mut stack: Vec<u32> = Vec::new();
        for &n in starts {
            if n != NONE && self.mark[n as usize] != self.epoch {
                self.mark[n as usize] = self.epoch;
                self.list.push(n);
                stack.push(n);
            }
        }
        let sir = self.sir;
        while let Some(n) = stack.pop() {
            for &lp in sir.loads(n) {
                let c = sir.pin_cell(lp);
                if !matches!(
                    sir.cells[c as usize].kind,
                    CellKind::Comb(_) | CellKind::Icg
                ) {
                    continue;
                }
                comb_inputs(sir, self.d, c, &mut self.ins);
                if !self.ins.contains(&n) {
                    continue;
                }
                let out = sir.out_net(c);
                if out == NONE
                    || self.d.consts[out as usize].is_some()
                    || self.mark[out as usize] == self.epoch
                {
                    continue;
                }
                self.mark[out as usize] = self.epoch;
                self.list.push(out);
                stack.push(out);
            }
        }
    }

    /// Closure from `starts` staged through each set of `through` in order.
    /// False when some stage is not reached; otherwise the marks hold the
    /// final closure.
    fn staged(&mut self, starts: &[u32], through: &[Vec<u32>]) -> bool {
        let mut s: Vec<u32> = starts.to_vec();
        for t in through {
            self.run(&s);
            s = t.iter().copied().filter(|&n| self.seen(n)).collect();
            if s.is_empty() {
                return false;
            }
        }
        self.run(&s);
        true
    }

    /// Endpoints whose timing pins the last closure reaches, in id order.
    fn ends(&self) -> BTreeSet<u32> {
        let sir = self.sir;
        let mut out = BTreeSet::new();
        for &n in &self.list {
            for &lp in sir.loads(n) {
                let c = sir.pin_cell(lp);
                if is_end_pin(sir, c, sir.pin(lp as usize).role()) {
                    out.insert(c);
                }
            }
        }
        out
    }
}

/// Whether pin role `r` of cell `c` is a timing endpoint.
fn is_end_pin(sir: &Sir, c: u32, r: Role) -> bool {
    match sir.cells[c as usize].kind {
        CellKind::OutPort => !r.is_driver(),
        CellKind::Latch { .. } => matches!(r, Role::D | Role::Rst { .. } | Role::Set { .. }),
        k if k.is_sequential() => {
            matches!(r, Role::D | Role::En | Role::Rst { .. } | Role::Set { .. })
        }
        _ => false,
    }
}

/// Timing pin nets of endpoint `c`.
fn end_nets(sir: &Sir, c: u32) -> Vec<u32> {
    let mut v: Vec<u32> = sir
        .pins_of(c)
        .filter(|(_, p)| p.net != NONE && is_end_pin(sir, c, p.role()))
        .map(|(_, p)| p.net)
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Clocks of a startpoint / endpoint cell.
fn cell_clocks(d: &Domains, c: u32, kind: CellKind) -> Vec<u32> {
    let mut v: Vec<u32> = match kind {
        CellKind::InPort => match d.port_domain.get(&c) {
            Some(PortDomain::Clock(k)) => vec![*k],
            _ => Vec::new(),
        },
        CellKind::OutPort => d.out_domain.get(&c).cloned().unwrap_or_default(),
        k if k.is_sequential() => d.seq_clocks[c as usize].iter().map(|e| e.0).collect(),
        _ => Vec::new(),
    };
    v.sort();
    v.dedup();
    v
}

/// Report name of a cell: the port name for a port cell.
fn cell_label(sir: &Sir, c: u32) -> String {
    if matches!(
        sir.cells[c as usize].kind,
        CellKind::InPort | CellKind::OutPort
    ) && let Some(p) = sir.ports.iter().find(|p| p.1 == c)
    {
        return p.0.clone();
    }
    sir.cell_name(c).to_string()
}

fn clock_names(d: &Domains, ks: &[u32]) -> String {
    ks.iter()
        .map(|&k| d.clocks[k as usize].name.as_str())
        .collect::<Vec<_>>()
        .join("+")
}

fn sync(d: &Domains, a: u32, b: u32) -> bool {
    matches!(d.rel(a, b), Rel::Same | Rel::Synchronous)
}

/// The cells of a recognised synchronizer chain, first stage first.
fn chain_cells(sir: &Sir, d: &Domains, ch: &Chain0) -> Vec<u32> {
    let mut v = vec![ch.first];
    let mut cur = ch.first;
    while cur != ch.last && v.len() < ch.stages as usize {
        let q = sir.net_of(cur, Role::Q);
        if q == NONE {
            break;
        }
        let (terms, _) = fanout_terminals(sir, q);
        let next = terms
            .iter()
            .map(|&lp| (lp, sir.pin_cell(lp)))
            .find(|&(lp, c)| {
                sir.pin(lp as usize).role() == Role::D
                    && matches!(sir.cells[c as usize].kind, CellKind::Flop { .. })
                    && d.seq_clocks[c as usize] == d.seq_clocks[cur as usize]
                    && !v.contains(&c)
            });
        let Some((_, c)) = next else { break };
        v.push(c);
        cur = c;
    }
    v
}

/// One end of a crossing, as the exceptions see it.
struct XEnd {
    cell: u32,
    net: u32,
    clocks: Vec<u32>,
}

struct V<'a> {
    sir: &'a Sir,
    d: &'a Domains,
    reach: Reach<'a>,
    /// Phase-1 clock table (bit k: a startpoint of clock k reaches the net).
    bits: BitRows,
    lay: Layout,
    /// Every endpoint cell (sequential cells and output ports), in id order.
    ends: Vec<u32>,
    /// Every startpoint cell (sequential cells and input ports), in id order.
    starts: Vec<u32>,
    out: Vec<Finding>,
}

impl V<'_> {
    fn kind(&self, c: u32) -> CellKind {
        self.sir.cells[c as usize].kind
    }

    fn mask(&self, clocks: &[u32], any: bool) -> Vec<u64> {
        let mut m = vec![0u64; self.lay.width().div_ceil(64)];
        let mut set = |i: usize| m[i / 64] |= 1 << (i % 64);
        if any {
            (0..self.lay.width()).for_each(&mut set);
        } else {
            clocks.iter().for_each(|&k| set(k as usize));
        }
        m
    }

    /// Clocks whose startpoints reach net `n` (phase-1 table).
    fn net_clocks(&self, n: u32) -> Vec<u32> {
        (0..self.lay.nc as u32)
            .filter(|&k| self.bits.meets(n as usize, &self.mask(&[k], false)))
            .collect()
    }

    fn resolve_end(&self, objs: &Option<Vec<Obj>>, from: bool) -> End {
        let sir = self.sir;
        let Some(objs) = objs else {
            return End {
                any: true,
                ..End::default()
            };
        };
        let mut e = End::default();
        for o in objs {
            match o.kind {
                ObjKind::Clock => e.clocks.extend(self.d.clock_id(&o.name)),
                ObjKind::Port => {
                    if let Some(p) = sir.ports.iter().find(|p| p.0 == o.name) {
                        let want = if from {
                            CellKind::InPort
                        } else {
                            CellKind::OutPort
                        };
                        if self.kind(p.1) == want {
                            e.cells.insert(p.1);
                        } else {
                            e.nets.push(p.2);
                        }
                    }
                }
                ObjKind::Cell => match sir.cell_by_name(&o.name) {
                    Some(c) if self.kind(c).is_sequential() => {
                        e.cells.insert(c);
                    }
                    Some(c) if from => e.nets.push(sir.out_net(c)),
                    Some(c) => e.nets.extend(
                        sir.pins_of(c)
                            .filter(|(_, p)| !p.role().is_driver() && p.net != NONE)
                            .map(|(_, p)| p.net),
                    ),
                    None => {
                        // a hierarchical instance: every sequential cell inside
                        let pre = format!("{}.", o.name);
                        e.cells.extend(
                            sir.sequential_cells()
                                .filter(|&c| sir.cell_name(c).starts_with(&pre)),
                        );
                    }
                },
                ObjKind::Pin => {
                    let seq = o
                        .name
                        .rsplit_once('/')
                        .and_then(|(c, _)| sir.cell_by_name(c))
                        .filter(|&c| self.kind(c).is_sequential());
                    match seq {
                        Some(c) => {
                            e.cells.insert(c);
                        }
                        None => e.nets.extend(sir.pin_net_by_name(&o.name)),
                    }
                }
                ObjKind::Net => e.nets.extend(sir.net_by_name(&o.name)),
            }
        }
        e.clocks.sort();
        e.clocks.dedup();
        e.nets.retain(|&n| n != NONE);
        e.nets.sort();
        e.nets.dedup();
        e
    }

    fn resolve_through(&self, objs: &[Obj]) -> Vec<u32> {
        let sir = self.sir;
        let mut v = Vec::new();
        for o in objs {
            match o.kind {
                ObjKind::Port => v.extend(sir.port_net(&o.name)),
                ObjKind::Net => v.extend(sir.net_by_name(&o.name)),
                ObjKind::Pin => match sir.pin_net_by_name(&o.name) {
                    Some(n) => v.push(n),
                    None => {
                        // a pin of a non-primitive leaf cell: find it by name
                        if let Some((c, pin)) = o.name.rsplit_once('/')
                            && let Some(c) = sir.cell_by_name(c)
                        {
                            v.extend(
                                sir.pins_of(c)
                                    .filter(|(_, p)| p.net != NONE && sir.sym(p.name()) == pin)
                                    .map(|(_, p)| p.net),
                            );
                        }
                    }
                },
                ObjKind::Cell => {
                    if let Some(c) = sir.cell_by_name(&o.name) {
                        if self.kind(c).is_sequential() {
                            v.extend(end_nets(sir, c));
                        }
                        v.push(sir.out_net(c));
                    }
                }
                ObjKind::Clock => {}
            }
        }
        v.retain(|&n| n != NONE);
        v.sort();
        v.dedup();
        v
    }

    fn resolve<'x>(&self, x: &'x Exception) -> Rx<'x> {
        Rx {
            x,
            from: self.resolve_end(&x.from, true),
            through: x.through.iter().map(|t| self.resolve_through(t)).collect(),
            to: self.resolve_end(&x.to, false),
        }
    }

    /// Startpoints of a `-from` list (not `any`).
    fn start_list(&self, f: &End) -> Vec<Start> {
        let mut v: Vec<Start> = Vec::new();
        for &c in &self.starts {
            let k = self.kind(c);
            let ks = cell_clocks(self.d, c, k);
            if f.cells.contains(&c) || ks.iter().any(|x| f.clocks.contains(x)) {
                v.push(Start {
                    net: self.sir.out_net(c),
                    cell: c,
                    clocks: ks,
                });
            }
        }
        for &c in &f.cells {
            // a sequential cell given by name that is not a startpoint (no clock)
            if !v.iter().any(|s| s.cell == c) && self.kind(c).is_sequential() {
                v.push(Start {
                    net: self.sir.out_net(c),
                    cell: c,
                    clocks: Vec::new(),
                });
            }
        }
        for &n in &f.nets {
            v.push(Start {
                net: n,
                cell: NONE,
                clocks: self.net_clocks(n),
            });
        }
        v.retain(|s| s.net != NONE);
        v
    }

    /// Endpoints matched by an exception, in id order (and whether a `-to`
    /// net is reached). Domain mode or closure mode, see the module docs.
    fn matched(&mut self, rx: &Rx) -> (BTreeSet<u32>, bool) {
        let d = self.d;
        let mut ends = BTreeSet::new();
        if rx.through.is_empty() && rx.from.clocks_only() {
            let m = self.mask(&rx.from.clocks, rx.from.any);
            let cands: Vec<u32> = if rx.to.any {
                self.ends.clone()
            } else {
                self.ends
                    .iter()
                    .copied()
                    .filter(|&c| rx.to.names(c, &cell_clocks(d, c, self.kind(c))))
                    .collect()
            };
            for c in cands {
                if end_nets(self.sir, c)
                    .iter()
                    .any(|&n| self.bits.meets(n as usize, &m))
                {
                    ends.insert(c);
                }
            }
            let net_hit = rx.to.nets.iter().any(|&n| self.bits.meets(n as usize, &m));
            return (ends, net_hit);
        }
        let starts: Vec<u32> = if rx.from.any {
            Vec::new()
        } else {
            self.start_list(&rx.from).iter().map(|s| s.net).collect()
        };
        let ok = if rx.from.any {
            self.reach.staged(&rx.through[0], &rx.through[1..])
        } else {
            self.reach.staged(&starts, &rx.through)
        };
        if !ok {
            return (ends, false);
        }
        for e in self.reach.ends() {
            if rx.to.names(e, &cell_clocks(d, e, self.kind(e))) {
                ends.insert(e);
            }
        }
        let net_hit = rx.to.nets.iter().any(|&n| self.reach.seen(n));
        (ends, net_hit)
    }

    /// A synchronous path matched by the exception (V02): (start, end).
    fn sync_path(&mut self, rx: &Rx, ends: &BTreeSet<u32>) -> Option<(String, String)> {
        let d = self.d;
        // endpoints grouped by clock set
        let mut by_set: BTreeMap<Vec<u32>, Vec<u32>> = BTreeMap::new();
        for &e in ends {
            let ke = cell_clocks(d, e, self.kind(e));
            if !ke.is_empty() && (self.kind(e).is_sequential() || self.kind(e) == CellKind::OutPort)
            {
                by_set.entry(ke).or_default().push(e);
            }
        }
        for (ke, es) in by_set {
            let ok = |ks: &[u32]| {
                !ks.is_empty() && ks.iter().all(|&k| ke.iter().all(|&e| sync(d, k, e)))
            };
            if rx.through.is_empty() && rx.from.clocks_only() {
                // phase-1 table: a synchronous clock of `-from` reaches the endpoint
                let ks: Vec<u32> = if rx.from.any {
                    (0..self.lay.nc as u32).collect()
                } else {
                    rx.from.clocks.clone()
                };
                for &e in &es {
                    for &k in ks.iter().filter(|&&k| ok(&[k])) {
                        let m = self.mask(&[k], false);
                        if end_nets(self.sir, e)
                            .iter()
                            .any(|&n| self.bits.meets(n as usize, &m))
                        {
                            let s = self.leaf_of_clock(e, k);
                            return Some((s, cell_label(self.sir, e)));
                        }
                    }
                }
                continue;
            }
            let starts: Vec<Start> = if rx.from.any {
                // the first -through set, with the clocks reaching each net
                rx.through[0]
                    .iter()
                    .map(|&n| Start {
                        net: n,
                        cell: NONE,
                        clocks: self.net_clocks(n),
                    })
                    .filter(|s| s.clocks.iter().any(|&k| ok(&[k])))
                    .collect()
            } else {
                self.start_list(&rx.from)
                    .into_iter()
                    .filter(|s| ok(&s.clocks))
                    .collect()
            };
            if starts.is_empty() {
                continue;
            }
            let rest = if rx.from.any {
                &rx.through[1..]
            } else {
                &rx.through[..]
            };
            let nets: Vec<u32> = starts.iter().map(|s| s.net).collect();
            if !self.reach.staged(&nets, rest) {
                continue;
            }
            let reached = self.reach.ends();
            let Some(&e) = es.iter().find(|e| reached.contains(e)) else {
                continue;
            };
            // name one startpoint that reaches it
            let en = end_nets(self.sir, e);
            for s in starts.iter().take(64) {
                if self.reach.staged(&[s.net], rest) && en.iter().any(|&n| self.reach.seen(n)) {
                    let name = if s.cell != NONE {
                        cell_label(self.sir, s.cell)
                    } else {
                        self.sir.net_name(s.net).to_string()
                    };
                    return Some((name, cell_label(self.sir, e)));
                }
            }
            return Some((clock_names(d, &ke), cell_label(self.sir, e)));
        }
        None
    }

    /// A startpoint of clock `k` in the fan-in cone of endpoint `e`.
    fn leaf_of_clock(&self, e: u32, k: u32) -> String {
        let (sir, d) = (self.sir, self.d);
        let mut stack = end_nets(sir, e);
        let mut seen = BTreeSet::new();
        let mut ins = Vec::new();
        while let Some(n) = stack.pop() {
            if !seen.insert(n) || d.consts[n as usize].is_some() {
                continue;
            }
            let Some(c) = sir.driver_cell(n) else {
                continue;
            };
            let kind = self.kind(c);
            if matches!(kind, CellKind::Comb(_) | CellKind::Icg) {
                comb_inputs(sir, d, c, &mut ins);
                stack.extend(ins.iter().copied());
            } else if cell_clocks(d, c, kind).contains(&k) {
                return cell_label(sir, c);
            }
        }
        d.clocks[k as usize].name.clone()
    }

    /// A path from a synchronizer stage matched by the exception (V03):
    /// (stage, end, first stage, stage-to-stage).
    fn stage_path(
        &mut self,
        rx: &Rx,
        stages: &[(u32, u32)],
    ) -> Option<(String, String, String, bool)> {
        let d = self.d;
        // stage cells the -from list names (any stage when -from is absent)
        let cands: Vec<(u32, u32)> = stages
            .iter()
            .copied()
            .filter(|&(s, _)| {
                let q = self.sir.out_net(s);
                rx.from.names(s, &cell_clocks(d, s, self.kind(s))) || rx.from.nets.contains(&q)
            })
            .collect();
        if cands.is_empty() {
            return None;
        }
        let nets: Vec<u32> = cands.iter().map(|c| self.sir.out_net(c.0)).collect();
        if !self.reach.staged(&nets, &rx.through) {
            return None;
        }
        let hit = |v: &mut Self| -> Option<u32> {
            let reached = v.reach.ends();
            reached
                .into_iter()
                .find(|&e| rx.to.names(e, &cell_clocks(d, e, v.kind(e))))
                .or_else(|| rx.to.nets.iter().any(|&n| v.reach.seen(n)).then_some(NONE))
        };
        hit(self)?;
        for &(s, first) in &cands {
            if !self.reach.staged(&[self.sir.out_net(s)], &rx.through) {
                continue;
            }
            if let Some(e) = hit(self) {
                let en = if e == NONE {
                    rx.to
                        .nets
                        .iter()
                        .find(|&&n| self.reach.seen(n))
                        .map(|&n| self.sir.net_name(n).to_string())
                        .unwrap_or_default()
                } else {
                    cell_label(self.sir, e)
                };
                let s2s = e != NONE && stages.iter().any(|&(c, f)| c == e && f == first);
                return Some((
                    cell_label(self.sir, s),
                    en,
                    cell_label(self.sir, first),
                    s2s,
                ));
            }
        }
        None
    }

    /// Does exception `rx` cover the crossing path `src` -> `dst`?
    fn covers(&mut self, rx: &Rx, src: &XEnd, dst: &XEnd) -> bool {
        let from_named = if src.cell != NONE {
            rx.from.names(src.cell, &src.clocks)
        } else {
            rx.from.any || src.clocks.iter().any(|k| rx.from.clocks.contains(k))
        };
        let to_named = rx.to.names(dst.cell, &dst.clocks);
        if rx.plain() {
            // the crossing is itself a path from src to dst
            return from_named && to_named;
        }
        if src.net == NONE || (!from_named && rx.from.nets.is_empty()) {
            return false;
        }
        if !to_named && rx.to.nets.is_empty() {
            return false;
        }
        let mut starts = vec![src.net];
        if !from_named {
            self.reach.run(&starts);
            starts = rx
                .from
                .nets
                .iter()
                .copied()
                .filter(|&n| self.reach.seen(n))
                .collect();
            if starts.is_empty() {
                return false;
            }
        }
        if !self.reach.staged(&starts, &rx.through) {
            return false;
        }
        let dn = end_nets(self.sir, dst.cell);
        if to_named {
            return dn.iter().any(|&n| self.reach.seen(n));
        }
        let mid: Vec<u32> = rx
            .to
            .nets
            .iter()
            .copied()
            .filter(|&n| self.reach.seen(n))
            .collect();
        if mid.is_empty() {
            return false;
        }
        self.reach.run(&mid);
        dn.iter().any(|&n| self.reach.seen(n))
    }

    fn push(&mut self, d: Diag) {
        self.out.push(Finding {
            diag: d,
            group: None,
            waiver: None,
        });
    }
}

/// Objects named by an exception, for SDC-V06.
fn exc_objects(x: &Exception) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let all = x
        .from
        .iter()
        .flatten()
        .chain(x.through.iter().flatten())
        .chain(x.to.iter().flatten());
    for o in all {
        if !v.contains(&o.name) {
            v.push(o.name.clone());
        }
    }
    v
}

/// Run the validation. Returns no finding when [`active`] is false.
pub fn validate(sir: &Sir, d: &Domains, cons: &Constraints, res: &CdcResult) -> Vec<Finding> {
    if !active(cons) {
        return Vec::new();
    }
    let nc = d.clocks.len();
    let mut v = V {
        sir,
        d,
        reach: Reach::new(sir, d),
        bits: BitRows::default(),
        lay: Layout { nc },
        ends: Vec::new(),
        starts: Vec::new(),
        out: Vec::new(),
    };
    if !cons.exceptions.is_empty() {
        let mut ctx = Ctx {
            sir,
            d,
            lay: Layout { nc },
            bits: BitRows::default(),
        };
        ctx.phase1();
        v.bits = ctx.bits;
        for c in 0..sir.cells.len() as u32 {
            match sir.cells[c as usize].kind {
                CellKind::OutPort => v.ends.push(c),
                CellKind::InPort => v.starts.push(c),
                k if k.is_sequential() => {
                    v.ends.push(c);
                    v.starts.push(c);
                }
                _ => {}
            }
        }
    }
    let rxs: Vec<Rx> = cons.exceptions.iter().map(|x| v.resolve(x)).collect();

    // synchronizer stages: (stage, first stage)
    let mut stages: Vec<(u32, u32)> = Vec::new();
    for ch in &res.chains {
        for c in chain_cells(sir, d, ch) {
            stages.push((c, ch.first));
        }
    }
    stages.sort();
    stages.dedup();

    // V02, V03, V06: per exception
    for rx in &rxs {
        let x = rx.x;
        let cmd = x.command();
        let (ends, net_hit) = v.matched(rx);
        if ends.is_empty() && !net_hit {
            v.push(
                Diag::info(
                    "SDC-V06",
                    x.loc,
                    format!("{cmd} matches no path in the design"),
                )
                .with_objects(exc_objects(x)),
            );
            continue;
        }
        let relaxes_setup = match x.kind {
            ExcKind::FalsePath { setup, .. } => setup,
            ExcKind::Multicycle { hold, .. } => !hold,
            ExcKind::MaxDelay { .. } => true,
            ExcKind::MinDelay { .. } => false,
        };
        // the start of the synchronizer path reported by SDC-V03, if any
        let mut v03_start: Option<String> = None;
        if relaxes_setup
            && !stages.is_empty()
            && let Some((s, e, first, s2s)) = v.stage_path(rx, &stages)
        {
            v03_start = Some(s.clone());
            v.push(
                Diag::error(
                    "SDC-V03",
                    x.loc,
                    format!(
                        "{cmd} covers the path '{s}' -> '{e}' inside the synchronizer at '{first}' \
                         ({}): it removes the timing that gives metastability time to resolve",
                        if s2s {
                            "stage to stage"
                        } else {
                            "stage to load"
                        }
                    ),
                )
                .with_objects(vec![s, e]),
            );
        }
        if matches!(
            x.kind,
            ExcKind::FalsePath { .. } | ExcKind::Multicycle { hold: false, .. }
        ) && let Some((s, e)) = v.sync_path(rx, &ends)
            // a synchronizer path is reported once, by SDC-V03
            && v03_start.as_deref() != Some(s.as_str())
        {
            v.push(
                Diag::warning(
                    "SDC-V02",
                    x.loc,
                    format!(
                        "{cmd} covers the synchronous path '{s}' -> '{e}', which is not a clock \
                         domain crossing: it may hide a real timing failure"
                    ),
                )
                .with_objects(vec![s, e]),
            );
        }
    }

    // crossing ends as the exceptions see them
    let xend = |name: &str, clock: &str, dest: bool, port: bool| -> XEnd {
        let mut clocks: Vec<u32> = d.clock_id(clock).into_iter().collect();
        if !port && let Some(c) = sir.cell_by_name(name) {
            clocks.extend(cell_clocks(d, c, sir.cells[c as usize].kind));
            clocks.sort();
            clocks.dedup();
            let net = if dest { NONE } else { sir.out_net(c) };
            return XEnd {
                cell: c,
                net,
                clocks,
            };
        }
        let want = if dest {
            CellKind::OutPort
        } else {
            CellKind::InPort
        };
        match sir
            .ports
            .iter()
            .find(|p| p.0 == name && (!port || sir.cells[p.1 as usize].kind == want))
        {
            Some(p) => XEnd {
                cell: p.1,
                net: p.2,
                clocks,
            },
            None => XEnd {
                cell: NONE,
                net: NONE,
                clocks,
            },
        }
    };
    // an asynchronous clock group between the crossing's clocks
    let grouped = |s: u32, t: u32| {
        d.rel(s, t) == Rel::Asynchronous && d.rel_reason(s, t) == "set_clock_groups"
    };
    let timed = |name: &str| d.clock_id(name).filter(|&k| !d.clocks[k as usize].inferred);

    // V01: per crossing group, the crossings no exception or group covers
    let mut uncovered: BTreeMap<super::Fingerprint, Vec<usize>> = BTreeMap::new();
    let mut gorder: Vec<super::Fingerprint> = Vec::new();
    for (i, x) in res.crossings.iter().enumerate() {
        let (Some(sk), Some(dk)) = (timed(&x.source_clock), timed(&x.dest_clock)) else {
            continue;
        };
        if grouped(sk, dk) {
            continue;
        }
        let (src, dst) = (
            xend(&x.source, &x.source_clock, false, false),
            xend(&x.dest, &x.dest_clock, true, x.dest_port),
        );
        if dst.cell == NONE {
            continue;
        }
        let covered = rxs.iter().any(|rx| {
            matches!(
                rx.x.kind,
                ExcKind::FalsePath { setup: true, .. }
                    | ExcKind::MaxDelay {
                        datapath_only: true,
                        ..
                    }
            ) && v.covers(rx, &src, &dst)
        });
        if !covered {
            let e = uncovered.entry(x.group).or_default();
            if e.is_empty() {
                gorder.push(x.group);
            }
            e.push(i);
        }
    }
    let total: BTreeMap<super::Fingerprint, usize> =
        res.crossings.iter().fold(BTreeMap::new(), |mut m, x| {
            *m.entry(x.group).or_insert(0) += 1;
            m
        });
    for g in gorder {
        let idx = &uncovered[&g];
        let x = &res.crossings[idx[0]];
        let loc = if x.dest_port {
            sir.ports
                .iter()
                .find(|p| p.0 == x.dest && sir.cells[p.1 as usize].kind == CellKind::OutPort)
                .map(|p| sir.cell_loc(p.1))
                .unwrap_or_default()
        } else {
            sir.cell_by_name(&x.dest)
                .map(|c| sir.cell_loc(c))
                .unwrap_or_default()
        };
        let n = total[&g];
        let bits = if n > 1 {
            format!(" ({} of {n} bits of the group)", idx.len())
        } else {
            String::new()
        };
        v.push(
            Diag::warning(
                "SDC-V01",
                loc,
                format!(
                    "asynchronous crossing '{}' ({}) -> '{}' ({}){bits} has no false path, \
                     set_max_delay -datapath_only or asynchronous clock group: STA times it as a \
                     synchronous path",
                    x.source, x.source_clock, x.dest, x.dest_clock
                ),
            )
            .with_objects(vec![x.source.clone(), x.dest.clone()]),
        );
    }

    // V04: buses whose bit-to-bit skew needs set_max_delay -datapath_only
    struct BusX {
        what: &'static str,
        src: String,
        dst: String,
        loc: q3acdc_text::Loc,
        bits: Vec<usize>,
    }
    let mut buses: Vec<BusX> = Vec::new();
    for b in res.buses.iter().filter(|b| b.gray_structural) {
        let names: BTreeSet<&str> = b.src_cells.iter().map(|&c| sir.cell_name(c)).collect();
        let bits: Vec<usize> = res
            .crossings
            .iter()
            .enumerate()
            .filter(|(_, x)| names.contains(x.source.as_str()) && base_name(&x.dest) == b.dest)
            .map(|(i, _)| i)
            .collect();
        buses.push(BusX {
            what: "gray-coded bus",
            src: b.source.clone(),
            dst: b.dest.clone(),
            loc: b.loc,
            bits,
        });
    }
    let mut holds: BTreeMap<super::Fingerprint, Vec<usize>> = BTreeMap::new();
    let mut horder = Vec::new();
    for (i, x) in res.crossings.iter().enumerate() {
        if x.rule == "CDC-S05" {
            let e = holds.entry(x.group).or_default();
            if e.is_empty() {
                horder.push(x.group);
            }
            e.push(i);
        }
    }
    for g in &horder {
        let bits = &holds[g];
        if bits.len() < 2 {
            continue;
        }
        let x = &res.crossings[bits[0]];
        buses.push(BusX {
            what: "data-hold bus",
            src: base_name(&x.source).to_string(),
            dst: base_name(&x.dest).to_string(),
            loc: sir
                .cell_by_name(&x.dest)
                .map(|c| sir.cell_loc(c))
                .unwrap_or_default(),
            bits: bits.clone(),
        });
    }
    for b in &buses {
        // why the first bad bit is not bounded
        let mut why: Option<String> = None;
        for &i in &b.bits {
            let x = &res.crossings[i];
            let (src, dst) = (
                xend(&x.source, &x.source_clock, false, false),
                xend(&x.dest, &x.dest_clock, true, x.dest_port),
            );
            if dst.cell == NONE {
                continue;
            }
            let dp = rxs.iter().position(|rx| {
                matches!(
                    rx.x.kind,
                    ExcKind::MaxDelay {
                        datapath_only: true,
                        ..
                    }
                ) && v.covers(rx, &src, &dst)
            });
            let Some(dp) = dp else {
                why = Some(format!(
                    "bit '{}' -> '{}' has no set_max_delay -datapath_only",
                    x.source, x.dest
                ));
                break;
            };
            let fp = rxs.iter().position(|rx| {
                matches!(rx.x.kind, ExcKind::FalsePath { setup: true, .. })
                    && v.covers(rx, &src, &dst)
            });
            let group = match (timed(&x.source_clock), timed(&x.dest_clock)) {
                (Some(s), Some(t)) => grouped(s, t),
                _ => false,
            };
            if let Some(fp) = fp {
                why = Some(format!(
                    "set_max_delay -datapath_only ({}) of bit '{}' -> '{}' is overridden by \
                     set_false_path ({})",
                    rxs[dp].x.loc, x.source, x.dest, rxs[fp].x.loc
                ));
                break;
            }
            if group {
                why = Some(format!(
                    "set_max_delay -datapath_only ({}) of bit '{}' -> '{}' is overridden by \
                     set_clock_groups -asynchronous",
                    rxs[dp].x.loc, x.source, x.dest
                ));
                break;
            }
        }
        if let Some(why) = why {
            v.push(
                Diag::warning(
                    "SDC-V04",
                    b.loc,
                    format!(
                        "{} '{}' -> '{}' ({} bits): {why}; bit-to-bit skew is not bounded",
                        b.what,
                        b.src,
                        b.dst,
                        b.bits.len()
                    ),
                )
                .with_objects(vec![b.src.clone(), b.dst.clone()]),
            );
        }
    }

    // V05: multicycle paths on data-hold crossings longer than the qualifier latency
    let latency: BTreeMap<u32, u32> = res.hold_latency.iter().copied().collect();
    for rx in &rxs {
        let ExcKind::Multicycle {
            mult, hold: false, ..
        } = rx.x.kind
        else {
            continue;
        };
        for g in &horder {
            for &i in &holds[g] {
                let x = &res.crossings[i];
                let (src, dst) = (
                    xend(&x.source, &x.source_clock, false, false),
                    xend(&x.dest, &x.dest_clock, true, x.dest_port),
                );
                let Some(&lat) = latency.get(&dst.cell) else {
                    continue;
                };
                if mult > i64::from(lat) && v.covers(rx, &src, &dst) {
                    v.push(
                        Diag::warning(
                            "SDC-V05",
                            rx.x.loc,
                            format!(
                                "set_multicycle_path {mult} on data-hold crossing '{}' -> '{}' is \
                                 longer than the {lat}-flop synchronizer latency of its qualifier: \
                                 STA would accept a data path longer than the data is held",
                                x.source, x.dest
                            ),
                        )
                        .with_objects(vec![x.source.clone(), x.dest.clone()]),
                    );
                    break;
                }
            }
        }
    }
    v.out
}
