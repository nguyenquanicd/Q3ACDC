//! Mutation and metamorphic tests (roadmap P1: "catch 100% of structural
//! mutants"; "group count stable under metamorphic transforms").
//!
//! A small generated gate netlist has several clock domains, each a ring of
//! xor/flop stages, with clean 2FF synchronizers and plain unsynchronized
//! crossings between them. Each mutant breaks exactly one synchronizer in one
//! way; the analysis must lose that S01 and report the rule the spec assigns to
//! the defect. Each metamorphic transform keeps the circuit and must keep the
//! report.

use q3acdc_app::{Outcome, run_check};
use q3acdc_text::Severity;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

const DOMAINS: usize = 3;
const RING: usize = 12;

/// One crossing: source flop `q_{src}_{k}` captured in domain `dst`.
#[derive(Clone, Copy)]
struct Cross {
    src: usize,
    dst: usize,
    k: usize,
    good: bool,
}

fn crossings() -> Vec<Cross> {
    let mut v = Vec::new();
    for src in 0..DOMAINS {
        for dst in 0..DOMAINS {
            if src != dst {
                v.push(Cross {
                    src,
                    dst,
                    k: 2 + src + 3 * dst,
                    good: (src + dst) % 3 != 0,
                });
            }
        }
    }
    v
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mutant {
    /// second stage replaced by a buffer (one-stage synchronizer)
    OneStage,
    /// combinational logic of two same-domain sources before the first stage
    LogicBefore,
    /// logic between the first and the second stage
    LogicBetween,
    /// inverter between the first and the second stage
    InvBetween,
    /// the first stage also drives destination logic
    MidFanout,
    /// sources from two domains merged before the first stage
    MultiSource,
    /// synchronizer removed: the source drives destination logic directly
    Bypass,
}

/// Expected rule per spec §8.7: a lone first stage whose Q reaches logic
/// (through anything but buffers/inverters) has no chain at all, so it is U01;
/// S04 is an inverter or buffer-level break between stages.
const MUTANTS: [(Mutant, &str); 7] = [
    (Mutant::OneStage, "CDC-U01"),
    (Mutant::LogicBefore, "CDC-G01"),
    (Mutant::LogicBetween, "CDC-U01"),
    (Mutant::InvBetween, "CDC-S04"),
    (Mutant::MidFanout, "CDC-S03"),
    (Mutant::MultiSource, "CDC-M01"),
    (Mutant::Bypass, "CDC-U01"),
];

/// Cell lines of the design; `mutate` applies one mutant to crossing `c`.
fn cells(mutate: Option<(usize, Mutant)>, buffered: bool) -> Vec<String> {
    let xs = crossings();
    let mut out = Vec::new();
    // per destination flop index: the net feeding its xor B input
    let mut extra: BTreeMap<(usize, usize), String> = BTreeMap::new();
    for (ci, c) in xs.iter().enumerate() {
        let src = format!("q_{}_{}", c.src, c.k);
        let y = format!("y_{ci}");
        let m = mutate.filter(|m| m.0 == ci).map(|m| m.1);
        if !c.good || m == Some(Mutant::Bypass) {
            extra.insert((c.dst, c.k), src);
            continue;
        }
        let clk = format!("clk{}", c.dst);
        let d1 = match m {
            Some(Mutant::LogicBefore) => {
                out.push(format!(
                    "q3_xor2 mx_{ci} (.A({src}), .B(q_{}_{}), .Y(md_{ci}));",
                    c.src,
                    c.k + 1
                ));
                format!("md_{ci}")
            }
            Some(Mutant::MultiSource) => {
                let other = (0..DOMAINS).find(|&d| d != c.src && d != c.dst).unwrap();
                out.push(format!(
                    "q3_xor2 mx_{ci} (.A({src}), .B(q_{other}_{}), .Y(md_{ci}));",
                    c.k
                ));
                format!("md_{ci}")
            }
            _ if buffered => {
                out.push(format!("q3_buf bb_{ci} (.A({src}), .Y(bd_{ci}));"));
                format!("bd_{ci}")
            }
            _ => src.clone(),
        };
        out.push(format!(
            "q3_dff s1_{ci} (.CK({clk}), .D({d1}), .Q(a_{ci}));"
        ));
        let d2 = match m {
            Some(Mutant::LogicBetween) => {
                out.push(format!(
                    "q3_xor2 mb_{ci} (.A(a_{ci}), .B(q_{}_0), .Y(mb_{ci}));",
                    c.dst
                ));
                format!("mb_{ci}")
            }
            Some(Mutant::InvBetween) => {
                out.push(format!("q3_inv mb_{ci} (.A(a_{ci}), .Y(mb_{ci}));"));
                format!("mb_{ci}")
            }
            _ => format!("a_{ci}"),
        };
        if m == Some(Mutant::OneStage) {
            out.push(format!("q3_buf s2_{ci} (.A({d2}), .Y({y}));"));
        } else {
            out.push(format!("q3_dff s2_{ci} (.CK({clk}), .D({d2}), .Q({y}));"));
        }
        if m == Some(Mutant::MidFanout) {
            // the extra load joins the destination ring at a slot no crossing uses
            extra.insert((c.dst, 0), format!("a_{ci}"));
        }
        extra.insert((c.dst, c.k), y);
    }
    for d in 0..DOMAINS {
        for i in 0..RING {
            let prev = format!("q_{d}_{}", (i + RING - 1) % RING);
            let b = extra
                .get(&(d, i))
                .cloned()
                .unwrap_or_else(|| format!("q_{d}_{}", (i + RING - 2) % RING));
            out.push(format!(
                "q3_xor2 g_{d}_{i} (.A({prev}), .B({b}), .Y(n_{d}_{i}));"
            ));
            out.push(format!(
                "q3_dff f_{d}_{i} (.CK(clk{d}), .D(n_{d}_{i}), .Q(q_{d}_{i}));"
            ));
        }
    }
    out
}

/// Write the design and run the analysis. `rename` prefixes every internal
/// instance and net name; `order` permutes the cell lines.
fn run(name: &str, mut lines: Vec<String>, rename: Option<&str>, shuffle: Option<u64>) -> Outcome {
    if let Some(mut s) = shuffle {
        for i in (1..lines.len()).rev() {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            lines.swap(i, (s % (i as u64 + 1)) as usize);
        }
    }
    if let Some(p) = rename {
        lines = lines.iter().map(|l| prefix_names(l, p)).collect();
    }
    let dir: PathBuf =
        std::env::temp_dir().join(format!("q3acdc-mut-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let clks: Vec<String> = (0..DOMAINS).map(|d| format!("clk{d}")).collect();
    let mut v = format!(
        "module top ({});\n  input {};\n",
        clks.join(", "),
        clks.join(", ")
    );
    for l in &lines {
        writeln!(v, "  {l}").unwrap();
    }
    v.push_str("endmodule\n");
    let mut sdc = String::new();
    for (d, c) in clks.iter().enumerate() {
        writeln!(
            sdc,
            "create_clock -name {c} -period {} [get_ports {c}]",
            3 + d
        )
        .unwrap();
    }
    std::fs::write(dir.join("t.v"), v).unwrap();
    std::fs::write(dir.join("c.sdc"), sdc).unwrap();
    std::fs::write(
        dir.join("case.q3acdc"),
        "q3acdc 1\ntop \"top\"\nnetlist \"t.v\"\nsdc \"c.sdc\"\noption formal off\n",
    )
    .unwrap();
    let o = run_check(&dir.join("case.q3acdc"), 2);
    let _ = std::fs::remove_dir_all(&dir);
    o
}

/// Prefix instance names and nets (everything except cell types, pins and clocks).
fn prefix_names(line: &str, p: &str) -> String {
    let (ty, rest) = line.split_once(' ').unwrap();
    let (inst, conns) = rest.split_once(' ').unwrap();
    let mut out = format!("{ty} {p}{inst} ");
    let mut it = conns.split('(');
    out.push_str(it.next().unwrap());
    for part in it {
        out.push('(');
        if part.starts_with('.') || part.starts_with("clk") {
            out.push_str(part);
        } else {
            out.push_str(p);
            out.push_str(part);
        }
    }
    out
}

fn rule_counts(o: &Outcome) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for f in &o.findings {
        *m.entry(f.diag.rule.to_string()).or_insert(0) += 1;
    }
    m
}

/// (rule, objects) of every finding, with a name prefix removed, sorted.
fn finding_set(o: &Outcome, strip: &str) -> Vec<(String, Vec<String>)> {
    let mut v: Vec<_> = o
        .findings
        .iter()
        .map(|f| {
            (
                f.diag.rule.to_string(),
                f.diag
                    .objects
                    .iter()
                    .map(|s| s.replace(strip, ""))
                    .collect(),
            )
        })
        .collect();
    v.sort();
    v
}

fn groups(o: &Outcome) -> usize {
    o.cdc.as_ref().map_or(0, |c| c.groups.len())
}

fn count(m: &BTreeMap<String, usize>, r: &str) -> usize {
    m.get(r).copied().unwrap_or(0)
}

#[test]
fn baseline_matches_construction() {
    let o = run("base", cells(None, false), None, None);
    let rc = rule_counts(&o);
    let xs = crossings();
    let good = xs.iter().filter(|c| c.good).count();
    assert_eq!(count(&rc, "CDC-S01"), good, "{rc:?}");
    assert_eq!(count(&rc, "CDC-U01"), xs.len() - good, "{rc:?}");
    let errors = o
        .findings
        .iter()
        .filter(|f| f.diag.severity == Severity::Error)
        .count();
    assert_eq!(
        errors,
        xs.len() - good,
        "only the planted U01 are errors: {rc:?}"
    );
}

#[test]
fn every_structural_mutant_is_caught() {
    let base = rule_counts(&run("mbase", cells(None, false), None, None));
    let mut missed = Vec::new();
    for (ci, c) in crossings().iter().enumerate() {
        if !c.good {
            continue;
        }
        for (m, rule) in MUTANTS {
            let o = run(
                &format!("m{ci}{m:?}"),
                cells(Some((ci, m)), false),
                None,
                None,
            );
            let rc = rule_counts(&o);
            let lost_s01 = count(&rc, "CDC-S01") + 1 == count(&base, "CDC-S01");
            let flagged = count(&rc, rule) > count(&base, rule);
            if !(lost_s01 && flagged) {
                missed.push(format!("crossing {ci} {m:?}: expected {rule}, got {rc:?}"));
            }
        }
    }
    assert!(missed.is_empty(), "missed mutants:\n{}", missed.join("\n"));
}

#[test]
fn report_is_invariant_under_cell_order_and_renaming() {
    let base = run("ibase", cells(None, false), None, None);
    let want = finding_set(&base, "");
    for seed in [1u64, 0x9E3779B97F4A7C15, 12345] {
        let o = run(&format!("shuf{seed}"), cells(None, false), None, Some(seed));
        assert_eq!(finding_set(&o, ""), want, "cell order, seed {seed}");
        assert_eq!(groups(&o), groups(&base), "group count, seed {seed}");
    }
    let o = run("ren", cells(None, false), Some("zq9_"), Some(7));
    assert_eq!(finding_set(&o, "zq9_"), want, "renaming");
    assert_eq!(groups(&o), groups(&base), "group count after renaming");
}

#[test]
fn buffer_before_first_stage_keeps_the_synchronizer() {
    let base = rule_counts(&run("bbase", cells(None, false), None, None));
    let o = rule_counts(&run("buf", cells(None, true), None, None));
    for r in ["CDC-S01", "CDC-U01", "CDC-G01", "CDC-S04"] {
        assert_eq!(count(&o, r), count(&base, r), "{r}: {o:?}");
    }
}
