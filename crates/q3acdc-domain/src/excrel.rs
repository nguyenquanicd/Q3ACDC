//! Clock relations declared by timing exceptions (A2).
//!
//! `set_false_path -from [get_clocks A] -to [get_clocks B]` (setup checks
//! removed, no `-through`) declares A and B asynchronous, like
//! `set_clock_groups -asynchronous`. In one direction only the pair is still
//! asynchronous for CDC (data crosses between unrelated timing in both
//! directions) and SDC-V07 notes that STA still times the reverse direction.
//! A relation that contradicts `set_clock_groups` is SDC-W02, the clock
//! groups being kept; so is a clock-to-clock multicycle path between clocks
//! declared asynchronous.

use crate::{ClockInfo, Rel};
use q3acdc_sdc::{Constraints, ExcKind};
use q3acdc_text::{Diag, Loc};
use std::collections::{BTreeMap, BTreeSet};

/// Apply the clock-to-clock false paths of `cons` to the relation matrix.
/// `groups` holds the pairs `set_clock_groups` declared (smaller id first).
pub(crate) fn exception_relations(
    cons: &Constraints,
    clocks: &[ClockInfo],
    groups: &BTreeMap<(usize, usize), Rel>,
    rel: &mut [Rel],
    why: &mut [&'static str],
    diags: &mut Vec<Diag>,
) {
    if cons.exceptions.is_empty() {
        return;
    }
    let nc = clocks.len();
    let idx = |n: &str| clocks.iter().position(|c| c.name == n);
    let pairs = |f: &[&str], t: &[&str]| -> Vec<(usize, usize)> {
        let mut v = Vec::new();
        for a in f.iter().filter_map(|n| idx(n)) {
            for b in t.iter().filter_map(|n| idx(n)) {
                if a != b {
                    v.push((a, b));
                }
            }
        }
        v
    };
    // directional clock pairs with a false path, and its first declaration
    let mut fp: BTreeMap<(usize, usize), Loc> = BTreeMap::new();
    let mut order: Vec<(usize, usize)> = Vec::new();
    for x in &cons.exceptions {
        let ExcKind::FalsePath { setup: true, .. } = x.kind else {
            continue;
        };
        let Some((f, t)) = x.clock_pair() else {
            continue;
        };
        for p in pairs(&f, &t) {
            if let std::collections::btree_map::Entry::Vacant(e) = fp.entry(p) {
                e.insert(x.loc);
                order.push(p);
            }
        }
    }
    let mut done = BTreeSet::new();
    for (a, b) in order {
        let key = (a.min(b), a.max(b));
        if !done.insert(key) {
            continue;
        }
        let loc = fp[&(a, b)];
        let names = vec![clocks[key.0].name.clone(), clocks[key.1].name.clone()];
        match groups.get(&key) {
            Some(Rel::Exclusive) => {
                diags.push(
                    Diag::warning(
                        "SDC-W02",
                        loc,
                        format!(
                            "false path between clocks '{}' and '{}' declares them asynchronous, \
                             but set_clock_groups declares them exclusive; the clock groups are kept",
                            clocks[a].name, clocks[b].name
                        ),
                    )
                    .with_objects(names),
                );
                continue;
            }
            // already asynchronous by set_clock_groups
            Some(_) => continue,
            None => {}
        }
        rel[a * nc + b] = Rel::Asynchronous;
        rel[b * nc + a] = Rel::Asynchronous;
        why[a * nc + b] = "set_false_path";
        why[b * nc + a] = "set_false_path";
        if !fp.contains_key(&(b, a)) {
            diags.push(
                Diag::info(
                    "SDC-V07",
                    loc,
                    format!(
                        "false path from clock '{}' to '{}' in one direction only: STA still times \
                         '{}' -> '{}'; the pair is asynchronous for CDC",
                        clocks[a].name, clocks[b].name, clocks[b].name, clocks[a].name
                    ),
                )
                .with_objects(vec![clocks[a].name.clone(), clocks[b].name.clone()]),
            );
        }
    }
    // a multicycle path between clocks declared asynchronous
    for x in &cons.exceptions {
        let ExcKind::Multicycle { .. } = x.kind else {
            continue;
        };
        let Some((f, t)) = x.clock_pair() else {
            continue;
        };
        if let Some((a, b)) = pairs(&f, &t).into_iter().find(|&(a, b)| {
            rel[a * nc + b] == Rel::Asynchronous
                && matches!(why[a * nc + b], "set_clock_groups" | "set_false_path")
        }) {
            diags.push(
                Diag::warning(
                    "SDC-W02",
                    x.loc,
                    format!(
                        "set_multicycle_path between clocks '{}' and '{}', which {} declares asynchronous",
                        clocks[a].name,
                        clocks[b].name,
                        why[a * nc + b]
                    ),
                )
                .with_objects(vec![clocks[a].name.clone(), clocks[b].name.clone()]),
            );
        }
    }
}
