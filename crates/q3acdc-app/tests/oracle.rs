//! Slow crossing oracle (spec P0-VER-01, P0-XNG-01).
//!
//! A naive extractor written from the definition in spec §8.6, not from the
//! engine: for every sequential destination it enumerates every combinational
//! path backward from each data pin (no visited set, no phase-1 filter, no
//! sharing between destinations), classifies the leaf it reaches, and keeps the
//! pair `(source, dest)` when the two domains are asynchronous. The set of pairs
//! must equal the engine's crossing list on every corpus case and on random
//! gate netlists of at most 2,000 cells.

use q3acdc_app::{Outcome, run_check};
use q3acdc_domain::{Domains, PortDomain, Rel};
use q3acdc_sir::{CellKind, CombOp, NONE, Role, Sir};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

type Pairs = BTreeSet<(String, String)>;

/// Domain of a leaf of a data cone (spec §8.4 rule 5, §8.6, P0-XNG-03).
enum Leaf {
    Clocks(Vec<u32>),
    /// Asynchronous to every clock: async input port, blackbox output, or a
    /// quasi-static net (reported as CDC-Q01, still a crossing).
    Async,
    None,
}

struct Oracle<'a> {
    sir: &'a Sir,
    d: &'a Domains,
    on_path: Vec<bool>,
    /// Path steps taken so far (guards against an exponential cone).
    steps: u64,
}

const STEP_BUDGET: u64 = 50_000_000;

impl Oracle<'_> {
    fn clocks_of(&self, c: u32) -> Vec<u32> {
        let mut v: Vec<u32> = self.d.seq_clocks[c as usize].iter().map(|e| e.0).collect();
        v.sort();
        v.dedup();
        v
    }

    /// Name and domain of the leaf driving `n`, which ends the path.
    fn leaf(&self, n: u32, comb_static: bool) -> Option<(String, Leaf)> {
        let sir = self.sir;
        if comb_static {
            return Some((sir.net_name(n).to_string(), Leaf::Async));
        }
        let c = sir.driver_cell(n)?;
        let cell = &sir.cells[c as usize];
        let kind = cell.kind;
        if kind.is_sequential() {
            let v = self.clocks_of(c);
            return (!v.is_empty()).then(|| (sir.name_of(cell).to_string(), Leaf::Clocks(v)));
        }
        match kind {
            CellKind::InPort => {
                let name = sir
                    .ports
                    .iter()
                    .find(|p| p.1 == c)
                    .map(|p| p.0.clone())
                    .unwrap_or_else(|| sir.name_of(cell).to_string());
                let dom = match self.d.port_domain.get(&c) {
                    Some(PortDomain::Clock(k)) => Leaf::Clocks(vec![*k]),
                    Some(PortDomain::Async) => Leaf::Async,
                    _ => Leaf::None,
                };
                Some((name, dom))
            }
            // an IP abstraction declares the clocks of the pin (Accellera CDC)
            CellKind::Blackbox => match self.d.ip_src.get(&n) {
                Some(v) => {
                    let pin = sir
                        .cell_pins(c)
                        .find(|&p| sir.pin_net(p) == n)
                        .map(|p| sir.pin_name(p).to_string())
                        .unwrap();
                    Some((
                        format!("{}.{pin}", sir.name_of(cell)),
                        Leaf::Clocks(v.clone()),
                    ))
                }
                None => Some((sir.name_of(cell).to_string(), Leaf::Async)),
            },
            _ => None,
        }
    }

    fn crosses(&self, leaf: &Leaf, dest: &[u32]) -> bool {
        match leaf {
            Leaf::Async => true,
            Leaf::None => false,
            // one clock mux in front of both: a single domain
            Leaf::Clocks(v) if v.as_slice() == dest => false,
            Leaf::Clocks(v) => v
                .iter()
                .any(|&s| dest.iter().any(|&t| self.d.rel(s, t) == Rel::Asynchronous)),
        }
    }

    /// Inputs of a combinational cell that belong to a data cone: all of them,
    /// except a mux whose select is constant keeps only the selected input.
    fn inputs(&self, c: u32) -> Vec<u32> {
        let sir = self.sir;
        let pins: Vec<usize> = sir.cell_pins(c).collect();
        if { sir.cells[c as usize].kind } == CellKind::Comb(CombOp::Mux2) {
            let sel = pins
                .iter()
                .find(|&&p| sir.pin(p).role() == Role::Sel)
                .map(|&p| sir.pin_net(p));
            if let Some(v) = sel
                .filter(|&s| s != NONE)
                .and_then(|s| self.d.consts[s as usize])
            {
                let data: Vec<u32> = pins
                    .iter()
                    .filter(|&&p| sir.pin(p).role() == Role::In)
                    .map(|&p| sir.pin_net(p))
                    .collect();
                return data.get(v as usize).copied().into_iter().collect();
            }
        }
        pins.iter()
            .map(|&p| sir.pin(p))
            .filter(|p| {
                matches!(
                    p.role(),
                    Role::In | Role::Sel | Role::Clk | Role::En | Role::Te
                ) && p.net != NONE
            })
            .map(|p| p.net)
            .collect()
    }

    /// Every path from net `n` backward to a leaf.
    fn paths(&mut self, n: u32, found: &mut Vec<(String, Leaf)>) {
        self.steps += 1;
        assert!(self.steps < STEP_BUDGET, "oracle step budget exceeded");
        if self.d.consts[n as usize].is_some() {
            return;
        }
        let Some(c) = self.sir.driver_cell(n) else {
            return;
        };
        let comb = matches!(
            self.sir.cells[c as usize].kind,
            CellKind::Comb(_) | CellKind::Icg
        );
        let stat = self.d.static_nets.contains(n as usize);
        if comb && !stat {
            for i in self.inputs(c) {
                if !self.on_path[i as usize] {
                    self.on_path[i as usize] = true;
                    self.paths(i, found);
                    self.on_path[i as usize] = false;
                }
            }
            return;
        }
        if let Some(l) = self.leaf(n, comb && stat) {
            found.push(l);
        }
    }
}

fn oracle_pairs(sir: &Sir, d: &Domains) -> Pairs {
    let mut o = Oracle {
        sir,
        d,
        on_path: vec![false; sir.net_count()],
        steps: 0,
    };
    let mut out = Pairs::new();
    for c in 0..sir.cells.len() as u32 {
        let cell = &sir.cells[c as usize];
        let kind = cell.kind;
        if !kind.is_sequential() {
            continue;
        }
        let dest = o.clocks_of(c);
        if dest.is_empty() {
            continue;
        }
        let latch = matches!(kind, CellKind::Latch { .. });
        let roots: Vec<u32> = sir
            .cell_pins(c)
            .map(|p| sir.pin(p))
            .filter(|p| p.role() == Role::D || (!latch && p.role() == Role::En))
            .map(|p| p.net)
            .filter(|&n| n != NONE)
            .collect();
        let dname = sir.name_of(cell).to_string();
        let mut found = Vec::new();
        for r in roots {
            o.on_path[r as usize] = true;
            o.paths(r, &mut found);
            o.on_path[r as usize] = false;
        }
        for (s, leaf) in found {
            if o.crosses(&leaf, &dest) {
                out.insert((s, dname.clone()));
            }
        }
    }
    // output ports with a declared domain are destinations in that domain
    for (pname, pc, pn) in &sir.ports {
        let Some(dest) = d.out_domain.get(pc) else {
            continue;
        };
        let mut found = Vec::new();
        o.on_path[*pn as usize] = true;
        o.paths(*pn, &mut found);
        o.on_path[*pn as usize] = false;
        for (s, leaf) in found {
            if o.crosses(&leaf, dest) {
                out.insert((s, pname.clone()));
            }
        }
    }
    out
}

fn engine_pairs(o: &Outcome) -> Pairs {
    o.cdc
        .as_ref()
        .unwrap()
        .crossings
        .iter()
        .map(|c| (c.source.clone(), c.dest.clone()))
        .collect()
}

/// Compare oracle and engine on one finished run; `None` when the run stopped
/// before the CDC analysis (input errors).
fn compare(label: &str, o: &Outcome) -> Option<usize> {
    let (Some(sir), Some(d), Some(_)) = (&o.sir, &o.dom, &o.cdc) else {
        return None;
    };
    let want = oracle_pairs(sir, d);
    let got = engine_pairs(o);
    if want != got {
        let missed: Vec<_> = want.difference(&got).collect();
        let extra: Vec<_> = got.difference(&want).collect();
        panic!(
            "{label}: engine crossings differ from the oracle\n  missed by the engine: {missed:?}\n  not in the oracle: {extra:?}"
        );
    }
    Some(want.len())
}

/// The taint agrees with the synchronizer verdicts: a flop capturing a
/// crossing is `meta`, the last stage of an S01 chain is `clean`, and the last
/// stage of a chain with too few stages (S02) is not.
fn taint_agrees(label: &str, o: &Outcome) -> usize {
    use q3acdc_cdc::taint::Tau;
    let (Some(sir), Some(cdc)) = (&o.sir, &o.cdc) else {
        return 0;
    };
    let tau = |c: u32| cdc.taint.of(sir.out_net(c));
    for ch in &cdc.chains {
        let first = sir.cell_name(ch.first);
        let flop = matches!(
            sir.cells[ch.first as usize].kind,
            q3acdc_sir::CellKind::Flop { .. }
        );
        if flop {
            assert_eq!(
                tau(ch.first),
                Tau::META,
                "{label}: first stage '{first}' is not meta"
            );
        }
        match ch.rule {
            "CDC-S01" => assert_eq!(
                tau(ch.last),
                Tau::CLEAN,
                "{label}: S01 chain '{first}' ({} stages) ends {}",
                ch.stages,
                tau(ch.last).label()
            ),
            "CDC-S02" => assert_ne!(
                tau(ch.last),
                Tau::CLEAN,
                "{label}: S02 chain '{first}' ({} stages) ends clean",
                ch.stages
            ),
            _ => {}
        }
    }
    cdc.chains.len()
}

fn corpus_cases() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus");
    let mut out = Vec::new();
    for phase in ["p0", "p1"] {
        let Ok(rd) = std::fs::read_dir(root.join(phase)) else {
            continue;
        };
        for e in rd {
            let dir = e.unwrap().path();
            if !dir.is_dir() {
                continue;
            }
            for f in std::fs::read_dir(&dir).unwrap() {
                let f = f.unwrap().path();
                let n = f.file_name().unwrap().to_string_lossy().into_owned();
                if n.starts_with("case") && n.ends_with(".q3acdc") {
                    out.push(f);
                }
            }
        }
    }
    out.sort();
    out
}

/// RDC-C01 by naive path search (spec §8.6 for reset domains): for every
/// element `s` an asynchronous reset can clear, a depth-first walk forward
/// from its output through combinational cells only (no sharing between
/// sources) to the data pins of same-clock receivers. A pair is a crossing
/// when some reset of `s` does not also clear the receiver, unless the
/// receiver is resetless and its capture is forced off by that reset. The
/// set of (source register, receiver register) pairs must equal the
/// engine's RDC-C01 findings (one per register pair). Reset roots and the
/// reset-hold predicate come from the engine; the reachability is what is
/// checked.
fn rdc_agrees(label: &str, o: &Outcome) -> usize {
    let (Some(sir), Some(d)) = (&o.sir, &o.dom) else {
        return 0;
    };
    use q3acdc_cdc::rdc;
    let roots = rdc::reset_roots(sir, d);
    let clocks = |c: u32| -> Vec<u32> {
        let mut v: Vec<u32> = d.seq_clocks[c as usize].iter().map(|e| e.0).collect();
        v.sort();
        v.dedup();
        v
    };
    let mut want: Pairs = BTreeSet::new();
    for (&s, sroots) in &roots {
        let q = sir.net_of(s, Role::Q);
        if q == NONE {
            continue;
        }
        let mut seen = vec![false; sir.net_count()];
        let mut stack = vec![q];
        while let Some(n) = stack.pop() {
            if std::mem::replace(&mut seen[n as usize], true) {
                continue;
            }
            for &lp in sir.loads(n) {
                let c = sir.pin_cell(lp);
                let k = sir.cells[c as usize].kind;
                if matches!(k, CellKind::Comb(_)) {
                    let y = sir.out_net(c);
                    if y != NONE && d.consts[y as usize].is_none() {
                        stack.push(y);
                    }
                    continue;
                }
                if !k.is_sequential()
                    || c == s
                    || !matches!(sir.pin(lp as usize).role(), Role::D | Role::En)
                {
                    continue;
                }
                let (sc, dc) = (clocks(s), clocks(c));
                if dc.is_empty()
                    || sc
                        .iter()
                        .any(|&a| dc.iter().any(|&b| d.rel(a, b) == Rel::Asynchronous))
                {
                    continue;
                }
                let empty = BTreeSet::new();
                let droots = roots.get(&c).unwrap_or(&empty);
                if let Some(&r) = sroots.iter().find(|r| !droots.contains(r)) {
                    // the engine's reset-hold predicate, like its reset roots
                    if droots.is_empty() && rdc::reset_holds_capture(sir, d, s, c, r) {
                        continue;
                    }
                    // reported once per (source register, receiver register)
                    want.insert((
                        rdc::register_name(sir.name_of(&sir.cells[s as usize])).to_string(),
                        rdc::register_name(sir.name_of(&sir.cells[c as usize])).to_string(),
                    ));
                }
            }
        }
    }
    let got: Pairs = o
        .findings
        .iter()
        .filter(|f| f.diag.rule == "RDC-C01")
        .map(|f| (f.diag.objects[0].clone(), f.diag.objects[1].clone()))
        .collect();
    let n_got = o
        .findings
        .iter()
        .filter(|f| f.diag.rule == "RDC-C01")
        .count();
    assert_eq!(n_got, got.len(), "{label}: duplicate RDC-C01 findings");
    if want != got {
        let miss: Vec<_> = want.difference(&got).take(5).collect();
        let extra: Vec<_> = got.difference(&want).take(5).collect();
        panic!("{label}: RDC-C01 differs from the oracle: missing {miss:?}, extra {extra:?}");
    }
    got.len()
}

/// Brainstorm §5 item 6: every safe crossing names a template, and that
/// template has a certificate (proven, or a declared library cell) whose
/// parameter matches the instance. Returns the number of safe crossings.
fn templates_agree(label: &str, o: &Outcome) -> usize {
    let Some(cdc) = &o.cdc else {
        return 0;
    };
    let mut n = 0;
    for x in cdc
        .crossings
        .iter()
        .filter(|x| x.verdict.starts_with("SAFE"))
    {
        let t = x.template.unwrap_or_else(|| {
            panic!(
                "{label}: safe crossing {} -> {} has no template",
                x.source, x.dest
            )
        });
        if let q3acdc_cdc::Template::Nff(k) = t {
            assert_eq!(
                k, x.stages,
                "{label}: template of {} has the wrong stage count",
                x.dest
            );
        }
        let c = cdc
            .templates
            .iter()
            .find(|c| c.id == t.id())
            .unwrap_or_else(|| panic!("{label}: no certificate for {}", t.id()));
        assert!(
            c.status == "proven"
                || (c.status == "assumed"
                    && matches!(
                        t,
                        q3acdc_cdc::Template::LibSync | q3acdc_cdc::Template::Fifo
                    )),
            "{label}: template {} is {} ({})",
            c.id,
            c.status,
            c.note
        );
        n += 1;
    }
    n
}

#[test]
fn oracle_matches_engine_on_corpus() {
    let cases = corpus_cases();
    assert!(!cases.is_empty());
    let (mut checked, mut pairs, mut schemes, mut chains, mut rdc, mut safe) = (0, 0, 0, 0, 0, 0);
    for c in &cases {
        let o = run_check(c, 2);
        if let (Some(sir), Some(dom)) = (&o.sir, &o.dom) {
            schemes += q3acdc_cdc::scheme_oracle_check(sir, dom)
                .unwrap_or_else(|e| panic!("{}: {e}", c.display()));
        }
        chains += taint_agrees(&c.display().to_string(), &o);
        rdc += rdc_agrees(&c.display().to_string(), &o);
        safe += templates_agree(&c.display().to_string(), &o);
        if let Some(n) = compare(&c.display().to_string(), &o) {
            checked += 1;
            pairs += n;
        }
    }
    eprintln!(
        "oracle: {checked}/{} corpus cases analysed, {pairs} crossings equal, {schemes} cells classified alike, {chains} chains with consistent taint, {rdc} reset domain crossings equal, {safe} safe crossings with a template certificate",
        cases.len()
    );
    assert!(
        checked * 2 > cases.len(),
        "too few corpus cases reached the CDC analysis"
    );
    assert!(pairs > 0);
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn chance(&mut self, pct: u64) -> bool {
        self.next() % 100 < pct
    }
}

/// A random gate netlist (≤ 2,000 cells) with several clocks, a generated
/// clock, input ports with and without a domain, constant mux selects,
/// enable flops, exclusive clocks and quasi-static nets. Returns
/// (netlist, sdc, cell count).
fn random_design(seed: u64) -> (String, String, usize) {
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let nclk = 2 + r.below(3);
    let clks: Vec<String> = (0..nclk).map(|i| format!("clk{i}")).collect();
    let nin = 1 + r.below(4);
    let mut ins: Vec<String> = (0..nin).map(|i| format!("in{i}")).collect();
    let mut cells = Vec::new();
    // asynchronous resets: two ports, and one combined from both
    ins.push("rst0".into());
    ins.push("rst1".into());
    cells.push("q3_and2 rstg (.A(rst0), .B(rst1), .Y(rst01));".to_string());
    let rsts = ["rst0", "rst1", "rst01"];
    // clock nets per domain: primaries plus a generated clock on div/Q
    let mut doms: Vec<String> = clks.clone();
    cells.push("q3_inv divi (.A(divq), .Y(divd));".to_string());
    cells.push("q3_dff div (.CK(clk0), .D(divd), .Q(divq));".to_string());
    doms.push("divq".into());
    cells.push("q3_tie0 t0 (.Y(zero));".to_string());
    cells.push("q3_tie1 t1 (.Y(one));".to_string());

    struct Flop {
        name: String,
        clk: String,
        en: bool,
        rst: Option<&'static str>,
    }
    let mut flops = Vec::new();
    let mut layer0: Vec<String> = ins.clone();
    layer0.push("zero".into());
    for (di, ck) in doms.iter().enumerate() {
        for k in 0..3 + r.below(30) {
            let name = format!("f{di}_{k}");
            layer0.push(format!("{name}_q"));
            flops.push(Flop {
                name,
                clk: ck.clone(),
                en: r.chance(20),
                rst: r.chance(40).then(|| rsts[r.below(rsts.len())]),
            });
        }
    }
    let mut pool = layer0.clone();
    let mut gates = 0;
    let budget = 1900usize.saturating_sub(flops.len());
    let layers = 1 + r.below(5);
    let gtypes = [
        "q3_and2", "q3_or2", "q3_xor2", "q3_nand2", "q3_nor2", "q3_xnor2",
    ];
    let mut statics = Vec::new();
    for l in 0..layers {
        let mut next = Vec::new();
        for g in 0..r.below(budget / layers + 1) {
            if gates >= budget {
                break;
            }
            gates += 1;
            let y = format!("n{l}_{g}");
            let a = pool[r.below(pool.len())].clone();
            let b = pool[r.below(pool.len())].clone();
            let inst = format!("g{l}_{g}");
            match r.below(10) {
                0 => cells.push(format!("q3_inv {inst} (.A({a}), .Y({y}));")),
                1 => cells.push(format!("q3_buf {inst} (.A({a}), .Y({y}));")),
                2 | 3 => {
                    let s = if r.chance(50) {
                        ["zero", "one"][r.below(2)].to_string()
                    } else {
                        pool[r.below(pool.len())].clone()
                    };
                    cells.push(format!(
                        "q3_mux2 {inst} (.A({a}), .B({b}), .S({s}), .Y({y}));"
                    ));
                }
                _ => {
                    let t = gtypes[r.below(gtypes.len())];
                    cells.push(format!("{t} {inst} (.A({a}), .B({b}), .Y({y}));"));
                }
            }
            if r.chance(2) {
                statics.push(y.clone());
            }
            next.push(y);
        }
        pool.extend(next);
    }
    for f in &flops {
        let mut d = pool[r.below(pool.len())].clone();
        if r.chance(15) {
            // data-hold capture: D = S ? new : Q (or the other way round)
            let (s, x) = (
                pool[r.below(pool.len())].clone(),
                pool[r.below(pool.len())].clone(),
            );
            let hold = format!("{}_hold", f.name);
            let q = format!("{}_q", f.name);
            let (a, b) = if r.chance(50) { (x, q) } else { (q, x) };
            cells.push(format!(
                "q3_mux2 {}_m (.A({a}), .B({b}), .S({s}), .Y({hold}));",
                f.name
            ));
            d = hold;
        }
        let (rt, rp) = match f.rst {
            Some(n) => ("r", format!(", .RN({n})")),
            None => ("", String::new()),
        };
        if f.en {
            let e = pool[r.below(pool.len())].clone();
            cells.push(format!(
                "q3_dff{rt}e {} (.CK({}), .D({d}), .E({e}){rp}, .Q({}_q));",
                f.name, f.clk, f.name
            ));
        } else {
            cells.push(format!(
                "q3_dff{rt} {} (.CK({}), .D({d}){rp}, .Q({}_q));",
                f.name, f.clk, f.name
            ));
        }
    }
    let ports: Vec<String> = clks.iter().chain(ins.iter()).cloned().collect();
    let mut v = format!(
        "module top ({});\n  input {};\n",
        ports.join(", "),
        ports.join(", ")
    );
    for c in &cells {
        writeln!(v, "  {c}").unwrap();
    }
    v.push_str("endmodule\n");

    let mut sdc = String::new();
    for (i, c) in clks.iter().enumerate() {
        writeln!(
            sdc,
            "create_clock -name {c} -period {} [get_ports {c}]",
            4 + i
        )
        .unwrap();
    }
    writeln!(
        sdc,
        "create_generated_clock -name gdiv -source [get_ports clk0] -divide_by 2 [get_pins div/Q]"
    )
    .unwrap();
    if nclk >= 3 && r.chance(50) {
        writeln!(
            sdc,
            "set_clock_groups -physically_exclusive -group {{clk1}} -group {{clk2}}"
        )
        .unwrap();
    }
    if r.chance(50) {
        writeln!(
            sdc,
            "q3_cdc_input_domain -clock {} [get_ports in0]",
            clks[r.below(nclk)]
        )
        .unwrap();
    }
    for s in &statics {
        writeln!(sdc, "q3_cdc_static [get_nets {s}]").unwrap();
    }
    (v, sdc, cells.len())
}

#[test]
fn oracle_matches_engine_on_random_netlists() {
    let dir = std::env::temp_dir().join(format!("q3acdc-oracle-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut pairs = 0;
    let mut schemes = 0;
    let mut chains = 0;
    let mut rdc = 0;
    let mut safe = 0;
    let mut max_cells = 0;
    for seed in 1..=40u64 {
        let (v, sdc, n) = random_design(seed);
        assert!(n <= 2000);
        max_cells = max_cells.max(n);
        std::fs::write(dir.join("t.v"), v).unwrap();
        std::fs::write(dir.join("c.sdc"), sdc).unwrap();
        std::fs::write(
            dir.join("case.q3acdc"),
            "q3acdc 1\ntop \"top\"\nnetlist \"t.v\"\nsdc \"c.sdc\"\noption formal off\n",
        )
        .unwrap();
        let o = run_check(&dir.join("case.q3acdc"), 1 + (seed % 4) as usize);
        let label = format!("random seed {seed}");
        if let (Some(sir), Some(dom)) = (&o.sir, &o.dom) {
            schemes += q3acdc_cdc::scheme_oracle_check(sir, dom)
                .unwrap_or_else(|e| panic!("{label}: {e}"));
        }
        chains += taint_agrees(&label, &o);
        rdc += rdc_agrees(&label, &o);
        safe += templates_agree(&label, &o);
        let Some(k) = compare(&label, &o) else {
            let msgs: Vec<String> = o.findings.iter().map(|f| format!("{:?}", f.diag)).collect();
            panic!("{label}: no CDC analysis: {msgs:?}");
        };
        pairs += k;
    }
    let _ = std::fs::remove_dir_all(&dir);
    eprintln!(
        "oracle: 40 random netlists (up to {max_cells} cells), {pairs} crossings equal, {schemes} cells classified alike by the scheme rules and the recognizer, {chains} chains with consistent taint, {rdc} reset domain crossings equal, {safe} safe crossings with a template certificate"
    );
    assert!(pairs > 0);
    assert!(rdc > 0);
    assert!(safe > 0);
}
