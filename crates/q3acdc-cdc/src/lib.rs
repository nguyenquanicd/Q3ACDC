//! Crossing extraction and synchronizer recognition (spec §8.6–8.8).
//!
//! Phase 1: forward bitset of source clocks over the combinational network.
//! Phase 2: per destination, iterative backward DFS of the data cone
//! (epoch-marked), then classification of the receiving structure.

pub mod ip;
mod marks;
pub mod mtbf;
pub mod rdc;
pub mod scheme;
pub mod sdcv;
pub mod taint;

use q3acdc_base::intern::{Interner, Sym};
use q3acdc_base::par::par_map_sink;
use q3acdc_base::{Fingerprint, Hasher128};
use q3acdc_domain::{Domains, PortDomain, Rel};
use q3acdc_sir::{CellKind, CombOp, NONE, Role, Sir};
use q3acdc_text::glob::glob_match;
use q3acdc_text::{Diag, Loc};
use scheme::{Matcher, Scheme, through_bufs};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

#[derive(Clone, Debug)]
pub struct Crossing {
    pub source: String,
    pub dest: String,
    pub source_clock: String,
    pub dest_clock: String,
    pub verdict: &'static str,
    pub scheme: Option<&'static str>,
    pub stages: u32,
    pub rule: &'static str,
    pub group: Fingerprint,
    /// The proven template a safe crossing's synchronizer is an instance of
    /// (brainstorm §3.3); `None` for violations.
    pub template: Option<Template>,
    /// The destination is an output port with a declared domain
    /// (`set_output_delay -clock`, `q3_cdc_output_domain`), not a cell.
    pub dest_port: bool,
}

/// A synchronizer template: proven once, inherited by every instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Template {
    /// A chain of N flops on one clock, nothing between the stages.
    Nff(u32),
    /// Rule `i` of the scheme rules (a data-hold capture).
    Rule(u16),
    /// A library synchronizer cell (declared, not proven).
    LibSync,
    /// An asynchronous FIFO read (recognised or declared, not proven).
    Fifo,
}

impl Template {
    pub fn id(&self) -> String {
        match self {
            Template::Nff(n) => format!("nff:{n}"),
            Template::Rule(i) => format!("rule:{}", i + 1),
            Template::LibSync => "lib_sync".into(),
            Template::Fifo => "fifo".into(),
        }
    }
}

/// Certificate of one template, as the report shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateCert {
    pub id: String,
    /// Hash of the template's source rule, netlist, constraints and property.
    pub hash: String,
    /// The scheme rule (and parameter) the template comes from.
    pub source: String,
    pub property: String,
    /// "proven", "assumed" (declared library cell) or "failed".
    pub status: &'static str,
    pub engine: &'static str,
    /// k-induction depth.
    pub depth: usize,
    /// UNSAT obligations, each with a checked DRAT proof.
    pub obligations: usize,
    /// Why a proof failed (empty otherwise).
    pub note: String,
}

#[derive(Clone, Debug)]
pub struct Group {
    pub id: Fingerprint,
    pub key: String,
    pub bits: usize,
    pub rule: &'static str,
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub diag: Diag,
    pub group: Option<Fingerprint>,
    /// Index of the waiver (in `Constraints::waivers`) that covers this finding.
    pub waiver: Option<u32>,
}

/// A bus whose bits cross through separate synchronizers: a coherency candidate.
#[derive(Clone, Debug)]
pub struct Bus {
    pub source: String,
    pub dest: String,
    pub sdom: String,
    /// Source register bits, LSB first.
    pub src_cells: Vec<u32>,
    pub loc: Loc,
    /// `X[i] ^ X[i+1]` structure recognised at the source.
    pub gray_structural: bool,
}

#[derive(Clone, Debug, Default)]
pub struct CdcResult {
    pub crossings: Vec<Crossing>,
    pub groups: Vec<Group>,
    pub findings: Vec<Finding>,
    /// Multi-bit buses synchronized bit-by-bit with clean NFF chains.
    pub buses: Vec<Bus>,
    /// Synchronizer MTBF estimates, lowest first (filled by the caller via `mtbf::estimate`).
    pub mtbf: Vec<mtbf::MtbfEntry>,
    /// Counterexample traces of formal findings (filled by the caller).
    pub witnesses: Vec<Witness>,
    /// Metastability taint of every net (brainstorm §3.4).
    pub taint: taint::Taint,
    /// Recognised synchronizer chains.
    pub chains: Vec<Chain0>,
    /// Certificates of the templates the safe crossings inherit (filled by the caller).
    pub templates: Vec<TemplateCert>,
    /// Data-hold captures (CDC-S05): (capture cell, synchronizer latency of
    /// the qualifier in flops, first stage included).
    pub hold_latency: Vec<(u32, u32)>,
}

/// A recognised synchronizer: first stage, last stage, stage count and the
/// rule it was given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chain0 {
    pub first: u32,
    pub last: u32,
    pub stages: u32,
    pub rule: &'static str,
}

/// Counterexample trace of a formal finding, for the waveform view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Witness {
    /// Group of the finding it explains.
    pub group: Fingerprint,
    /// Frames of the trace; frame 0 is the reset state.
    pub frames: usize,
    /// (signal, one `0`/`1` per frame).
    pub signals: Vec<(String, String)>,
}

/// Domain of a crossing source.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum SrcDom {
    Clocks(Vec<u32>),
    AsyncInput(String),
    Unknown(String),
    NoDomain,
}

#[derive(Clone, Debug)]
struct Source {
    name: String,
    dom: SrcDom,
    static_decl: bool,
    /// The driving cell (`NONE` for a static combinational net).
    cell: u32,
}

impl Source {
    /// The non-port cell named like the source, as `Sir::cell_by_name`
    /// gives it, without building the name index when the source is its
    /// own driving cell (cell names are unique).
    fn named_cell(&self, sir: &Sir) -> Option<u32> {
        if self.cell != NONE
            && !matches!(
                sir.cells[self.cell as usize].kind,
                CellKind::InPort | CellKind::OutPort
            )
            && sir.cell_name(self.cell) == self.name
        {
            return Some(self.cell);
        }
        sir.cell_by_name(&self.name)
    }
}

/// Bit layout of the phase-1 table: clocks 0..nc, then ASYNC, then NODOM.
struct Layout {
    nc: usize,
}
impl Layout {
    fn async_bit(&self) -> usize {
        self.nc
    }
    fn nodom_bit(&self) -> usize {
        self.nc + 1
    }
    fn width(&self) -> usize {
        self.nc + 2
    }
}

fn base_name(s: &str) -> &str {
    if let Some(stripped) = s.strip_suffix(']')
        && let Some(i) = stripped.rfind('[')
        && stripped[i + 1..].bytes().all(|b| b.is_ascii_digit())
        && i + 1 < stripped.len()
    {
        return &s[..i];
    }
    s
}

fn dom_label(d: &Domains, sd: &SrcDom) -> String {
    match sd {
        SrcDom::Clocks(v) => v
            .iter()
            .map(|&k| d.clocks[k as usize].name.as_str())
            .collect::<Vec<_>>()
            .join("+"),
        SrcDom::AsyncInput(p) => format!("async_input:{p}"),
        SrcDom::Unknown(c) => format!("unknown:{c}"),
        SrcDom::NoDomain => "none".into(),
    }
}

/// Cone-hash group name: every numeric index normalised, so bus bits and the
/// same structure replicated by generate loops or instance arrays share a group.
fn group_name(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'[' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 && j < b.len() && b[j] == b']' {
                out.push_str("[*]");
                i = j + 1;
                continue;
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn group_id(src: &str, dst: &str, sdom: &str, ddom: &str, rule: &str) -> (Fingerprint, String) {
    let (sb, db) = (group_name(src), group_name(dst));
    let (sb, db) = (sb.as_str(), db.as_str());
    let mut h = Hasher128::new();
    for s in [sb, db, sdom, ddom, rule] {
        h.write_str(s);
    }
    (h.finish(), format!("{sb} -> {db}"))
}

/// Combinational inputs of a cell that belong to a data cone (unselected mux
/// branches removed by constants).
fn comb_inputs(sir: &Sir, d: &Domains, c: u32, out: &mut Vec<u32>) {
    out.clear();
    let cell = &sir.cells[c as usize];
    if { cell.kind } == CellKind::Comb(CombOp::Mux2) {
        let s = sir.net_of(c, Role::Sel);
        if s != NONE
            && let Some(v) = d.consts[s as usize]
        {
            let ins: Vec<u32> = sir
                .cell_pins(c)
                .filter(|&p| sir.pin(p).role() == Role::In)
                .map(|p| sir.pin_net(p))
                .collect();
            if let Some(&n) = ins.get(v as usize) {
                out.push(n);
            }
            return;
        }
    }
    for p in sir.cell_pins(c) {
        let pin = sir.pin(p);
        if matches!(
            pin.role(),
            Role::In | Role::Sel | Role::Clk | Role::En | Role::Te
        ) && pin.net != NONE
        {
            out.push(pin.net);
        }
    }
}

fn data_nets(sir: &Sir, c: u32) -> Vec<u32> {
    let latch = matches!(sir.cells[c as usize].kind, CellKind::Latch { .. });
    sir.cell_pins(c)
        .filter(|&p| {
            let r = sir.pin(p).role();
            r == Role::D || (!latch && r == Role::En)
        })
        .map(|p| sir.pin_net(p))
        .filter(|&n| n != NONE)
        .collect()
}

struct Ctx<'a> {
    sir: &'a Sir,
    d: &'a Domains,
    lay: Layout,
    /// Phase-1 bitsets per net.
    bits: BitRows,
}

/// One bitset of `width` bits per net. Up to 32 bits, several nets share a
/// `u64` (each in a power-of-two lane); wider sets take whole words.
#[derive(Default)]
struct BitRows {
    /// Bits per lane when packed, 0 when each net takes `words` words.
    lane: usize,
    words: usize,
    data: Vec<u64>,
}

impl BitRows {
    fn new(width: usize, nn: usize) -> BitRows {
        if width <= 32 {
            let lane = width.next_power_of_two().max(1);
            BitRows {
                lane,
                words: 1,
                data: vec![0; nn.div_ceil(64 / lane)],
            }
        } else {
            let words = width.div_ceil(64);
            BitRows {
                lane: 0,
                words,
                data: vec![0; nn * words],
            }
        }
    }

    /// Word and shift of bit 0 of net `n`'s row (packed form).
    fn at(&self, n: usize) -> (usize, usize) {
        let per = 64 / self.lane;
        (n / per, (n % per) * self.lane)
    }

    fn lane_mask(&self) -> u64 {
        if self.lane == 64 {
            u64::MAX
        } else {
            (1u64 << self.lane) - 1
        }
    }

    fn set(&mut self, n: usize, i: usize) {
        if self.lane > 0 {
            let (w, sh) = self.at(n);
            self.data[w] |= 1 << (sh + i);
        } else {
            self.data[n * self.words + i / 64] |= 1 << (i % 64);
        }
    }

    /// `row(dst) |= row(src)`; whether it changed.
    fn or_into(&mut self, dst: usize, src: usize) -> bool {
        if self.lane > 0 {
            let (sw, ss) = self.at(src);
            let v = (self.data[sw] >> ss) & self.lane_mask();
            let (dw, ds) = self.at(dst);
            let old = self.data[dw];
            self.data[dw] = old | (v << ds);
            self.data[dw] != old
        } else {
            let (si, di) = (src * self.words, dst * self.words);
            let mut changed = false;
            for w in 0..self.words {
                let nv = self.data[di + w] | self.data[si + w];
                changed |= nv != self.data[di + w];
                self.data[di + w] = nv;
            }
            changed
        }
    }

    /// Whether row `n` meets `mask` (words of the row, LSB first).
    fn meets(&self, n: usize, mask: &[u64]) -> bool {
        if self.lane > 0 {
            let (w, sh) = self.at(n);
            (self.data[w] >> sh) & self.lane_mask() & mask[0] != 0
        } else {
            self.data[n * self.words..(n + 1) * self.words]
                .iter()
                .zip(mask)
                .any(|(a, b)| a & b != 0)
        }
    }
}

impl Ctx<'_> {
    /// Leaf classification of a net driven by a non-combinational element.
    fn leaf_source(&self, n: u32) -> Option<Source> {
        let sir = self.sir;
        let c = sir.driver_cell(n)?;
        let cell = &sir.cells[c as usize];
        let static_decl = self.d.static_nets.contains(n as usize);
        let (name, dom) = match cell.kind {
            k if k.is_sequential() => {
                let mut v: Vec<u32> = self.d.seq_clocks[c as usize].iter().map(|e| e.0).collect();
                v.sort();
                v.dedup();
                if v.is_empty() {
                    return None;
                }
                (sir.name_of(cell).to_string(), SrcDom::Clocks(v))
            }
            CellKind::InPort => {
                let pname = sir
                    .ports
                    .iter()
                    .find(|p| p.1 == c)
                    .map(|p| p.0.clone())
                    .unwrap_or_else(|| self.sir.name_of(cell).to_string());
                let dom = match self
                    .d
                    .port_domain
                    .get(&c)
                    .copied()
                    .unwrap_or(PortDomain::None)
                {
                    PortDomain::Clock(k) => SrcDom::Clocks(vec![k]),
                    PortDomain::Async => SrcDom::AsyncInput(pname.clone()),
                    PortDomain::None => SrcDom::NoDomain,
                    PortDomain::ClockPort => return None,
                };
                (pname, dom)
            }
            CellKind::Blackbox => match self.d.ip_src.get(&n) {
                // an IP abstraction declares the pin's driving clocks
                Some(v) => (ip::pin_label(sir, c, n), SrcDom::Clocks(v.clone())),
                None => (
                    sir.name_of(cell).to_string(),
                    SrcDom::Unknown(self.sir.name_of(cell).to_string()),
                ),
            },
            _ => return None,
        };
        Some(Source {
            name,
            dom,
            static_decl,
            cell: c,
        })
    }

    fn phase1(&mut self) {
        let sir = self.sir;
        let nn = sir.net_count();
        self.bits = BitRows::new(self.lay.width(), nn);
        let mut work = VecDeque::new();
        let mut queued = vec![false; nn];
        for n in 0..nn as u32 {
            if self.d.consts[n as usize].is_some() {
                continue;
            }
            if let Some(s) = self.leaf_source(n) {
                let b = &mut self.bits;
                let mut set = |i: usize| b.set(n as usize, i);
                match &s.dom {
                    SrcDom::Clocks(v) => v.iter().for_each(|&k| set(k as usize)),
                    SrcDom::AsyncInput(_) | SrcDom::Unknown(_) => set(self.lay.async_bit()),
                    SrcDom::NoDomain => set(self.lay.nodom_bit()),
                }
                work.push_back(n);
                queued[n as usize] = true;
            } else if self.d.static_nets.contains(n as usize)
                && sir.driver_cell(n).is_some_and(|c| {
                    matches!(
                        sir.cells[c as usize].kind,
                        CellKind::Comb(_) | CellKind::Icg
                    )
                })
            {
                // a quasi-static combinational net is a source of its own in the
                // cone walk (CDC-Q01): the filter must let its loads through even
                // when everything feeding it is in the destination's domain
                let i = self.lay.async_bit();
                self.bits.set(n as usize, i);
                work.push_back(n);
                queued[n as usize] = true;
            }
        }
        let mut ins = Vec::new();
        while let Some(n) = work.pop_front() {
            queued[n as usize] = false;
            for &lp in sir.loads(n) {
                let c = sir.pin_cell(lp);
                if !matches!(
                    sir.cells[c as usize].kind,
                    CellKind::Comb(_) | CellKind::Icg
                ) {
                    continue;
                }
                comb_inputs(sir, self.d, c, &mut ins);
                if !ins.contains(&n) {
                    continue;
                }
                let out = sir.out_net(c);
                if out == NONE || self.d.consts[out as usize].is_some() {
                    continue;
                }
                let changed = self.bits.or_into(out as usize, n as usize);
                if changed && !queued[out as usize] {
                    queued[out as usize] = true;
                    work.push_back(out);
                }
            }
        }
    }

    /// Relation summary between a source domain and the destination clocks.
    /// Returns (asynchronous pair, synchronous pair with different ratio).
    fn relate(&self, sd: &SrcDom, dest: &[u32]) -> (Option<(String, String)>, bool) {
        let d = self.d;
        match sd {
            // Identical clock sets (e.g. both behind one clock mux) form one domain:
            // only one clock is active at a time, so the pair never crosses.
            SrcDom::Clocks(v) if v.as_slice() == dest => (None, false),
            SrcDom::Clocks(v) => {
                let mut i2 = false;
                for &s in v {
                    for &t in dest {
                        match d.rel(s, t) {
                            Rel::Asynchronous => {
                                return (
                                    Some((
                                        d.clocks[s as usize].name.clone(),
                                        d.clocks[t as usize].name.clone(),
                                    )),
                                    false,
                                );
                            }
                            Rel::Synchronous
                                if d.clocks[s as usize].ratio != d.clocks[t as usize].ratio =>
                            {
                                i2 = true
                            }
                            _ => {}
                        }
                    }
                }
                (None, i2)
            }
            SrcDom::AsyncInput(_) | SrcDom::Unknown(_) => (
                Some((dom_label(d, sd), d.clocks[dest[0] as usize].name.clone())),
                false,
            ),
            SrcDom::NoDomain => (None, false),
        }
    }

    fn filter_pass(&self, dest_clocks: &[u32], nets: &[u32]) -> bool {
        let d = self.d;
        let mut mask = vec![0u64; self.lay.width().div_ceil(64)];
        let mut set = |i: usize| mask[i / 64] |= 1 << (i % 64);
        set(self.lay.async_bit());
        set(self.lay.nodom_bit());
        for k in 0..self.lay.nc as u32 {
            if dest_clocks.iter().any(|&t| {
                let r = d.rel(k, t);
                r == Rel::Asynchronous
                    || (r == Rel::Synchronous
                        && d.clocks[k as usize].ratio != d.clocks[t as usize].ratio)
            }) {
                set(k as usize);
            }
        }
        nets.iter().any(|&n| self.bits.meets(n as usize, &mask))
    }
}

struct Scratch {
    /// Visit marks of the cone walk (sized to the cone, not the design).
    marks: marks::ConeMarks,
    /// Scheme automaton (transition table filled per thread).
    matcher: Matcher,
}

/// One synchronized path for divergence detection: (dest, dest loc, source domain, dest domain).
type Receiver = (String, Loc, String, String);

#[derive(Default)]
struct DestOut {
    findings: Vec<Finding>,
    crossings: Vec<Crossing>,
    /// (source, dest-domain key, dest) for divergence detection.
    /// (source, destination cell, receiver) for divergence detection; the
    /// cell stands for its clock set.
    reach: Vec<(String, u32, Receiver)>,
    nodom_ports: Vec<String>,
    /// Blackboxes (name, cell) feeding a data cone.
    bb_cells: Vec<(String, u32)>,
    /// First synchronizer stage and the source domains it receives.
    first_stage: Option<(u32, Vec<String>)>,
    tail: Option<Tail>,
    pending: Option<Pending>,
    /// Element capturing a crossing whose value may be metastable (taint seed).
    capture: Option<u32>,
    /// A read through a destination-domain select, decided once the
    /// synchronized pointers are known.
    read: Option<Read>,
    /// A data-hold capture and its qualifier's synchronizer latency.
    hold_latency: Option<(u32, u32)>,
}

impl DestOut {
    fn is_empty(&self) -> bool {
        self.findings.is_empty()
            && self.crossings.is_empty()
            && self.reach.is_empty()
            && self.nodom_ports.is_empty()
            && self.bb_cells.is_empty()
            && self.first_stage.is_none()
            && self.tail.is_none()
            && self.pending.is_none()
            && self.capture.is_none()
            && self.read.is_none()
            && self.hold_latency.is_none()
    }
}

struct Cone {
    sources: Vec<Source>,
    logic: bool,
    /// Some gate has two or more inputs carrying a crossing value: the ternary
    /// (Eichelberger) condition for a possible hazard. Without it, a single
    /// changing source reaches D through one path and toggles it at most once.
    multi_x: bool,
}

fn walk_cone(ctx: &Ctx, sc: &mut Scratch, roots: &[u32], dest_clocks: &[u32]) -> Cone {
    let sir = ctx.sir;
    use marks::{DONE, HAS_X};
    sc.marks.begin();
    let mk = &mut sc.marks;
    let mut sources: BTreeMap<String, Source> = BTreeMap::new();
    let mut logic = false;
    let mut multi_x = false;
    let mut stack: Vec<(u32, bool)> = roots.iter().map(|&n| (n, false)).collect();
    let mut ins = Vec::new();
    while let Some((n, post)) = stack.pop() {
        let nu = n as usize;
        if post {
            let c = sir.driver_cell(n).unwrap();
            comb_inputs(sir, ctx.d, c, &mut ins);
            let nx = ins
                .iter()
                .filter(|&&i| mk.get(i) == Some(DONE | HAS_X))
                .count();
            let hx = nx > 0;
            multi_x |= nx >= 2;
            mk.set(n, if hx { DONE | HAS_X } else { DONE });
            let k = sir.cells[c as usize].kind;
            if hx && !matches!(k, CellKind::Comb(CombOp::Buf | CombOp::Inv)) {
                logic = true;
            }
            continue;
        }
        if mk.get(n).is_some() {
            continue;
        }
        if ctx.d.consts[nu].is_some() {
            mk.set(n, DONE);
            continue;
        }
        let Some(c) = sir.driver_cell(n) else {
            mk.set(n, DONE);
            continue;
        };
        let is_comb = matches!(
            sir.cells[c as usize].kind,
            CellKind::Comb(_) | CellKind::Icg
        );
        let is_static_net = ctx.d.static_nets.contains(nu);
        if is_comb && !is_static_net {
            mk.set(n, 0);
            stack.push((n, true));
            comb_inputs(sir, ctx.d, c, &mut ins);
            for &i in ins.iter().rev() {
                if mk.get(i).is_none() {
                    stack.push((i, false));
                }
            }
            continue;
        }
        mk.set(n, DONE);
        let src = if is_comb {
            // static declared on a combinational net: treat the net as the source
            Some(Source {
                name: sir.net_name(n).to_string(),
                dom: SrcDom::Unknown(sir.net_name(n).to_string()),
                static_decl: true,
                cell: NONE,
            })
        } else {
            ctx.leaf_source(n)
        };
        if let Some(s) = src {
            let crossing = match &s.dom {
                SrcDom::NoDomain => true,
                sd => {
                    let (a, i2) = ctx.relate(sd, dest_clocks);
                    a.is_some() || i2
                }
            };
            if crossing {
                if !s.static_decl && ctx.relate(&s.dom, dest_clocks).0.is_some() {
                    mk.set(n, DONE | HAS_X);
                }
                sources.entry(s.name.clone()).or_insert(s);
            }
        }
    }
    Cone {
        sources: sources.into_values().collect(),
        logic,
        multi_x,
    }
}

struct Chain {
    stages: u32,
    s03: bool,
    s04: bool,
    enable_mid: bool,
    scheme: &'static str,
    /// Last stage of the chain (its output is the synchronized signal).
    last: u32,
}

fn enable_active(sir: &Sir, d: &Domains, c: u32) -> bool {
    let en = sir.net_of(c, Role::En);
    en != NONE && d.consts[en as usize] != Some(true)
}

/// Control net of a data-hold capture: an active enable pin, or the select of a
/// recirculation mux (`D = S ? x : Q` or `D = S ? Q : x`) in front of D.
/// The hand-written recognizer the scheme rules replaced; kept as the oracle
/// of `scheme_oracle_check`.
fn hold_control(sir: &Sir, d: &Domains, c: u32) -> Option<u32> {
    if !matches!(sir.cells[c as usize].kind, CellKind::Flop { .. }) {
        return None;
    }
    if enable_active(sir, d, c) {
        return Some(sir.net_of(c, Role::En));
    }
    let q = sir.net_of(c, Role::Q);
    let dn = sir.net_of(c, Role::D);
    if q == NONE || dn == NONE {
        return None;
    }
    let m = sir.driver_cell(through_bufs(sir, dn))?;
    if { sir.cells[m as usize].kind } != CellKind::Comb(CombOp::Mux2) {
        return None;
    }
    let s = sir.net_of(m, Role::Sel);
    let recirc = sir
        .cell_pins(m)
        .filter(|&p| sir.pin(p).role() == Role::In)
        .any(|p| through_bufs(sir, sir.pin_net(p)) == q);
    (recirc && s != NONE && d.consts[s as usize].is_none()).then_some(s)
}

/// Whether the data-hold capture of cell `c` happens when its control `ctl`
/// is 1: an enable pin, or a recirculation mux that keeps Q on select 0
/// (`D = S ? x : Q` captures on 0).
fn hold_active_high(sir: &Sir, c: u32, ctl: u32) -> bool {
    if sir.net_of(c, Role::En) == ctl {
        return true;
    }
    let q = sir.net_of(c, Role::Q);
    let dn = sir.net_of(c, Role::D);
    if q == NONE || dn == NONE {
        return true;
    }
    let Some(m) = sir.driver_cell(through_bufs(sir, dn)) else {
        return true;
    };
    // inputs In(A), In(B): B is selected on 1
    let b = sir
        .cell_pins(m)
        .filter(|&p| sir.pin(p).role() == Role::In)
        .map(|p| sir.pin_net(p))
        .nth(1);
    !b.is_some_and(|b| through_bufs(sir, b) == q)
}

/// Terminal loads of `n` following buffers (and inverters, which are counted).
fn fanout_terminals(sir: &Sir, n: u32) -> (Vec<u32>, bool) {
    let mut out = Vec::new();
    let mut inv = false;
    let mut stack = vec![n];
    let mut seen = BTreeSet::new();
    while let Some(m) = stack.pop() {
        if !seen.insert(m) {
            continue;
        }
        for &lp in sir.loads(m) {
            let c = sir.pin_cell(lp);
            match sir.cells[c as usize].kind {
                CellKind::Comb(CombOp::Buf) => stack.push(sir.out_net(c)),
                CellKind::Comb(CombOp::Inv) => {
                    inv = true;
                    stack.push(sir.out_net(c));
                }
                _ => out.push(lp),
            }
        }
    }
    out.sort();
    (out, inv)
}

fn walk_chain(sir: &Sir, d: &Domains, first: u32, min: u32) -> Chain {
    let clocks = &d.seq_clocks[first as usize];
    let mut chain = Chain {
        stages: 1,
        s03: false,
        s04: false,
        enable_mid: false,
        scheme: "nff",
        last: first,
    };
    let mut cur = first;
    let mut visited = BTreeSet::from([first]);
    while chain.stages < min.max(2) + 6 {
        let q = sir.net_of(cur, Role::Q);
        if q == NONE {
            break;
        }
        let (terms, inv) = fanout_terminals(sir, q);
        let next: Vec<u32> = terms
            .iter()
            .filter(|&&lp| {
                let p = sir.pin(lp as usize);
                p.role() == Role::D
                    && matches!(
                        sir.cells[sir.pin_cell(lp) as usize].kind,
                        CellKind::Flop { .. }
                    )
                    && &d.seq_clocks[sir.pin_cell(lp) as usize] == clocks
                    && !visited.contains(&sir.pin_cell(lp))
            })
            .map(|&lp| sir.pin_cell(lp))
            .collect();
        if next.len() != 1 {
            break;
        }
        let in_window = chain.stages < min;
        if !in_window && (terms.len() != 1 || inv) {
            break;
        }
        if in_window {
            if terms.len() > 1 {
                chain.s03 = true;
            }
            if inv {
                chain.s04 = true;
            }
        }
        if enable_active(sir, d, cur) && cur != first {
            chain.enable_mid = true;
        }
        cur = next[0];
        visited.insert(cur);
        chain.stages += 1;
    }
    chain.last = cur;
    chain
}

/// Everything needed to report one destination once its rule is known.
struct Emit {
    cell: u32,
    dest: String,
    loc: Loc,
    objs: Vec<String>,
    srcs: Vec<String>,
    first_name: String,
    sdom: String,
    ddom: String,
    /// (source, source clock, dest clock)
    crossing: Vec<(String, String, String)>,
    ndomains: usize,
    min: u32,
    /// Why the logic in front of the first stage cannot glitch, if it has logic.
    glitch_free_logic: Option<&'static str>,
    /// Glitch freedom rests on a checked SAT proof (verdict `SAFE_COMB`).
    comb_proven: bool,
    /// Stable values under which the SAT check found a static hazard.
    hazard: Option<String>,
    /// Scheme rule that classified the first stage.
    rule_idx: usize,
    /// The destination is a declared output port.
    dest_port: bool,
}

/// Conflict budget of the combinational glitch check.
const COMB_BUDGET: u64 = 20_000;

fn emit(
    e: &Emit,
    emitted: &[&'static str],
    scheme: Option<&'static str>,
    stages: u32,
    note: &str,
    out: &mut DestOut,
) {
    let has_sync = emitted.iter().any(|r| {
        matches!(
            *r,
            "CDC-S01" | "CDC-S02" | "CDC-S03" | "CDC-S04" | "CDC-S05" | "CDC-G01" | "CDC-M01"
        )
    });
    let safe = |r: &str| matches!(r, "CDC-S01" | "CDC-S05");
    let verdict = if emitted.iter().any(|r| !safe(r)) {
        "VIOLATION"
    } else if e.comb_proven {
        "SAFE_COMB"
    } else {
        "SAFE_STRUCT"
    };
    let main_rule = emitted
        .iter()
        .copied()
        .find(|r| !safe(r))
        .or_else(|| emitted.first().copied())
        .unwrap_or("CDC-U01");
    let (gid, _) = group_id(&e.first_name, &e.dest, &e.sdom, &e.ddom, main_rule);
    let dest = &e.dest;
    for r in emitted {
        let (g, _) = group_id(&e.first_name, dest, &e.sdom, &e.ddom, r);
        let msg = match *r {
            "CDC-S01" => format!(
                "{} synchronizer ({} stages) recognised at '{}'{}",
                scheme.unwrap_or("nff"),
                stages,
                dest,
                match e.glitch_free_logic {
                    Some(why) => format!("; gating logic is glitch-free ({why})"),
                    None => String::new(),
                }
            ),
            "CDC-S02" => format!(
                "synchronizer at '{}' has {} stage(s); {} required",
                dest, stages, e.min
            ),
            "CDC-S03" => format!("intermediate stage of synchronizer at '{dest}' has extra fanout"),
            "CDC-S04" => format!("logic/inverter between synchronizer stages at '{dest}'"),
            "CDC-S05" => format!(
                "data-hold (MCP/handshake) capture at '{dest}' qualified by synchronized control '{note}'"
            ),
            "CDC-U01" => format!(
                "crossing into '{}' from {} has no synchronizer{}",
                dest,
                e.srcs.join(", "),
                if note.is_empty() {
                    String::new()
                } else {
                    format!("; {note}")
                }
            ),
            "CDC-U02" if note.is_empty() => {
                format!("crossing into latch '{dest}' is not a recognised synchronizer")
            }
            "CDC-U02" => format!("data-hold capture at '{dest}': {note}"),
            "CDC-G01" => match &e.hazard {
                Some(w) => format!(
                    "combinational logic before first synchronizer stage '{dest}' (glitch risk: static hazard when {w}, SAT)"
                ),
                None => format!(
                    "combinational logic before first synchronizer stage '{dest}' (glitch risk)"
                ),
            },
            "CDC-M01" => format!(
                "sources from {} domains converge into '{}'",
                e.ndomains, dest
            ),
            _ => String::new(),
        };
        let diag = if safe(r) {
            Diag::info(r, e.loc, msg)
        } else {
            Diag::error(r, e.loc, msg)
        };
        out.findings.push(Finding {
            diag: diag.with_objects(e.objs.clone()),
            group: Some(g),
            waiver: None,
        });
    }
    if !e.crossing.is_empty() && !emitted.contains(&"CDC-S05") {
        out.capture = Some(e.cell);
    }
    for (s, sclk, dclk) in &e.crossing {
        out.crossings.push(Crossing {
            source: s.clone(),
            dest: dest.clone(),
            source_clock: sclk.clone(),
            dest_clock: dclk.clone(),
            verdict,
            scheme: if has_sync { scheme } else { None },
            stages: if has_sync { stages } else { 0 },
            rule: main_rule,
            group: gid,
            template: match (verdict, scheme) {
                ("VIOLATION", _) | (_, None) => None,
                (_, Some("lib_sync")) => Some(Template::LibSync),
                (_, Some("mcp")) => Some(Template::Rule(e.rule_idx as u16)),
                (_, Some(_)) => Some(Template::Nff(stages)),
            },
            dest_port: e.dest_port,
        });
    }
}

/// Sort the sources of a destination's cone: no-domain inputs and
/// blackboxes are noted, quasi-static crossings reported (CDC-Q01),
/// synchronous paths of different ratio noted (CLK-I02); the asynchronous
/// sources are returned with (source clock, destination clock).
fn classify_sources<'c>(
    ctx: &Ctx,
    cone: &'c Cone,
    dest_clocks: &[u32],
    dest: &str,
    ddom: &str,
    loc_cell: u32,
    out: &mut DestOut,
) -> Vec<(&'c Source, String, String)> {
    let (sir, d) = (ctx.sir, ctx.d);
    let mut crossing_srcs: Vec<(&Source, String, String)> = Vec::new();
    for s in &cone.sources {
        if s.dom == SrcDom::NoDomain {
            out.nodom_ports.push(s.name.clone());
            continue;
        }
        if let SrcDom::Unknown(b) = &s.dom
            && !s.static_decl
        {
            out.bb_cells.push((b.clone(), s.cell));
        }
        let (a, i2) = ctx.relate(&s.dom, dest_clocks);
        match a {
            Some((sclk, dclk)) => {
                if s.static_decl {
                    let (gid, _) = group_id(&s.name, dest, &dom_label(d, &s.dom), ddom, "CDC-Q01");
                    out.findings.push(Finding {
                        diag: Diag::info(
                            "CDC-Q01",
                            sir.cell_loc(loc_cell),
                            format!(
                                "crossing from quasi-static '{}' to '{}' (user assumption)",
                                s.name, dest
                            ),
                        )
                        .with_objects(vec![s.name.clone(), dest.to_string()]),
                        group: Some(gid),
                        waiver: None,
                    });
                    out.crossings.push(Crossing {
                        source: s.name.clone(),
                        dest: dest.to_string(),
                        source_clock: sclk,
                        dest_clock: dclk,
                        verdict: "ASSUMED",
                        scheme: None,
                        stages: 0,
                        rule: "CDC-Q01",
                        group: gid,
                        template: None,
                        dest_port: sir.cells[loc_cell as usize].kind == CellKind::OutPort,
                    });
                } else {
                    crossing_srcs.push((s, sclk, dclk));
                }
            }
            None if i2 => {
                out.findings.push(Finding {
                    diag: Diag::info(
                        "CLK-I02",
                        sir.cell_loc(loc_cell),
                        format!(
                            "data path between synchronous clocks of different ratio: '{}' -> '{}'",
                            s.name, dest
                        ),
                    )
                    .with_objects(vec![s.name.clone(), dest.to_string()]),
                    group: None,
                    waiver: None,
                });
            }
            None => {}
        }
    }
    crossing_srcs
}

/// An output port with a declared domain (`dest_clocks`, the clocks that
/// capture it outside the design) is a destination of its own: a source of
/// an asynchronous domain reaching it through combinational logic is a
/// crossing, and no synchronizer can follow it inside the design (CDC-U01).
/// A port driven from its own domain (a synchronizer's last stage
/// included) is not a crossing.
fn analyze_out_port(
    ctx: &Ctx,
    sc: &mut Scratch,
    port: &str,
    c: u32,
    n: u32,
    dest_clocks: &[u32],
) -> DestOut {
    let (sir, d) = (ctx.sir, ctx.d);
    let mut out = DestOut::default();
    if n == NONE || d.consts[n as usize].is_some() || !ctx.filter_pass(dest_clocks, &[n]) {
        return out;
    }
    let cone = walk_cone(ctx, sc, &[n], dest_clocks);
    if cone.sources.is_empty() {
        return out;
    }
    let ddom = dest_clocks
        .iter()
        .map(|&k| d.clocks[k as usize].name.as_str())
        .collect::<Vec<_>>()
        .join("+");
    let crossing_srcs = classify_sources(ctx, &cone, dest_clocks, port, &ddom, c, &mut out);
    if crossing_srcs.is_empty() {
        return out;
    }
    let mut srcs: Vec<String> = crossing_srcs
        .iter()
        .map(|(s, _, _)| s.name.clone())
        .collect();
    srcs.sort();
    let mut objs = srcs.clone();
    objs.push(port.to_string());
    let first = crossing_srcs[0].0;
    let domains: BTreeSet<&SrcDom> = crossing_srcs.iter().map(|(s, _, _)| &s.dom).collect();
    let e = Emit {
        cell: c,
        dest: port.to_string(),
        loc: sir.cell_loc(c),
        objs,
        srcs,
        first_name: first.name.clone(),
        sdom: dom_label(d, &first.dom),
        ddom: ddom.clone(),
        crossing: crossing_srcs
            .iter()
            .map(|(s, a, b)| (s.name.clone(), a.clone(), b.clone()))
            .collect(),
        ndomains: domains.len(),
        min: 0,
        glitch_free_logic: None,
        comb_proven: false,
        hazard: None,
        rule_idx: usize::MAX,
        dest_port: true,
    };
    let note = format!(
        "output port captured in '{ddom}' outside the design, no synchronizer can follow inside it"
    );
    emit(&e, &["CDC-U01"], None, 0, &note, &mut out);
    // the port is not an element: nothing inside the design is tainted
    out.capture = None;
    out
}

/// INP-W03 for an output port without a declared domain: the domains of
/// the sequential elements, IP pins and inputs with a domain that drive it
/// through combinational logic (quasi-static and no-domain sources left
/// out). Returns the domain labels, sorted.
fn out_port_domains(ctx: &Ctx, n: u32) -> Vec<String> {
    let (sir, d) = (ctx.sir, ctx.d);
    let mut doms: BTreeSet<String> = BTreeSet::new();
    let mut seen: BTreeSet<u32> = BTreeSet::new();
    let mut stack = vec![n];
    let mut ins = Vec::new();
    while let Some(x) = stack.pop() {
        if x == NONE || !seen.insert(x) || d.consts[x as usize].is_some() {
            continue;
        }
        let Some(c) = sir.driver_cell(x) else {
            continue;
        };
        let comb = matches!(
            sir.cells[c as usize].kind,
            CellKind::Comb(_) | CellKind::Icg
        );
        if comb && !d.static_nets.contains(x as usize) {
            comb_inputs(sir, d, c, &mut ins);
            stack.extend(ins.iter().copied());
            continue;
        }
        if comb {
            continue;
        }
        if let Some(s) = ctx.leaf_source(x)
            && !s.static_decl
            && s.dom != SrcDom::NoDomain
        {
            doms.insert(dom_label(d, &s.dom));
        }
    }
    doms.into_iter().collect()
}

fn analyze_dest(ctx: &Ctx, sc: &mut Scratch, c: u32) -> DestOut {
    let sir = ctx.sir;
    let d = ctx.d;
    let mut out = DestOut::default();
    let dest_clocks: Vec<u32> = {
        let mut v: Vec<u32> = d.seq_clocks[c as usize].iter().map(|e| e.0).collect();
        v.sort();
        v.dedup();
        v
    };
    if dest_clocks.is_empty() {
        return out;
    }
    let roots = data_nets(sir, c);
    if roots.is_empty() || !ctx.filter_pass(&dest_clocks, &roots) {
        return out;
    }
    let cone = walk_cone(ctx, sc, &roots, &dest_clocks);
    if cone.sources.is_empty() {
        return out;
    }
    let cell = &sir.cells[c as usize];
    let dest = sir.name_of(cell).to_string();
    let ddom = dest_clocks
        .iter()
        .map(|&k| d.clocks[k as usize].name.as_str())
        .collect::<Vec<_>>()
        .join("+");
    let min = dest_clocks
        .iter()
        .map(|&k| d.min_stages[k as usize])
        .max()
        .unwrap_or(2);

    let crossing_srcs = classify_sources(ctx, &cone, &dest_clocks, &dest, &ddom, c, &mut out);
    if crossing_srcs.is_empty() {
        return out;
    }

    let domains: BTreeSet<&SrcDom> = crossing_srcs.iter().map(|(s, _, _)| &s.dom).collect();
    let m01 = domains.len() >= 2;
    // ternary glitch check: one changing source on a single path cannot glitch
    let mut glitch = cone.logic && !(crossing_srcs.len() == 1 && !cone.multi_x);
    let mut glitch_why = "single path, ternary check";
    let mut comb_proven = false;
    let mut hazard = None;
    if glitch && crossing_srcs.len() == 1 {
        // reconvergent paths of one source: decide static hazards exactly (SAT)
        let src = &crossing_srcs[0].0.name;
        let is_x = |n: u32| {
            ctx.leaf_source(n)
                .is_some_and(|s| !s.static_decl && &s.name == src)
        };
        match q3acdc_mc::glitch_check(sir, d, &roots, &is_x, COMB_BUDGET) {
            q3acdc_mc::CombVerdict::GlitchFree => {
                glitch = false;
                comb_proven = true;
                glitch_why = "no static hazard for any stable input: SAT, DRAT proof checked";
            }
            q3acdc_mc::CombVerdict::Hazard(w) => {
                let mut v: Vec<String> = w
                    .iter()
                    .map(|&(n, b)| format!("{}={}", sir.net_name(n), b as u8))
                    .collect();
                v.sort();
                hazard = Some(v.join(", "));
            }
            q3acdc_mc::CombVerdict::Unknown(_) => {}
        }
    }

    let mut srcs: Vec<String> = crossing_srcs
        .iter()
        .map(|(s, _, _)| s.name.clone())
        .collect();
    srcs.sort();
    let mut objs = srcs.clone();
    objs.push(dest.clone());
    let first = crossing_srcs[0].0;
    let sdom = dom_label(d, &first.dom);
    let e = Emit {
        cell: c,
        dest: dest.clone(),
        loc: sir.cell_loc(c),
        objs,
        srcs,
        first_name: first.name.clone(),
        sdom: sdom.clone(),
        ddom: ddom.clone(),
        crossing: crossing_srcs
            .iter()
            .map(|(s, a, b)| (s.name.clone(), a.clone(), b.clone()))
            .collect(),
        ndomains: domains.len(),
        min,
        glitch_free_logic: (cone.logic && !glitch).then_some(glitch_why),
        comb_proven,
        hazard,
        rule_idx: usize::MAX,
        dest_port: false,
    };
    let sdoms: Vec<String> = domains.iter().map(|sd| dom_label(d, sd)).collect();

    // the scheme rules decide what the first stage is
    let (sch, rule_idx, binds) = sc.matcher.classify_rule(&scheme::tree_of(sir, d, c));
    let mut e = e;
    e.rule_idx = rule_idx;

    // a capture through a destination-domain select of several crossing
    // sources (a memory or register-file read) is a data capture with logic
    // in front: never the first stage of a synchronizer, whatever follows it
    if matches!(sch, Scheme::Nff | Scheme::Hold) && crossing_srcs.len() >= 2 {
        let dn = sir.net_of(c, Role::D);
        if dn != NONE
            && let Some(sels) = mux_read_selects(ctx, dn, &dest_clocks)
        {
            let hold_ctl = (sch == Scheme::Hold).then(|| {
                binds
                    .iter()
                    .find(|b| b.0 == "ctl")
                    .map(|b| b.1)
                    .expect("a hold rule binds @ctl")
            });
            out.read = Some(Read {
                e,
                sels,
                src_cells: crossing_srcs.iter().map(|(s, _, _)| s.cell).collect(),
                src_doms: crossing_srcs
                    .iter()
                    .map(|(s, _, _)| s.dom.clone())
                    .collect(),
                hold_ctl,
                sdoms,
                m01,
            });
            return out;
        }
    }

    // data-hold captures are decided after all destinations are known
    if sch == Scheme::Hold {
        let ctl = binds
            .iter()
            .find(|b| b.0 == "ctl")
            .map(|b| b.1)
            .expect("a hold rule binds @ctl");
        out.pending = Some(Pending { e, ctl, sdoms, m01 });
        return out;
    }

    let (rule, scheme, stages, last): (&'static str, Option<&'static str>, u32, Option<u32>) =
        match sch {
            Scheme::Latch => ("CDC-U02", None, 0, None),
            Scheme::LibSync => {
                let CellKind::Sync { stages } = cell.kind else {
                    unreachable!("lib_sync matches SYNC cells only")
                };
                (
                    if u32::from(stages) >= min {
                        "CDC-S01"
                    } else {
                        "CDC-S02"
                    },
                    Some("lib_sync"),
                    u32::from(stages),
                    Some(c),
                )
            }
            Scheme::Nff => {
                let ch = walk_chain(sir, d, c, min);
                let r = if ch.stages < 2 {
                    "CDC-U01"
                } else if ch.enable_mid {
                    "CDC-U02"
                } else if ch.s04 {
                    "CDC-S04"
                } else if ch.s03 {
                    "CDC-S03"
                } else if ch.stages < min {
                    "CDC-S02"
                } else {
                    "CDC-S01"
                };
                (r, Some(ch.scheme), ch.stages, Some(ch.last))
            }
            Scheme::None | Scheme::Hold => ("CDC-U01", None, 0, None),
        };
    let has_sync = matches!(rule, "CDC-S01" | "CDC-S02" | "CDC-S03" | "CDC-S04");
    if has_sync {
        for (s, _, _) in &crossing_srcs {
            out.reach.push((
                s.name.clone(),
                c,
                (
                    dest.clone(),
                    sir.cell_loc(c),
                    dom_label(d, &s.dom),
                    ddom.clone(),
                ),
            ));
        }
        out.first_stage = Some((c, sdoms.clone()));
        if let Some(l) = last {
            out.tail = Some(Tail {
                cell: l,
                first: c,
                stages,
                rule,
                sdom: sdom.clone(),
                src: first.name.clone(),
                dest: dest.clone(),
                clean: rule == "CDC-S01" && !glitch && !m01 && crossing_srcs.len() == 1,
                src_cell: first.named_cell(sir),
            });
        }
    }
    let mut emitted: Vec<&'static str> = Vec::new();
    let clean = !glitch && !m01 && crossing_srcs.len() == 1;
    if !(rule == "CDC-S01" && !clean) {
        emitted.push(rule);
    }
    if has_sync && glitch {
        emitted.push("CDC-G01");
    }
    if has_sync && m01 {
        emitted.push("CDC-M01");
    }
    emit(&e, &emitted, scheme, stages, "", &mut out);
    out
}

/// A capture through a destination-domain select (memory read), waiting for
/// the synchronized pointers.
struct Read {
    e: Emit,
    /// Selects of the read muxes (destination-domain nets).
    sels: Vec<u32>,
    /// Driving cells of the crossing sources.
    src_cells: Vec<u32>,
    src_doms: Vec<SrcDom>,
    /// Control of a data-hold capture (`if (re) q <= mem[ra]`).
    hold_ctl: Option<u32>,
    sdoms: Vec<String>,
    m01: bool,
}

/// Selects of the muxes in the combinational cone of `root` that pick
/// between crossing values under a select no crossing value reaches (an
/// address of the destination domain). `None` when there is none.
fn mux_read_selects(ctx: &Ctx, root: u32, dest_clocks: &[u32]) -> Option<Vec<u32>> {
    let (sir, d) = (ctx.sir, ctx.d);
    let mut sels = Vec::new();
    let mut stack = vec![root];
    let mut seen = BTreeSet::new();
    let mut ins = Vec::new();
    while let Some(n) = stack.pop() {
        if !seen.insert(n) || d.consts[n as usize].is_some() || d.static_nets.contains(n as usize) {
            continue;
        }
        let Some(c) = sir.driver_cell(n) else {
            continue;
        };
        let kind = sir.cells[c as usize].kind;
        if !matches!(kind, CellKind::Comb(_)) {
            continue;
        }
        if kind == CellKind::Comb(CombOp::Mux2) {
            let s = sir.net_of(c, Role::Sel);
            let data: Vec<u32> = sir
                .cell_pins(c)
                .filter(|&p| sir.pin(p).role() == Role::In)
                .map(|p| sir.pin_net(p))
                .filter(|&x| x != NONE)
                .collect();
            if s != NONE
                && d.consts[s as usize].is_none()
                && !ctx.filter_pass(dest_clocks, &[s])
                && ctx.filter_pass(dest_clocks, &data)
            {
                sels.push(s);
            }
        }
        comb_inputs(sir, d, c, &mut ins);
        stack.extend(ins.iter().copied());
    }
    sels.sort();
    sels.dedup();
    (!sels.is_empty()).then_some(sels)
}

/// Flops driving the combinational cones of `roots` that satisfy `keep`.
fn flop_leaves(sir: &Sir, d: &Domains, roots: &[u32], keep: &dyn Fn(u32) -> bool) -> BTreeSet<u32> {
    let mut out = BTreeSet::new();
    let mut stack = roots.to_vec();
    let mut seen = BTreeSet::new();
    let mut ins = Vec::new();
    while let Some(n) = stack.pop() {
        if n == NONE || !seen.insert(n) || d.consts[n as usize].is_some() {
            continue;
        }
        let Some(c) = sir.driver_cell(n) else {
            continue;
        };
        let kind = sir.cells[c as usize].kind;
        if matches!(kind, CellKind::Comb(_)) {
            comb_inputs(sir, d, c, &mut ins);
            stack.extend(ins.iter().copied());
        } else if matches!(kind, CellKind::Flop { .. }) && keep(c) {
            out.insert(c);
        }
    }
    out
}

/// The memory of a read: every crossing source is a flop of one register
/// (`mem` of `mem[i][j]`) in one source clock domain. (memory, domain).
fn read_memory(sir: &Sir, r: &Read) -> Option<(String, String)> {
    let mut mem: Option<&str> = None;
    for &c in &r.src_cells {
        if c == NONE || !matches!(sir.cells[c as usize].kind, CellKind::Flop { .. }) {
            return None;
        }
        let m = rdc::register_name(sir.cell_name(c));
        if *mem.get_or_insert(m) != m {
            return None;
        }
    }
    let dom = r.src_doms.first()?;
    if r.src_doms.iter().any(|x| x != dom) || !matches!(dom, SrcDom::Clocks(_)) {
        return None;
    }
    Some((mem?.to_string(), r.sdoms.first()?.clone()))
}

/// A gray-coded bus synchronized bit by bit: a FIFO pointer candidate.
struct GrayPtr {
    name: String,
    sdom: String,
    ddom: String,
    /// Source register bits and the flops of their domain feeding them.
    cone: BTreeSet<u32>,
}

/// Flops of domain `dom` (other than the memory itself) that drive the
/// write enable, address or data of memory `mem`'s cells.
fn memory_writers(sir: &Sir, d: &Domains, mem: &str, dom: &str) -> BTreeSet<u32> {
    let roots: Vec<u32> = sir
        .sequential_cells()
        .filter(|&c| rdc::register_name(sir.cell_name(c)) == mem)
        .flat_map(|c| data_nets(sir, c))
        .collect();
    flop_leaves(sir, d, &roots, &|f| {
        clock_label(d, f) == dom && rdc::register_name(sir.cell_name(f)) != mem
    })
}

/// Decide a data-hold capture once the synchronizer map is known.
fn decide_hold(
    sir: &Sir,
    d: &Domains,
    p: &Pending,
    sync_first: &BTreeMap<u32, Vec<String>>,
) -> DestOut {
    let mut out = DestOut::default();
    let key = &d.seq_clocks[p.e.cell as usize];
    let active_high = hold_active_high(sir, p.e.cell, p.ctl);
    match mcp_control(
        sir,
        d,
        p.ctl,
        active_high,
        key,
        sync_first,
        &p.sdoms,
        &p.e.ddom,
    ) {
        Ok((q, depth)) => {
            // the qualifier is `depth` flops after the first stage
            out.hold_latency = Some((p.e.cell, depth + 1));
            let mut em = vec!["CDC-S05"];
            if p.m01 {
                em.push("CDC-M01");
            }
            emit(&p.e, &em, Some("mcp"), 0, &q, &mut out);
        }
        Err(why) => emit(&p.e, &["CDC-U02"], None, 0, &why, &mut out),
    }
    out
}

/// A data-hold capture waiting for the synchronizer map.
struct Pending {
    e: Emit,
    ctl: u32,
    sdoms: Vec<String>,
    m01: bool,
}

/// One synchronized bit of a candidate bus: (index, source cell, source, dest).
/// (bit index, source cell, source name, destination name, destination cell).
type BusBit = (i64, u32, Sym, Sym, u32);

/// A [`Tail`] once merged: names interned.
struct TailS {
    cell: u32,
    first: u32,
    stages: u32,
    rule: &'static str,
    sdom: Sym,
    src: Sym,
    dest: Sym,
    clean: bool,
    src_cell: Option<u32>,
}

/// A [`Receiver`] once merged: (dest, loc, source domain, dest domain).
type ReceiverS = (Sym, Loc, Sym, Sym);

/// Last stage of a recognised synchronizer chain.
#[derive(Clone)]
struct Tail {
    cell: u32,
    first: u32,
    stages: u32,
    rule: &'static str,
    sdom: String,
    src: String,
    dest: String,
    clean: bool,
    src_cell: Option<u32>,
}

/// Clock set of a sequential cell as a domain label (`a+b`), the form
/// `dom_label` gives a source domain.
fn clock_label(d: &Domains, c: u32) -> String {
    let mut v: Vec<u32> = d.seq_clocks[c as usize].iter().map(|e| e.0).collect();
    v.sort();
    v.dedup();
    v.iter()
        .map(|&k| d.clocks[k as usize].name.as_str())
        .collect::<Vec<_>>()
        .join("+")
}

/// Terms that must all hold for `n == want`: the conjuncts of an AND (or of
/// the dual forms NOR, OR with `want = 0`, NAND with `want = 0`), followed
/// through buffers and inverters. A net that does not decompose is a term.
fn conjuncts(sir: &Sir, d: &Domains, n: u32, want: bool, out: &mut Vec<u32>) {
    let mut stack = vec![(n, want)];
    let mut seen = BTreeSet::new();
    while let Some((n, want)) = stack.pop() {
        if !seen.insert((n, want)) {
            continue;
        }
        let Some(c) = sir.driver_cell(n) else {
            out.push(n);
            continue;
        };
        let ins = || {
            sir.cell_pins(c)
                .filter(|&p| sir.pin(p).role() == Role::In)
                .map(|p| sir.pin_net(p))
                .filter(|&x| x != NONE)
                .collect::<Vec<u32>>()
        };
        match (sir.cells[c as usize].kind, want) {
            (CellKind::Comb(CombOp::Buf), w) => stack.extend(ins().into_iter().map(|x| (x, w))),
            (CellKind::Comb(CombOp::Inv), w) => stack.extend(ins().into_iter().map(|x| (x, !w))),
            (CellKind::Comb(CombOp::And), true) | (CellKind::Comb(CombOp::Nand), false) => {
                stack.extend(ins().into_iter().map(|x| (x, true)))
            }
            (CellKind::Comb(CombOp::Or), false) | (CellKind::Comb(CombOp::Nor), true) => {
                stack.extend(ins().into_iter().map(|x| (x, false)))
            }
            _ if d.consts[n as usize].is_some() => {}
            _ => out.push(n),
        }
    }
    out.sort();
    out.dedup();
}

/// Kind of one leaf of a data-hold control.
#[derive(Clone, Debug, PartialEq, Eq)]
enum CtlLeaf {
    /// Destination-domain signal: a flop of the capture's clock, or an input
    /// port / IP output whose declared domain is exactly that clock.
    Dest,
    /// Destination flop fed (through same-domain flops) by a first stage
    /// synchronized from these source domains; `depth` flops after it.
    Qualifier { depth: u32, doms: Vec<String> },
    /// Register of a source domain (`label`), assumed held like the data.
    Held { label: String },
    /// Anything else: rejects the capture.
    Foreign,
}

/// Is `ctl` (a destination-domain control) qualified by a synchronized signal
/// from one of `sdoms`? Returns the synchronizer output that qualifies it
/// (the one nearest to the first stage), or why it is not qualified.
///
/// Leaves of the control's combinational cone:
/// * flops of the capture's clock, and input ports / IP outputs declared in
///   exactly that clock, are destination signals: they can only delay or
///   repeat the capture, which the synchronized qualifier already gates;
/// * a register of a source domain that the qualifier is synchronized from is
///   accepted as one more held source (the scheme already assumes the data is
///   held while the qualifier is active), but only outside the term that
///   gates the capture: some conjunct of the capture condition must depend on
///   the qualifier and on destination signals alone;
/// * anything else (another domain, an asynchronous or undeclared input, an
///   undeclared blackbox output, an undriven net) rejects the capture.
#[allow(clippy::too_many_arguments)]
fn mcp_control(
    sir: &Sir,
    d: &Domains,
    ctl: u32,
    active_high: bool,
    dest_key: &[(u32, bool)],
    sync_first: &BTreeMap<u32, Vec<String>>,
    sdoms: &[String],
    ddom: &str,
) -> Result<(String, u32), String> {
    let ctl_name = sir.net_name(ctl);
    let mut dest_clocks: Vec<u32> = dest_key.iter().map(|e| e.0).collect();
    dest_clocks.sort();
    dest_clocks.dedup();
    let foreign = |leaf: &str| {
        format!("control '{ctl_name}' depends on '{leaf}', which is not in domain '{ddom}'")
    };
    // leaves of the cone of `root`, each classified once
    let mut memo = BTreeMap::new();
    type Memo = BTreeMap<u32, (String, CtlLeaf)>;
    let leaves_of = |memo: &mut Memo, root: u32| -> Result<Vec<u32>, String> {
        let mut stack = vec![root];
        let mut seen = BTreeSet::new();
        let mut leaves = Vec::new();
        let mut ins = Vec::new();
        while let Some(n) = stack.pop() {
            if !seen.insert(n)
                || d.consts[n as usize].is_some()
                || d.static_nets.contains(n as usize)
            {
                continue;
            }
            let Some(c) = sir.driver_cell(n) else {
                return Err(foreign(sir.net_name(n)));
            };
            if matches!(sir.cells[c as usize].kind, CellKind::Comb(_)) {
                comb_inputs(sir, d, c, &mut ins);
                stack.extend(ins.iter().copied());
                continue;
            }
            let (name, kind) = memo
                .entry(n)
                .or_insert_with(|| ctl_leaf(sir, d, n, c, dest_key, &dest_clocks, sync_first));
            if *kind == CtlLeaf::Foreign {
                return Err(foreign(name));
            }
            leaves.push(n);
        }
        leaves.sort();
        Ok(leaves)
    };
    let leaves = leaves_of(&mut memo, ctl)?;
    // qualifiers synchronized from a source domain of this capture
    let quals: Vec<(u32, String, Vec<String>, u32)> = leaves
        .iter()
        .filter_map(|n| match &memo[n] {
            (name, CtlLeaf::Qualifier { depth, doms })
                if doms.iter().any(|x| sdoms.contains(x)) =>
            {
                Some((*depth, name.clone(), doms.clone(), *n))
            }
            _ => None,
        })
        .collect();
    let Some(best) = quals.iter().min_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1))) else {
        return Err(format!(
            "control '{ctl_name}' is not qualified by a signal synchronized from '{}'",
            sdoms.join("', '")
        ));
    };
    let qualifier = best.1.clone();
    let best_depth = best.0;
    let held: Vec<(String, String)> = leaves
        .iter()
        .filter_map(|n| match &memo[n] {
            (name, CtlLeaf::Held { label }) => Some((name.clone(), label.clone())),
            _ => None,
        })
        .collect();
    if held.is_empty() {
        return Ok((qualifier, best_depth));
    }
    // a held register from a domain no qualifier is synchronized from
    if let Some((name, _)) = held
        .iter()
        .find(|(_, l)| !quals.iter().any(|q| q.2.iter().any(|x| x == l)))
    {
        return Err(foreign(name));
    }
    // some conjunct of the capture condition is gated by a qualifier and
    // depends on destination signals only
    let mut terms = Vec::new();
    conjuncts(sir, d, ctl, active_high, &mut terms);
    for t in terms {
        let Ok(tl) = leaves_of(&mut memo, t) else {
            continue;
        };
        let only_dest = tl
            .iter()
            .all(|n| matches!(memo[n].1, CtlLeaf::Dest | CtlLeaf::Qualifier { .. }));
        if let Some(q) = quals
            .iter()
            .filter(|q| tl.contains(&q.3))
            .min_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)))
            && only_dest
        {
            return Ok((q.1.clone(), q.0));
        }
    }
    Err(format!(
        "control '{ctl_name}' depends on source register '{}' ({}) outside the term gated by the synchronized control '{qualifier}'",
        held[0].0, held[0].1
    ))
}

/// Classify one non-combinational leaf `n` (driven by cell `c`) of a
/// data-hold control. Returns its name and kind.
fn ctl_leaf(
    sir: &Sir,
    d: &Domains,
    n: u32,
    c: u32,
    dest_key: &[(u32, bool)],
    dest_clocks: &[u32],
    sync_first: &BTreeMap<u32, Vec<String>>,
) -> (String, CtlLeaf) {
    let k = sir.cells[c as usize].kind;
    let cell_name = sir.name_of(&sir.cells[c as usize]).to_string();
    match k {
        CellKind::InPort => {
            let name = sir
                .ports
                .iter()
                .find(|p| p.1 == c)
                .map(|p| p.0.clone())
                .unwrap_or(cell_name);
            let dest =
                matches!(d.port_domain.get(&c), Some(PortDomain::Clock(k)) if dest_clocks == [*k]);
            return (
                name,
                if dest {
                    CtlLeaf::Dest
                } else {
                    CtlLeaf::Foreign
                },
            );
        }
        CellKind::Blackbox => {
            let dest = d.ip_src.get(&n).is_some_and(|v| {
                let mut v = v.clone();
                v.sort();
                v.dedup();
                v == dest_clocks
            });
            let name = ip::pin_label(sir, c, n);
            return (
                name,
                if dest {
                    CtlLeaf::Dest
                } else {
                    CtlLeaf::Foreign
                },
            );
        }
        _ => {}
    }
    if !k.is_sequential() {
        return (cell_name, CtlLeaf::Foreign);
    }
    if &d.seq_clocks[c as usize] != dest_key {
        // a register of another domain: held source if it is a flop of a
        // single known clock set (checked against the qualifier later)
        if matches!(k, CellKind::Flop { .. }) && !d.seq_clocks[c as usize].is_empty() {
            let label = clock_label(d, c);
            return (cell_name, CtlLeaf::Held { label });
        }
        return (cell_name, CtlLeaf::Foreign);
    }
    if sync_first.contains_key(&c) {
        // first stage used directly: metastable, never a qualifier
        return (cell_name, CtlLeaf::Dest);
    }
    // walk back along same-domain flops to a first stage fed from a source domain
    let mut cur = c;
    for depth in 1..=6 {
        let dn = sir.net_of(cur, Role::D);
        if dn == NONE {
            break;
        }
        let mut m = dn;
        for _ in 0..64 {
            match sir.driver_cell(m) {
                Some(b)
                    if matches!(
                        sir.cells[b as usize].kind,
                        CellKind::Comb(CombOp::Buf | CombOp::Inv)
                    ) =>
                {
                    m = sir.net_of(b, Role::In)
                }
                _ => break,
            }
        }
        let Some(p) = sir.driver_cell(m) else { break };
        if !{ sir.cells[p as usize].kind }.is_sequential() || &d.seq_clocks[p as usize] != dest_key
        {
            break;
        }
        if let Some(doms) = sync_first.get(&p) {
            return (
                cell_name,
                CtlLeaf::Qualifier {
                    depth,
                    doms: doms.clone(),
                },
            );
        }
        cur = p;
    }
    (cell_name, CtlLeaf::Dest)
}

/// Is a bus of synchronized source bits gray-coded by construction? Each bit's
/// register input must be `X[i] ^ X[i+1]` (the MSB `X[msb]`) for one vector X.
fn gray_coded(sir: &Sir, bits: &[(i64, u32)]) -> bool {
    if bits.len() < 2 {
        return false;
    }
    let msb = bits.iter().map(|b| b.0).max().unwrap();
    let lsb = bits.iter().map(|b| b.0).min().unwrap();
    if (msb - lsb + 1) as usize != bits.len() {
        return false;
    }
    let idx = |n: u32| -> Option<(String, i64)> {
        let name = sir.net_name(n);
        let b = base_name(name);
        if b.len() == name.len() {
            return None;
        }
        name[b.len() + 1..name.len() - 1]
            .parse()
            .ok()
            .map(|i| (b.to_string(), i))
    };
    let mut vec_name: Option<String> = None;
    let mut off: Option<i64> = None;
    for &(i, cell) in bits {
        let dn = sir.net_of(cell, Role::D);
        if dn == NONE {
            return false;
        }
        // nearest indexed name through buffers (assignments lower to buffers)
        let named_idx = |mut n: u32| -> Option<(String, i64)> {
            for _ in 0..64 {
                if let Some(x) = idx(n) {
                    return Some(x);
                }
                match sir.driver_cell(n) {
                    Some(b) if { sir.cells[b as usize].kind } == CellKind::Comb(CombOp::Buf) => {
                        n = sir.net_of(b, Role::In)
                    }
                    _ => return None,
                }
            }
            None
        };
        let want = if i == msb { 1 } else { 2 };
        let mut dn = dn;
        let ins: Vec<u32> = if want == 1 {
            vec![dn]
        } else {
            loop {
                match sir.driver_cell(dn) {
                    Some(x) if { sir.cells[x as usize].kind } == CellKind::Comb(CombOp::Xor) => {
                        break sir
                            .cell_pins(x)
                            .filter(|&p| sir.pin(p).role() == Role::In)
                            .map(|p| sir.pin_net(p))
                            .collect();
                    }
                    Some(x)
                        if { sir.cells[x as usize].kind } == CellKind::Comb(CombOp::Buf)
                            && idx(dn).is_none() =>
                    {
                        dn = sir.net_of(x, Role::In)
                    }
                    _ => break vec![dn],
                }
            }
        };
        let mut named: Vec<(String, i64)> = match ins
            .iter()
            .map(|&n| named_idx(n))
            .collect::<Option<Vec<_>>>()
        {
            Some(v) => v,
            None => return false,
        };
        named.sort_by_key(|x| x.1);
        if named.len() != want
            || named
                .iter()
                .any(|x| Some(&x.0) != vec_name.as_ref() && vec_name.is_some())
        {
            return false;
        }
        vec_name.get_or_insert_with(|| named[0].0.clone());
        let o = named[0].1 - i;
        if *off.get_or_insert(o) != o || (want == 2 && named[1].1 != named[0].1 + 1) {
            return false;
        }
    }
    true
}

pub fn analyze(sir: &Sir, d: &Domains, threads: usize) -> CdcResult {
    let mut ctx = Ctx {
        sir,
        d,
        lay: Layout { nc: d.clocks.len() },
        bits: BitRows::default(),
    };
    ctx.phase1();
    let dests: Vec<u32> = sir.sequential_cells().collect();
    let ctx = &ctx;
    let mut res = CdcResult::default();
    // names of the merged per-destination results, stored once
    let mut nm = Interner::default();
    // (source, destination clock set id) -> receivers
    let mut reach: HashMap<(Sym, u32), Vec<ReceiverS>> = HashMap::new();
    let mut nodom: BTreeSet<String> = BTreeSet::new();
    let mut bbs: BTreeMap<String, u32> = BTreeMap::new();
    let mut sync_first: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    let mut tails: Vec<TailS> = Vec::new();
    let mut pending: Vec<Pending> = Vec::new();
    let mut reads: Vec<Read> = Vec::new();
    let mut captures: Vec<u32> = Vec::new();
    // each destination's results are merged in order as soon as they exist
    par_map_sink(
        &dests,
        threads,
        || Scratch {
            matcher: Matcher::new(scheme::builtin()),
            marks: marks::ConeMarks::new(),
        },
        // most destinations yield nothing: keep only a pointer for the rest
        |sc, &c| {
            let o = analyze_dest(ctx, sc, c);
            (!o.is_empty()).then(|| Box::new(o))
        },
        |o| {
            let Some(o) = o else { return };
            let o = *o;
            captures.extend(o.capture);
            res.findings.extend(o.findings);
            res.crossings.extend(o.crossings);
            for (s, cell, r) in o.reach {
                let key = (nm.intern(&s), d.seq_clocks.id(cell as usize));
                let r = (nm.intern(&r.0), r.1, nm.intern(&r.2), nm.intern(&r.3));
                reach.entry(key).or_default().push(r);
            }
            nodom.extend(o.nodom_ports);
            for (b, c) in o.bb_cells {
                bbs.entry(b).or_insert(c);
            }
            if let Some((c, v)) = o.first_stage {
                sync_first.insert(c, v);
            }
            if let Some(t) = o.tail {
                tails.push(TailS {
                    cell: t.cell,
                    first: t.first,
                    stages: t.stages,
                    rule: t.rule,
                    sdom: nm.intern(&t.sdom),
                    src: nm.intern(&t.src),
                    dest: nm.intern(&t.dest),
                    clean: t.clean,
                    src_cell: t.src_cell,
                });
            }
            pending.extend(o.pending);
            reads.extend(o.read);
        },
    );

    // output ports: declared ones are destinations in their domain; once
    // one is declared, an undeclared one driven from a domain is INP-W03
    if !d.out_domain.is_empty() {
        let mut sc = Scratch {
            matcher: Matcher::new(scheme::builtin()),
            marks: marks::ConeMarks::new(),
        };
        for (pname, pc, pn) in &sir.ports {
            if sir.cells[*pc as usize].kind != CellKind::OutPort {
                continue;
            }
            if let Some(ks) = d.out_domain.get(pc) {
                let o = analyze_out_port(ctx, &mut sc, pname, *pc, *pn, ks);
                res.findings.extend(o.findings);
                res.crossings.extend(o.crossings);
                nodom.extend(o.nodom_ports);
                for (b, c) in o.bb_cells {
                    bbs.entry(b).or_insert(c);
                }
                continue;
            }
            // a forwarded clock or a constant is not data
            if d.consts[*pn as usize].is_some()
                || (!d.net_clocks[*pn as usize].is_empty()
                    && sir
                        .driver_cell(*pn)
                        .is_none_or(|c| !sir.cells[c as usize].kind.is_sequential()))
            {
                continue;
            }
            let doms = out_port_domains(ctx, *pn);
            if doms.is_empty() {
                continue;
            }
            res.findings.push(Finding {
                diag: Diag::warning(
                    "INP-W03",
                    sir.cell_loc(*pc),
                    format!(
                        "output port '{pname}' has no domain and is driven from {} ({}) while other outputs are declared",
                        if doms.len() == 1 {
                            "one domain".to_string()
                        } else {
                            format!("{} domains", doms.len())
                        },
                        doms.join(", ")
                    ),
                )
                .with_objects(vec![pname.clone()]),
                group: None,
                waiver: None,
            });
        }
    }

    // gray-coded buses: clean NFF crossings grouped by (source vector, dest vector, domains)
    let mut buses: BTreeMap<(String, String, String), Vec<BusBit>> = BTreeMap::new();
    for t in tails.iter().filter(|t| t.clean) {
        let Some(sc) = t.src_cell else { continue };
        let src = nm.get(t.src);
        let sb = base_name(src);
        if sb.len() == src.len() {
            continue;
        }
        let Ok(i) = src[sb.len() + 1..src.len() - 1].parse::<i64>() else {
            continue;
        };
        buses
            .entry((
                sb.to_string(),
                base_name(nm.get(t.dest)).to_string(),
                nm.get(t.sdom).to_string(),
            ))
            .or_default()
            .push((i, sc, t.src, t.dest, t.first));
    }
    let mut gray_tail: BTreeMap<u32, String> = BTreeMap::new();
    let mut s06: Vec<Finding> = Vec::new();
    let mut gray_ptrs: Vec<GrayPtr> = Vec::new();
    for ((sb, db, sdom), mut v) in buses {
        v.sort_by_key(|x| x.0);
        let bits: Vec<(i64, u32)> = v.iter().map(|x| (x.0, x.1)).collect();
        if bits.len() < 2 {
            continue;
        }
        let gray = gray_coded(sir, &bits);
        // the destination name is that of the first stage
        let dloc = sir.cell_loc(v[0].4);
        res.buses.push(Bus {
            source: sb.clone(),
            dest: db.clone(),
            sdom: sdom.clone(),
            src_cells: bits.iter().map(|b| b.1).collect(),
            loc: dloc,
            gray_structural: gray,
        });
        if !gray {
            continue;
        }
        let gkey = format!("{sb} -> {db}");
        for x in &v {
            if let Some(t) = tails.iter().find(|t| t.src == x.2 && t.dest == x.3) {
                gray_tail.insert(t.cell, gkey.clone());
            }
        }
        let (g, _) = group_id(&sb, &db, &sdom, "", "CDC-S06");
        let loc = sir.cell_loc(v[0].4);
        gray_ptrs.push(GrayPtr {
            name: sb.clone(),
            sdom: sdom.clone(),
            ddom: clock_label(d, v[0].4),
            cone: {
                let roots: Vec<u32> = bits.iter().map(|b| sir.net_of(b.1, Role::D)).collect();
                let lbl = sdom.clone();
                let mut c = flop_leaves(sir, d, &roots, &|f| clock_label(d, f) == lbl);
                c.extend(bits.iter().map(|b| b.1));
                c
            },
        });
        s06.push(Finding {
            diag: Diag::info("CDC-S06", loc, format!("{}-bit bus '{sb}' is gray-coded at the source and synchronized bit-by-bit into '{db}'", v.len())).with_objects(vec![sb.clone(), db.clone()]),
            group: Some(g),
            waiver: None,
        });
    }

    // data-hold (MCP / handshake) captures
    for p in &pending {
        let out = decide_hold(sir, d, p, &sync_first);
        res.hold_latency.extend(out.hold_latency);
        res.findings.extend(out.findings);
        res.crossings.extend(out.crossings);
        captures.extend(out.capture);
    }

    // reads through a destination-domain select: asynchronous FIFOs, or
    // data captures without a synchronizer
    let mut fifo_used = vec![false; d.fifo_decls.len()];
    // (memory, receiver register) -> (group, loc, source domain, dest domain, why, bits)
    type FifoGroup = (Fingerprint, Loc, String, String, String, usize);
    let mut fifo_groups: BTreeMap<(String, String), FifoGroup> = BTreeMap::new();
    let mut mem_writers: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    for r in reads {
        let mut fifo: Option<(String, String, String)> = None;
        if let Some((mem, sl)) = read_memory(sir, &r) {
            let mut declared = false;
            for (k, (g, _)) in d.fifo_decls.iter().enumerate() {
                if glob_match(g, &mem) || glob_match(rdc::register_name(g), &mem) {
                    fifo_used[k] = true;
                    declared = true;
                }
            }
            if declared {
                fifo = Some((mem, sl, "declared by q3_cdc_fifo".to_string()));
            } else {
                let w = mem_writers
                    .entry(mem.clone())
                    .or_insert_with(|| memory_writers(sir, d, &mem, &sl));
                let ddom = r.e.ddom.as_str();
                let rd = flop_leaves(sir, d, &r.sels, &|f| clock_label(d, f) == ddom);
                let wp = gray_ptrs
                    .iter()
                    .find(|g| g.sdom == sl && g.ddom == ddom && !g.cone.is_disjoint(w));
                let rp = gray_ptrs
                    .iter()
                    .find(|g| g.sdom == ddom && g.ddom == sl && !g.cone.is_disjoint(&rd));
                if let (Some(wp), Some(rp)) = (wp, rp) {
                    let why = format!(
                        "write pointer '{}' and read pointer '{}' cross through gray-coded synchronizers",
                        wp.name, rp.name
                    );
                    fifo = Some((mem, sl, why));
                }
            }
        }
        match (fifo, r.hold_ctl) {
            (Some((mem, sl, why)), _) => {
                let dreg = rdc::register_name(&r.e.dest).to_string();
                let (g, _) = group_id(&mem, &dreg, &sl, &r.e.ddom, "CDC-S07");
                fifo_groups
                    .entry((mem, dreg))
                    .or_insert((g, r.e.loc, sl, r.e.ddom.clone(), why, 0))
                    .5 += 1;
                for (src, sclk, dclk) in &r.e.crossing {
                    res.crossings.push(Crossing {
                        source: src.clone(),
                        dest: r.e.dest.clone(),
                        source_clock: sclk.clone(),
                        dest_clock: dclk.clone(),
                        verdict: "SAFE_STRUCT",
                        scheme: Some("fifo"),
                        stages: 0,
                        rule: "CDC-S07",
                        group: g,
                        template: Some(Template::Fifo),
                        dest_port: false,
                    });
                }
            }
            (None, Some(ctl)) => {
                let p = Pending {
                    e: r.e,
                    ctl,
                    sdoms: r.sdoms,
                    m01: r.m01,
                };
                let out = decide_hold(sir, d, &p, &sync_first);
                res.hold_latency.extend(out.hold_latency);
                res.findings.extend(out.findings);
                res.crossings.extend(out.crossings);
                captures.extend(out.capture);
            }
            (None, None) => {
                let mut out = DestOut::default();
                emit(
                    &r.e,
                    &["CDC-U01"],
                    None,
                    0,
                    "read through a destination-domain select (memory or multiplexer), not a synchronizer",
                    &mut out,
                );
                res.findings.extend(out.findings);
                res.crossings.extend(out.crossings);
                captures.extend(out.capture);
            }
        }
    }
    for ((mem, dreg), (g, loc, sl, ddom, why, n)) in fifo_groups {
        res.findings.push(Finding {
            diag: Diag::info(
                "CDC-S07",
                loc,
                format!("asynchronous FIFO: memory '{mem}' written in '{sl}' is read into '{dreg}' in '{ddom}' ({n} bit(s)); {why}"),
            )
            .with_objects(vec![mem, dreg]),
            group: Some(g),
            waiver: None,
        });
    }
    for (k, (g, loc)) in d.fifo_decls.iter().enumerate() {
        if !fifo_used[k] {
            res.findings.push(Finding {
                diag: Diag::warning(
                    "SDC-W01",
                    *loc,
                    format!("q3_cdc_fifo memory '{g}' matches no memory read across clock domains"),
                )
                .with_objects(vec![g.clone()]),
                group: None,
                waiver: None,
            });
        }
    }
    res.findings.extend(s06);
    captures.sort();
    captures.dedup();
    // τ and σ are independent passes: run them side by side when allowed
    let mut tail_ids: Vec<u32> = tails.iter().map(|t| t.cell).collect();
    tail_ids.sort();
    tail_ids.dedup();
    let (tau, reached) = if threads > 1 {
        std::thread::scope(|s| {
            let h = s.spawn(|| taint::reach_sets(sir, d, &tail_ids));
            let t = taint::propagate(sir, d, &captures);
            (t, h.join().expect("reach_sets thread"))
        })
    } else {
        (
            taint::propagate(sir, d, &captures),
            taint::reach_sets(sir, d, &tail_ids),
        )
    };
    res.taint = tau;
    res.chains = tails
        .iter()
        .map(|t| Chain0 {
            first: t.first,
            last: t.cell,
            stages: t.stages,
            rule: t.rule,
        })
        .collect();
    res.chains.sort_by_key(|c| c.first);

    // reconvergence of separately synchronized signals: σ of the taint
    // (synchronizer outputs reaching a data input through logic)
    let tail_cells: BTreeMap<u32, &TailS> = tails.iter().map(|t| (t.cell, t)).collect();
    for (c, ts) in reached {
        if ts.len() < 2 || tail_cells.contains_key(&c) || sync_first.contains_key(&c) {
            continue;
        }
        let gk: BTreeSet<Option<&String>> = ts.iter().map(|t| gray_tail.get(t)).collect();
        if gk.len() == 1 && gk.iter().next().unwrap().is_some() {
            continue; // bits of one gray-coded bus
        }
        let mut objs: Vec<String> = ts
            .iter()
            .map(|&t| sir.name_of(&sir.cells[t as usize]).to_string())
            .collect();
        objs.sort();
        let dest = sir.name_of(&sir.cells[c as usize]).to_string();
        let (g, _) = group_id(
            &objs[0],
            &dest,
            nm.get(tail_cells[ts.iter().next().unwrap()].sdom),
            "",
            "CDC-R01",
        );
        let msg = format!(
            "{} separately synchronized signals ({}) reconverge at '{}'",
            objs.len(),
            objs.join(", "),
            dest
        );
        objs.push(dest);
        res.findings.push(Finding {
            diag: Diag::warning("CDC-R01", sir.cell_loc(c), msg).with_objects(objs),
            group: Some(g),
            waiver: None,
        });
    }

    // in the order of (source name, destination clock set), as before
    let mut reach: Vec<((Sym, u32), Vec<ReceiverS>)> = reach.into_iter().collect();
    let sets = d.seq_clocks.sets();
    reach.sort_by(|a, b| {
        (nm.get(a.0.0), &sets[a.0.1 as usize]).cmp(&(nm.get(b.0.0), &sets[b.0.1 as usize]))
    });
    for ((src, _), v) in reach {
        let src = nm.get(src).to_string();
        let mut v: Vec<Receiver> = v
            .into_iter()
            .map(|r| {
                (
                    nm.get(r.0).to_string(),
                    r.1,
                    nm.get(r.2).to_string(),
                    nm.get(r.3).to_string(),
                )
            })
            .collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v.dedup_by(|a, b| a.0 == b.0);
        if v.len() >= 2 {
            let (g, _) = group_id(&src, &v[0].0, &v[0].2, &v[0].3, "CDC-D01");
            let mut objs = vec![src.clone()];
            objs.extend(v.iter().map(|e| e.0.clone()));
            res.findings.push(Finding {
                diag: Diag::warning("CDC-D01", v[0].1, format!("source '{}' is synchronized by {} receivers in the same destination domain", src, v.len())).with_objects(objs),
                group: Some(g),
                waiver: None,
            });
        }
    }
    for p in nodom {
        res.findings.push(Finding {
            diag: Diag::warning(
                "INP-W01",
                Loc::none(),
                format!("input port '{p}' has no domain and feeds a data cone"),
            )
            .with_objects(vec![p]),
            group: None,
            waiver: None,
        });
    }
    for (b, c) in bbs {
        let loc = sir.cell_loc(c);
        res.findings.push(Finding {
            diag: Diag::warning(
                "NET-W04",
                loc,
                format!("blackbox '{b}' output feeds a data cone (domain unknown)"),
            )
            .with_objects(vec![b]),
            group: None,
            waiver: None,
        });
    }

    // groups
    let mut groups: BTreeMap<Fingerprint, Group> = BTreeMap::new();
    for x in &res.crossings {
        // the key and rule come from the group's first crossing
        groups
            .entry(x.group)
            .or_insert_with(|| Group {
                id: x.group,
                key: format!("{} -> {}", group_name(&x.source), group_name(&x.dest)),
                bits: 0,
                rule: x.rule,
            })
            .bits += 1;
    }
    let mut gv: Vec<Group> = groups.into_values().collect();
    gv.sort_by(|a, b| {
        a.key
            .cmp(&b.key)
            .then(a.rule.cmp(b.rule))
            // fixed-width hex of (u64, u64) orders as the pair itself
            .then(a.id.cmp(&b.id))
    });
    res.groups = gv;
    res.crossings
        .sort_by(|a, b| a.dest.cmp(&b.dest).then(a.source.cmp(&b.source)));
    res
}

/// Differential check of the scheme rules against the hand-written
/// recognizer they replaced: for every sequential cell, the scheme and the
/// hold control must agree. Returns the number of cells compared.
pub fn scheme_oracle_check(sir: &Sir, d: &Domains) -> Result<usize, String> {
    let mut m = Matcher::new(scheme::builtin());
    let mut n = 0;
    for c in sir.sequential_cells() {
        let legacy = match hold_control(sir, d, c) {
            Some(ctl) => (Scheme::Hold, Some(ctl)),
            None => match sir.cells[c as usize].kind {
                CellKind::Latch { .. } => (Scheme::Latch, None),
                CellKind::Sync { .. } => (Scheme::LibSync, None),
                CellKind::Flop { .. } => (Scheme::Nff, None),
                _ => (Scheme::None, None),
            },
        };
        let (sch, binds) = m.classify(&scheme::tree_of(sir, d, c));
        let ctl = binds.iter().find(|b| b.0 == "ctl").map(|b| b.1);
        if (sch, ctl) != legacy {
            return Err(format!(
                "cell '{}': rules say {sch:?} {ctl:?}, recognizer says {:?} {:?}",
                sir.cell_name(c),
                legacy.0,
                legacy.1
            ));
        }
        n += 1;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    #[test]
    fn base_names() {
        assert_eq!(super::base_name("a.b[3]"), "a.b");
        assert_eq!(super::base_name("a.b"), "a.b");
        assert_eq!(super::base_name("a[x]"), "a[x]");
        assert_eq!(super::base_name("a[]"), "a[]");
        // a bus is the word: one trailing index (the bit) is stripped
        assert_eq!(super::base_name("mem[2][5]"), "mem[2]");
        assert_eq!(super::base_name("m[1][2][3]"), "m[1][2]");
    }

    #[test]
    fn register_names_strip_every_trailing_index() {
        use super::rdc::register_name;
        // a vector bit, a memory word bit, a bit of a word of a 3-D memory
        assert_eq!(register_name("r[3]"), "r");
        assert_eq!(register_name("mem[2][5]"), "mem");
        assert_eq!(register_name("m[1][2][3]"), "m");
        assert_eq!(register_name("m[0][1][2][7]"), "m");
        // generate-scope and instance indices before the name stay
        assert_eq!(register_name("g[1].u.m[0][2][3]"), "g[1].u.m");
        assert_eq!(register_name("u[1].q[0]"), "u[1].q");
        assert_eq!(register_name("a[x]"), "a[x]");
    }
}
