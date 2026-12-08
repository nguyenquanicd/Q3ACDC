//! q3acdc-sat — a CDCL SAT solver, std only.
//!
//! Two-watched-literal propagation, VSIDS (binary heap) with phase saving,
//! first-UIP learning with local minimisation, LBD-based learnt clause
//! reduction, Luby restarts, incremental solving under assumptions with a
//! final conflict (the failed assumptions), and DRAT proof output that the
//! independent `q3acdc-check` verifies.

use std::io::Write;

/// Literal: `var * 2 + negated`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct Lit(u32);

impl Lit {
    pub fn new(var: u32, negated: bool) -> Lit {
        Lit(var * 2 + negated as u32)
    }
    pub fn pos(var: u32) -> Lit {
        Lit(var * 2)
    }
    pub fn var(self) -> u32 {
        self.0 >> 1
    }
    pub fn is_neg(self) -> bool {
        self.0 & 1 == 1
    }
    fn idx(self) -> usize {
        self.0 as usize
    }
    /// DIMACS integer (variables are 1-based there).
    pub fn dimacs(self) -> i64 {
        let v = self.var() as i64 + 1;
        if self.is_neg() { -v } else { v }
    }
    pub fn from_dimacs(x: i64) -> Lit {
        Lit::new((x.unsigned_abs() - 1) as u32, x < 0)
    }
}

impl std::ops::Not for Lit {
    type Output = Lit;
    fn not(self) -> Lit {
        Lit(self.0 ^ 1)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SolveResult {
    Sat,
    Unsat,
    /// Conflict budget exhausted.
    Unknown,
}

const UNDEF: i8 = 0;
const NO_REASON: u32 = u32::MAX;

struct Clause {
    lits: Vec<Lit>,
    learnt: bool,
    deleted: bool,
    lbd: u32,
    act: f64,
}

#[derive(Clone, Copy)]
struct Watch {
    cref: u32,
    blocker: Lit,
}

/// Max-heap of variables ordered by activity.
#[derive(Default)]
struct Heap {
    heap: Vec<u32>,
    pos: Vec<i32>,
}

impl Heap {
    fn contains(&self, v: u32) -> bool {
        self.pos.get(v as usize).is_some_and(|&p| p >= 0)
    }
    fn up(&mut self, mut i: usize, act: &[f64]) {
        let v = self.heap[i];
        while i > 0 {
            let p = (i - 1) / 2;
            if act[self.heap[p] as usize] >= act[v as usize] {
                break;
            }
            self.heap[i] = self.heap[p];
            self.pos[self.heap[i] as usize] = i as i32;
            i = p;
        }
        self.heap[i] = v;
        self.pos[v as usize] = i as i32;
    }
    fn down(&mut self, mut i: usize, act: &[f64]) {
        let v = self.heap[i];
        let n = self.heap.len();
        loop {
            let l = 2 * i + 1;
            if l >= n {
                break;
            }
            let r = l + 1;
            let c = if r < n && act[self.heap[r] as usize] > act[self.heap[l] as usize] {
                r
            } else {
                l
            };
            if act[self.heap[c] as usize] <= act[v as usize] {
                break;
            }
            self.heap[i] = self.heap[c];
            self.pos[self.heap[i] as usize] = i as i32;
            i = c;
        }
        self.heap[i] = v;
        self.pos[v as usize] = i as i32;
    }
    fn insert(&mut self, v: u32, act: &[f64]) {
        if self.pos.len() <= v as usize {
            self.pos.resize(v as usize + 1, -1);
        }
        if self.contains(v) {
            return;
        }
        self.heap.push(v);
        let i = self.heap.len() - 1;
        self.pos[v as usize] = i as i32;
        self.up(i, act);
    }
    fn pop(&mut self, act: &[f64]) -> Option<u32> {
        let top = *self.heap.first()?;
        let last = self.heap.pop().unwrap();
        self.pos[top as usize] = -1;
        if !self.heap.is_empty() {
            self.heap[0] = last;
            self.pos[last as usize] = 0;
            self.down(0, act);
        }
        Some(top)
    }
    fn bumped(&mut self, v: u32, act: &[f64]) {
        if self.contains(v) {
            let i = self.pos[v as usize] as usize;
            self.up(i, act);
        }
    }
}

fn luby(y: f64, mut x: u64) -> f64 {
    let (mut size, mut seq) = (1u64, 0i32);
    while size < x + 1 {
        seq += 1;
        size = 2 * size + 1;
    }
    while size - 1 != x {
        size = (size - 1) >> 1;
        seq -= 1;
        x %= size;
    }
    y.powi(seq)
}

pub struct Solver {
    clauses: Vec<Clause>,
    learnts: Vec<u32>,
    watches: Vec<Vec<Watch>>,
    assigns: Vec<i8>,
    level: Vec<u32>,
    reason: Vec<u32>,
    trail: Vec<Lit>,
    trail_lim: Vec<usize>,
    qhead: usize,
    activity: Vec<f64>,
    var_inc: f64,
    heap: Heap,
    polarity: Vec<bool>,
    seen: Vec<bool>,
    cla_inc: f64,
    max_learnts: f64,
    ok: bool,
    model: Vec<bool>,
    conflict: Vec<Lit>,
    proof: Option<Box<dyn Write + Send>>,
    pub conflicts: u64,
    pub decisions: u64,
    pub propagations: u64,
    budget: Option<u64>,
}

impl Default for Solver {
    fn default() -> Self {
        Self::new()
    }
}

impl Solver {
    pub fn new() -> Solver {
        Solver {
            clauses: Vec::new(),
            learnts: Vec::new(),
            watches: Vec::new(),
            assigns: Vec::new(),
            level: Vec::new(),
            reason: Vec::new(),
            trail: Vec::new(),
            trail_lim: Vec::new(),
            qhead: 0,
            activity: Vec::new(),
            var_inc: 1.0,
            heap: Heap::default(),
            polarity: Vec::new(),
            seen: Vec::new(),
            cla_inc: 1.0,
            max_learnts: 0.0,
            ok: true,
            model: Vec::new(),
            conflict: Vec::new(),
            proof: None,
            conflicts: 0,
            decisions: 0,
            propagations: 0,
            budget: None,
        }
    }

    /// Write a DRAT proof (text format) of every learnt and deleted clause.
    pub fn set_proof(&mut self, w: Box<dyn Write + Send>) {
        self.proof = Some(w);
    }
    pub fn flush_proof(&mut self) {
        if let Some(p) = self.proof.as_mut() {
            let _ = p.flush();
        }
    }
    /// Stop with `Unknown` after this many further conflicts.
    pub fn set_conflict_budget(&mut self, n: Option<u64>) {
        self.budget = n.map(|b| self.conflicts + b);
    }

    pub fn num_vars(&self) -> u32 {
        self.assigns.len() as u32
    }
    pub fn new_var(&mut self) -> u32 {
        let v = self.assigns.len() as u32;
        self.assigns.push(UNDEF);
        self.level.push(0);
        self.reason.push(NO_REASON);
        self.activity.push(0.0);
        self.polarity.push(true);
        self.seen.push(false);
        self.watches.push(Vec::new());
        self.watches.push(Vec::new());
        self.heap.insert(v, &self.activity);
        v
    }
    fn ensure_var(&mut self, v: u32) {
        while self.num_vars() <= v {
            self.new_var();
        }
    }

    fn value(&self, l: Lit) -> i8 {
        let a = self.assigns[l.var() as usize];
        if l.is_neg() { -a } else { a }
    }
    /// Value in the last model (after `Sat`).
    pub fn model_value(&self, l: Lit) -> bool {
        self.model.get(l.var() as usize).copied().unwrap_or(false) ^ l.is_neg()
    }
    /// After `Unsat` under assumptions: the negations of a subset of the
    /// assumptions that already makes the formula unsatisfiable.
    pub fn final_conflict(&self) -> &[Lit] {
        &self.conflict
    }
    pub fn is_ok(&self) -> bool {
        self.ok
    }

    fn proof_line(&mut self, del: bool, lits: &[Lit]) {
        if let Some(p) = self.proof.as_mut() {
            let mut s = String::with_capacity(lits.len() * 6 + 4);
            if del {
                s.push_str("d ");
            }
            for l in lits {
                s.push_str(&l.dimacs().to_string());
                s.push(' ');
            }
            s.push_str("0\n");
            let _ = p.write_all(s.as_bytes());
        }
    }

    fn decision_level(&self) -> u32 {
        self.trail_lim.len() as u32
    }

    fn enqueue(&mut self, l: Lit, reason: u32) {
        let v = l.var() as usize;
        self.assigns[v] = if l.is_neg() { -1 } else { 1 };
        self.level[v] = self.decision_level();
        self.reason[v] = reason;
        self.trail.push(l);
    }

    /// Add a clause (at decision level 0). Returns false once the formula is unsatisfiable.
    pub fn add_clause(&mut self, lits: &[Lit]) -> bool {
        if !self.ok {
            return false;
        }
        self.cancel_until(0);
        let mut c: Vec<Lit> = lits.to_vec();
        for l in &c {
            self.ensure_var(l.var());
        }
        c.sort();
        c.dedup();
        if c.windows(2).any(|w| w[0] == !w[1]) {
            return true; // tautology
        }
        let orig_len = c.len();
        if c.iter().any(|&l| self.value(l) == 1) {
            return true;
        }
        c.retain(|&l| self.value(l) != -1);
        if c.len() < orig_len {
            self.proof_line(false, &c); // RUP: removed literals are false at level 0
        }
        match c.len() {
            0 => {
                self.ok = false;
                false
            }
            1 => {
                self.enqueue(c[0], NO_REASON);
                if self.propagate() != NO_REASON {
                    self.ok = false;
                    self.proof_line(false, &[]);
                }
                self.ok
            }
            _ => {
                self.attach(c, false, 0);
                true
            }
        }
    }

    fn attach(&mut self, lits: Vec<Lit>, learnt: bool, lbd: u32) -> u32 {
        let cref = self.clauses.len() as u32;
        self.watches[(!lits[0]).idx()].push(Watch {
            cref,
            blocker: lits[1],
        });
        self.watches[(!lits[1]).idx()].push(Watch {
            cref,
            blocker: lits[0],
        });
        self.clauses.push(Clause {
            lits,
            learnt,
            deleted: false,
            lbd,
            act: 0.0,
        });
        if learnt {
            self.learnts.push(cref);
        }
        cref
    }

    /// Unit propagation; returns the conflicting clause or `NO_REASON`.
    fn propagate(&mut self) -> u32 {
        let mut confl = NO_REASON;
        while self.qhead < self.trail.len() {
            let p = self.trail[self.qhead];
            self.qhead += 1;
            self.propagations += 1;
            let false_lit = !p;
            let mut ws = std::mem::take(&mut self.watches[p.idx()]);
            let (mut i, mut j) = (0, 0);
            'next: while i < ws.len() {
                let w = ws[i];
                i += 1;
                if self.value(w.blocker) == 1 {
                    ws[j] = w;
                    j += 1;
                    continue;
                }
                let cref = w.cref as usize;
                if self.clauses[cref].deleted {
                    continue; // drop stale watch
                }
                {
                    let c = &mut self.clauses[cref].lits;
                    if c[0] == false_lit {
                        c.swap(0, 1);
                    }
                }
                let first = self.clauses[cref].lits[0];
                if first != w.blocker && self.value(first) == 1 {
                    ws[j] = Watch {
                        cref: w.cref,
                        blocker: first,
                    };
                    j += 1;
                    continue;
                }
                // look for a new literal to watch
                let n = self.clauses[cref].lits.len();
                for k in 2..n {
                    let l = self.clauses[cref].lits[k];
                    if self.value(l) != -1 {
                        self.clauses[cref].lits.swap(1, k);
                        self.watches[(!l).idx()].push(Watch {
                            cref: w.cref,
                            blocker: first,
                        });
                        continue 'next;
                    }
                }
                ws[j] = Watch {
                    cref: w.cref,
                    blocker: first,
                };
                j += 1;
                if self.value(first) == -1 {
                    confl = w.cref;
                    self.qhead = self.trail.len();
                    while i < ws.len() {
                        ws[j] = ws[i];
                        j += 1;
                        i += 1;
                    }
                } else {
                    self.enqueue(first, w.cref);
                }
            }
            ws.truncate(j);
            // watches pushed for `p` during the loop (none: new watches go to other literals)
            let added = std::mem::take(&mut self.watches[p.idx()]);
            ws.extend(added);
            self.watches[p.idx()] = ws;
            if confl != NO_REASON {
                break;
            }
        }
        confl
    }

    fn cancel_until(&mut self, lvl: u32) {
        if self.decision_level() <= lvl {
            return;
        }
        let lim = self.trail_lim[lvl as usize];
        for k in (lim..self.trail.len()).rev() {
            let l = self.trail[k];
            let v = l.var() as usize;
            self.assigns[v] = UNDEF;
            self.reason[v] = NO_REASON;
            self.polarity[v] = l.is_neg();
            self.heap.insert(l.var(), &self.activity);
        }
        self.trail.truncate(lim);
        self.trail_lim.truncate(lvl as usize);
        self.qhead = lim;
    }

    fn bump_var(&mut self, v: u32) {
        self.activity[v as usize] += self.var_inc;
        if self.activity[v as usize] > 1e100 {
            for a in self.activity.iter_mut() {
                *a *= 1e-100;
            }
            self.var_inc *= 1e-100;
        }
        self.heap.bumped(v, &self.activity);
    }
    fn bump_clause(&mut self, c: u32) {
        let cl = &mut self.clauses[c as usize];
        if !cl.learnt {
            return;
        }
        cl.act += self.cla_inc;
        if cl.act > 1e20 {
            for &l in &self.learnts {
                self.clauses[l as usize].act *= 1e-20;
            }
            self.cla_inc *= 1e-20;
        }
    }

    /// First-UIP conflict analysis. Returns (learnt clause, backjump level, lbd).
    fn analyze(&mut self, mut confl: u32) -> (Vec<Lit>, u32, u32) {
        let mut learnt: Vec<Lit> = vec![Lit(0)];
        let mut path = 0;
        let mut p: Option<Lit> = None;
        let mut idx = self.trail.len();
        let dl = self.decision_level();
        loop {
            self.bump_clause(confl);
            let lits = self.clauses[confl as usize].lits.clone();
            for &q in lits.iter().skip(usize::from(p.is_some())) {
                let v = q.var() as usize;
                if !self.seen[v] && self.level[v] > 0 {
                    self.seen[v] = true;
                    self.bump_var(q.var());
                    if self.level[v] >= dl {
                        path += 1;
                    } else {
                        learnt.push(q);
                    }
                }
            }
            loop {
                idx -= 1;
                if self.seen[self.trail[idx].var() as usize] {
                    break;
                }
            }
            let pl = self.trail[idx];
            p = Some(pl);
            confl = self.reason[pl.var() as usize];
            self.seen[pl.var() as usize] = false;
            path -= 1;
            if path == 0 {
                break;
            }
        }
        learnt[0] = !p.unwrap();
        // local minimisation: drop literals implied by other literals of the clause
        let keep: Vec<bool> = learnt
            .iter()
            .enumerate()
            .map(|(i, &l)| {
                if i == 0 {
                    return true;
                }
                let r = self.reason[l.var() as usize];
                if r == NO_REASON {
                    return true;
                }
                !self.clauses[r as usize]
                    .lits
                    .iter()
                    .skip(1)
                    .all(|&q| self.seen[q.var() as usize] || self.level[q.var() as usize] == 0)
            })
            .collect();
        for l in &learnt {
            self.seen[l.var() as usize] = false;
        }
        let mut out: Vec<Lit> = learnt
            .iter()
            .zip(keep)
            .filter(|(_, k)| *k)
            .map(|(l, _)| *l)
            .collect();
        // backjump level: highest level among the rest, moved to position 1
        let mut bt = 0;
        if out.len() > 1 {
            let mut mi = 1;
            for i in 2..out.len() {
                if self.level[out[i].var() as usize] > self.level[out[mi].var() as usize] {
                    mi = i;
                }
            }
            out.swap(1, mi);
            bt = self.level[out[1].var() as usize];
        }
        let mut lv: Vec<u32> = out.iter().map(|l| self.level[l.var() as usize]).collect();
        lv.sort();
        lv.dedup();
        (out, bt, lv.len() as u32)
    }

    /// Failed assumptions: which assumption negations explain that `p` is false.
    fn analyze_final(&mut self, p: Lit) {
        self.conflict.clear();
        self.conflict.push(p);
        if self.decision_level() == 0 {
            return;
        }
        self.seen[p.var() as usize] = true;
        for i in (self.trail_lim[0]..self.trail.len()).rev() {
            let x = self.trail[i].var() as usize;
            if self.seen[x] {
                let r = self.reason[x];
                if r == NO_REASON {
                    if self.level[x] > 0 {
                        self.conflict.push(!self.trail[i]);
                    }
                } else {
                    for &q in self.clauses[r as usize].lits.iter().skip(1) {
                        if self.level[q.var() as usize] > 0 {
                            self.seen[q.var() as usize] = true;
                        }
                    }
                }
                self.seen[x] = false;
            }
        }
        self.seen[p.var() as usize] = false;
    }

    fn locked(&self, c: u32) -> bool {
        let l = self.clauses[c as usize].lits[0];
        self.value(l) == 1 && self.reason[l.var() as usize] == c
    }

    fn reduce_db(&mut self) {
        let mut ls: Vec<u32> = self
            .learnts
            .iter()
            .copied()
            .filter(|&c| !self.clauses[c as usize].deleted)
            .collect();
        ls.sort_by(|&a, &b| {
            let (x, y) = (&self.clauses[a as usize], &self.clauses[b as usize]);
            y.lbd.cmp(&x.lbd).then(x.act.total_cmp(&y.act))
        });
        let half = ls.len() / 2;
        let mut kept = Vec::with_capacity(ls.len());
        for (i, &c) in ls.iter().enumerate() {
            let cl = &self.clauses[c as usize];
            if i < half && cl.lbd > 2 && cl.lits.len() > 2 && !self.locked(c) {
                let lits = std::mem::take(&mut self.clauses[c as usize].lits);
                self.proof_line(true, &lits);
                self.clauses[c as usize].deleted = true;
            } else {
                kept.push(c);
            }
        }
        self.learnts = kept;
        // purge stale watches
        for w in self.watches.iter_mut() {
            w.retain(|x| !self.clauses[x.cref as usize].deleted);
        }
    }

    fn pick_branch(&mut self) -> Option<Lit> {
        while let Some(v) = self.heap.pop(&self.activity) {
            if self.assigns[v as usize] == UNDEF {
                return Some(Lit::new(v, self.polarity[v as usize]));
            }
        }
        None
    }

    pub fn solve(&mut self) -> SolveResult {
        self.solve_with(&[])
    }

    /// Solve under assumptions (literals forced true for this call only).
    pub fn solve_with(&mut self, assumptions: &[Lit]) -> SolveResult {
        self.conflict.clear();
        self.model.clear();
        if !self.ok {
            return SolveResult::Unsat;
        }
        for a in assumptions {
            self.ensure_var(a.var());
        }
        self.max_learnts = (self.clauses.len() as f64 / 3.0).max(2000.0);
        let mut restart = 0u64;
        loop {
            let limit = (luby(2.0, restart) * 100.0) as u64;
            restart += 1;
            match self.search(limit, assumptions) {
                Some(r) => {
                    if r == SolveResult::Sat {
                        self.model = self.assigns.iter().map(|&a| a == 1).collect();
                    }
                    self.cancel_until(0);
                    self.flush_proof();
                    return r;
                }
                None => continue,
            }
        }
    }

    /// Returns None when the restart limit is reached.
    fn search(&mut self, limit: u64, assumptions: &[Lit]) -> Option<SolveResult> {
        let mut local = 0u64;
        loop {
            let confl = self.propagate();
            if confl != NO_REASON {
                self.conflicts += 1;
                local += 1;
                if self.decision_level() == 0 {
                    self.ok = false;
                    self.proof_line(false, &[]);
                    return Some(SolveResult::Unsat);
                }
                let (learnt, bt, lbd) = self.analyze(confl);
                self.cancel_until(bt);
                self.proof_line(false, &learnt);
                if learnt.len() == 1 {
                    self.enqueue(learnt[0], NO_REASON);
                } else {
                    let first = learnt[0];
                    let c = self.attach(learnt, true, lbd);
                    self.bump_clause(c);
                    self.enqueue(first, c);
                }
                self.var_inc /= 0.95;
                self.cla_inc /= 0.999;
                continue;
            }
            if self.budget.is_some_and(|b| self.conflicts >= b) {
                self.cancel_until(0);
                return Some(SolveResult::Unknown);
            }
            if local >= limit {
                self.cancel_until(0);
                return None;
            }
            if self.learnts.len() as f64 - self.trail.len() as f64 >= self.max_learnts {
                self.reduce_db();
                self.max_learnts *= 1.1;
            }
            // assumptions first, one decision level each
            let mut next = None;
            while (self.decision_level() as usize) < assumptions.len() {
                let a = assumptions[self.decision_level() as usize];
                match self.value(a) {
                    1 => self.trail_lim.push(self.trail.len()),
                    -1 => {
                        self.analyze_final(!a);
                        return Some(SolveResult::Unsat);
                    }
                    _ => {
                        next = Some(a);
                        break;
                    }
                }
            }
            let next = match next {
                Some(a) => a,
                None => match self.pick_branch() {
                    Some(l) => {
                        self.decisions += 1;
                        l
                    }
                    None => return Some(SolveResult::Sat),
                },
            };
            self.trail_lim.push(self.trail.len());
            self.enqueue(next, NO_REASON);
        }
    }
}

/// Parse DIMACS CNF text into (number of variables, clauses).
pub fn parse_dimacs(text: &str) -> Result<(u32, Vec<Vec<Lit>>), String> {
    let mut nv = 0u32;
    let mut out = Vec::new();
    let mut cur = Vec::new();
    for (ln, line) in text.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('c') || t.starts_with('%') {
            continue;
        }
        if let Some(h) = t.strip_prefix("p ") {
            let f: Vec<&str> = h.split_whitespace().collect();
            if f.len() != 3 || f[0] != "cnf" {
                return Err(format!("line {}: bad header", ln + 1));
            }
            nv = f[1]
                .parse()
                .map_err(|_| format!("line {}: bad variable count", ln + 1))?;
            continue;
        }
        for tok in t.split_whitespace() {
            let x: i64 = tok
                .parse()
                .map_err(|_| format!("line {}: bad literal '{tok}'", ln + 1))?;
            if x == 0 {
                out.push(std::mem::take(&mut cur));
            } else {
                nv = nv.max(x.unsigned_abs() as u32);
                cur.push(Lit::from_dimacs(x));
            }
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    Ok((nv, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rng(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }

    fn brute(nv: u32, cls: &[Vec<Lit>]) -> bool {
        (0u64..1 << nv).any(|m| {
            cls.iter()
                .all(|c| c.iter().any(|l| ((m >> l.var()) & 1 == 1) != l.is_neg()))
        })
    }

    #[test]
    fn random_3sat_matches_brute_force() {
        let mut seed = 0x9E3779B97F4A7C15u64;
        for round in 0..400 {
            let nv = 4 + (round % 9) as u32;
            let nc = (nv as f64 * 4.3) as usize;
            let cls: Vec<Vec<Lit>> = (0..nc)
                .map(|_| {
                    (0..3)
                        .map(|_| {
                            Lit::new((rng(&mut seed) % nv as u64) as u32, rng(&mut seed) & 1 == 1)
                        })
                        .collect()
                })
                .collect();
            let mut s = Solver::new();
            for c in &cls {
                s.add_clause(c);
            }
            let r = s.solve();
            assert_eq!(r == SolveResult::Sat, brute(nv, &cls), "round {round}");
            if r == SolveResult::Sat {
                assert!(
                    cls.iter().all(|c| c.iter().any(|&l| s.model_value(l))),
                    "model must satisfy"
                );
            }
        }
    }

    #[test]
    fn pigeonhole_is_unsat() {
        // 6 pigeons, 5 holes
        let (p, h) = (6u32, 5u32);
        let v = |i: u32, j: u32| Lit::pos(i * h + j);
        let mut s = Solver::new();
        for i in 0..p {
            s.add_clause(&(0..h).map(|j| v(i, j)).collect::<Vec<_>>());
        }
        for j in 0..h {
            for a in 0..p {
                for b in a + 1..p {
                    s.add_clause(&[!v(a, j), !v(b, j)]);
                }
            }
        }
        assert_eq!(s.solve(), SolveResult::Unsat);
    }

    #[test]
    fn assumptions_and_final_conflict() {
        let mut s = Solver::new();
        let (a, b, c) = (Lit::pos(0), Lit::pos(1), Lit::pos(2));
        s.add_clause(&[!a, b]);
        s.add_clause(&[!b, c]);
        assert_eq!(s.solve_with(&[a, !c]), SolveResult::Unsat);
        let fc = s.final_conflict().to_vec();
        assert!(fc.contains(&c) || fc.contains(&!a));
        assert_eq!(s.solve_with(&[a]), SolveResult::Sat);
        assert!(s.model_value(c));
        assert_eq!(s.solve(), SolveResult::Sat);
    }
}
