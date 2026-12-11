//! Rule catalog (spec §9), deterministic JSON report (§12.2) and text summary (§12.1).

use q3acdc_base::Fingerprint;
use q3acdc_cdc::{CdcResult, Finding};
use q3acdc_domain::Domains;
use q3acdc_sir::Sir;
use q3acdc_text::json::Json;
use q3acdc_text::{Diag, Severity};
use std::fmt::Write as _;

pub mod export;
pub mod hier;
pub use export::{to_html, to_sarif};

pub const TOOL_VERSION: &str = env!("CARGO_PKG_VERSION");

/// (rule, severity, description)
pub const RULES: &[(&str, Severity, &str)] = &[
    (
        "INP-E01",
        Severity::Error,
        "Manifest syntax or semantic error",
    ),
    (
        "INP-E02",
        Severity::Error,
        "Referenced file missing or unreadable",
    ),
    (
        "INP-W01",
        Severity::Warning,
        "Input port without a domain feeds a data cone",
    ),
    (
        "INP-W02",
        Severity::Warning,
        "Paths differ only in letter case",
    ),
    (
        "INP-W03",
        Severity::Warning,
        "Output port without a domain is driven from a clock domain while other outputs are declared",
    ),
    (
        "NET-E01",
        Severity::Error,
        "Netlist syntax error or construct outside the subset",
    ),
    (
        "NET-E02",
        Severity::Error,
        "Module or cell has no definition",
    ),
    ("NET-E03", Severity::Error, "Net with multiple drivers"),
    ("NET-E04", Severity::Error, "Port missing or width mismatch"),
    ("NET-E05", Severity::Error, "Constant contains x or z"),
    ("NET-E06", Severity::Error, "Recursive hierarchy"),
    ("NET-W01", Severity::Warning, "Net with loads but no driver"),
    ("NET-W02", Severity::Warning, "Combinational loop"),
    (
        "NET-W03",
        Severity::Warning,
        "inout port (treated as input and output)",
    ),
    (
        "NET-W04",
        Severity::Warning,
        "Blackbox output feeds a data cone of a sequential element",
    ),
    (
        "NET-I01",
        Severity::Info,
        "Sequential element without load (kept)",
    ),
    ("LIB-E01", Severity::Error, "Liberty syntax error"),
    (
        "LIB-W01",
        Severity::Warning,
        "clocked_on with several variables",
    ),
    (
        "LIB-W02",
        Severity::Warning,
        "Unsupported statetable/bus cell treated as blackbox",
    ),
    (
        "LIB-W03",
        Severity::Warning,
        "Duplicate cell name across Liberty files",
    ),
    ("SDC-E01", Severity::Error, "SDC/Tcl syntax error"),
    ("SDC-E02", Severity::Error, "Unsupported command (strict)"),
    ("SDC-E03", Severity::Error, "Invalid parameter value"),
    ("SDC-W01", Severity::Warning, "Pattern matches no object"),
    ("SDC-W02", Severity::Warning, "Conflicting clock relations"),
    (
        "SDC-W03",
        Severity::Warning,
        "Unsupported command (lenient)",
    ),
    (
        "SDC-W04",
        Severity::Warning,
        "proc redefines a built-in command (ignored)",
    ),
    (
        "SDC-I01",
        Severity::Info,
        "Command ignored: no CDC effect in P0",
    ),
    (
        "SDC-V01",
        Severity::Warning,
        "Asynchronous crossing without false path, -datapath_only max delay or asynchronous clock group",
    ),
    (
        "SDC-V02",
        Severity::Warning,
        "False path or multicycle path covers a synchronous path that is not a crossing",
    ),
    (
        "SDC-V03",
        Severity::Error,
        "Timing exception inside a synchronizer (between stages or to its load)",
    ),
    (
        "SDC-V04",
        Severity::Warning,
        "Gray, FIFO pointer or data-hold bus crossing without set_max_delay -datapath_only",
    ),
    (
        "SDC-V05",
        Severity::Warning,
        "Multicycle path on a data-hold crossing longer than the qualifier synchronizer latency",
    ),
    (
        "SDC-V06",
        Severity::Info,
        "Timing exception matches no path",
    ),
    (
        "SDC-V07",
        Severity::Info,
        "Clock-to-clock false path in one direction only",
    ),
    (
        "SDC-I02",
        Severity::Info,
        "set_case_analysis rising/falling treated as a constant",
    ),
    (
        "SDC-E04",
        Severity::Error,
        "Constraint command applies to no object (strict mode)",
    ),
    (
        "SDC-W05",
        Severity::Warning,
        "Constraint command applies to no object (lenient mode)",
    ),
    ("CON-E01", Severity::Error, "Invalid q3_cdc_* command"),
    ("CON-W01", Severity::Warning, "Waiver matches no finding"),
    (
        "RDC-A01",
        Severity::Warning,
        "Asynchronous reset deasserted asynchronously to the clock (no reset synchronizer)",
    ),
    (
        "RDC-A02",
        Severity::Error,
        "Asynchronous reset generated in another clock domain",
    ),
    ("RDC-S01", Severity::Info, "Reset synchronizer recognised"),
    (
        "RDC-C01",
        Severity::Warning,
        "Reset domain crossing: receiver not cleared by the source's reset",
    ),
    (
        "RDC-G01",
        Severity::Warning,
        "Reset generated by combinational logic from several sources",
    ),
    (
        "CDC-T01",
        Severity::Warning,
        "Synchronizer MTBF below the required minimum",
    ),
    (
        "CDC-F01",
        Severity::Info,
        "Bus coherency proven: at most one bit changes per update (k-induction)",
    ),
    (
        "CDC-F02",
        Severity::Warning,
        "Bus coherency violated: several bits can change in one update (counterexample)",
    ),
    (
        "CDC-F03",
        Severity::Info,
        "Bus coherency neither proven nor refuted within the bound",
    ),
    (
        "CDC-F04",
        Severity::Warning,
        "Bus coherency proof failed independent DRAT certification",
    ),
    ("HDL-E01", Severity::Error, "RTL syntax error"),
    ("MODEL-E01", Severity::Error, "Block model file invalid"),
    (
        "MODEL-I01",
        Severity::Info,
        "Instance analyzed through a block model (interface logic only)",
    ),
    (
        "ACC-E01",
        Severity::Error,
        "Accellera CDC file: Tcl syntax error",
    ),
    (
        "ACC-E02",
        Severity::Error,
        "Accellera CDC file: name not specified",
    ),
    (
        "ACC-E03",
        Severity::Error,
        "Accellera CDC file: unknown command or attribute",
    ),
    (
        "ACC-E04",
        Severity::Error,
        "Accellera CDC file: command before set_module",
    ),
    (
        "ACC-E05",
        Severity::Error,
        "Accellera CDC file: invalid attribute value",
    ),
    (
        "ACC-E06",
        Severity::Error,
        "Accellera CDC file: group name used twice",
    ),
    (
        "ACC-E07",
        Severity::Error,
        "Accellera CDC file: malformed port range",
    ),
    (
        "ACC-E08",
        Severity::Error,
        "Accellera CDC file: attribute not applicable to the port type",
    ),
    (
        "ACC-E09",
        Severity::Error,
        "Accellera CDC file: clock group names a clock that is not a clock port",
    ),
    (
        "ACC-E10",
        Severity::Error,
        "Two Accellera CDC abstractions for one module",
    ),
    (
        "ACC-W01",
        Severity::Warning,
        "Accellera CDC file: command outside the accellera_cdc namespace ignored",
    ),
    (
        "ACC-W02",
        Severity::Warning,
        "Accellera CDC file: mandatory -polarity missing",
    ),
    (
        "ACC-W03",
        Severity::Warning,
        "Accellera CDC file: attribute names an undeclared clock or reset port",
    ),
    (
        "ACC-W04",
        Severity::Warning,
        "Accellera CDC file: singular attribute spelling read as the plural",
    ),
    (
        "ACC-E20",
        Severity::Error,
        "Unsynchronized crossing into an IP pin (abstraction declares no internal synchronizer)",
    ),
    (
        "ACC-E21",
        Severity::Error,
        "Asynchronous reset into an IP pin not synchronized",
    ),
    (
        "ACC-E22",
        Severity::Error,
        "IP pin tied to the opposite of the constant its abstraction assumes",
    ),
    (
        "ACC-I20",
        Severity::Info,
        "Crossing into an IP pin synchronized inside the IP (-logic internal_sync)",
    ),
    (
        "ACC-W20",
        Severity::Warning,
        "IP pin not constant although its abstraction assumes a constant",
    ),
    (
        "ACC-I21",
        Severity::Info,
        "Crossing into an IP data pin qualified by the IP's CDC control port",
    ),
    (
        "ACC-W21",
        Severity::Warning,
        "IP clock pin not reached by any clock",
    ),
    (
        "ACC-W22",
        Severity::Warning,
        "IP data pin without -associated_to_clocks: crossings into it not checked",
    ),
    (
        "ACC-W23",
        Severity::Warning,
        "Combinational logic before a synchronizer inside an IP",
    ),
    (
        "ACC-E23",
        Severity::Error,
        "IP rdc_control generated outside the reset domain of its receiving logic",
    ),
    (
        "ACC-E24",
        Severity::Error,
        "IP rdc_control derived from an asynchronous reset",
    ),
    (
        "ACC-I22",
        Severity::Info,
        "Reset domain crossing into an IP pin blocked by the IP's rdc_control",
    ),
    (
        "ACC-W27",
        Severity::Warning,
        "Reset domain crossing into an IP pin (no internal synchronizer, no rdc_control)",
    ),
    (
        "ACC-W24",
        Severity::Warning,
        "IP clock group connected to asynchronous clocks",
    ),
    (
        "ACC-W25",
        Severity::Warning,
        "IP pin without set_port in its abstraction",
    ),
    (
        "ACC-W26",
        Severity::Warning,
        "Bits of an IP bus synchronized one by one inside the IP (not Gray coded, no control)",
    ),
    ("HDL-E02", Severity::Error, "RTL construct not supported"),
    ("HDL-E03", Severity::Error, "Include file not found"),
    ("HDL-E04", Severity::Error, "Undefined or malformed macro"),
    (
        "HDL-E05",
        Severity::Error,
        "RTL elaboration error (non-constant bound, undeclared name, bad loop)",
    ),
    (
        "HDL-E06",
        Severity::Error,
        "Positional connection cannot be mapped to a port",
    ),
    (
        "HDL-W02",
        Severity::Warning,
        "Asynchronous load of a non-constant value",
    ),
    (
        "HDL-W03",
        Severity::Warning,
        "Latch inferred in a combinational block",
    ),
    (
        "HDL-W05",
        Severity::Warning,
        "Implicit net (undeclared identifier)",
    ),
    ("HDL-W06", Severity::Warning, "Constant index out of range"),
    (
        "HDL-W07",
        Severity::Warning,
        "Mixed edge and level sensitivity list",
    ),
    (
        "HDL-W08",
        Severity::Warning,
        "Async control tested at the opposite level of its edge",
    ),
    (
        "HDL-W09",
        Severity::Warning,
        "$warning elaboration task in a generate block that is taken",
    ),
    (
        "HDL-W10",
        Severity::Warning,
        "Simulation-only process left out (initial/final, always without event control)",
    ),
    (
        "HDL-W11",
        Severity::Warning,
        "Non-synthesizable function left out (never called)",
    ),
    (
        "HDL-I01",
        Severity::Info,
        "Operator approximated by a dependency-preserving network",
    ),
    (
        "HDL-I02",
        Severity::Info,
        "$info elaboration task in a generate block that is taken",
    ),
    (
        "CLK-E01",
        Severity::Error,
        "Sequential element without clock",
    ),
    ("CLK-W01", Severity::Warning, "Clock used as data"),
    (
        "CLK-W02",
        Severity::Warning,
        "Clock through combinational logic (derived clock)",
    ),
    (
        "CLK-W03",
        Severity::Warning,
        "Sequential element with two or more clocks",
    ),
    (
        "CLK-W05",
        Severity::Warning,
        "Inferred clock (not declared in SDC)",
    ),
    (
        "CLK-I01",
        Severity::Info,
        "Clock list, root, ratio and element count",
    ),
    (
        "CLK-I02",
        Severity::Info,
        "Data path between synchronous clocks of different ratio",
    ),
    (
        "RST-I01",
        Severity::Info,
        "Asynchronous reset domains and element counts",
    ),
    ("CDC-U01", Severity::Error, "Crossing without synchronizer"),
    (
        "CDC-U02",
        Severity::Error,
        "Latch receiver, or data-hold capture whose control is not synchronized",
    ),
    (
        "CDC-S01",
        Severity::Info,
        "Recognised NFF / library synchronizer (SAFE_STRUCT)",
    ),
    (
        "CDC-S02",
        Severity::Error,
        "Synchronizer with too few stages",
    ),
    (
        "CDC-S03",
        Severity::Error,
        "Intermediate synchronizer stage has other loads",
    ),
    (
        "CDC-S04",
        Severity::Error,
        "Logic between synchronizer stages",
    ),
    (
        "CDC-G01",
        Severity::Error,
        "Combinational logic before the first stage (glitch risk)",
    ),
    (
        "CDC-M01",
        Severity::Error,
        "Sources from several domains converge into one first stage",
    ),
    (
        "CDC-D01",
        Severity::Warning,
        "One source synchronized by several receivers in the same domain",
    ),
    (
        "CDC-S05",
        Severity::Info,
        "Data-hold (MCP / handshake) capture qualified by a synchronized control",
    ),
    (
        "CDC-S06",
        Severity::Info,
        "Gray-coded bus synchronized bit-by-bit",
    ),
    (
        "CDC-S07",
        Severity::Info,
        "Asynchronous FIFO read: memory written in one domain, read in another (SAFE_STRUCT)",
    ),
    (
        "CDC-R01",
        Severity::Warning,
        "Separately synchronized signals reconverge",
    ),
    (
        "CDC-Q01",
        Severity::Info,
        "Crossing from a quasi-static source (user assumption)",
    ),
];

pub fn rules_text() -> String {
    let mut s = String::new();
    for (r, sev, d) in RULES {
        let _ = writeln!(s, "{r}  {:<7}  {d}", sev.as_str());
    }
    s
}

#[derive(Clone, Debug)]
pub struct InputFile {
    pub kind: &'static str,
    pub path: String,
    pub fingerprint: Fingerprint,
}

#[derive(Clone, Debug)]
pub struct OptionsView {
    pub min_sync_stages: u32,
    pub default_clock_relation: &'static str,
    pub sdc_mode: &'static str,
    pub input_default_domain: &'static str,
    pub max_findings_per_rule: u64,
}

/// Everything the report needs. `sir`, `dom` and `cdc` are absent when the
/// analysis stopped on input errors.
pub struct ReportData<'a> {
    pub build_id: Fingerprint,
    pub inputs: &'a [InputFile],
    pub options: &'a OptionsView,
    pub sir: Option<&'a Sir>,
    pub dom: Option<&'a Domains>,
    pub cdc: Option<&'a CdcResult>,
    /// All findings (input, structural, clock and CDC) — sorted here.
    pub findings: &'a [Finding],
    /// Waivers referenced by `Finding::waiver`.
    pub waivers: &'a [q3acdc_sdc::Waiver],
}

/// Sort key of a finding: rule, group, objects, location, message. The
/// group orders as its fixed-width hex (`None` first, as the empty string);
/// only the location is built as text.
type FindingKey<'a> = (
    &'static str,
    Option<Fingerprint>,
    &'a [String],
    String,
    &'a str,
);

fn finding_key(f: &Finding) -> FindingKey<'_> {
    (
        f.diag.rule,
        f.group,
        &f.diag.objects,
        f.diag.loc.to_string(),
        &f.diag.message,
    )
}

/// Findings in report order, duplicates removed. Borrowed when they are
/// already in that order (the usual case: `sort_findings` ran before).
pub fn sorted_findings(fs: &[Finding]) -> std::borrow::Cow<'_, [Finding]> {
    let keys: Vec<FindingKey> = fs.iter().map(finding_key).collect();
    if keys.windows(2).all(|w| w[0] < w[1]) {
        return std::borrow::Cow::Borrowed(fs);
    }
    std::borrow::Cow::Owned(order(&keys).into_iter().map(|i| fs[i].clone()).collect())
}

/// [`sorted_findings`] of an owned list, without copying the findings.
pub fn sort_findings(fs: Vec<Finding>) -> Vec<Finding> {
    let idx = {
        let keys: Vec<FindingKey> = fs.iter().map(finding_key).collect();
        order(&keys)
    };
    let mut slots: Vec<Option<Finding>> = fs.into_iter().map(Some).collect();
    idx.into_iter()
        .map(|i| slots[i].take().expect("each index once"))
        .collect()
}

/// Indices in key order (stable), the first of equal keys kept.
fn order(keys: &[FindingKey]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..keys.len()).collect();
    idx.sort_by(|&a, &b| keys[a].cmp(&keys[b]));
    idx.dedup_by(|a, b| keys[*a] == keys[*b]);
    idx
}

pub fn severity_counts(fs: &[Finding]) -> (usize, usize, usize) {
    let mut c = (0, 0, 0);
    for f in fs {
        match f.diag.severity {
            Severity::Error => c.0 += 1,
            Severity::Warning => c.1 += 1,
            Severity::Info => c.2 += 1,
        }
    }
    c
}

fn diag_json(
    d: &Diag,
    g: Option<Fingerprint>,
    w: Option<&q3acdc_sdc::Waiver>,
    wit: Option<&q3acdc_cdc::Witness>,
) -> Json {
    let mut locs = Vec::new();
    if !d.loc.is_none() {
        locs.push(Json::from(d.loc.to_string()));
    }
    let mut j = Json::obj()
        .with("rule", d.rule)
        .with("severity", d.severity.as_str())
        .with("group", g.map(|g| g.to_hex()).unwrap_or_default())
        .with("objects", d.objects.clone())
        .with("locations", Json::Arr(locs))
        .with("message", d.message.clone());
    if let Some(w) = w {
        j.push(
            "waiver",
            Json::obj()
                .with("reason", w.reason.clone())
                .with("source", w.loc.to_string()),
        );
    }
    if let Some(x) = wit {
        j.push(
            "witness",
            Json::obj().with("frames", x.frames).with(
                "signals",
                Json::Arr(
                    x.signals
                        .iter()
                        .map(|(n, v)| {
                            Json::obj()
                                .with("name", n.clone())
                                .with("values", v.clone())
                        })
                        .collect(),
                ),
            ),
        );
    }
    j
}

pub fn to_json(r: &ReportData) -> Json {
    let findings = sorted_findings(r.findings);
    let mut root = Json::obj()
        .with("format", "q3acdc-report")
        .with("format_version", 1i64)
        .with(
            "tool",
            Json::obj()
                .with("name", "q3acdc")
                .with("version", TOOL_VERSION)
                .with("build_id", r.build_id.to_hex()),
        );
    let mut inputs: Vec<&InputFile> = r.inputs.iter().collect();
    inputs.sort_by(|a, b| a.kind.cmp(b.kind).then(a.path.cmp(&b.path)));
    root.push(
        "inputs",
        Json::Arr(
            inputs
                .iter()
                .map(|i| {
                    Json::obj()
                        .with("kind", i.kind)
                        .with("path", i.path.clone())
                        .with("fingerprint", i.fingerprint.to_hex())
                })
                .collect(),
        ),
    );
    let o = r.options;
    root.push(
        "options",
        Json::obj()
            .with("min_sync_stages", o.min_sync_stages)
            .with("default_clock_relation", o.default_clock_relation)
            .with("sdc_mode", o.sdc_mode)
            .with("input_default_domain", o.input_default_domain),
    );

    let mut assumptions = Vec::new();
    let mut clocks = Vec::new();
    let mut rels = Vec::new();
    let mut resets = Vec::new();
    if let Some(d) = r.dom {
        let mut st = d.static_locs.clone();
        st.sort();
        for (obj, loc) in st {
            assumptions.push(
                Json::obj()
                    .with("kind", "static")
                    .with("object", obj)
                    .with("source", loc.to_string()),
            );
        }
        let mut order: Vec<usize> = (0..d.clocks.len()).collect();
        order.sort_by(|&a, &b| d.clocks[a].name.cmp(&d.clocks[b].name));
        for &i in &order {
            let c = &d.clocks[i];
            let cnt = d
                .seq_clocks
                .iter()
                .filter(|v| v.iter().any(|e| e.0 as usize == i))
                .count();
            clocks.push(
                Json::obj()
                    .with("name", c.name.clone())
                    .with("root", d.clocks[c.root as usize].name.clone())
                    .with("ratio", format!("{}/{}", c.ratio.0, c.ratio.1))
                    .with(
                        "period_ps",
                        c.period_ps.map(Json::Int).unwrap_or(Json::Null),
                    )
                    .with("source", c.loc.to_string())
                    .with("sequential_count", cnt),
            );
        }
        for (ai, &a) in order.iter().enumerate() {
            for &b in order.iter().skip(ai + 1) {
                rels.push(
                    Json::obj()
                        .with("a", d.clocks[a].name.clone())
                        .with("b", d.clocks[b].name.clone())
                        .with("relation", d.rel(a as u32, b as u32).as_str())
                        .with("reason", d.rel_reason(a as u32, b as u32)),
                );
            }
        }
        for rd in &d.reset_domains {
            resets.push(
                Json::obj()
                    .with("source", rd.source.clone())
                    .with("polarity", if rd.active_low { "low" } else { "high" })
                    .with("sequential_count", rd.count),
            );
        }
    }
    root.push("assumptions", Json::Arr(assumptions));
    root.push("clocks", Json::Arr(clocks));
    root.push("clock_relations", Json::Arr(rels));
    root.push("reset_domains", Json::Arr(resets));

    let mut xs = Vec::new();
    let mut gs = Vec::new();
    if let Some(c) = r.cdc {
        for x in &c.crossings {
            let mut h = q3acdc_base::Hasher128::new();
            h.write_str(&x.source);
            h.write_str(&x.dest);
            let mut j = Json::obj()
                .with("id", h.finish().to_hex())
                .with("source", x.source.clone())
                .with("dest", x.dest.clone())
                .with("source_clock", x.source_clock.clone())
                .with("dest_clock", x.dest_clock.clone())
                .with("verdict", x.verdict)
                .with("rule", x.rule);
            j.push("scheme", x.scheme.map(Json::from).unwrap_or(Json::Null));
            j.push("stages", x.stages);
            j.push("group", x.group.to_hex());
            if let Some(t) = x.template {
                j.push("template", t.id());
            }
            xs.push(j);
        }
        for g in &c.groups {
            gs.push(
                Json::obj()
                    .with("id", g.id.to_hex())
                    .with("key", g.key.clone())
                    .with("bits", g.bits)
                    .with("rule", g.rule),
            );
        }
    }
    let ncross = xs.len();
    let ngroups = gs.len();
    root.push("crossings", Json::Arr(xs));
    root.push("groups", Json::Arr(gs));
    let mut ts = Vec::new();
    if let Some(c) = r.cdc {
        for t in &c.templates {
            let mut j = Json::obj()
                .with("id", t.id.clone())
                .with("hash", t.hash.clone())
                .with("source", t.source.clone())
                .with("property", t.property.clone())
                .with("status", t.status)
                .with("engine", t.engine)
                .with("depth", t.depth)
                .with("obligations", t.obligations);
            if !t.note.is_empty() {
                j.push("note", t.note.clone());
            }
            ts.push(j);
        }
    }
    root.push("templates", Json::Arr(ts));
    let mut mt = Vec::new();
    if let Some(c) = r.cdc {
        for e in &c.mtbf {
            mt.push(
                Json::obj()
                    .with("source", e.source.clone())
                    .with("dest", e.dest.clone())
                    .with("source_clock", e.source_clock.clone())
                    .with("dest_clock", e.dest_clock.clone())
                    .with("stages", e.stages)
                    .with("log10_years", Json::Num(format!("{:.2}", e.log10_years))),
            );
        }
    }
    root.push("mtbf", Json::Arr(mt));
    root.push(
        "hierarchy",
        Json::Arr(
            hier::summary(r)
                .into_iter()
                .map(|b| {
                    Json::obj()
                        .with("block", b.path)
                        .with("errors", b.errors)
                        .with("warnings", b.warnings)
                        .with("info", b.info)
                        .with("waived", b.waived)
                        .with("crossings", b.crossings)
                        .with("unsafe_crossings", b.unsafe_crossings)
                })
                .collect(),
        ),
    );
    root.push(
        "findings",
        Json::Arr(
            findings
                .iter()
                .map(|f| {
                    diag_json(
                        &f.diag,
                        f.group,
                        f.waiver.and_then(|i| r.waivers.get(i as usize)),
                        r.cdc.and_then(|c| {
                            c.witnesses
                                .iter()
                                .find(|x| Some(x.group) == f.group && f.diag.rule == "CDC-F02")
                        }),
                    )
                })
                .collect(),
        ),
    );
    let (cells, nets, seq) = r
        .sir
        .map(|s| (s.cells.len(), s.net_count(), s.sequential_cells().count()))
        .unwrap_or((0, 0, 0));
    root.push(
        "stats",
        Json::obj()
            .with("cells", cells)
            .with("nets", nets)
            .with("sequential", seq)
            .with("crossings", ncross)
            .with("groups", ngroups),
    );
    root
}

pub fn to_text(r: &ReportData) -> String {
    let findings = sorted_findings(r.findings);
    let mut s = String::new();
    let _ = writeln!(s, "q3acdc {TOOL_VERSION} report");
    if let Some(d) = r.dom {
        let _ = writeln!(s, "clocks: {}", d.clocks.len());
        let mut names: Vec<(String, usize)> = d
            .clocks
            .iter()
            .enumerate()
            .map(|(i, c)| {
                (
                    c.name.clone(),
                    d.seq_clocks
                        .iter()
                        .filter(|v| v.iter().any(|e| e.0 as usize == i))
                        .count(),
                )
            })
            .collect();
        names.sort();
        for (n, k) in names {
            let _ = writeln!(s, "  {n}: {k} sequential element(s)");
        }
    }
    if let Some(c) = r.cdc {
        let _ = writeln!(
            s,
            "crossings: {}  groups: {}",
            c.crossings.len(),
            c.groups.len()
        );
        for e in c.mtbf.iter().take(3) {
            let _ = writeln!(
                s,
                "  mtbf 1e{:.1} years: {} -> {} ({} stages, {})",
                e.log10_years, e.source, e.dest, e.stages, e.dest_clock
            );
        }
    }
    let (e, w, i) = severity_counts(&findings);
    let _ = writeln!(s, "findings: {e} error(s), {w} warning(s), {i} info");
    let nw = findings.iter().filter(|f| f.waiver.is_some()).count();
    if nw > 0 {
        let _ = writeln!(s, "waived: {nw}");
    }
    // blocks with the most errors, then warnings (top 10)
    let mut blocks: Vec<hier::Block> = hier::summary(r)
        .into_iter()
        .filter(|b| b.errors + b.warnings > 0)
        .collect();
    if !blocks.is_empty() {
        blocks.sort_by(|a, b| {
            (b.errors, b.warnings)
                .cmp(&(a.errors, a.warnings))
                .then_with(|| a.path.cmp(&b.path))
        });
        let _ = writeln!(s, "blocks with findings: {}", blocks.len());
        for b in blocks.iter().take(10) {
            let _ = writeln!(
                s,
                "  {}: {} error(s), {} warning(s), {}/{} unsafe crossing(s)",
                b.path, b.errors, b.warnings, b.unsafe_crossings, b.crossings
            );
        }
    }
    let mut per_rule: std::collections::BTreeMap<&str, u64> = Default::default();
    for f in findings
        .iter()
        .filter(|f| f.diag.severity != Severity::Info)
    {
        let n = per_rule.entry(f.diag.rule).or_insert(0);
        *n += 1;
        if *n > r.options.max_findings_per_rule {
            continue;
        }
        let g = f
            .group
            .map(|g| g.to_hex()[..8].to_string())
            .unwrap_or_else(|| "-".into());
        let objs = if f.diag.objects.len() >= 2 && f.diag.rule.starts_with("CDC-") {
            let (last, rest) = f.diag.objects.split_last().unwrap();
            format!("{} -> {}", rest.join(", "), last)
        } else {
            f.diag.objects.join(", ")
        };
        let _ = writeln!(
            s,
            "{}  {:<7}  {}  {}  ({})  {}",
            f.diag.rule,
            f.diag.severity.as_str(),
            g,
            objs,
            f.diag.loc,
            f.diag.message
        );
        if let Some(w) = f.waiver.and_then(|i| r.waivers.get(i as usize)) {
            let _ = writeln!(s, "    waived ({}): {}", w.loc, w.reason);
        }
    }
    for (rule, n) in per_rule {
        if n > r.options.max_findings_per_rule {
            let _ = writeln!(
                s,
                "{rule}: {} more not shown (max_findings_per_rule)",
                n - r.options.max_findings_per_rule
            );
        }
    }
    s
}

#[cfg(test)]
mod tests {
    #[test]
    fn catalog_has_unique_rules() {
        let mut v: Vec<&str> = super::RULES.iter().map(|r| r.0).collect();
        let n = v.len();
        v.sort();
        v.dedup();
        assert_eq!(v.len(), n);
    }
}
