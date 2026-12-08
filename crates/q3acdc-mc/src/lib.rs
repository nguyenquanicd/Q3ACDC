//! q3acdc-mc — bounded model checking and k-induction over the S-IR.
//!
//! Multi-clock semantics (sound over-approximation of any clock waveform):
//! every step, each (clock, edge) pair has a free *tick*; a flop loads D when
//! its tick (and enable) is set, otherwise it holds. Asynchronous reset/set
//! inputs act at any step. Ports, latches, blackbox outputs and nets outside
//! the model are free inputs. Proofs are therefore valid for every relative
//! clock frequency and phase; counterexamples may need a check against real
//! clock ratios.
//!
//! Initial state: elements with an asynchronous reset/set start at that value
//! (the design starts after reset); all others are unconstrained.

mod comb;
mod pdr;
pub use comb::{CombVerdict, glitch_check};
pub use pdr::pdr;

use q3acdc_domain::Domains;
use q3acdc_sat::{Lit, SolveResult, Solver};
use q3acdc_sir::{CellKind, CombOp, NONE, Role, Sir};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A flop of the model.
#[derive(Clone, Debug)]
struct Reg {
    q: u32,
    d: u32,
    en: u32,
    /// (net, active_low, value forced)
    async_ctl: Vec<(u32, bool, bool)>,
    tick: usize,
}

/// Transition system: the cone of influence of some nets.
pub struct Ts {
    regs: Vec<Reg>,
    /// Combinational cells in topological order.
    comb: Vec<u32>,
    /// Nets that are free inputs every step.
    inputs: Vec<u32>,
    ticks: usize,
    reg_of_q: HashMap<u32, usize>,
}

fn comb_ins(sir: &Sir, c: u32) -> Vec<u32> {
    sir.cell_pins(c)
        .filter(|&p| matches!(sir.pins[p].role(), Role::In | Role::Sel))
        .map(|p| sir.pins[p].net)
        .collect()
}

impl Ts {
    /// Build the cone of influence of `roots` (nets).
    pub fn coi(sir: &Sir, d: &Domains, roots: &[u32]) -> Ts {
        let mut regs = Vec::new();
        let mut reg_of_q = HashMap::new();
        let mut comb_set = BTreeSet::new();
        let mut inputs = BTreeSet::new();
        let mut ticks: BTreeMap<Vec<(u32, bool)>, usize> = BTreeMap::new();
        let mut seen = BTreeSet::new();
        let mut stack: Vec<u32> = roots.to_vec();
        while let Some(n) = stack.pop() {
            if n == NONE || !seen.insert(n) || d.consts[n as usize].is_some() {
                continue;
            }
            let Some(c) = sir.driver_cell(n) else {
                inputs.insert(n);
                continue;
            };
            match sir.cells[c as usize].kind {
                CellKind::Comb(_) => {
                    comb_set.insert(c);
                    stack.extend(comb_ins(sir, c));
                }
                CellKind::Flop { .. } | CellKind::Sync { .. } if sir.net_of(c, Role::Q) == n => {
                    let key = d.seq_clocks[c as usize].clone();
                    let nt = ticks.len();
                    let tick = *ticks.entry(key).or_insert(nt);
                    let mut async_ctl = Vec::new();
                    for p in sir.cell_pins(c) {
                        let pin = &sir.pins[p];
                        let (low, val) = match pin.role() {
                            Role::Rst { active_low } => (active_low, false),
                            Role::Set { active_low } => (active_low, true),
                            _ => continue,
                        };
                        if pin.net == NONE || d.consts[pin.net as usize] == Some(low) {
                            continue; // tied inactive
                        }
                        async_ctl.push((pin.net, low, val));
                        stack.push(pin.net);
                    }
                    let dn = sir.net_of(c, Role::D);
                    let en = sir.net_of(c, Role::En);
                    stack.push(dn);
                    if en != NONE {
                        stack.push(en);
                    }
                    reg_of_q.insert(n, regs.len());
                    regs.push(Reg {
                        q: n,
                        d: dn,
                        en,
                        async_ctl,
                        tick,
                    });
                }
                _ => {
                    inputs.insert(n);
                }
            }
        }
        // topological order of the combinational cells
        let mut order = Vec::new();
        let mut state: HashMap<u32, u8> = HashMap::new();
        for &c in &comb_set {
            let mut st = vec![(c, false)];
            while let Some((x, post)) = st.pop() {
                if post {
                    state.insert(x, 2);
                    order.push(x);
                    continue;
                }
                if state.contains_key(&x) {
                    continue;
                }
                state.insert(x, 1);
                st.push((x, true));
                for i in comb_ins(sir, x) {
                    if let Some(dc) = sir.driver_cell(i)
                        && comb_set.contains(&dc)
                        && !state.contains_key(&dc)
                    {
                        st.push((dc, false));
                    }
                }
            }
        }
        Ts {
            regs,
            comb: order,
            inputs: inputs.into_iter().collect(),
            ticks: ticks.len(),
            reg_of_q,
        }
    }

    pub fn num_regs(&self) -> usize {
        self.regs.len()
    }

    /// Canonical fingerprint of everything a check of this model reads:
    /// registers, combinational cells (kind, pin roles), inputs, tick keys and
    /// constants, with net ids replaced by their rank among the model's nets.
    /// Ranks keep the relative id order the encoding follows, so equal keys
    /// mean the same computation, whatever else changed in the design.
    pub fn key(
        &self,
        sir: &Sir,
        d: &Domains,
        roots: &[u32],
        params: &str,
    ) -> q3acdc_base::Fingerprint {
        let mut nets: BTreeSet<u32> = roots.iter().copied().collect();
        for r in &self.regs {
            nets.extend([r.q, r.d, r.en]);
            nets.extend(r.async_ctl.iter().map(|a| a.0));
        }
        for &c in &self.comb {
            nets.extend(sir.cell_pins(c).map(|p| sir.pins[p].net));
        }
        nets.extend(self.inputs.iter().copied());
        nets.remove(&NONE);
        let rank: HashMap<u32, usize> = nets.iter().enumerate().map(|(i, &n)| (n, i)).collect();
        let rk = |n: u32| rank.get(&n).map_or("-".to_string(), |r| r.to_string());
        let mut h = q3acdc_base::Hasher128::new();
        h.write_str(params);
        h.write_str(&format!(
            "roots {:?}",
            roots.iter().map(|&n| rk(n)).collect::<Vec<_>>()
        ));
        h.write_str(&format!("ticks {}", self.ticks));
        for r in &self.regs {
            let c = sir
                .driver_cell(r.q)
                .map(|c| format!("{:?}", { sir.cells[c as usize].kind }));
            let clocks = sir
                .driver_cell(r.q)
                .map(|c| format!("{:?}", d.seq_clocks[c as usize]));
            h.write_str(&format!(
                "reg {} {} {} {:?} {} {c:?} {clocks:?}",
                rk(r.q),
                rk(r.d),
                rk(r.en),
                r.async_ctl
                    .iter()
                    .map(|a| (rk(a.0), a.1, a.2))
                    .collect::<Vec<_>>(),
                r.tick
            ));
        }
        for &c in &self.comb {
            let pins: Vec<(String, String)> = sir
                .cell_pins(c)
                .map(|p| (format!("{:?}", sir.pins[p].role()), rk(sir.pins[p].net)))
                .collect();
            h.write_str(&format!("comb {:?} {pins:?}", {
                sir.cells[c as usize].kind
            }));
        }
        h.write_str(&format!(
            "inputs {:?}",
            self.inputs.iter().map(|&n| rk(n)).collect::<Vec<_>>()
        ));
        for &n in &nets {
            if let Some(v) = d.consts[n as usize] {
                h.write_str(&format!("const {} {v}", rk(n)));
            }
        }
        h.finish()
    }
}

/// Cache key of `at_most_one_change` on `q_nets` with these settings.
pub fn at_most_one_change_key(
    sir: &Sir,
    d: &Domains,
    q_nets: &[u32],
    params: &str,
) -> q3acdc_base::Fingerprint {
    Ts::coi(sir, d, q_nets).key(sir, d, q_nets, &format!("amoc {params}"))
}

/// Literal map of one time frame.
struct Frame {
    net: HashMap<u32, Lit>,
    ticks: Vec<Lit>,
}

/// Incremental unrolling of a transition system into a SAT solver.
pub struct Unroll<'a> {
    sir: &'a Sir,
    d: &'a Domains,
    ts: &'a Ts,
    pub solver: Solver,
    frames: Vec<Frame>,
    tlit: Lit,
    /// Every clause given to the solver, for proof certificates.
    log: Vec<Vec<Lit>>,
}

impl<'a> Unroll<'a> {
    pub fn new(sir: &'a Sir, d: &'a Domains, ts: &'a Ts) -> Unroll<'a> {
        let mut solver = Solver::new();
        let t = solver.new_var();
        let tlit = Lit::pos(t);
        solver.add_clause(&[tlit]);
        Unroll {
            sir,
            d,
            ts,
            solver,
            frames: Vec::new(),
            tlit,
            log: vec![vec![tlit]],
        }
    }
    fn add(&mut self, c: &[Lit]) {
        self.log.push(c.to_vec());
        self.solver.add_clause(c);
    }
    /// Every clause so far plus the given unit clauses (an UNSAT query as a
    /// standalone formula).
    pub fn query(&self, units: &[Lit]) -> Cnf {
        let mut clauses = self.log.clone();
        clauses.extend(units.iter().map(|&l| vec![l]));
        Cnf {
            vars: self.solver.num_vars(),
            clauses,
        }
    }
    fn fresh(&mut self) -> Lit {
        Lit::pos(self.solver.new_var())
    }
    fn const_lit(&self, v: bool) -> Lit {
        if v { self.tlit } else { !self.tlit }
    }

    /// Literal of `net` in frame `t` (constants fold to the true literal).
    pub fn lit(&self, t: usize, net: u32) -> Lit {
        if let Some(v) = self.d.consts[net as usize] {
            return self.const_lit(v);
        }
        self.frames[t].net[&net]
    }
    pub fn tick(&self, t: usize, k: usize) -> Lit {
        self.frames[t].ticks[k]
    }
    pub fn frames(&self) -> usize {
        self.frames.len()
    }

    pub fn and_gate(&mut self, ins: &[Lit]) -> Lit {
        let y = self.fresh();
        for &a in ins {
            self.add(&[!y, a]);
        }
        let mut c: Vec<Lit> = ins.iter().map(|&a| !a).collect();
        c.push(y);
        self.add(&c);
        y
    }
    pub fn xor2(&mut self, a: Lit, b: Lit) -> Lit {
        let y = self.fresh();
        self.add(&[!y, a, b]);
        self.add(&[!y, !a, !b]);
        self.add(&[y, !a, b]);
        self.add(&[y, a, !b]);
        y
    }
    fn mux(&mut self, s: Lit, a: Lit, b: Lit) -> Lit {
        // y = s ? b : a
        let y = self.fresh();
        self.add(&[s, !a, y]);
        self.add(&[s, a, !y]);
        self.add(&[!s, !b, y]);
        self.add(&[!s, b, !y]);
        y
    }

    /// Add the next frame. Frame 0 gets the initial-state constraints when `init`.
    pub fn push_frame(&mut self, init: bool) {
        let t = self.frames.len();
        let mut f = Frame {
            net: HashMap::new(),
            ticks: Vec::new(),
        };
        for _ in 0..self.ts.ticks {
            let l = self.fresh();
            f.ticks.push(l);
        }
        for &n in &self.ts.inputs {
            let l = self.fresh();
            f.net.insert(n, l);
        }
        // state: fresh in frame 0, next-state of the previous frame otherwise
        let regs = self.ts.regs.clone();
        for r in &regs {
            let l = if t == 0 {
                self.fresh()
            } else {
                self.next_state(t - 1, r)
            };
            f.net.insert(r.q, l);
        }
        self.frames.push(f);
        // combinational logic of this frame
        let sir = self.sir;
        for &c in &self.ts.comb.clone() {
            let out = sir.out_net(c);
            if out == NONE || self.d.consts[out as usize].is_some() {
                continue;
            }
            let ins: Vec<Lit> = comb_ins(sir, c)
                .into_iter()
                .map(|n| self.lit_or_free(t, n))
                .collect();
            let CellKind::Comb(op) = sir.cells[c as usize].kind else {
                continue;
            };
            let y = match op {
                CombOp::Tie0 => self.const_lit(false),
                CombOp::Tie1 => self.const_lit(true),
                CombOp::Buf => ins[0],
                CombOp::Inv => !ins[0],
                CombOp::And => self.and_gate(&ins),
                CombOp::Nand => !self.and_gate(&ins),
                CombOp::Or => {
                    let n: Vec<Lit> = ins.iter().map(|&a| !a).collect();
                    !self.and_gate(&n)
                }
                CombOp::Nor => {
                    let n: Vec<Lit> = ins.iter().map(|&a| !a).collect();
                    self.and_gate(&n)
                }
                CombOp::Xor | CombOp::Xnor => {
                    let mut acc = ins[0];
                    for &b in &ins[1..] {
                        acc = self.xor2(acc, b);
                    }
                    if op == CombOp::Xnor { !acc } else { acc }
                }
                CombOp::Mux2 => {
                    // pins: In(A), In(B), Sel(S)
                    let (mut a, mut b, mut s) = (None, None, None);
                    for p in sir.cell_pins(c) {
                        let pin = &sir.pins[p];
                        match pin.role() {
                            Role::In if a.is_none() => a = Some(pin.net),
                            Role::In => b = Some(pin.net),
                            Role::Sel => s = Some(pin.net),
                            _ => {}
                        }
                    }
                    let (a, b, s) = (
                        self.lit_or_free(t, a.unwrap()),
                        self.lit_or_free(t, b.unwrap()),
                        self.lit_or_free(t, s.unwrap()),
                    );
                    self.mux(s, a, b)
                }
            };
            self.frames[t].net.insert(out, y);
        }
        if init && t == 0 {
            for r in &regs {
                let q = self.frames[0].net[&r.q];
                // reset value of the first asynchronous control (reset wins over set)
                let rv = r
                    .async_ctl
                    .iter()
                    .find(|x| !x.2)
                    .or(r.async_ctl.first())
                    .map(|x| x.2);
                if let Some(v) = rv {
                    self.add(&[if v { q } else { !q }]);
                }
            }
        }
    }

    fn lit_or_free(&mut self, t: usize, n: u32) -> Lit {
        if let Some(v) = self.d.consts.get(n as usize).copied().flatten() {
            return self.const_lit(v);
        }
        if let Some(&l) = self.frames[t].net.get(&n) {
            return l;
        }
        let l = self.fresh();
        self.frames[t].net.insert(n, l);
        l
    }

    /// Asynchronous control of `r` active in frame `t`: Some(value forced).
    fn async_active(&mut self, t: usize, r: &Reg) -> Vec<(Lit, bool)> {
        r.async_ctl
            .iter()
            .map(|&(n, low, v)| {
                (
                    if low {
                        !self.lit_or_free(t, n)
                    } else {
                        self.lit_or_free(t, n)
                    },
                    v,
                )
            })
            .collect()
    }

    /// Any asynchronous control of the given registers active in frame `t`.
    pub fn any_async(&mut self, t: usize, q_nets: &[u32]) -> Lit {
        let mut acts = Vec::new();
        for q in q_nets {
            if let Some(&ri) = self.ts.reg_of_q.get(q) {
                let r = self.ts.regs[ri].clone();
                acts.extend(self.async_active(t, &r).into_iter().map(|x| x.0));
            }
        }
        if acts.is_empty() {
            return self.const_lit(false);
        }
        let n: Vec<Lit> = acts.iter().map(|&a| !a).collect();
        !self.and_gate(&n)
    }

    fn next_state(&mut self, t: usize, r: &Reg) -> Lit {
        let q = self.frames[t].net[&r.q];
        let d = self.lit_or_free(t, r.d);
        let mut load = self.frames[t].ticks[r.tick];
        if r.en != NONE {
            let e = self.lit_or_free(t, r.en);
            load = self.and_gate(&[load, e]);
        }
        let mut nxt = self.mux(load, q, d);
        // asynchronous controls override (set first, reset last so reset wins)
        let acts = self.async_active(t, r);
        for (a, v) in acts
            .iter()
            .filter(|x| x.1)
            .chain(acts.iter().filter(|x| !x.1))
        {
            nxt = self.mux(*a, nxt, self.const_lit(*v));
        }
        nxt
    }

    /// Clauses forcing two frames to differ on the model state (simple path).
    pub fn distinct(&mut self, a: usize, b: usize) {
        let regs: Vec<u32> = self.ts.regs.iter().map(|r| r.q).collect();
        let mut diffs = Vec::new();
        for q in regs {
            let (x, y) = (self.frames[a].net[&q], self.frames[b].net[&q]);
            diffs.push(self.xor2(x, y));
        }
        self.add(&diffs);
    }
}

/// A standalone UNSAT query: a proof obligation behind a `Proven` verdict.
#[derive(Clone, Debug)]
pub struct Cnf {
    pub vars: u32,
    pub clauses: Vec<Vec<Lit>>,
}

impl Cnf {
    pub fn dimacs(&self) -> String {
        let mut s = format!("p cnf {} {}\n", self.vars, self.clauses.len());
        for c in &self.clauses {
            for l in c {
                s.push_str(&l.dimacs().to_string());
                s.push(' ');
            }
            s.push_str("0\n");
        }
        s
    }
}

/// Result of a check, with the UNSAT queries a proof rests on (the BMC base
/// cases and the induction step) when it is `Proven`.
#[derive(Clone, Debug)]
pub struct Outcome {
    pub verdict: Verdict,
    pub obligations: Vec<Cnf>,
    /// "k-induction" or "PDR"
    pub engine: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Holds in every reachable state (k-induction depth).
    Proven(usize),
    /// Violated at this step from the initial state.
    Cex(usize),
    /// Neither proven nor refuted within the bound.
    Unknown(usize),
}

/// Per-step property over frames t and t+1: build the "bad" literal of step t.
pub type BadFn<'f> = dyn FnMut(&mut Unroll, usize) -> Lit + 'f;

/// Check a safety property whose violation at step t is `bad(u, t)` (frames t
/// and t+1 are available) by BMC then k-induction, up to depth `kmax`.
pub fn check(
    sir: &Sir,
    d: &Domains,
    ts: &Ts,
    bad: &mut BadFn,
    kmax: usize,
    budget: u64,
) -> Outcome {
    let done = |verdict, obligations| Outcome {
        verdict,
        obligations,
        engine: "k-induction",
    };
    let mut obligations = Vec::new();
    // base: BMC from the initial state
    let mut base = Unroll::new(sir, d, ts);
    base.solver.set_conflict_budget(Some(budget));
    base.push_frame(true);
    // induction: free start, simple path
    let mut step = Unroll::new(sir, d, ts);
    step.solver.set_conflict_budget(Some(budget));
    step.push_frame(false);
    for k in 0..=kmax {
        base.push_frame(false);
        let b = bad(&mut base, k);
        match base.solver.solve_with(&[b]) {
            SolveResult::Sat => return done(Verdict::Cex(k), Vec::new()),
            SolveResult::Unknown => return done(Verdict::Unknown(k), Vec::new()),
            SolveResult::Unsat => {
                obligations.push(base.query(&[b]));
                base.add(&[!b]);
            }
        };
        // step: P holds at 0..k-1 (asserted), violated at k
        step.push_frame(false);
        let sb = bad(&mut step, k);
        // states 0..k+1 pairwise distinct (earlier pairs were added before)
        for i in 0..=k {
            step.distinct(i, k + 1);
        }
        match step.solver.solve_with(&[sb]) {
            SolveResult::Unsat => {
                obligations.push(step.query(&[sb]));
                return done(Verdict::Proven(k + 1), obligations);
            }
            SolveResult::Unknown => return done(Verdict::Unknown(k), Vec::new()),
            SolveResult::Sat => {}
        }
        step.add(&[!sb]);
    }
    done(Verdict::Unknown(kmax), Vec::new())
}

/// Re-solve every obligation in a fresh solver with DRAT output and check each
/// proof with the independent checker. `Err` names the first failure.
pub fn certify(obligations: &[Cnf]) -> Result<(), String> {
    drat_proofs(obligations).map(|_| ())
}

/// Like [`certify`], returning the checked DRAT proof of each obligation, so
/// that it can be written out and checked again by `q3acdc-check`.
pub fn drat_proofs(obligations: &[Cnf]) -> Result<Vec<String>, String> {
    #[derive(Clone, Default)]
    struct Buf(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Buf {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .map_err(|_| std::io::Error::other("poisoned"))?
                .extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut proofs = Vec::new();
    for (i, cnf) in obligations.iter().enumerate() {
        let buf = Buf::default();
        let mut s = Solver::new();
        s.set_proof(Box::new(buf.clone()));
        while s.num_vars() < cnf.vars {
            s.new_var();
        }
        for c in &cnf.clauses {
            s.add_clause(c);
        }
        let r = s.solve();
        s.flush_proof();
        drop(s);
        if r != SolveResult::Unsat {
            return Err(format!(
                "obligation {} is not UNSAT when re-solved ({r:?})",
                i + 1
            ));
        }
        let proof = buf
            .0
            .lock()
            .map(|v| String::from_utf8_lossy(&v).into_owned())
            .unwrap_or_default();
        if let q3acdc_check::Verdict::Failed(why) = q3acdc_check::check(&cnf.dimacs(), &proof) {
            return Err(format!("obligation {}: {why}", i + 1));
        }
        proofs.push(proof);
    }
    Ok(proofs)
}

/// Bad-state literal of the coherency property at step t: two or more bits
/// of `q` change while no asynchronous control is active.
fn two_bits_change(q: Vec<u32>) -> impl FnMut(&mut Unroll, usize) -> Lit {
    move |u: &mut Unroll, t: usize| -> Lit {
        let diffs: Vec<Lit> = q
            .iter()
            .map(|&n| {
                let (a, b) = (u.lit(t, n), u.lit(t + 1, n));
                u.xor2(a, b)
            })
            .collect();
        let rst = u.any_async(t, &q);
        // two_or_more <-> OR_{i<j} (d_i & d_j)
        let mut pairs = Vec::new();
        for i in 0..diffs.len() {
            for j in i + 1..diffs.len() {
                pairs.push(u.and_gate(&[diffs[i], diffs[j]]));
            }
        }
        let n: Vec<Lit> = pairs.iter().map(|&p| !p).collect();
        let two = !u.and_gate(&n);
        u.and_gate(&[two, !rst])
    }
}

/// A counterexample: the value of each signal at every frame (frame 0 is
/// the reset state).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trace {
    /// Frames in the trace (the violating step and the one after it included).
    pub frames: usize,
    /// (net, value per frame): the property's registers first, then the
    /// other registers of the cone, then its free inputs.
    pub signals: Vec<(u32, Vec<bool>)>,
}

/// Replay the counterexample of `at_most_one_change` found at step `t` (a
/// `Verdict::Cex(t)`) and read its trace from the SAT model. The same clauses
/// as the BMC in `check` are built, so the result is deterministic.
pub fn at_most_one_change_trace(
    sir: &Sir,
    d: &Domains,
    q_nets: &[u32],
    t: usize,
    budget: u64,
) -> Option<Trace> {
    let ts = Ts::coi(sir, d, q_nets);
    if q_nets.iter().any(|q| !ts.reg_of_q.contains_key(q)) {
        return None;
    }
    let mut bad = two_bits_change(q_nets.to_vec());
    let mut u = Unroll::new(sir, d, &ts);
    u.solver.set_conflict_budget(Some(budget));
    u.push_frame(true);
    let mut last = None;
    for k in 0..=t {
        u.push_frame(false);
        let b = bad(&mut u, k);
        if k < t {
            u.add(&[!b]);
        }
        last = Some(b);
    }
    if u.solver.solve_with(&[last?]) != SolveResult::Sat {
        return None;
    }
    let mut nets: Vec<u32> = q_nets.to_vec();
    for r in &ts.regs {
        if !nets.contains(&r.q) {
            nets.push(r.q);
        }
    }
    for &n in &ts.inputs {
        if !nets.contains(&n) && d.consts[n as usize].is_none() {
            nets.push(n);
        }
    }
    let frames = u.frames();
    let signals = nets
        .into_iter()
        .map(|n| {
            let v = (0..frames)
                .map(|f| u.solver.model_value(u.lit(f, n)))
                .collect();
            (n, v)
        })
        .collect();
    Some(Trace { frames, signals })
}

/// "At most one bit of `q_nets` changes per step, outside asynchronous control":
/// the coherency property of a bus synchronized bit by bit (gray coding).
pub fn at_most_one_change(
    sir: &Sir,
    d: &Domains,
    q_nets: &[u32],
    kmax: usize,
    budget: u64,
) -> Outcome {
    let ts = Ts::coi(sir, d, q_nets);
    if q_nets.iter().any(|q| !ts.reg_of_q.contains_key(q)) {
        return Outcome {
            verdict: Verdict::Unknown(0),
            obligations: Vec::new(),
            engine: "k-induction",
        };
    }
    let mut bad = two_bits_change(q_nets.to_vec());
    let out = check(sir, d, &ts, &mut bad, kmax, budget);
    if let Verdict::Unknown(_) = out.verdict {
        // not k-inductive within the bound: look for an invariant
        return pdr(sir, d, &ts, &mut bad, budget);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn certify_accepts_unsat_and_rejects_sat_obligations() {
        let (a, b) = (Lit::pos(0), Lit::pos(1));
        let unsat = Cnf {
            vars: 2,
            clauses: vec![vec![a, b], vec![a, !b], vec![!a, b], vec![!a, !b]],
        };
        assert_eq!(certify(std::slice::from_ref(&unsat)), Ok(()));
        let sat = Cnf {
            vars: 2,
            clauses: vec![vec![a, b]],
        };
        assert!(
            certify(&[unsat, sat])
                .unwrap_err()
                .starts_with("obligation 2")
        );
    }
}
