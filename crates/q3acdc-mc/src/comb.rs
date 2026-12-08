//! Combinational glitch check (verdict `SAFE_COMB`).
//!
//! One crossing source `x` changes; every other leaf of the cone in front of
//! a synchronizer is stable (destination-domain signals settle before the
//! sampling edge, constants and quasi-static nets do not move). A static
//! hazard is possible exactly when, for some value of the stable leaves, the
//! output is the same for `x = 0` and `x = 1` but ternary (Eichelberger)
//! simulation with `x = X` gives X at the output. Gates are simulated as
//! written, and a multiplexer as its AND-OR gate structure (no consensus
//! term), so the check is conservative.
//!
//! Encoding per cone net: `b0`, `b1` (binary value for x = 0 and x = 1) and
//! the dual-rail ternary pair `t1` ("can be 1"), `t0` ("can be 0"). The query
//! is `b0 = b1 ∧ t0 ∧ t1` at some root. UNSAT means no static hazard under
//! any stable assignment; the proof is re-solved with DRAT output and checked
//! by `q3acdc-check`.

use crate::{Cnf, certify};
use q3acdc_domain::Domains;
use q3acdc_sat::{Lit, SolveResult, Solver};
use q3acdc_sir::{CellKind, CombOp, NONE, Role, Sir};
use std::collections::HashMap;

/// Cones larger than this are left to the structural check.
const MAX_CELLS: usize = 4000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CombVerdict {
    /// No static hazard; the UNSAT proof was checked by `q3acdc-check`.
    GlitchFree,
    /// A stable assignment that lets the output glitch: (leaf net, value).
    Hazard(Vec<(u32, bool)>),
    /// Outside the subset (latch/ICG/blackbox inside the cone, size, budget)
    /// or the proof did not check.
    Unknown(String),
}

#[derive(Clone, Copy)]
struct Val {
    b0: Lit,
    b1: Lit,
    t1: Lit,
    t0: Lit,
}

struct Enc {
    s: Solver,
    log: Vec<Vec<Lit>>,
    tru: Lit,
}

impl Enc {
    fn fresh(&mut self) -> Lit {
        Lit::pos(self.s.new_var())
    }
    fn add(&mut self, c: &[Lit]) {
        self.log.push(c.to_vec());
        self.s.add_clause(c);
    }
    fn and(&mut self, ins: &[Lit]) -> Lit {
        match ins {
            [] => self.tru,
            [a] => *a,
            _ => {
                let y = self.fresh();
                let mut big = vec![y];
                for &a in ins {
                    self.add(&[!y, a]);
                    big.push(!a);
                }
                self.add(&big);
                y
            }
        }
    }
    fn or(&mut self, ins: &[Lit]) -> Lit {
        let n: Vec<Lit> = ins.iter().map(|&l| !l).collect();
        !self.and(&n)
    }
    fn xor(&mut self, a: Lit, b: Lit) -> Lit {
        let y = self.fresh();
        self.add(&[!y, a, b]);
        self.add(&[!y, !a, !b]);
        self.add(&[y, !a, b]);
        self.add(&[y, a, !b]);
        y
    }
    fn eq(&mut self, a: Lit, b: Lit) -> Lit {
        !self.xor(a, b)
    }
    fn konst(&self, v: bool) -> Val {
        let l = if v { self.tru } else { !self.tru };
        Val {
            b0: l,
            b1: l,
            t1: l,
            t0: !l,
        }
    }
    /// Ternary and binary AND of the inputs.
    fn and_v(&mut self, ins: &[Val]) -> Val {
        let b0 = self.and(&ins.iter().map(|v| v.b0).collect::<Vec<_>>());
        let b1 = self.and(&ins.iter().map(|v| v.b1).collect::<Vec<_>>());
        let t1 = self.and(&ins.iter().map(|v| v.t1).collect::<Vec<_>>());
        let t0 = self.or(&ins.iter().map(|v| v.t0).collect::<Vec<_>>());
        Val { b0, b1, t1, t0 }
    }
    fn not_v(v: Val) -> Val {
        Val {
            b0: !v.b0,
            b1: !v.b1,
            t1: v.t0,
            t0: v.t1,
        }
    }
    fn or_v(&mut self, ins: &[Val]) -> Val {
        let n: Vec<Val> = ins.iter().map(|&v| Enc::not_v(v)).collect();
        Enc::not_v(self.and_v(&n))
    }
    fn xor_v(&mut self, a: Val, b: Val) -> Val {
        let b0 = self.xor(a.b0, b.b0);
        let b1 = self.xor(a.b1, b.b1);
        let p = self.and(&[a.t1, b.t0]);
        let q = self.and(&[a.t0, b.t1]);
        let t1 = self.or(&[p, q]);
        let r = self.and(&[a.t0, b.t0]);
        let u = self.and(&[a.t1, b.t1]);
        let t0 = self.or(&[r, u]);
        Val { b0, b1, t1, t0 }
    }
}

/// Is the logic in front of `roots` free of static hazards when only the
/// leaves for which `is_x` holds change? `budget` caps solver conflicts.
pub fn glitch_check(
    sir: &Sir,
    d: &Domains,
    roots: &[u32],
    is_x: &dyn Fn(u32) -> bool,
    budget: u64,
) -> CombVerdict {
    // collect the cone in topological order (post-order DFS)
    let mut order: Vec<u32> = Vec::new();
    let mut leaves: Vec<u32> = Vec::new();
    let mut state: HashMap<u32, u8> = HashMap::new(); // 1 = open, 2 = done
    let mut stack: Vec<(u32, bool)> = roots.iter().map(|&n| (n, false)).collect();
    while let Some((n, post)) = stack.pop() {
        if post {
            state.insert(n, 2);
            order.push(n);
            continue;
        }
        match state.get(&n) {
            Some(2) => continue,
            Some(_) => return CombVerdict::Unknown("combinational loop".into()),
            None => {}
        }
        if d.consts[n as usize].is_some() || d.static_nets.contains(n as usize) || is_x(n) {
            state.insert(n, 2);
            leaves.push(n);
            continue;
        }
        let comb = sir
            .driver_cell(n)
            .filter(|&c| matches!(sir.cells[c as usize].kind, CellKind::Comb(_)));
        let Some(c) = comb else {
            if let Some(c) = sir.driver_cell(n)
                && { sir.cells[c as usize].kind } == CellKind::Icg
            {
                return CombVerdict::Unknown("clock gate inside the cone".into());
            }
            state.insert(n, 2);
            leaves.push(n);
            continue;
        };
        if order.len() + stack.len() > MAX_CELLS {
            return CombVerdict::Unknown(format!("cone larger than {MAX_CELLS} cells"));
        }
        state.insert(n, 1);
        stack.push((n, true));
        for p in sir.cell_pins(c).rev() {
            let pin = &sir.pins[p];
            if matches!(pin.role(), Role::In | Role::Sel) && pin.net != NONE {
                match state.get(&pin.net) {
                    Some(2) => {}
                    Some(_) => return CombVerdict::Unknown("combinational loop".into()),
                    None => stack.push((pin.net, false)),
                }
            }
        }
    }
    if !leaves.iter().any(|&l| is_x(l)) {
        return CombVerdict::GlitchFree;
    }

    let mut e = Enc {
        s: Solver::new(),
        log: Vec::new(),
        tru: Lit::pos(0),
    };
    e.tru = e.fresh();
    let t = e.tru;
    e.add(&[t]);
    let mut val: HashMap<u32, Val> = HashMap::new();
    let mut stable: Vec<(u32, Lit)> = Vec::new();
    leaves.sort_unstable();
    leaves.dedup();
    for &l in &leaves {
        let v = if let Some(c) = d.consts[l as usize] {
            e.konst(c)
        } else if is_x(l) {
            Val {
                b0: !t,
                b1: t,
                t1: t,
                t0: t,
            }
        } else {
            let s = e.fresh();
            stable.push((l, s));
            Val {
                b0: s,
                b1: s,
                t1: s,
                t0: !s,
            }
        };
        val.insert(l, v);
    }
    for &n in &order {
        if val.contains_key(&n) {
            continue;
        }
        let c = sir.driver_cell(n).expect("cone net has a driver");
        let CellKind::Comb(op) = sir.cells[c as usize].kind else {
            unreachable!("only combinational cells are expanded")
        };
        let mut ins: Vec<Val> = Vec::new();
        let mut sel: Option<Val> = None;
        for p in sir.cell_pins(c) {
            let pin = &sir.pins[p];
            let v = || val.get(&pin.net).copied();
            match pin.role() {
                Role::In if pin.net == NONE => ins.push(e.konst(false)),
                Role::In => ins.push(v().expect("input encoded")),
                Role::Sel if pin.net == NONE => sel = Some(e.konst(false)),
                Role::Sel => sel = v(),
                _ => {}
            }
        }
        let out = match op {
            CombOp::Tie0 => e.konst(false),
            CombOp::Tie1 => e.konst(true),
            CombOp::Buf => ins[0],
            CombOp::Inv => Enc::not_v(ins[0]),
            CombOp::And => e.and_v(&ins),
            CombOp::Nand => {
                let y = e.and_v(&ins);
                Enc::not_v(y)
            }
            CombOp::Or => e.or_v(&ins),
            CombOp::Nor => {
                let y = e.or_v(&ins);
                Enc::not_v(y)
            }
            CombOp::Xor | CombOp::Xnor => {
                let mut y = ins[0];
                for &i in &ins[1..] {
                    y = e.xor_v(y, i);
                }
                if op == CombOp::Xnor { Enc::not_v(y) } else { y }
            }
            CombOp::Mux2 => {
                // Y = (!S & A) | (S & B), simulated gate by gate
                let s = sel.unwrap_or_else(|| e.konst(false));
                let (a, b) = (ins[0], ins.get(1).copied().unwrap_or(ins[0]));
                let p = e.and_v(&[Enc::not_v(s), a]);
                let q = e.and_v(&[s, b]);
                e.or_v(&[p, q])
            }
        };
        val.insert(n, out);
    }
    let mut bad = Vec::new();
    for r in roots {
        let v = val[r];
        let same = e.eq(v.b0, v.b1);
        bad.push(e.and(&[same, v.t0, v.t1]));
    }
    e.add(&bad);
    e.s.set_conflict_budget(Some(budget));
    match e.s.solve() {
        SolveResult::Sat => CombVerdict::Hazard(
            stable
                .iter()
                .map(|&(n, l)| (n, e.s.model_value(l)))
                .collect(),
        ),
        SolveResult::Unsat => {
            let cnf = Cnf {
                vars: e.s.num_vars(),
                clauses: e.log,
            };
            match certify(&[cnf]) {
                Ok(()) => CombVerdict::GlitchFree,
                Err(why) => CombVerdict::Unknown(format!("DRAT certification failed: {why}")),
            }
        }
        _ => CombVerdict::Unknown("solver budget exhausted".into()),
    }
}
