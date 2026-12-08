//! Property-directed reachability (IC3/PDR) over the same multi-clock model
//! as the k-induction engine. It finds inductive invariants that k-induction
//! would need a very deep unrolling for (e.g. a counter that never reaches a
//! value guarding a bad transition).
//!
//! One solver holds a two-frame unrolling (state, inputs, next state). Frame
//! `F_i` (i ≥ 1) is the set of blocked cubes stored at levels ≥ i, each clause
//! guarded by an activation literal; `F_0` is the initial state. A proof yields
//! an invariant that is re-checked as three kinds of standalone UNSAT queries
//! (initiation, consecution, safety) for DRAT certification.

use super::{BadFn, Cnf, Outcome, Reg, Ts, Unroll, Verdict};
use q3acdc_domain::Domains;
use q3acdc_sat::{Lit, SolveResult};
use q3acdc_sir::Sir;

/// A conjunction of register values (register index, value).
type Cube = Vec<(usize, bool)>;

const MAX_FRAMES: usize = 200;
const MAX_QUERIES: usize = 200_000;

enum Q {
    Sat,
    Unsat,
}

struct Unk;

/// Initial value of a register: its asynchronous reset/set value, if any.
fn init_value(r: &Reg) -> Option<bool> {
    r.async_ctl
        .iter()
        .find(|x| !x.2)
        .or(r.async_ctl.first())
        .map(|x| x.2)
}

struct Pdr<'a> {
    u: Unroll<'a>,
    bad: Lit,
    x: Vec<Lit>,
    xn: Vec<Lit>,
    /// free literals of the step (frame-0 inputs and clock ticks)
    ins: Vec<Lit>,
    init: Vec<Option<bool>>,
    act_init: Lit,
    acts: Vec<Lit>,
    levels: Vec<Vec<Cube>>,
    queries: usize,
}

impl Pdr<'_> {
    fn solve(&mut self, asm: &[Lit]) -> Result<Q, Unk> {
        self.queries += 1;
        if self.queries > MAX_QUERIES {
            return Err(Unk);
        }
        match self.u.solver.solve_with(asm) {
            SolveResult::Sat => Ok(Q::Sat),
            SolveResult::Unsat => Ok(Q::Unsat),
            SolveResult::Unknown => Err(Unk),
        }
    }
    /// Assumptions selecting frame `F_i`.
    fn frame(&self, i: usize) -> Vec<Lit> {
        if i == 0 {
            vec![self.act_init]
        } else {
            self.acts[i..].to_vec()
        }
    }
    fn lits(&self, c: &Cube, next: bool) -> Vec<Lit> {
        let v = if next { &self.xn } else { &self.x };
        c.iter()
            .map(|&(r, b)| if b { v[r] } else { !v[r] })
            .collect()
    }
    fn model_cube(&self) -> Cube {
        (0..self.x.len())
            .map(|r| (r, self.u.solver.model_value(self.x[r])))
            .collect()
    }
    /// Shrink the model's state cube to the literals that, with the model's
    /// inputs, still force `goal` false under assumption `not_goal` (SAT-based
    /// lifting): every state of the result has the same successor behaviour.
    fn lift(&mut self, not_goal: Lit) -> Result<Cube, Unk> {
        let full = self.model_cube();
        let ins: Vec<Lit> = self
            .ins
            .iter()
            .map(|&l| if self.u.solver.model_value(l) { l } else { !l })
            .collect();
        let st = self.lits(&full, false);
        let mut asm = st.clone();
        asm.extend(ins);
        asm.push(not_goal);
        Ok(match self.solve(&asm)? {
            Q::Unsat => {
                let conf = self.u.solver.final_conflict().to_vec();
                full.iter()
                    .zip(&st)
                    .filter(|(_, l)| conf.contains(&!**l))
                    .map(|(x, _)| *x)
                    .collect()
            }
            Q::Sat => full,
        })
    }
    /// Intersects the initial state (which is itself a cube).
    fn in_init(&self, c: &Cube) -> bool {
        c.iter().all(|&(r, b)| self.init[r] != Some(!b))
    }
    /// Is `c` blocked by a stored cube at level ≥ i (syntactic subsumption)?
    fn subsumed(&self, c: &Cube, i: usize) -> bool {
        self.levels[i..]
            .iter()
            .flatten()
            .any(|g| g.iter().all(|l| c.contains(l)))
    }
    /// F_{i-1} ∧ ¬c ∧ T ∧ c': Ok(Err(pred)) when satisfiable, Ok(Ok(core)) with
    /// the part of `c` the refutation used otherwise.
    fn rel_ind(&mut self, c: &Cube, i: usize) -> Result<Result<Cube, Cube>, Unk> {
        let tmp = self.u.fresh();
        let mut cl: Vec<Lit> = self.lits(c, false).iter().map(|&l| !l).collect();
        cl.push(!tmp);
        self.u.solver.add_clause(&cl); // temporary: not part of any certificate
        let mut asm = self.frame(i - 1);
        asm.push(tmp);
        let next = self.lits(c, true);
        asm.extend(&next);
        let r = self.solve(&asm);
        let out = match r {
            Err(Unk) => Err(Unk),
            Ok(Q::Sat) => {
                // lift: every state of the predecessor cube steps into c
                let g = self.u.fresh();
                let mut cl: Vec<Lit> = next.iter().map(|&l| !l).collect();
                cl.push(!g);
                self.u.solver.add_clause(&cl);
                let p = self.lift(g);
                self.u.solver.add_clause(&[!g]);
                match p {
                    Ok(p) => Ok(Err(p)),
                    Err(Unk) => Err(Unk),
                }
            }
            Ok(Q::Unsat) => {
                let conf = self.u.solver.final_conflict().to_vec();
                let core: Cube = c
                    .iter()
                    .zip(&next)
                    .filter(|(_, l)| conf.contains(&!**l))
                    .map(|(x, _)| *x)
                    .collect();
                Ok(Ok(core))
            }
        };
        self.u.solver.add_clause(&[!tmp]);
        out
    }
    /// Shrink a blocked cube, keeping it disjoint from the initial state.
    fn generalize(&mut self, full: &Cube, core: Cube, i: usize) -> Result<Cube, Unk> {
        let fix = |me: &Self, mut g: Cube| -> Cube {
            if me.in_init(&g)
                && let Some(&l) = full.iter().find(|&&(r, b)| me.init[r] == Some(!b))
            {
                g.push(l);
                g.sort_unstable();
            }
            g
        };
        let mut g = fix(self, if core.is_empty() { full.clone() } else { core });
        let mut k = 0;
        while k < g.len() && g.len() > 1 {
            let mut cand = g.clone();
            cand.remove(k);
            if self.in_init(&cand) {
                k += 1;
                continue;
            }
            match self.rel_ind(&cand, i)? {
                Ok(core) => {
                    let core = if core.is_empty() { cand } else { core };
                    let core = fix(self, core);
                    if self.in_init(&core) {
                        k += 1;
                    } else {
                        g = core;
                    }
                }
                Err(_) => k += 1,
            }
        }
        Ok(g)
    }
    fn add_blocked(&mut self, g: Cube, i: usize) {
        let mut cl: Vec<Lit> = self.lits(&g, false).iter().map(|&l| !l).collect();
        cl.push(!self.acts[i]);
        self.u.solver.add_clause(&cl);
        self.levels[i].push(g);
    }
    /// Block a bad cube at level k. Ok(Some(depth)) is a counterexample.
    fn block(&mut self, cube: Cube, k: usize) -> Result<Option<usize>, Unk> {
        // obligations: (level, cube, distance to the bad state)
        let mut q: Vec<(usize, Cube, usize)> = vec![(k, cube, 0)];
        while let Some(pos) = (0..q.len()).min_by_key(|&j| (q[j].0, std::cmp::Reverse(q[j].2))) {
            let (i, s, dist) = q.swap_remove(pos);
            if i == 0 || self.in_init(&s) {
                return Ok(Some(dist));
            }
            if self.subsumed(&s, i) {
                continue;
            }
            match self.rel_ind(&s, i)? {
                Err(pred) => {
                    q.push((i, s, dist));
                    q.push((i - 1, pred, dist + 1));
                }
                Ok(core) => {
                    let g = self.generalize(&s, core, i)?;
                    let mut lvl = i;
                    while lvl < k {
                        match self.rel_ind(&g, lvl + 1)? {
                            Ok(_) => lvl += 1,
                            Err(_) => break,
                        }
                    }
                    self.add_blocked(g, lvl);
                    if lvl < k {
                        q.push((lvl + 1, s, dist));
                    }
                }
            }
        }
        Ok(None)
    }
    fn new_level(&mut self) {
        let a = self.u.fresh();
        self.acts.push(a);
        self.levels.push(Vec::new());
    }
    /// Push clauses forward; Some(i) when level i empties (F_i = F_{i+1}).
    fn propagate(&mut self, k: usize) -> Result<Option<usize>, Unk> {
        for i in 1..k {
            let cubes = std::mem::take(&mut self.levels[i]);
            for g in cubes {
                let mut asm = self.frame(i);
                asm.extend(self.lits(&g, true));
                match self.solve(&asm)? {
                    Q::Unsat => self.add_blocked(g, i + 1),
                    Q::Sat => self.levels[i].push(g),
                }
            }
            if self.levels[i].is_empty() {
                return Ok(Some(i));
            }
        }
        Ok(None)
    }
}

/// Run PDR for the property `bad` (frames 0 and 1 of the step).
pub fn pdr(sir: &Sir, d: &Domains, ts: &Ts, bad: &mut BadFn, budget: u64) -> Outcome {
    let unknown = |k| Outcome {
        verdict: Verdict::Unknown(k),
        obligations: Vec::new(),
        engine: "PDR",
    };
    let mut u = Unroll::new(sir, d, ts);
    u.solver.set_conflict_budget(Some(budget));
    u.push_frame(false);
    u.push_frame(false);
    let b = bad(&mut u, 0);
    let x: Vec<Lit> = ts.regs.iter().map(|r| u.lit(0, r.q)).collect();
    let xn: Vec<Lit> = ts.regs.iter().map(|r| u.lit(1, r.q)).collect();
    let init: Vec<Option<bool>> = ts.regs.iter().map(init_value).collect();
    let mut ins: Vec<Lit> = (0..ts.ticks).map(|k| u.tick(0, k)).collect();
    let comb_out: std::collections::HashSet<u32> =
        ts.comb.iter().map(|&c| sir.out_net(c)).collect();
    let mut free: Vec<(u32, Lit)> = u.frames[0]
        .net
        .iter()
        .filter(|(n, _)| !ts.reg_of_q.contains_key(n) && !comb_out.contains(n))
        .map(|(&n, &l)| (n, l))
        .collect();
    free.sort_unstable_by_key(|x| x.0);
    ins.extend(free.into_iter().map(|x| x.1));
    let act_init = u.fresh();
    for (r, v) in init.iter().enumerate() {
        if let Some(v) = *v {
            let l = if v { x[r] } else { !x[r] };
            u.solver.add_clause(&[!act_init, l]);
        }
    }
    let mut p = Pdr {
        u,
        bad: b,
        x,
        xn,
        ins,
        init,
        act_init,
        acts: Vec::new(),
        levels: Vec::new(),
        queries: 0,
    };
    // level 0 is the initial state; levels[0] stays empty
    p.new_level();
    match p.solve(&[p.act_init, p.bad]) {
        Err(Unk) => return unknown(0),
        Ok(Q::Sat) => {
            return Outcome {
                verdict: Verdict::Cex(0),
                obligations: Vec::new(),
                engine: "PDR",
            };
        }
        Ok(Q::Unsat) => {}
    }
    p.new_level();
    let mut k = 1;
    loop {
        // block every bad state of F_k
        loop {
            let mut asm = p.frame(k);
            asm.push(p.bad);
            match p.solve(&asm) {
                Err(Unk) => return unknown(k),
                Ok(Q::Unsat) => break,
                Ok(Q::Sat) => {
                    let Ok(c) = p.lift(!p.bad) else {
                        return unknown(k);
                    };
                    match p.block(c, k) {
                        Err(Unk) => return unknown(k),
                        Ok(Some(dist)) => {
                            // replay with plain BMC from reset before reporting
                            if !bmc_hits(sir, d, ts, bad, dist, budget) {
                                return unknown(k);
                            }
                            return Outcome {
                                verdict: Verdict::Cex(dist),
                                obligations: Vec::new(),
                                engine: "PDR",
                            };
                        }
                        Ok(None) => {}
                    }
                }
            }
        }
        p.new_level();
        match p.propagate(k + 1) {
            Err(Unk) => return unknown(k),
            Ok(Some(i)) => {
                let inv: Vec<Cube> = p.levels[i + 1..].iter().flatten().cloned().collect();
                let obligations = certificate(sir, d, ts, bad, &inv);
                return Outcome {
                    verdict: Verdict::Proven(k),
                    obligations,
                    engine: "PDR",
                };
            }
            Ok(None) => {}
        }
        k += 1;
        if k > MAX_FRAMES {
            return unknown(k);
        }
    }
}

/// BMC from the initial state: can `bad` hold at step `t`?
fn bmc_hits(sir: &Sir, d: &Domains, ts: &Ts, bad: &mut BadFn, t: usize, budget: u64) -> bool {
    let mut u = Unroll::new(sir, d, ts);
    u.solver.set_conflict_budget(Some(budget.saturating_mul(4)));
    u.push_frame(true);
    for _ in 0..=t {
        u.push_frame(false);
    }
    let b = bad(&mut u, t);
    u.solver.solve_with(&[b]) == SolveResult::Sat
}

/// Standalone UNSAT queries showing that the conjunction of the clauses ¬g
/// (g ∈ inv) is an inductive invariant that excludes the bad states.
fn certificate(sir: &Sir, d: &Domains, ts: &Ts, bad: &mut BadFn, inv: &[Cube]) -> Vec<Cnf> {
    let lit = |u: &Unroll, t: usize, &(r, b): &(usize, bool)| {
        let l = u.lit(t, ts.regs[r].q);
        if b { l } else { !l }
    };
    let mut out = Vec::new();
    // initiation: Init ∧ g is UNSAT for every cube
    for g in inv {
        let mut u = Unroll::new(sir, d, ts);
        u.push_frame(true);
        let units: Vec<Lit> = g.iter().map(|x| lit(&u, 0, x)).collect();
        out.push(u.query(&units));
    }
    // consecution and safety over Inv ∧ T
    let two = |bad: &mut BadFn| {
        let mut u = Unroll::new(sir, d, ts);
        u.push_frame(false);
        u.push_frame(false);
        let b = bad(&mut u, 0);
        for g in inv {
            let cl: Vec<Lit> = g.iter().map(|x| !lit(&u, 0, x)).collect();
            u.add(&cl);
        }
        (u, b)
    };
    for g in inv {
        let (u, _) = two(bad);
        let units: Vec<Lit> = g.iter().map(|x| lit(&u, 1, x)).collect();
        out.push(u.query(&units));
    }
    let (u, b) = two(bad);
    out.push(u.query(&[b]));
    out
}
