//! Q3ACDC application layer: manifest, pipeline (`run_check`) and exit codes.
//! Every phase is a pure function of its inputs (P0-INC-04).

pub mod cache;
pub mod cone;
pub mod manifest;
pub mod templates;
pub mod tokenfp;

use manifest::{FileKind, Manifest};
use q3acdc_base::os::{join_rel, read_text};
use q3acdc_base::par::par_map;
use q3acdc_base::{Fingerprint, Hasher128};
use q3acdc_cdc::{CdcResult, Finding};
use q3acdc_domain::{DefaultRel, Domains, InputDefault};
use q3acdc_netlist::{Library, SourceFile, parse_liberty, parse_netlist_par};
use q3acdc_report::{InputFile, OptionsView, ReportData};
use q3acdc_sdc::{Constraints, Interp, SdcMode};
use q3acdc_sir::{ElabInput, Sir, elaborate, elaborate_consuming};
use q3acdc_text::glob::{glob_match, obj_match};
use q3acdc_text::json::Json;
use q3acdc_text::{Diag, Loc, Severity};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const EXIT_OK: i32 = 0;
pub const EXIT_VIOLATION: i32 = 1;
pub const EXIT_INPUT: i32 = 2;
pub const EXIT_INTERNAL: i32 = 3;
/// A lone netlist at least this large is parsed while it is elaborated
/// (`parse_netlist_stream`); `Q3ACDC_STREAM_MIN` (bytes) overrides it.
const STREAM_MIN_BYTES: usize = 4 << 20;

pub struct Outcome {
    pub manifest: Option<Manifest>,
    pub inputs: Vec<InputFile>,
    pub options: OptionsView,
    pub sir: Option<Sir>,
    pub cons: Option<Constraints>,
    pub dom: Option<Domains>,
    pub cdc: Option<CdcResult>,
    pub findings: Vec<Finding>,
    pub exit_code: i32,
}

impl Outcome {
    /// Files this run read: the manifest, every input and every include.
    pub fn dependencies(&self, manifest_path: &Path) -> Vec<PathBuf> {
        let base = manifest_path.parent().unwrap_or(Path::new("."));
        let mut v = vec![manifest_path.to_path_buf()];
        v.extend(self.inputs.iter().map(|i| join_rel(base, &i.path)));
        v
    }

    pub fn report_data(&self) -> ReportData<'_> {
        ReportData {
            build_id: build_id(),
            inputs: &self.inputs,
            options: &self.options,
            sir: self.sir.as_ref(),
            dom: self.dom.as_ref(),
            cdc: self.cdc.as_ref(),
            findings: &self.findings,
            waivers: self
                .cons
                .as_ref()
                .map(|c| c.waivers.as_slice())
                .unwrap_or(&[]),
        }
    }
    pub fn json(&self) -> Json {
        q3acdc_report::to_json(&self.report_data())
    }
    pub fn text(&self) -> String {
        q3acdc_report::to_text(&self.report_data())
    }
}

pub fn build_id() -> Fingerprint {
    let mut h = Hasher128::new();
    h.write_str("q3acdc");
    h.write_str(q3acdc_report::TOOL_VERSION);
    h.write_str("p0");
    h.finish()
}

/// Analyze the block of `manifest` (its top module) and build its block
/// model for the file `out`, with locations relative to that file. Returns
/// the model and the block's cell count, or the run when it has input errors.
pub fn block_model(
    manifest: &Path,
    out: &Path,
    threads: usize,
) -> Result<(q3acdc_sir::BlockModel, usize), Box<Outcome>> {
    let o = run_with_cache(manifest, threads, true, None);
    let Some(sir) = o.sir.as_ref().filter(|_| o.exit_code != EXIT_INPUT) else {
        return Err(Box::new(o));
    };
    let count = |s: Severity| o.findings.iter().filter(|f| f.diag.severity == s).count();
    let summary = (
        count(Severity::Error),
        count(Severity::Warning),
        count(Severity::Info),
    );
    let mut bm = q3acdc_sir::blockmodel::extract(sir, summary);
    // declared output domains, by port (all bits together)
    if let Some(dom) = o.dom.as_ref() {
        for (&pc, ks) in &dom.out_domain {
            let bit = sir.cell_name(pc);
            let base = match (bit.ends_with(']'), bit.rfind('[')) {
                (true, Some(i)) => &bit[..i],
                _ => bit,
            };
            if let Some(p) = bm.ports.iter_mut().find(|p| p.name == base) {
                p.clocks
                    .extend(ks.iter().map(|&k| dom.clocks[k as usize].name.clone()));
                p.clocks.sort();
                p.clocks.dedup();
            }
        }
    }
    // locations: relative to the block manifest -> relative to the model file
    let mdir = manifest.parent().unwrap_or(Path::new("."));
    let odir = match out.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    bm.map_files(|p| relative_path(&odir, &join_rel(mdir, p)));
    Ok((bm, sir.cells.len()))
}

/// The Accellera CDC 1.0 abstraction (Tcl format) of the block of
/// `manifest` (its top module), or the run when it has input errors.
pub fn accellera_abstraction(manifest: &Path, threads: usize) -> Result<String, Box<Outcome>> {
    let o = run_with_cache(manifest, threads, true, None);
    let (Some(sir), Some(dom), Some(cdc), Some(m)) = (
        o.sir.as_ref(),
        o.dom.as_ref(),
        o.cdc.as_ref(),
        o.manifest.as_ref(),
    ) else {
        return Err(Box::new(o));
    };
    if o.exit_code == EXIT_INPUT {
        return Err(Box::new(o));
    }
    let am = q3acdc_cdc::ip::abstract_block(sir, dom, cdc, &m.top);
    let count = |s: Severity| o.findings.iter().filter(|f| f.diag.severity == s).count();
    let header = vec![
        "IP abstraction for clock and reset domain crossing integration".to_string(),
        "(Accellera CDC 1.0, Tcl format, clause 6)".to_string(),
        format!(
            "tool name q3acdc, tool version {}",
            q3acdc_report::TOOL_VERSION
        ),
        format!(
            "block analysis: {} error(s), {} warning(s), {} info",
            count(Severity::Error),
            count(Severity::Warning),
            count(Severity::Info)
        ),
    ];
    Ok(q3acdc_sdc::accellera::write(&am, &header))
}

/// Closed-box CDC integrity assertions (Accellera CDC 1.0 clause 8) for
/// every module of the Accellera CDC Tcl file `tcl`: one checker module and
/// one `bind` per module. Errors of the file are returned as text.
/// The modules of an Accellera Tcl abstraction, or its errors as text.
fn load_abstraction(tcl: &Path) -> Result<(String, Vec<q3acdc_sdc::accellera::AccModule>), String> {
    let src = read_text(tcl).map_err(|e| format!("cannot read '{}': {e}", tcl.display()))?;
    let name = tcl
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let file: Arc<str> = Arc::from(name.as_str());
    let (mods, d) = q3acdc_sdc::accellera::parse(&file, &src);
    let errs: Vec<String> = d
        .iter()
        .filter(|x| x.severity == Severity::Error)
        .map(|x| format!("{}  ({})  {}", x.rule, x.loc, x.message))
        .collect();
    if !errs.is_empty() {
        return Err(errs.join("\n"));
    }
    if mods.is_empty() {
        return Err(format!("'{name}' describes no module"));
    }
    Ok((name, mods))
}

/// IP-XACT (IEEE 1685-2022) form of a Tcl abstraction, with the Accellera
/// CDC 1.0 clause 7 vendor extensions (draft: placeholder namespace), one
/// document per module.
pub fn accellera_ipxact(tcl: &Path) -> Result<Vec<(String, String)>, String> {
    let (name, mods) = load_abstraction(tcl)?;
    let header = vec![
        "IP abstraction for clock and reset domain crossing integration".to_string(),
        "(Accellera CDC 1.0, IP-XACT vendor extensions, clause 7)".to_string(),
        format!(
            "generated by q3acdc {} from {name}",
            q3acdc_report::TOOL_VERSION
        ),
    ];
    Ok(mods
        .iter()
        .map(|m| (m.name.clone(), q3acdc_sdc::ipxact::write(m, &header)))
        .collect())
}

pub fn accellera_sva(tcl: &Path) -> Result<String, String> {
    let (name, mods) = load_abstraction(tcl)?;
    let header = vec![
        "Closed-box CDC integrity assertions (Accellera CDC 1.0, clause 8)".to_string(),
        format!(
            "generated by q3acdc {} from {name}",
            q3acdc_report::TOOL_VERSION
        ),
    ];
    Ok(mods
        .iter()
        .enumerate()
        .map(|(i, m)| q3acdc_sdc::accellera::sva(m, if i == 0 { &header } else { &[] }))
        .collect::<Vec<_>>()
        .join("\n"))
}

/// `p` (relative to directory `dir`, both `/`-separated) relative to the
/// manifest: joined and normalised; absolute paths are kept.
pub fn model_rel_path(dir: &str, p: &str) -> String {
    let abs = p.starts_with('/') || p.as_bytes().get(1) == Some(&b':');
    if abs || dir.is_empty() {
        return p.to_string();
    }
    let mut parts: Vec<&str> = Vec::new();
    for s in dir.split('/').chain(p.split('/')) {
        match s {
            "" | "." => {}
            ".." if parts.last().is_some_and(|l| *l != "..") => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

/// Path of `target` relative to directory `from` (`/` separators), or the
/// absolute target when they share no root (another drive).
pub fn relative_path(from: &Path, target: &Path) -> String {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let (f, t) = (canon(from), canon(target));
    let fc: Vec<_> = f.components().collect();
    let tc: Vec<_> = t.components().collect();
    if fc.first() != tc.first() {
        return t.to_string_lossy().replace('\\', "/");
    }
    let common = fc.iter().zip(&tc).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> = vec!["..".into(); fc.len() - common];
    parts.extend(
        tc[common..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    parts.join("/")
}

/// Token-level fingerprint: comments removed, whitespace runs collapsed (P0-INC-03).
pub fn token_fingerprint(kind: &FileKind, src: &str) -> Fingerprint {
    let mut t = tokenfp::TokenFp::new(slash_comments(kind));
    t.feed(src);
    t.finish()
}

/// Whether a file kind has `//` and `/* */` comments (otherwise `#`).
fn slash_comments(kind: &FileKind) -> bool {
    matches!(kind, FileKind::Netlist | FileKind::Rtl | FileKind::Liberty)
}

fn is_input_rule(r: &str) -> bool {
    // SDC-V*: constraint validation findings (design-level, not input errors)
    ["INP-", "NET-", "LIB-", "SDC-", "CON-", "HDL-", "MODEL-"]
        .iter()
        .any(|p| r.starts_with(p))
        && !r.starts_with("SDC-V")
        // Accellera CDC file errors (ACC-E20.. are integration findings)
        || r.strip_prefix("ACC-E").and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| n < 20)
}

fn has_input_error(ds: &[Diag]) -> bool {
    ds.iter()
        .any(|d| d.severity == Severity::Error && is_input_rule(d.rule))
}

fn options_view(m: &Manifest) -> OptionsView {
    let o = &m.options;
    OptionsView {
        min_sync_stages: o.min_sync_stages,
        default_clock_relation: if o.default_async {
            "asynchronous"
        } else {
            "synchronous"
        },
        sdc_mode: if o.sdc_strict { "strict" } else { "lenient" },
        input_default_domain: if o.input_async {
            "asynchronous"
        } else {
            "none"
        },
        max_findings_per_rule: o.max_findings_per_rule,
    }
}

fn run_constraints(
    sir: &Sir,
    m: &Manifest,
    texts: &BTreeMap<usize, String>,
) -> (Constraints, Vec<Diag>) {
    let mode = if m.options.sdc_strict {
        SdcMode::Strict
    } else {
        SdcMode::Lenient
    };
    let mut it = Interp::new(sir, mode);
    // SDC files first, then q3cdc files, each in manifest order.
    for kind in [FileKind::Sdc, FileKind::Cdc] {
        for (i, f) in m.files.iter().enumerate() {
            if f.kind == kind
                && let Some(src) = texts.get(&i)
            {
                let file: Arc<str> = Arc::from(f.path.as_str());
                it.run_file(&file, src);
            }
        }
    }
    (it.cons, it.diags)
}

fn finish(mut o: Outcome, diags: Vec<Diag>, extra: Vec<Finding>) -> Outcome {
    o.findings = diags
        .into_iter()
        .map(|d| Finding {
            diag: d,
            group: None,
            waiver: None,
        })
        .collect();
    o.findings.extend(extra);
    apply_waivers(&mut o);
    o.findings = q3acdc_report::sort_findings(std::mem::take(&mut o.findings));
    o.exit_code = if o
        .findings
        .iter()
        .any(|f| f.diag.severity == Severity::Error && is_input_rule(f.diag.rule))
    {
        EXIT_INPUT
    } else if o.findings.iter().any(|f| {
        f.diag.severity == Severity::Error
            && f.waiver.is_none()
            && (f.diag.rule.starts_with("CLK-")
                || f.diag.rule.starts_with("CDC-")
                || f.diag.rule.starts_with("RDC-")
                // an exception inside a synchronizer (SDC-V03)
                || f.diag.rule.starts_with("SDC-V")
                // IP integration findings (Accellera CDC abstractions)
                || f.diag.rule.starts_with("ACC-E2"))
    }) {
        EXIT_VIOLATION
    } else {
        EXIT_OK
    };
    o
}

/// Mark findings covered by `q3_cdc_waive`; input errors cannot be waived.
/// A waiver that covers nothing is reported (CON-W01) so stale waivers surface.
fn apply_waivers(o: &mut Outcome) {
    let Some(cons) = o.cons.as_ref() else { return };
    if cons.waivers.is_empty() {
        return;
    }
    let mut used = vec![false; cons.waivers.len()];
    for f in o.findings.iter_mut() {
        if f.diag.severity == Severity::Error && is_input_rule(f.diag.rule) {
            continue;
        }
        let objs = &f.diag.objects;
        let (dest, srcs) = match objs.split_last() {
            Some((l, r)) => (Some(l), r),
            None => (None, &objs[..0]),
        };
        for (i, w) in cons.waivers.iter().enumerate() {
            let ok = glob_match(&w.rule, f.diag.rule)
                && w.from
                    .as_ref()
                    .is_none_or(|g| srcs.iter().any(|s| obj_match(g, s)))
                && w.to
                    .as_ref()
                    .is_none_or(|g| dest.is_some_and(|d| obj_match(g, d)))
                && w.objects
                    .as_ref()
                    .is_none_or(|g| objs.iter().any(|s| obj_match(g, s)));
            if ok {
                f.waiver = Some(i as u32);
                used[i] = true;
                break;
            }
        }
    }
    for (i, w) in cons.waivers.iter().enumerate() {
        if !used[i] {
            o.findings.push(Finding {
                diag: Diag::warning(
                    "CON-W01",
                    w.loc,
                    format!("waiver for '{}' matches no finding", w.rule),
                ),
                group: None,
                waiver: None,
            });
        }
    }
}

/// Read inputs and stop after input checks (`q3acdc parse`) or run the full analysis.
pub fn run(manifest_path: &Path, threads: usize, full: bool) -> Outcome {
    run_with_cache(manifest_path, threads, full, None)
}

/// `run`, reusing formal results from `cache` when the bus models are unchanged.
pub fn run_with_cache(
    manifest_path: &Path,
    threads: usize,
    full: bool,
    cache: Option<&cache::Cache>,
) -> Outcome {
    let mut out = Outcome {
        manifest: None,
        inputs: Vec::new(),
        options: options_view(&Manifest::default()),
        sir: None,
        cons: None,
        dom: None,
        cdc: None,
        findings: Vec::new(),
        exit_code: EXIT_OK,
    };
    let mfile: Arc<str> = Arc::from(
        manifest_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
            .as_str(),
    );
    let msrc = match read_text(manifest_path) {
        Ok(s) => s,
        Err(e) => {
            return finish(
                out,
                vec![
                    Diag::error("INP-E02", Loc::none(), format!("cannot read manifest: {e}"))
                        .with_objects(vec![mfile.to_string()]),
                ],
                vec![],
            );
        }
    };
    let (m, mut diags) = manifest::parse_manifest(&mfile, &msrc);
    out.options = options_view(&m);
    if has_input_error(&diags) {
        out.manifest = Some(m);
        return finish(out, diags, vec![]);
    }
    let base = manifest_path.parent().unwrap_or(Path::new("."));

    // INP-W02: paths that differ only in case
    let mut lower: BTreeMap<String, &str> = BTreeMap::new();
    for f in &m.files {
        let l = f.path.to_lowercase();
        if let Some(prev) = lower.get(&l) {
            if *prev != f.path {
                diags.push(
                    Diag::warning(
                        "INP-W02",
                        f.loc,
                        format!("paths '{}' and '{}' differ only in case", prev, f.path),
                    )
                    .with_objects(vec![f.path.clone()]),
                );
            }
        } else {
            lower.insert(l, &f.path);
        }
    }

    // read all files
    let mut tm = Timer::new();
    let stream_min: usize = std::env::var("Q3ACDC_STREAM_MIN")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(STREAM_MIN_BYTES);
    let nl_idx: Vec<usize> = (0..m.files.len())
        .filter(|&i| m.files[i].kind == FileKind::Netlist)
        .collect();
    // A lone large netlist of a netlist-only design is not read here: it is
    // read piece by piece while it is parsed, so its text is never held whole
    // (`parse_netlist_stream_file`).
    let mut deferred: Option<(usize, usize)> = match nl_idx.as_slice() {
        [i] if !m.files.iter().any(|f| f.kind == FileKind::Rtl)
            && std::fs::metadata(join_rel(base, &m.files[*i].path))
                .is_ok_and(|md| md.is_file() && md.len() >= stream_min as u64) =>
        {
            Some((*i, 0))
        }
        _ => None,
    };
    let all_idx: Vec<usize> = (0..m.files.len()).collect();
    let reads: Vec<Option<Result<String, String>>> = par_map(&all_idx, threads, |&i| {
        if deferred.is_some_and(|d| d.0 == i) {
            return None;
        }
        Some(read_text(&join_rel(base, &m.files[i].path)).map_err(|e| e.to_string()))
    });
    let mut texts: BTreeMap<usize, String> = BTreeMap::new();
    for (i, (f, r)) in m.files.iter().zip(reads).enumerate() {
        match r {
            None => {
                // fingerprint filled in once the file has been read
                if let Some(d) = deferred.as_mut() {
                    d.1 = out.inputs.len();
                }
                out.inputs.push(InputFile {
                    kind: f.kind.as_str(),
                    path: f.path.clone(),
                    fingerprint: Fingerprint::of_str(""),
                });
            }
            Some(Ok(s)) => {
                out.inputs.push(InputFile {
                    kind: f.kind.as_str(),
                    path: f.path.clone(),
                    fingerprint: token_fingerprint(&f.kind, &s),
                });
                texts.insert(i, s);
            }
            Some(Err(e)) => diags.push(
                Diag::error("INP-E02", f.loc, format!("cannot read '{}': {e}", f.path))
                    .with_objects(vec![f.path.clone()]),
            ),
        }
    }
    // read the deferred netlist after all (a fallback): text and fingerprint
    let load_deferred = |deferred: &mut Option<(usize, usize)>,
                         texts: &mut BTreeMap<usize, String>,
                         inputs: &mut Vec<InputFile>,
                         diags: &mut Vec<Diag>| {
        let Some((i, slot)) = deferred.take() else {
            return;
        };
        let f = &m.files[i];
        match read_text(&join_rel(base, &f.path)) {
            Ok(s) => {
                inputs[slot].fingerprint = token_fingerprint(&f.kind, &s);
                texts.insert(i, s);
            }
            Err(e) => {
                inputs.remove(slot);
                diags.push(
                    Diag::error("INP-E02", f.loc, format!("cannot read '{}': {e}", f.path))
                        .with_objects(vec![f.path.clone()]),
                );
            }
        }
    };
    if has_input_error(&diags) {
        load_deferred(&mut deferred, &mut texts, &mut out.inputs, &mut diags);
        out.manifest = Some(m);
        return finish(out, diags, vec![]);
    }

    // parse netlists in parallel; merge in manifest order (P0-INC-05)
    let parse_netlists = |texts: &BTreeMap<usize, String>| -> (Vec<SourceFile>, Vec<Diag>) {
        let parsed: Vec<(SourceFile, Vec<Diag>)> = par_map(&nl_idx, threads, |&i| {
            let file: Arc<str> = Arc::from(m.files[i].path.as_str());
            // a lone large netlist is parsed in parallel chunks itself
            let inner = if nl_idx.len() == 1 { threads } else { 1 };
            parse_netlist_par(&file, &texts[&i], inner)
        });
        let mut files = Vec::new();
        let mut diags = Vec::new();
        for (sf, d) in parsed {
            files.push(sf);
            diags.extend(d);
        }
        (files, diags)
    };
    // A netlist-only design gives up the top module's instances to the
    // elaborator, which frees each once built (lower peak memory). If sync
    // cells turn out to be declared later, the netlists are parsed again.
    let consume = !m.files.iter().any(|f| f.kind == FileKind::Rtl)
        && !m
            .files
            .iter()
            .enumerate()
            .any(|(i, f)| f.kind == FileKind::Sdc && texts[&i].contains("sync_cell"));
    if !consume {
        load_deferred(&mut deferred, &mut texts, &mut out.inputs, &mut diags);
        if has_input_error(&diags) {
            out.manifest = Some(m);
            return finish(out, diags, vec![]);
        }
    }
    // A very large lone netlist is parsed while it is elaborated, so its
    // instances never all exist at once (`parse_netlist_stream`).
    let mut stream = None;
    let mut streamed_file = None;
    if let Some((i, slot)) = deferred {
        let f = &m.files[i];
        let file: Arc<str> = Arc::from(f.path.as_str());
        let mut fp = tokenfp::TokenFp::new(slash_comments(&f.kind));
        let r = q3acdc_netlist::parse_netlist_stream_file(
            &file,
            &join_rel(base, &f.path),
            threads,
            &m.top,
            &mut |s| fp.feed(s),
        );
        if let Some((sf, st)) = r {
            out.inputs[slot].fingerprint = fp.finish();
            stream = Some(st);
            streamed_file = Some(sf);
        } else {
            load_deferred(&mut deferred, &mut texts, &mut out.inputs, &mut diags);
            if has_input_error(&diags) {
                out.manifest = Some(m);
                return finish(out, diags, vec![]);
            }
        }
    }
    let (mut files, d) = match nl_idx.as_slice() {
        _ if streamed_file.is_some() => (vec![streamed_file.take().unwrap()], Vec::new()),
        [i] if consume && texts[i].len() >= stream_min => {
            let file: Arc<str> = Arc::from(m.files[*i].path.as_str());
            match q3acdc_netlist::parse_netlist_stream(&file, &texts[i], threads, &m.top) {
                Some((sf, st)) => {
                    stream = Some(st);
                    (vec![sf], Vec::new())
                }
                None => parse_netlists(&texts),
            }
        }
        _ => parse_netlists(&texts),
    };
    diags.extend(d);
    let mut lib = Library::default();
    for (i, f) in m.files.iter().enumerate() {
        if f.kind == FileKind::Liberty {
            let file: Arc<str> = Arc::from(f.path.as_str());
            diags.extend(parse_liberty(&file, &texts[&i], &mut lib));
        }
    }
    // block models
    let mut models: Vec<q3acdc_sir::BlockModel> = Vec::new();
    for (i, f) in m.files.iter().enumerate() {
        if f.kind == FileKind::Model {
            match q3acdc_sir::BlockModel::parse(&texts[&i], &f.path) {
                Ok(mut bm) => {
                    // locations are relative to the model file: make them
                    // relative to this manifest
                    let dir = f.path.rsplit_once('/').map_or("", |x| x.0);
                    bm.map_files(|p| model_rel_path(dir, p));
                    if models.iter().any(|x| x.module == bm.module) {
                        diags.push(Diag::error(
                            "MODEL-E01",
                            f.loc,
                            format!("a second block model for module '{}'", bm.module),
                        ));
                    } else {
                        models.push(bm);
                    }
                }
                Err(d) => diags.push(d),
            }
        }
    }
    // IP abstractions (Accellera CDC 1.0 Tcl): their modules are blackboxes
    // whose pins take the declared directions
    let mut ip_mods: Vec<q3acdc_sdc::accellera::AccModule> = Vec::new();
    for (i, f) in m.files.iter().enumerate() {
        if f.kind == FileKind::Accellera {
            let file: Arc<str> = Arc::from(f.path.as_str());
            let (mods, d) = q3acdc_sdc::accellera::parse(&file, &texts[&i]);
            diags.extend(d);
            for am in mods {
                if ip_mods.iter().any(|x| x.name == am.name) {
                    diags.push(Diag::error(
                        "ACC-E10",
                        am.loc,
                        format!(
                            "a second Accellera CDC abstraction for module '{}'",
                            am.name
                        ),
                    ));
                } else {
                    ip_mods.push(am);
                }
            }
        }
    }
    let mut bbs = m.blackboxes.clone();
    let mut bb_dirs: Vec<(String, String, bool)> = Vec::new();
    for am in &ip_mods {
        if !bbs.contains(&am.name) {
            bbs.push(am.name.clone());
        }
        let params = am.int_params();
        for p in &am.ports {
            if p.is_virtual() {
                continue;
            }
            let out = match p.direction() {
                "output" => true,
                "input" => false,
                _ => continue,
            };
            for (base, _) in p.selections(&params).unwrap_or_default() {
                if !bb_dirs.iter().any(|x| x.0 == am.name && x.1 == base) {
                    bb_dirs.push((am.name.clone(), base, out));
                }
            }
        }
    }
    tm.mark("parse");
    // RTL: preprocess + parse in parallel, then lower to q3_* netlist modules
    let rtl_idx: Vec<usize> = (0..m.files.len())
        .filter(|&i| m.files[i].kind == FileKind::Rtl)
        .collect();
    if !rtl_idx.is_empty() {
        let incs = std::sync::Mutex::new(Vec::<(String, String)>::new());
        let resolver = |cur: &str, inc: &str| -> Option<(String, String)> {
            let cur_dir = cur.rsplit_once('/').map(|x| x.0).unwrap_or("");
            let mut cands = vec![if cur_dir.is_empty() {
                inc.to_string()
            } else {
                format!("{cur_dir}/{inc}")
            }];
            cands.extend(
                m.incdirs
                    .iter()
                    .map(|d| format!("{}/{inc}", d.trim_end_matches('/'))),
            );
            for c in cands {
                if let Ok(t) = read_text(&join_rel(base, &c)) {
                    incs.lock().unwrap().push((c.clone(), t.clone()));
                    return Some((c, t));
                }
            }
            None
        };
        let parsed: Vec<(q3acdc_hdl::RtlFile, Vec<Diag>)> = par_map(&rtl_idx, threads, |&i| {
            q3acdc_hdl::parse_rtl(&m.files[i].path, &texts[&i], &m.defines, &resolver)
        });
        let mut rtl_files = Vec::new();
        for (f, d) in parsed {
            rtl_files.push(f);
            diags.extend(d);
        }
        let mut seen_inc = std::collections::BTreeSet::new();
        for (p, t) in incs.into_inner().unwrap() {
            if seen_inc.insert(p.clone()) {
                out.inputs.push(InputFile {
                    kind: "include",
                    path: p,
                    fingerprint: token_fingerprint(&FileKind::Rtl, &t),
                });
            }
        }
        if !has_input_error(&diags) {
            let ext = |name: &str| -> Option<Vec<String>> {
                if let Some(bm) = models.iter().find(|x| x.module == name) {
                    return Some(bm.ports.iter().map(|p| p.name.clone()).collect());
                }
                for sf in &files {
                    if let Some(md) = sf.modules.iter().find(|x| x.name == name) {
                        return Some(md.port_order.clone());
                    }
                }
                if let Some(c) = lib.cells.get(name) {
                    return Some(c.pins.iter().map(|p| p.name.clone()).collect());
                }
                q3acdc_hdl::primitive_ports(name)
            };
            let (mods, d, _attrs) = q3acdc_hdl::lower_design(&rtl_files, &m.top, &ext);
            diags.extend(d);
            files.push(SourceFile { modules: mods });
        }
    }
    tm.mark("rtl");
    if has_input_error(&diags) {
        out.manifest = Some(m);
        return finish(out, diags, vec![]);
    }

    // elaborate, constraints; re-elaborate when sync cells are declared
    let inp = ElabInput {
        files: &[],
        lib: &lib,
        top: &m.top,
        blackboxes: &bbs,
        sync_cells: &[],
        models: &models,
        bb_dirs: &bb_dirs,
    };
    let streamed = stream.take().map(|mut st| {
        let n = st.len();
        let einp = ElabInput {
            files: &files,
            ..inp
        };
        if threads <= 1 {
            let mut next = || st.next_batch();
            let r = q3acdc_sir::elaborate_streaming(&einp, &mut next, n);
            return (r, st.failed());
        }
        // parse the next window on other threads while this one elaborates
        std::thread::scope(|s| {
            // rendezvous: one window elaborating, the next one parsed
            let (tx, rx) = std::sync::mpsc::sync_channel(0);
            let producer = s.spawn(move || {
                while let Some(b) = st.next_batch() {
                    if tx.send(b).is_err() {
                        break;
                    }
                }
                st.failed()
            });
            let r = q3acdc_sir::elaborate_streaming(&einp, &mut || rx.recv().ok(), n);
            drop(rx);
            let failed = producer.join().unwrap_or(true);
            (r, failed)
        })
    });
    let streamed = match streamed {
        Some((r, false)) => Some(r),
        Some((_, true)) => {
            // a chunk failed on the second pass: parse normally, which
            // reports the error
            load_deferred(&mut deferred, &mut texts, &mut out.inputs, &mut diags);
            if has_input_error(&diags) {
                out.manifest = Some(m);
                return finish(out, diags, vec![]);
            }
            let (f, d) = parse_netlists(&texts);
            files = f;
            diags.extend(d);
            if has_input_error(&diags) {
                out.manifest = Some(m);
                return finish(out, diags, vec![]);
            }
            None
        }
        None => None,
    };
    let (sir, mut ed) = if let Some(r) = streamed {
        r
    } else if consume {
        let (s, d, f) = elaborate_consuming(&inp, std::mem::take(&mut files));
        files = f;
        (s, d)
    } else {
        elaborate(&ElabInput {
            files: &files,
            ..inp
        })
    };
    let Some(mut sir) = sir else {
        diags.extend(ed);
        out.manifest = Some(m);
        return finish(out, diags, vec![]);
    };
    tm.mark("elaborate");
    if tm.on {
        let mut total = 0;
        for (what, b) in sir.mem_report() {
            eprintln!("[mem]  {what:<12} {:>6} MB", b >> 20);
            total += b;
        }
        let cells = sir.cells.len().max(1);
        eprintln!(
            "[mem]  total {:.1} MB, {:.1} B per cell ({cells} cells)",
            total as f64 / 1048576.0,
            total as f64 / cells as f64
        );
    }
    let (mut cons, mut cd) = run_constraints(&sir, &m, &texts);
    tm.mark("constraints");
    if !cons.sync_cells.is_empty() {
        if consume {
            load_deferred(&mut deferred, &mut texts, &mut out.inputs, &mut diags);
            files = parse_netlists(&texts).0;
        }
        let sc = cons.sync_cells.clone();
        let (sir2, ed2) = elaborate(&ElabInput {
            files: &files,
            lib: &lib,
            top: &m.top,
            blackboxes: &bbs,
            sync_cells: &sc,
            models: &models,
            bb_dirs: &bb_dirs,
        });
        ed = ed2;
        match sir2 {
            Some(s2) => {
                sir = s2;
                let (c2, d2) = run_constraints(&sir, &m, &texts);
                cons = c2;
                cd = d2;
            }
            None => {
                diags.extend(ed);
                out.manifest = Some(m);
                return finish(out, diags, vec![]);
            }
        }
    }
    diags.extend(ed);
    diags.extend(cd);
    // The AST and the netlist texts are no longer needed: free them off the
    // critical path.
    let nl_texts: Vec<String> = nl_idx.iter().filter_map(|i| texts.remove(i)).collect();
    let ast = (files, lib, nl_texts);
    std::thread::spawn(move || drop(ast));
    if has_input_error(&diags) || !full {
        out.sir = Some(sir);
        out.cons = Some(cons);
        out.manifest = Some(m);
        return finish(out, diags, vec![]);
    }

    let dopt = q3acdc_domain::Options {
        default_rel: if m.options.default_async {
            DefaultRel::Asynchronous
        } else {
            DefaultRel::Synchronous
        },
        input_default: if m.options.input_async {
            InputDefault::Asynchronous
        } else {
            InputDefault::None
        },
        min_sync_stages: m.options.min_sync_stages,
    };
    let mut dom = q3acdc_domain::infer(&sir, &cons, &dopt);
    let ip_bind = q3acdc_cdc::ip::bind(&sir, &mut dom, &ip_mods);
    tm.mark("domain");
    diags.extend(dom.diags.iter().cloned());
    let mut cdc = q3acdc_cdc::analyze(&sir, &dom, threads);
    tm.mark("cdc");
    // the findings move to the outcome's list (nothing reads them in `cdc` after)
    let mut extra = std::mem::take(&mut cdc.findings);
    // SDC constraint validation (SDC-V01..V06): reports only
    extra.extend(q3acdc_cdc::sdcv::validate(&sir, &dom, &cons, &cdc));
    if !ip_mods.is_empty() {
        extra.extend(q3acdc_cdc::ip::check(&sir, &dom, &ip_mods, &ip_bind));
    }
    let (rdc, rdc_meta) = q3acdc_cdc::rdc::analyze_rdc(&sir, &dom);
    extra.extend(rdc);
    // receivers of reset domain crossings are sources of `meta` too (§3.4)
    if !rdc_meta.is_empty() {
        cdc.taint.raise(&sir, &dom, &rdc_meta);
    }
    tm.mark("rdc");
    let mp = q3acdc_cdc::mtbf::MtbfParams {
        tau_ps: m.options.mtbf_tau_ps,
        t0_ps: m.options.mtbf_t0_ps,
        toggle_rate: m.options.mtbf_toggle_rate,
        min_years: m.options.mtbf_min_years,
    };
    let (entries, mf) = q3acdc_cdc::mtbf::estimate(&cdc, &dom, &mp);
    cdc.mtbf = entries;
    extra.extend(mf);
    tm.mark("mtbf");
    // safe crossings inherit the proof of their template (brainstorm §3.3)
    let used: std::collections::BTreeSet<q3acdc_cdc::Template> =
        cdc.crossings.iter().filter_map(|x| x.template).collect();
    cdc.templates = templates::proofs_for(&used)
        .iter()
        .map(|p| p.cert.clone())
        .collect();
    tm.mark("templates");
    if m.options.formal && !cdc.buses.is_empty() {
        let (f, w) = formal_buses(&sir, &dom, &cdc.buses, &m.options, threads, cache);
        extra.extend(f);
        cdc.witnesses = w;
        tm.mark("formal");
    }
    out.sir = Some(sir);
    out.cons = Some(cons);
    out.dom = Some(dom);
    out.cdc = Some(cdc);
    out.manifest = Some(m);
    let r = finish(out, diags, extra);
    tm.mark("finish");
    r
}

pub fn run_check(manifest_path: &Path, threads: usize) -> Outcome {
    run(manifest_path, threads, true)
}

/// Phase timer, printed to stderr when `Q3ACDC_TIMING` is set (never in reports).
struct Timer {
    on: bool,
    t: std::time::Instant,
}
impl Timer {
    fn new() -> Self {
        Timer {
            on: std::env::var_os("Q3ACDC_TIMING").is_some(),
            t: std::time::Instant::now(),
        }
    }
    fn mark(&mut self, what: &str) {
        if self.on {
            let mem = q3acdc_base::os::memory()
                .map(|(c, p)| format!("  rss {:>6} MB  peak {:>6} MB", c >> 20, p >> 20))
                .unwrap_or_default()
                + &q3acdc_base::heapstat::take()
                    .map(|(l, p)| format!("  heap {:>6} MB  phase peak {:>6} MB", l >> 20, p >> 20))
                    .unwrap_or_default();
            eprintln!(
                "[time] {what:<12} {:>8.3}s{mem}",
                self.t.elapsed().as_secs_f64()
            );
            self.t = std::time::Instant::now();
        }
    }
}

/// Formal coherency check of buses synchronized bit by bit: at most one bit of
/// the source register may change per update (k-induction, all clock ratios).
fn formal_buses(
    sir: &Sir,
    dom: &q3acdc_domain::Domains,
    buses: &[q3acdc_cdc::Bus],
    o: &manifest::Options,
    threads: usize,
    cache: Option<&cache::Cache>,
) -> (Vec<Finding>, Vec<q3acdc_cdc::Witness>) {
    let verdicts = par_map(buses, threads, |b| {
        let q: Vec<u32> = b
            .src_cells
            .iter()
            .map(|&c| sir.net_of(c, q3acdc_sir::Role::Q))
            .collect();
        let key = cache.map(|_| {
            let params = format!(
                "depth={} budget={} certify={} build={}",
                o.formal_depth,
                o.formal_budget,
                o.formal_certify,
                build_id().to_hex()
            );
            q3acdc_mc::at_most_one_change_key(sir, dom, &q, &params)
        });
        if let (Some(c), Some(k)) = (cache, key)
            && let Some(e) = c.formal_get(k)
        {
            return e;
        }
        let out =
            q3acdc_mc::at_most_one_change(sir, dom, &q, o.formal_depth as usize, o.formal_budget);
        let cert = match out.verdict {
            q3acdc_mc::Verdict::Proven(_) if o.formal_certify => {
                Some(q3acdc_mc::certify(&out.obligations).map(|()| out.obligations.len()))
            }
            _ => None,
        };
        let e = (out.verdict, cert, out.engine);
        if let (Some(c), Some(k)) = (cache, key) {
            c.formal_put(k, &e);
        }
        e
    });
    let mut out = Vec::new();
    let mut witnesses = Vec::new();
    for (b, (v, cert, engine)) in buses.iter().zip(verdicts) {
        let mut h = q3acdc_base::Hasher128::new();
        for s in ["CDC-F", &b.source, &b.dest, &b.sdom] {
            h.write_str(s);
        }
        let n = b.src_cells.len();
        let how = |k: usize| {
            if engine == "PDR" {
                format!("PDR, inductive invariant at frame {k}")
            } else {
                format!("k-induction depth {k}")
            }
        };
        let diag = match (v.clone(), cert) {
            (q3acdc_mc::Verdict::Proven(k), Some(Err(why))) => Diag::warning(
                "CDC-F04",
                b.loc,
                format!(
                    "coherency proof of {n}-bit bus '{}' ({}) failed DRAT certification: {why}; treat the bus as unproven",
                    b.source,
                    how(k)
                ),
            ),
            (q3acdc_mc::Verdict::Proven(k), cert) => Diag::info(
                "CDC-F01",
                b.loc,
                format!(
                    "{n}-bit bus '{}' changes at most one bit per update (proven, {}{}); bit-wise synchronization into '{}' is coherent",
                    b.source,
                    how(k),
                    match cert {
                        Some(Ok(q)) => format!(", {q} DRAT proof(s) independently checked"),
                        _ => String::new(),
                    },
                    b.dest
                ),
            ),
            (q3acdc_mc::Verdict::Cex(t), _) => Diag::warning(
                "CDC-F02",
                b.loc,
                format!(
                    "{n}-bit bus '{}' can change several bits in one update (counterexample after {} step(s) from reset); bits synchronized separately into '{}' may be captured incoherently",
                    b.source,
                    t + 1,
                    b.dest
                ),
            ),
            (q3acdc_mc::Verdict::Unknown(k), _) => Diag::info(
                "CDC-F03",
                b.loc,
                format!(
                    "coherency of {n}-bit bus '{}' neither proven nor refuted (depth {k}, budget reached)",
                    b.source
                ),
            ),
        };
        let group = h.finish();
        if let q3acdc_mc::Verdict::Cex(t) = v {
            let q: Vec<u32> = b
                .src_cells
                .iter()
                .map(|&c| sir.net_of(c, q3acdc_sir::Role::Q))
                .collect();
            if let Some(tr) = q3acdc_mc::at_most_one_change_trace(sir, dom, &q, t, o.formal_budget)
            {
                witnesses.push(q3acdc_cdc::Witness {
                    group,
                    frames: tr.frames,
                    signals: tr
                        .signals
                        .iter()
                        .map(|(n, vals)| {
                            // registers by instance name, as findings name them
                            let name = match sir.driver_cell(*n) {
                                Some(c) if { sir.cells[c as usize].kind }.is_sequential() => {
                                    sir.name_of(&sir.cells[c as usize]).to_string()
                                }
                                _ => sir.net_name(*n).to_string(),
                            };
                            (
                                name,
                                vals.iter().map(|&x| if x { '1' } else { '0' }).collect(),
                            )
                        })
                        .collect(),
                });
            }
        }
        out.push(Finding {
            diag: diag.with_objects(vec![b.source.clone(), b.dest.clone()]),
            group: Some(group),
            waiver: None,
        });
    }
    (out, witnesses)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_ignores_comments_and_spacing() {
        let a = token_fingerprint(&FileKind::Netlist, "module m; // x\n  wire a;\nendmodule\n");
        let b = token_fingerprint(&FileKind::Netlist, "module   m;\n/* y */ wire a; endmodule");
        assert_eq!(a, b);
        let c = token_fingerprint(&FileKind::Netlist, "module m; wire b; endmodule");
        assert_ne!(a, c);
    }

    /// The original whole-text normalisation, kept to check the streaming one.
    /// Token-level fingerprint: comments removed, whitespace runs collapsed (P0-INC-03).
    fn token_text_ref(kind: &FileKind, src: &str) -> String {
        let mut out = String::with_capacity(src.len());
        let b = src.as_bytes();
        let mut i = 0;
        let mut in_str = false;
        let slash = matches!(kind, FileKind::Netlist | FileKind::Rtl | FileKind::Liberty);
        while i < b.len() {
            let c = b[i];
            if in_str {
                out.push(c as char);
                if c == b'\\' && i + 1 < b.len() {
                    out.push(b[i + 1] as char);
                    i += 2;
                    continue;
                }
                if c == b'"' {
                    in_str = false;
                }
                i += 1;
                continue;
            }
            if c == b'"' {
                in_str = true;
                out.push('"');
                i += 1;
            } else if slash && c == b'/' && b.get(i + 1) == Some(&b'/') {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            } else if slash && c == b'/' && b.get(i + 1) == Some(&b'*') {
                i += 2;
                while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                    i += 1;
                }
                i += 2;
            } else if !slash && c == b'#' {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            } else if c.is_ascii_whitespace() {
                if !out.ends_with(' ') && !out.is_empty() {
                    out.push(' ');
                }
                i += 1;
            } else {
                // copy a run of ordinary bytes at once; the run stops only at ASCII
                // bytes, so it never splits a UTF-8 sequence
                let st = i;
                i += 1;
                while i < b.len()
                    && !matches!(b[i], b'"' | b'/' | b'#')
                    && !b[i].is_ascii_whitespace()
                {
                    i += 1;
                }
                out.push_str(&src[st..i]);
            }
        }
        out.trim_end().to_string()
    }

    /// The streaming fingerprint, fed in random pieces, hashes exactly the
    /// text the original normalisation produced.
    #[test]
    fn streaming_fingerprint_equals_whole_text() {
        let parts: &[&str] = &[
            "a", "b9", " ", "  ", "\n", "\t", "//", "/*", "*/", "/", "*", "#", "\"", "\\", "é",
            "\u{a0}", "\u{85}", ";", "x y", "\r",
        ];
        let mut seed = 77u64;
        let mut rnd = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for k in 0..4000 {
            let mut src = String::new();
            for _ in 0..rnd(60) {
                src.push_str(parts[rnd(parts.len())]);
            }
            let kind = if k % 2 == 0 {
                FileKind::Netlist
            } else {
                FileKind::Sdc
            };
            let want = {
                let mut h = Hasher128::new();
                h.write(token_text_ref(&kind, &src).as_bytes());
                h.finish()
            };
            assert_eq!(token_fingerprint(&kind, &src), want, "{src:?}");
            // in pieces split at char boundaries
            let mut t = tokenfp::TokenFp::new(slash_comments(&kind));
            let cs: Vec<(usize, char)> = src.char_indices().collect();
            let mut i = 0;
            while i < cs.len() {
                let j = (i + 1 + rnd(5)).min(cs.len());
                let end = cs.get(j).map_or(src.len(), |c| c.0);
                t.feed(&src[cs[i].0..end]);
                i = j;
            }
            assert_eq!(t.finish(), want, "pieces {src:?}");
        }
        // longer than the hasher buffer of the stream
        let big: String = (0..40_000).map(|i| format!("w{i} /* c */ ;\n")).collect();
        let mut h = Hasher128::new();
        h.write(token_text_ref(&FileKind::Netlist, &big).as_bytes());
        assert_eq!(token_fingerprint(&FileKind::Netlist, &big), h.finish());
    }
}
