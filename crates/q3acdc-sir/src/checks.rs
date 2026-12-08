//! Structural checks on the S-IR (spec P0-SIR-01..03): multiple drivers, undriven
//! nets, combinational loops, unloaded sequential elements. Nothing is removed.

use crate::model::*;
use q3acdc_text::Diag;

pub fn structural_checks(s: &Sir) -> Vec<Diag> {
    let mut d = Vec::new();
    for n in 0..s.net_count() as u32 {
        let nu = n as usize;
        if s.net_multi_driven(n) {
            let mut drivers: Vec<String> = s
                .pins
                .iter()
                .enumerate()
                .filter(|(_, p)| p.net == n && p.role().is_driver())
                .map(|(i, p)| format!("{}/{}", s.cell_name(s.pin_cell(i as u32)), s.sym(p.name())))
                .collect();
            drivers.sort();
            d.push(
                Diag::error(
                    "NET-E03",
                    s.net_loc(nu as u32),
                    format!(
                        "net '{}' has {} drivers: {}",
                        s.net_name(n),
                        drivers.len(),
                        drivers.join(", ")
                    ),
                )
                .with_objects(vec![s.net_name(n).to_string()]),
            );
        } else if s.net_driver[nu] == NONE && !s.loads(n).is_empty() {
            d.push(
                Diag::warning(
                    "NET-W01",
                    s.net_loc(nu as u32),
                    format!("net '{}' has loads but no driver", s.net_name(n)),
                )
                .with_objects(vec![s.net_name(n).to_string()]),
            );
        }
    }
    for c in s.sequential_cells() {
        let q = s.net_of(c, Role::Q);
        if q == NONE || s.loads(q).is_empty() {
            let cell = &s.cells[c as usize];
            d.push(
                Diag::info(
                    "NET-I01",
                    cell.loc(),
                    format!("sequential element '{}' has no load (kept)", s.cell_name(c)),
                )
                .with_objects(vec![s.cell_name(c).to_string()]),
            );
        }
    }
    d.extend(comb_loops(s));
    d
}

/// Tarjan SCC over combinational cells (iterative).
fn comb_loops(s: &Sir) -> Vec<Diag> {
    let n = s.cells.len();
    let is_comb = |c: usize| matches!(s.cells[c].kind, CellKind::Comb(_) | CellKind::Icg);
    let succ = |c: usize| -> Vec<usize> {
        let mut v = Vec::new();
        for p in s.cell_pins(c as u32) {
            let pin = &s.pins[p];
            if pin.role().is_driver() && pin.net != NONE {
                for &lp in s.loads(pin.net) {
                    let lc = s.pin_cell(lp) as usize;
                    if is_comb(lc) {
                        v.push(lc);
                    }
                }
            }
        }
        v
    };
    let mut index = vec![u32::MAX; n];
    let mut low = vec![0u32; n];
    let mut on = vec![false; n];
    let mut stack: Vec<usize> = Vec::new();
    let mut idx = 0u32;
    let mut out = Vec::new();
    for root in 0..n {
        if !is_comb(root) || index[root] != u32::MAX {
            continue;
        }
        let mut work: Vec<(usize, Vec<usize>, usize)> = vec![(root, succ(root), 0)];
        index[root] = idx;
        low[root] = idx;
        idx += 1;
        stack.push(root);
        on[root] = true;
        while let Some(top) = work.last_mut() {
            let v = top.0;
            if top.2 < top.1.len() {
                let w = top.1[top.2];
                top.2 += 1;
                if index[w] == u32::MAX {
                    index[w] = idx;
                    low[w] = idx;
                    idx += 1;
                    stack.push(w);
                    on[w] = true;
                    let sw = succ(w);
                    work.push((w, sw, 0));
                } else if on[w] {
                    low[v] = low[v].min(index[w]);
                }
            } else {
                let self_loop = top.1.contains(&v);
                work.pop();
                if let Some(parent) = work.last() {
                    let p = parent.0;
                    low[p] = low[p].min(low[v]);
                }
                if low[v] == index[v] {
                    let mut comp = Vec::new();
                    loop {
                        let w = stack.pop().unwrap();
                        on[w] = false;
                        comp.push(w);
                        if w == v {
                            break;
                        }
                    }
                    if comp.len() > 1 || self_loop {
                        let mut names: Vec<String> = comp
                            .iter()
                            .map(|&c| s.cell_name(c as u32).to_string())
                            .collect();
                        names.sort();
                        let first = comp
                            .iter()
                            .min_by_key(|&&c| s.cell_name(c as u32))
                            .copied()
                            .unwrap();
                        out.push(
                            Diag::warning(
                                "NET-W02",
                                s.cells[first].loc(),
                                format!(
                                    "combinational loop through {} cell(s): {}",
                                    names.len(),
                                    names.join(", ")
                                ),
                            )
                            .with_objects(names),
                        );
                    }
                }
            }
        }
    }
    out
}
