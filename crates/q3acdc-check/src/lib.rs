//! q3acdc-check — independent DRAT proof checker (std only).
//!
//! Written separately from the solver on purpose: a bug in the solver cannot
//! hide in a shared routine. Forward checking: every added lemma must be RUP
//! (reverse unit propagation) with respect to the current clause set, or RAT
//! on its first literal; the proof is valid when the empty clause is derived
//! (or top-level propagation conflicts). Deletions of clauses that are the
//! reason for a top-level assignment are ignored, as drat-trim does.

use std::collections::HashMap;

type L = i64; // DIMACS literal

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Verified,
    Failed(String),
}

struct Db {
    clauses: Vec<Option<Vec<L>>>,
    /// watches by literal index: clauses whose first two literals include the key's negation
    watch: HashMap<L, Vec<usize>>,
    /// sorted literal set -> clause ids (for deletion)
    index: HashMap<Vec<L>, Vec<usize>>,
    val: HashMap<i64, bool>, // var -> value
    trail: Vec<L>,
    reason: HashMap<i64, usize>,
    units: Vec<usize>,
    conflict: bool,
}

impl Db {
    fn new() -> Db {
        Db {
            clauses: Vec::new(),
            watch: HashMap::new(),
            index: HashMap::new(),
            val: HashMap::new(),
            trail: Vec::new(),
            reason: HashMap::new(),
            units: Vec::new(),
            conflict: false,
        }
    }
    fn value(&self, l: L) -> Option<bool> {
        self.val.get(&l.abs()).map(|&v| v == (l > 0))
    }
    fn assign(&mut self, l: L, r: Option<usize>) {
        self.val.insert(l.abs(), l > 0);
        if let Some(r) = r {
            self.reason.insert(l.abs(), r);
        }
        self.trail.push(l);
    }
    /// Add a clause at top level, watching non-false literals, and assign it when unit.
    fn add_top(&mut self, mut c: Vec<L>) {
        c.sort_unstable();
        c.dedup();
        c.sort_by_key(|&l| match self.value(l) {
            Some(true) => 0,
            None => 1,
            Some(false) => 2,
        });
        let free = c.iter().filter(|&&l| self.value(l) != Some(false)).count();
        let first = c.first().copied();
        let sat = first.is_some_and(|l| self.value(l) == Some(true));
        let id = self.add(c);
        if sat {
            return;
        }
        match (free, first) {
            (0, _) => self.conflict = true,
            (1, Some(l)) => self.assign(l, Some(id)),
            _ => {}
        }
    }
    fn add(&mut self, c: Vec<L>) -> usize {
        let id = self.clauses.len();
        let mut key = c.clone();
        key.sort_unstable();
        self.index.entry(key).or_default().push(id);
        if c.len() >= 2 {
            self.watch.entry(-c[0]).or_default().push(id);
            self.watch.entry(-c[1]).or_default().push(id);
        } else {
            self.units.push(id);
        }
        self.clauses.push(Some(c));
        id
    }
    /// Propagate from trail position `from`; returns true on conflict.
    fn propagate(&mut self, mut head: usize) -> bool {
        // units first
        for k in 0..self.units.len() {
            let id = self.units[k];
            let Some(c) = &self.clauses[id] else { continue };
            if c.is_empty() {
                return true;
            }
            let l = c[0];
            match self.value(l) {
                Some(true) => {}
                Some(false) => return true,
                None => self.assign(l, Some(id)),
            }
        }
        while head < self.trail.len() {
            let p = self.trail[head];
            head += 1;
            let ws = self.watch.remove(&p).unwrap_or_default();
            let mut keep = Vec::with_capacity(ws.len());
            let mut confl = false;
            for (wi, &id) in ws.iter().enumerate() {
                if confl {
                    keep.push(id);
                    continue;
                }
                let Some(c) = self.clauses[id].as_mut() else {
                    continue;
                };
                if c[0] == -p {
                    c.swap(0, 1);
                }
                if c[1] != -p {
                    continue; // stale watch (clause re-watched elsewhere)
                }
                let first = c[0];
                let fv = self.val.get(&first.abs()).map(|&v| v == (first > 0));
                if fv == Some(true) {
                    keep.push(id);
                    continue;
                }
                let mut moved = false;
                for k in 2..c.len() {
                    let l = c[k];
                    let lv = self.val.get(&l.abs()).map(|&v| v == (l > 0));
                    if lv != Some(false) {
                        c.swap(1, k);
                        let nl = c[1];
                        self.watch.entry(-nl).or_default().push(id);
                        moved = true;
                        break;
                    }
                }
                if moved {
                    continue;
                }
                keep.push(id);
                match fv {
                    Some(false) => {
                        confl = true;
                        keep.extend_from_slice(&ws[wi + 1..]);
                        break;
                    }
                    _ => self.assign(first, Some(id)),
                }
            }
            let mut cur = self.watch.remove(&p).unwrap_or_default();
            keep.append(&mut cur);
            self.watch.insert(p, keep);
            if confl {
                return true;
            }
        }
        false
    }
    fn backtrack(&mut self, to: usize) {
        while self.trail.len() > to {
            let l = self.trail.pop().unwrap();
            self.val.remove(&l.abs());
            self.reason.remove(&l.abs());
        }
    }
    /// RUP: assuming the negation of `c` leads to a conflict by unit propagation.
    fn rup(&mut self, c: &[L]) -> bool {
        if self.conflict {
            return true;
        }
        let mark = self.trail.len();
        let mut confl = false;
        for &l in c {
            match self.value(l) {
                Some(true) => {
                    confl = true;
                    break;
                }
                Some(false) => {}
                None => self.assign(-l, None),
            }
        }
        if !confl {
            confl = self.propagate(mark);
        }
        self.backtrack(mark);
        confl
    }
    fn rat(&mut self, c: &[L]) -> bool {
        let Some(&pivot) = c.first() else {
            return false;
        };
        let cands: Vec<Vec<L>> = self
            .clauses
            .iter()
            .flatten()
            .filter(|d| d.contains(&-pivot))
            .cloned()
            .collect();
        for d in cands {
            let mut r: Vec<L> = c.to_vec();
            r.extend(d.iter().copied().filter(|&x| x != -pivot));
            if r.iter().any(|&x| r.contains(&-x)) {
                continue; // tautological resolvent
            }
            if !self.rup(&r) {
                return false;
            }
        }
        true
    }
}

fn parse_clauses(text: &str, allow_delete: bool) -> Result<Vec<(bool, Vec<L>)>, String> {
    let mut out = Vec::new();
    let mut cur = Vec::new();
    let mut del = false;
    for (ln, line) in text.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('c') || t.starts_with("p ") || t.starts_with('%') {
            continue;
        }
        for tok in t.split_whitespace() {
            if tok == "d" && allow_delete && cur.is_empty() {
                del = true;
                continue;
            }
            let x: L = tok
                .parse()
                .map_err(|_| format!("line {}: bad token '{tok}'", ln + 1))?;
            if x == 0 {
                out.push((del, std::mem::take(&mut cur)));
                del = false;
            } else {
                cur.push(x);
            }
        }
    }
    if !cur.is_empty() {
        return Err("last clause is not terminated by 0".into());
    }
    Ok(out)
}

/// Check a DRAT proof (text format) of unsatisfiability of a DIMACS CNF.
pub fn check(cnf: &str, drat: &str) -> Verdict {
    let formula = match parse_clauses(cnf, false) {
        Ok(f) => f,
        Err(e) => return Verdict::Failed(format!("cnf: {e}")),
    };
    let proof = match parse_clauses(drat, true) {
        Ok(p) => p,
        Err(e) => return Verdict::Failed(format!("proof: {e}")),
    };
    let mut db = Db::new();
    for (_, c) in formula {
        if c.is_empty() {
            return Verdict::Verified; // trivially unsatisfiable
        }
        db.add_top(c);
    }
    if db.conflict || db.propagate(0) {
        return Verdict::Verified;
    }
    for (k, (del, c)) in proof.into_iter().enumerate() {
        if del {
            let mut key = c.clone();
            key.sort_unstable();
            key.dedup();
            let Some(ids) = db.index.get_mut(&key) else {
                continue;
            };
            let Some(pos) = ids
                .iter()
                .position(|&id| !db.reason.values().any(|&r| r == id))
            else {
                continue;
            };
            let id = ids.remove(pos);
            db.clauses[id] = None;
            continue;
        }
        if !db.rup(&c) && !db.rat(&c) {
            return Verdict::Failed(format!("lemma {} ({:?}) is neither RUP nor RAT", k + 1, c));
        }
        if c.is_empty() {
            return Verdict::Verified;
        }
        let head = db.trail.len();
        db.add_top(c);
        if db.conflict || db.propagate(head) {
            db.conflict = true;
            return Verdict::Verified;
        }
    }
    Verdict::Failed("the proof does not derive the empty clause".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_and_rejects_invalid() {
        // (a|b)(a|-b)(-a|b)(-a|-b): lemma (a) then empty
        let cnf = "p cnf 2 4\n1 2 0\n1 -2 0\n-1 2 0\n-1 -2 0\n";
        assert_eq!(check(cnf, "1 0\n0\n"), Verdict::Verified);
        assert!(matches!(check(cnf, "0\n"), Verdict::Failed(_)));
        // satisfiable formula: no proof can work
        assert!(matches!(
            check("p cnf 2 1\n1 2 0\n", "1 0\n0\n"),
            Verdict::Failed(_)
        ));
    }
}
