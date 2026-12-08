//! Metastability taint (brainstorm §3.4).
//!
//! Every net carries τ ∈ {clean ⊑ settled(k) ⊑ meta}, the worst value that
//! can reach it, and σ, the set of synchronizers whose output reaches it
//! through combinational logic.
//!
//! - **Sources of `meta`:** the output of each element that captures a crossing.
//!   A library synchronizer cell absorbs its own stages.
//! - **Combinational logic** joins its inputs (the worst wins).
//! - **Absorption:** each flop stage moves `meta` → `settled(1)` → `settled(2)` …;
//!   once the capturing stage plus k stages reach the destination's minimum
//!   (`q3_cdc_min_sync_stages`, 2 by default) the value is `clean`.
//! - **σ** starts at the last stage of each recognised synchronizer and flows
//!   through combinational cells only. A sequential element whose data
//!   inputs carry two or more members of σ is a reconvergence point (CDC-R01):
//!   the test is a set union per net, with no path enumeration.
//!
//! τ is a fixpoint over the whole design (monotone, bounded: it ends). It is
//! computed once per run and kept per net in one byte.

use q3acdc_base::fastmap::FastMap;
use q3acdc_domain::Domains;
use q3acdc_sir::{CellKind, NONE, Role, Sir};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

/// τ in one byte: 0 clean, 255 meta, `255 - k` settled(k).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Tau(pub u8);

impl Tau {
    pub const CLEAN: Tau = Tau(0);
    pub const META: Tau = Tau(255);

    pub fn settled(k: u8) -> Tau {
        Tau(255 - k.clamp(1, 254))
    }

    /// One more flop stage behind a capture needing `min` stages in all.
    fn step(self, min: u32) -> Tau {
        match self.0 {
            0 => Tau::CLEAN,
            v => {
                let k = 255 - v as u32 + 1; // stages after the capturing one
                if 1 + k >= min {
                    Tau::CLEAN
                } else {
                    Tau::settled(k as u8)
                }
            }
        }
    }

    pub fn label(self) -> String {
        match self.0 {
            0 => "clean".into(),
            255 => "meta".into(),
            v => format!("settled({})", 255 - v),
        }
    }
}

/// τ of every net.
#[derive(Clone, Debug, Default)]
pub struct Taint {
    tau: Vec<Tau>,
}

impl Taint {
    pub fn of(&self, net: u32) -> Tau {
        self.tau.get(net as usize).copied().unwrap_or_default()
    }

    /// Nets per value: (clean, settled, meta), for statistics.
    pub fn census(&self) -> (usize, usize, usize) {
        let mut c = (0, 0, 0);
        for t in &self.tau {
            match t.0 {
                0 => c.0 += 1,
                255 => c.2 += 1,
                _ => c.1 += 1,
            }
        }
        c
    }
}

fn min_stages(d: &Domains, c: u32) -> u32 {
    d.seq_clocks[c as usize]
        .iter()
        .map(|e| d.min_stages[e.0 as usize])
        .max()
        .unwrap_or(2)
}

/// Data inputs of a sequential element (its D, and E of a flop).
fn data_nets(sir: &Sir, c: u32) -> impl Iterator<Item = u32> + '_ {
    let latch = matches!(sir.cells[c as usize].kind, CellKind::Latch { .. });
    sir.cell_pins(c)
        .filter(move |&p| {
            let r = sir.pins[p].role();
            r == Role::D || (!latch && r == Role::En)
        })
        .map(|p| sir.pins[p].net)
        .filter(|&n| n != NONE)
}

/// Propagate τ from the capturing elements `captures` (destination cells of
/// crossings) to a fixpoint.
pub fn propagate(sir: &Sir, d: &Domains, captures: &[u32]) -> Taint {
    let nn = sir.net_count();
    let tau = vec![Tau::CLEAN; nn];
    let mut seed: HashMap<u32, Tau> = HashMap::new();
    for &c in captures {
        let q = sir.out_net(c);
        if q == NONE {
            continue;
        }
        let t = match sir.cells[c as usize].kind {
            // a library synchronizer absorbs its own stages
            CellKind::Sync { stages } => {
                let min = min_stages(d, c);
                if u32::from(stages) >= min {
                    Tau::CLEAN
                } else {
                    Tau::settled(stages.saturating_sub(1).max(1))
                }
            }
            _ => Tau::META,
        };
        let e = seed.entry(q).or_default();
        *e = (*e).max(t);
    }
    let mut taint = Taint { tau };
    let mut seeds: Vec<(&u32, &Tau)> = seed.iter().collect();
    seeds.sort();
    let seeds: Vec<(u32, Tau)> = seeds.into_iter().map(|(&q, &t)| (q, t)).collect();
    taint.run(sir, d, &seeds);
    taint
}

impl Taint {
    /// Add `meta` at the outputs of `receivers` (elements that sample a reset
    /// domain crossing, RDC-C01) and move the fixpoint up. τ only rises, so
    /// starting from the current fixpoint is exact.
    pub fn raise(&mut self, sir: &Sir, d: &Domains, receivers: &[u32]) {
        let seeds: Vec<(u32, Tau)> = receivers
            .iter()
            .map(|&c| sir.out_net(c))
            .filter(|&q| q != NONE)
            .map(|q| (q, Tau::META))
            .collect();
        self.run(sir, d, &seeds);
    }

    /// Raise the nets in `seeds` and propagate to the fixpoint.
    fn run(&mut self, sir: &Sir, d: &Domains, seeds: &[(u32, Tau)]) {
        if self.tau.len() < sir.net_count() {
            self.tau.resize(sir.net_count(), Tau::CLEAN);
        }
        let tau = &mut self.tau;
        let nn = tau.len();
        let mut work: VecDeque<u32> = VecDeque::new();
        let mut queued = vec![false; nn];
        for &(q, t) in seeds {
            if t > tau[q as usize] {
                tau[q as usize] = t;
                if !queued[q as usize] {
                    queued[q as usize] = true;
                    work.push_back(q);
                }
            }
        }
        while let Some(n) = work.pop_front() {
            queued[n as usize] = false;
            for &lp in sir.loads(n) {
                let c = sir.pin_cell(lp);
                let cell = &sir.cells[c as usize];
                let kind = cell.kind;
                let role = sir.pins[lp as usize].role();
                let (out, val) = if matches!(kind, CellKind::Comb(_) | CellKind::Icg) {
                    let o = sir.out_net(c);
                    if o == NONE || d.consts[o as usize].is_some() {
                        continue;
                    }
                    (o, tau[n as usize])
                } else if kind.is_sequential()
                    && (role == Role::D || role == Role::En)
                    && !matches!(kind, CellKind::Sync { .. })
                {
                    let q = sir.out_net(c);
                    if q == NONE {
                        continue;
                    }
                    let worst = data_nets(sir, c)
                        .map(|i| tau[i as usize])
                        .max()
                        .unwrap_or_default();
                    (q, worst.step(min_stages(d, c)))
                } else {
                    continue;
                };
                // τ only rises from its seed, so the seed needs no second look
                let v = val;
                if v > tau[out as usize] {
                    tau[out as usize] = v;
                    if !queued[out as usize] {
                        queued[out as usize] = true;
                        work.push_back(out);
                    }
                }
            }
        }
    }
}

/// Merge sorted `add` into sorted `into`; true when `into` grew.
fn merge(into: &mut Vec<u32>, add: &[u32]) -> bool {
    let before = into.len();
    for &x in add {
        if let Err(k) = into.binary_search(&x) {
            into.insert(k, x);
        }
    }
    into.len() != before
}

/// σ, the one reachability pass behind every "what reaches what" rule: for
/// each sequential element, the `seeds` (cells) whose output reaches one of
/// its data inputs (D, E) through combinational logic (and through clock
/// gates when `through_icg`). A seed does not count as reaching itself.
/// Values are small sorted sets merged per net; nothing enumerates paths.
pub fn reach(sir: &Sir, d: &Domains, seeds: &[u32], through_icg: bool) -> FastMap<u32, Vec<u32>> {
    let mut sigma: FastMap<u32, Vec<u32>> = FastMap::default();
    let mut work: VecDeque<u32> = VecDeque::new();
    for &t in seeds {
        let q = sir.net_of(t, Role::Q);
        if q == NONE {
            continue;
        }
        if merge(sigma.entry(q).or_default(), &[t]) {
            work.push_back(q);
        }
    }
    let mut reach: FastMap<u32, Vec<u32>> = FastMap::default();
    while let Some(n) = work.pop_front() {
        let s = std::mem::take(sigma.get_mut(&n).expect("queued nets carry σ"));
        for &lp in sir.loads(n) {
            let c = sir.pin_cell(lp);
            let k = sir.cells[c as usize].kind;
            if matches!(k, CellKind::Comb(_)) || (through_icg && k == CellKind::Icg) {
                let o = sir.out_net(c);
                if o == NONE || d.consts[o as usize].is_some() {
                    continue;
                }
                if merge(sigma.entry(o).or_default(), &s) && o != n {
                    work.push_back(o);
                }
            } else if k.is_sequential()
                && matches!(sir.pins[lp as usize].role(), Role::D | Role::En)
            {
                let e = reach.entry(c).or_default();
                for &t in &s {
                    if t != c {
                        merge(e, &[t]);
                    }
                }
            }
        }
        // put σ(n) back (a loop through n may have added to it meanwhile)
        let back = sigma.entry(n).or_default();
        if back.is_empty() {
            *back = s;
        } else {
            let unseen = back.iter().any(|x| s.binary_search(x).is_err());
            merge(back, &s);
            if unseen {
                work.push_back(n);
            }
        }
    }
    reach.retain(|_, v| !v.is_empty());
    reach
}

/// Reconvergence query (CDC-R01): sequential elements whose data inputs two
/// or more synchronizer outputs (`tails`, last stage cells) reach.
pub fn reach_sets(sir: &Sir, d: &Domains, tails: &[u32]) -> BTreeMap<u32, BTreeSet<u32>> {
    reach(sir, d, tails, true)
        .into_iter()
        .filter(|(_, v)| v.len() >= 2)
        .map(|(c, v)| (c, v.into_iter().collect()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lattice_steps() {
        assert_eq!(Tau::META.step(2), Tau::CLEAN);
        assert_eq!(Tau::META.step(3), Tau::settled(1));
        assert_eq!(Tau::settled(1).step(3), Tau::CLEAN);
        assert_eq!(Tau::settled(1).step(4), Tau::settled(2));
        assert_eq!(Tau::CLEAN.step(5), Tau::CLEAN);
        assert!(Tau::CLEAN < Tau::settled(3) && Tau::settled(3) < Tau::settled(1));
        assert!(Tau::settled(1) < Tau::META);
        assert_eq!(Tau::settled(2).label(), "settled(2)");
    }
}
