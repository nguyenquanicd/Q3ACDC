//! `q3acdc` command-line interface (spec §11). Hand-written argument parser.

use q3acdc_app::cache::{Cache, RunEntry};
use q3acdc_app::{EXIT_INPUT, EXIT_INTERNAL, run_with_cache};
use q3acdc_base::os::available_threads;
use q3acdc_text::json::Json;
use std::path::PathBuf;
use std::process::ExitCode;

#[cfg(feature = "heapstat")]
#[global_allocator]
static HEAP: q3acdc_base::heapstat::Counting = q3acdc_base::heapstat::Counting;

const USAGE: &str = "\
usage:
  q3acdc check   <manifest> [--json <file>] [--text <file>] [--html <file>] [--sarif <file>] [--threads <n>] [--cache <dir>] [--quiet]
  q3acdc parse   <manifest> [--threads <n>]
  q3acdc dump    <manifest> --what <clocks|domains|crossings|sir> [--json <file>] [--threads <n>]
  q3acdc model   <manifest> --out <file> [--threads <n>]     (block model of the manifest's top)
  q3acdc abstract <manifest> [--out <file>] [--threads <n>]   (Accellera CDC 1.0 Tcl abstraction of the top)
  q3acdc sva     <abstraction.tcl> [--out <file>]   (closed-box CDC integrity SVA, Accellera CDC 1.0 clause 8)
  q3acdc ipxact  <abstraction.tcl> [--out <file>]   (IP-XACT 1685-2022 + Accellera CDC 1.0 clause 7 vendor extensions; DRAFT namespace)
  q3acdc cone    <manifest> --to <cell> [--json <file>] [--max-cells <n>]   (fanin cone of a destination, JSON)
  q3acdc templates [--out <dir>] [--max-stages <n>]   (prove the synchronizer templates; --out writes CNF + DRAT for q3acdc-check)
  q3acdc rules
  q3acdc version
";

struct Args {
    cmd: String,
    manifest: Option<PathBuf>,
    json: Option<PathBuf>,
    text: Option<PathBuf>,
    html: Option<PathBuf>,
    sarif: Option<PathBuf>,
    what: Option<String>,
    /// `model` output file
    out: Option<PathBuf>,
    /// incremental-analysis cache directory
    cache: Option<PathBuf>,
    /// `cone` destination cell
    to: Option<String>,
    max_cells: usize,
    /// `templates`: largest NFF chain
    max_stages: u32,
    threads: usize,
    quiet: bool,
    help: bool,
}

fn parse_args(v: &[String]) -> Result<Args, String> {
    let mut a = Args {
        cmd: String::new(),
        manifest: None,
        json: None,
        text: None,
        html: None,
        sarif: None,
        what: None,
        out: None,
        cache: None,
        to: None,
        max_cells: q3acdc_app::cone::DEFAULT_MAX_CELLS,
        max_stages: q3acdc_app::templates::MAX_STAGES,
        threads: 0,
        quiet: false,
        help: false,
    };
    let mut it = v.iter();
    a.cmd = it.next().cloned().unwrap_or_default();
    while let Some(x) = it.next() {
        let mut val = |name: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match x.as_str() {
            "--json" => a.json = Some(PathBuf::from(val("--json")?)),
            "--text" => a.text = Some(PathBuf::from(val("--text")?)),
            "--html" => a.html = Some(PathBuf::from(val("--html")?)),
            "--sarif" => a.sarif = Some(PathBuf::from(val("--sarif")?)),
            "--what" => a.what = Some(val("--what")?),
            "--out" => a.out = Some(PathBuf::from(val("--out")?)),
            "--cache" => a.cache = Some(PathBuf::from(val("--cache")?)),
            "--to" => a.to = Some(val("--to")?),
            "--max-cells" => {
                a.max_cells = val("--max-cells")?
                    .parse()
                    .ok()
                    .filter(|&n: &usize| n > 0)
                    .ok_or_else(|| "--max-cells needs a positive number".to_string())?
            }
            "--max-stages" => {
                a.max_stages = val("--max-stages")?
                    .parse()
                    .ok()
                    .filter(|n: &u32| (2..=64).contains(n))
                    .ok_or_else(|| "--max-stages needs a number from 2 to 64".to_string())?
            }
            "--threads" => {
                a.threads = val("--threads")?
                    .parse()
                    .map_err(|_| "--threads needs a number".to_string())?
            }
            "--quiet" => a.quiet = true,
            "-h" | "--help" => a.help = true,
            s if s.starts_with('-') => return Err(format!("unknown option '{s}'")),
            s => {
                if a.manifest.is_some() {
                    return Err(format!("unexpected argument '{s}'"));
                }
                a.manifest = Some(PathBuf::from(s));
            }
        }
    }
    if a.threads == 0 {
        a.threads = available_threads();
    }
    Ok(a)
}

fn write_out(path: &Option<PathBuf>, content: &str) -> Result<(), String> {
    match path {
        Some(p) if p.as_os_str() == "-" => {
            print!("{content}");
            Ok(())
        }
        Some(p) => {
            std::fs::write(p, content).map_err(|e| format!("cannot write '{}': {e}", p.display()))
        }
        None => Ok(()),
    }
}

fn pick(j: &Json, keys: &[&str]) -> Json {
    let mut o = Json::obj();
    for k in keys {
        if let Some(v) = j.get(k) {
            o.push(k, v.clone());
        }
    }
    o
}

fn real_main() -> Result<i32, String> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let a = parse_args(&argv)?;
    if a.help || a.cmd.is_empty() || a.cmd == "help" {
        print!("{USAGE}");
        return Ok(0);
    }
    match a.cmd.as_str() {
        "version" => {
            println!(
                "q3acdc {} build {} ({}-{})",
                q3acdc_report::TOOL_VERSION,
                q3acdc_app::build_id().to_hex(),
                std::env::consts::OS,
                std::env::consts::ARCH
            );
            Ok(0)
        }
        "templates" => {
            use q3acdc_app::templates::{all_templates, proofs_for, write_bundle};
            let mut ok = true;
            for p in proofs_for(&all_templates(a.max_stages)) {
                let c = &p.cert;
                ok &= c.status != "failed";
                println!(
                    "{:<9} {:<8} {:<12} k={} obligations={} hash={}",
                    c.id, c.status, c.engine, c.depth, c.obligations, c.hash
                );
                println!("          {}", c.source);
                println!("          {}", c.property);
                if !c.note.is_empty() {
                    println!("          {}", c.note);
                }
                if let Some(dir) = &a.out {
                    let d = write_bundle(&p, dir)?;
                    println!("          -> {}", d.display());
                }
            }
            Ok(if ok { 0 } else { 1 })
        }
        "rules" => {
            print!("{}", q3acdc_report::rules_text());
            Ok(0)
        }
        "model" => {
            let m = a.manifest.clone().ok_or("missing <manifest>")?;
            let out = a.out.clone().ok_or("model needs --out <file>")?;
            let (bm, cells) = match q3acdc_app::block_model(&m, &out, a.threads) {
                Ok(x) => x,
                Err(o) => {
                    for f in &o.findings {
                        if f.diag.severity == q3acdc_text::Severity::Error {
                            eprintln!("{}  ({})  {}", f.diag.rule, f.diag.loc, f.diag.message);
                        }
                    }
                    return Ok(EXIT_INPUT);
                }
            };
            let summary = bm.summary;
            std::fs::write(&out, bm.to_text())
                .map_err(|e| format!("cannot write '{}': {e}", out.display()))?;
            if !a.quiet {
                let kept = bm.cells.len();
                println!(
                    "block model of '{}': {} port(s), {kept} of {} cell(s) kept, {} net(s); \
                     block findings: {} error(s), {} warning(s), {} info -> {}",
                    bm.module,
                    bm.ports.len(),
                    cells,
                    bm.nets.len(),
                    summary.0,
                    summary.1,
                    summary.2,
                    out.display()
                );
            }
            Ok(0)
        }
        "abstract" => {
            let m = a.manifest.clone().ok_or("missing <manifest>")?;
            match q3acdc_app::accellera_abstraction(&m, a.threads) {
                Ok(t) => {
                    let out = a.out.clone().or(Some(PathBuf::from("-")));
                    write_out(&out, &t)?;
                    if let Some(p) = a.out.as_ref().filter(|_| !a.quiet) {
                        println!("Accellera CDC abstraction -> {}", p.display());
                    }
                    Ok(0)
                }
                Err(o) => {
                    for f in &o.findings {
                        if f.diag.severity == q3acdc_text::Severity::Error {
                            eprintln!("{}  ({})  {}", f.diag.rule, f.diag.loc, f.diag.message);
                        }
                    }
                    Ok(EXIT_INPUT)
                }
            }
        }
        "sva" => {
            let t = a.manifest.clone().ok_or("missing <abstraction.tcl>")?;
            match q3acdc_app::accellera_sva(&t) {
                Ok(sv) => {
                    let out = a.out.clone().or(Some(PathBuf::from("-")));
                    write_out(&out, &sv)?;
                    Ok(0)
                }
                Err(e) => {
                    eprintln!("{e}");
                    Ok(EXIT_INPUT)
                }
            }
        }
        "ipxact" => {
            let t = a.manifest.clone().ok_or("missing <abstraction.tcl>")?;
            match q3acdc_app::accellera_ipxact(&t) {
                Ok(docs) => {
                    let out = a.out.clone().unwrap_or(PathBuf::from("-"));
                    if docs.len() == 1 || out.as_os_str() == "-" {
                        let all: Vec<&str> = docs.iter().map(|(_, x)| x.as_str()).collect();
                        write_out(&Some(out), &all.join("\n"))?;
                    } else {
                        // one component per document: <out stem>_<module>.xml
                        let stem = out.with_extension("");
                        for (name, x) in &docs {
                            let p = PathBuf::from(format!("{}_{name}.xml", stem.display()));
                            write_out(&Some(p), x)?;
                        }
                    }
                    Ok(0)
                }
                Err(e) => {
                    eprintln!("{e}");
                    Ok(EXIT_INPUT)
                }
            }
        }
        "cone" => {
            let m = a.manifest.clone().ok_or("missing <manifest>")?;
            let to = a.to.clone().ok_or("cone needs --to <cell>")?;
            let o = q3acdc_app::run(&m, a.threads, true);
            let (Some(sir), Some(dom)) = (o.sir.as_ref(), o.dom.as_ref()) else {
                for f in &o.findings {
                    if f.diag.severity == q3acdc_text::Severity::Error {
                        eprintln!("{}  ({})  {}", f.diag.rule, f.diag.loc, f.diag.message);
                    }
                }
                return Ok(EXIT_INPUT);
            };
            match q3acdc_app::cone::cone_json(
                sir,
                dom,
                o.cdc.as_ref().map(|c| &c.taint),
                &to,
                a.max_cells,
            ) {
                Ok(j) => {
                    let out = a.json.clone().or(Some(PathBuf::from("-")));
                    write_out(
                        &out,
                        &(j.to_pretty()
                            + "
"),
                    )?;
                    Ok(0)
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    Ok(EXIT_INPUT)
                }
            }
        }
        "check" | "parse" | "dump" => {
            let m = a.manifest.clone().ok_or("missing <manifest>")?;
            let full = a.cmd != "parse";
            let cache = a.cache.as_deref().map(Cache::new);
            let emit = |e: &RunEntry| -> Result<(), String> {
                let text_to_stdout = a.text.as_deref() == Some(std::path::Path::new("-"));
                if !a.quiet && !text_to_stdout {
                    print!("{}", e.text);
                }
                write_out(&a.text, &e.text)?;
                write_out(&a.json, &e.json)?;
                write_out(&a.html, &e.html)?;
                write_out(&a.sarif, &e.sarif)
            };
            if a.cmd == "check"
                && let Some(c) = &cache
                && let Some(e) = c.run_get(&m)
            {
                // nothing this run depends on changed: reuse the reports as they are
                emit(&e)?;
                return Ok(e.exit_code);
            }
            let o = run_with_cache(&m, a.threads, full, cache.as_ref());
            match a.cmd.as_str() {
                "check" => {
                    let t0 = std::time::Instant::now();
                    let rd = || o.report_data();
                    // build only the reports that are written (the cache keeps all)
                    let e = RunEntry {
                        exit_code: o.exit_code,
                        text: if !a.quiet || a.text.is_some() || cache.is_some() {
                            o.text()
                        } else {
                            String::new()
                        },
                        json: if a.json.is_some() || cache.is_some() {
                            o.json().to_pretty()
                        } else {
                            String::new()
                        },
                        html: if a.html.is_some() || cache.is_some() {
                            q3acdc_report::to_html(&rd())
                        } else {
                            String::new()
                        },
                        sarif: if a.sarif.is_some() || cache.is_some() {
                            q3acdc_report::to_sarif(&rd()).to_pretty()
                        } else {
                            String::new()
                        },
                    };
                    emit(&e)?;
                    if std::env::var_os("Q3ACDC_TIMING").is_some() {
                        eprintln!("[time] report       {:>8.3}s", t0.elapsed().as_secs_f64());
                    }
                    if let Some(c) = &cache
                        && o.exit_code != EXIT_INPUT
                    {
                        c.run_put(&m, &o.dependencies(&m), &e);
                    }
                }
                "parse" => {
                    for f in &o.findings {
                        if !a.quiet || f.diag.severity == q3acdc_text::Severity::Error {
                            println!(
                                "{}  {:<7}  ({})  {}",
                                f.diag.rule,
                                f.diag.severity.as_str(),
                                f.diag.loc,
                                f.diag.message
                            );
                        }
                    }
                    if o.exit_code != EXIT_INPUT && !a.quiet {
                        println!("inputs ok");
                    }
                }
                _ => {
                    let what = a
                        .what
                        .as_deref()
                        .ok_or("dump needs --what <clocks|domains|crossings|sir>")?;
                    let j = o.json();
                    let out = match what {
                        "clocks" => pick(&j, &["clocks", "clock_relations"]),
                        "crossings" => pick(&j, &["crossings", "groups"]),
                        "domains" => {
                            let mut arr = Vec::new();
                            if let (Some(s), Some(d)) = (&o.sir, &o.dom) {
                                let mut v: Vec<(String, Vec<String>)> = s
                                    .sequential_cells()
                                    .map(|c| {
                                        let cl = d.seq_clocks[c as usize]
                                            .iter()
                                            .map(|&(k, r)| {
                                                format!(
                                                    "{}{}",
                                                    d.clocks[k as usize].name,
                                                    if r { "" } else { ":fall" }
                                                )
                                            })
                                            .collect();
                                        (s.name_of(&s.cells[c as usize]).to_string(), cl)
                                    })
                                    .collect();
                                v.sort();
                                for (n, cl) in v {
                                    arr.push(Json::obj().with("cell", n).with("clocks", cl));
                                }
                            }
                            Json::obj().with("sequential", Json::Arr(arr)).with(
                                "reset_domains",
                                j.get("reset_domains").cloned().unwrap_or(Json::Null),
                            )
                        }
                        "sir" => {
                            let mut cells = Vec::new();
                            if let Some(s) = &o.sir {
                                let mut v: Vec<(String, String, String)> = s
                                    .cells
                                    .iter()
                                    .enumerate()
                                    .map(|(i, c)| {
                                        (
                                            s.name_of(c).to_string(),
                                            format!("{:?}", { c.kind }),
                                            s.cell_type(i as u32).to_string(),
                                        )
                                    })
                                    .collect();
                                v.sort();
                                for (n, k, t) in v {
                                    cells.push(
                                        Json::obj().with("name", n).with("kind", k).with("type", t),
                                    );
                                }
                            }
                            Json::obj()
                                .with("cells", Json::Arr(cells))
                                .with("stats", j.get("stats").cloned().unwrap_or(Json::Null))
                        }
                        other => return Err(format!("unknown --what '{other}'")),
                    };
                    let txt = out.to_pretty();
                    if a.json.is_some() {
                        write_out(&a.json, &txt)?;
                    } else {
                        print!("{txt}");
                    }
                }
            }
            let code = o.exit_code;
            // Process exit reclaims memory; skipping destructors of large graphs saves time.
            std::mem::forget(o);
            Ok(code)
        }
        other => Err(format!("unknown command '{other}'\n{USAGE}")),
    }
}

fn main() -> ExitCode {
    // Release builds use panic=abort; the hook turns any panic into exit code 3.
    std::panic::set_hook(Box::new(|info| {
        eprintln!("q3acdc: internal error: {info}");
        std::process::exit(EXIT_INTERNAL);
    }));
    match real_main() {
        Ok(c) => ExitCode::from(c as u8),
        Err(e) => {
            eprintln!("q3acdc: {e}");
            ExitCode::from(EXIT_INPUT as u8)
        }
    }
}
