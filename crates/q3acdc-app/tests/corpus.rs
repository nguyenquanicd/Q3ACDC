//! Corpus runner (spec §14.1): every `corpus/p{0,1}/*/case*.q3acdc` must produce
//! exactly the findings listed in the matching `expected*.json`.
//!
//! Matched findings: all errors and warnings, plus the info rules in
//! `ALWAYS_INFO`, plus any rule listed in the case's optional `check_rules`.

use q3acdc_app::run_check;
use q3acdc_text::Severity;
use q3acdc_text::json::{Json, parse};
use std::path::{Path, PathBuf};

const ALWAYS_INFO: &[&str] = &[
    "CDC-S01",
    "CDC-S05",
    "CDC-S06",
    "CDC-S07",
    "CDC-Q01",
    "NET-I01",
    "CLK-I02",
    "CDC-F01",
    "MODEL-I01",
];

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus")
}

fn cases() -> Vec<(PathBuf, PathBuf)> {
    let mut out = Vec::new();
    let mut dirs: Vec<PathBuf> = Vec::new();
    for phase in ["p0", "p1"] {
        let Ok(rd) = std::fs::read_dir(corpus_dir().join(phase)) else {
            continue;
        };
        dirs.extend(rd.map(|e| e.unwrap().path()).filter(|p| p.is_dir()));
    }
    dirs.sort();
    for d in dirs {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        files.sort();
        for f in files {
            let name = f.file_name().unwrap().to_string_lossy().into_owned();
            if let Some(rest) = name
                .strip_prefix("case")
                .and_then(|r| r.strip_suffix(".q3acdc"))
            {
                out.push((f.clone(), d.join(format!("expected{rest}.json"))));
            }
        }
    }
    out
}

fn strs(j: Option<&Json>) -> Vec<String> {
    j.and_then(|v| v.as_arr())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn check_case(manifest: &Path, expected: &Path) -> Result<(), String> {
    let exp_src =
        std::fs::read_to_string(expected).map_err(|e| format!("{}: {e}", expected.display()))?;
    let exp = parse(&exp_src).map_err(|e| format!("{}: {e}", expected.display()))?;
    let o = run_check(manifest, 1);
    let check_rules = strs(exp.get("check_rules"));
    // every emitted rule is documented in the catalog with the same severity
    for f in &o.findings {
        match q3acdc_report::RULES.iter().find(|r| r.0 == f.diag.rule) {
            Some(r) if r.1 == f.diag.severity => {}
            Some(r) => {
                return Err(format!(
                    "{} emitted as {:?} but catalogued as {:?}",
                    f.diag.rule, f.diag.severity, r.1
                ));
            }
            None => return Err(format!("{} is not in the rule catalog", f.diag.rule)),
        }
    }
    let mut actual: Vec<(String, Vec<String>, String)> = o
        .findings
        .iter()
        .filter(|f| {
            f.diag.severity != Severity::Info
                || ALWAYS_INFO.contains(&f.diag.rule)
                || check_rules.iter().any(|r| r == f.diag.rule)
        })
        .map(|f| {
            (
                if f.waiver.is_some() {
                    format!("{}!waived", f.diag.rule)
                } else {
                    f.diag.rule.to_string()
                },
                f.diag.objects.clone(),
                f.diag.loc.to_string(),
            )
        })
        .collect();
    actual.sort();
    let mut wanted: Vec<(String, Vec<String>, Option<String>)> = exp
        .get("findings")
        .and_then(|v| v.as_arr())
        .unwrap_or(&[])
        .iter()
        .map(|f| {
            (
                {
                    let r = f.get("rule").and_then(|r| r.as_str()).unwrap_or("");
                    if f.get("waived").is_some_and(|w| *w == Json::Bool(true)) {
                        format!("{r}!waived")
                    } else {
                        r.to_string()
                    }
                },
                strs(f.get("objects")),
                f.get("loc").and_then(|l| l.as_str()).map(String::from),
            )
        })
        .collect();
    wanted.sort();
    let mut problems = Vec::new();
    let mut remaining = actual.clone();
    for (r, objs, loc) in &wanted {
        match remaining.iter().position(|a| &a.0 == r && &a.1 == objs) {
            Some(i) => {
                let a = remaining.remove(i);
                if let Some(l) = loc
                    && &a.2 != l
                {
                    problems.push(format!("{r} {objs:?}: location {} != expected {l}", a.2));
                }
            }
            None => problems.push(format!("missing {r} {objs:?}")),
        }
    }
    for a in &remaining {
        problems.push(format!("unexpected {} {:?} ({})", a.0, a.1, a.2));
    }
    if let Some(code) = exp.get("exit_code").and_then(|c| c.as_i64())
        && code != o.exit_code as i64
    {
        problems.push(format!("exit code {} != expected {code}", o.exit_code));
    }
    let report = o.json();
    for key in ["crossings", "groups"] {
        if let Some(n) = exp.get(key).and_then(|v| v.as_i64()) {
            let got = report
                .get(key)
                .and_then(|v| v.as_arr())
                .map(|a| a.len())
                .unwrap_or(0) as i64;
            if got != n {
                problems.push(format!("{key}: {got} != expected {n}"));
            }
        }
    }
    // determinism across thread counts (P0-PRD-05)
    let a = report.to_pretty();
    let b = run_check(manifest, 4).json().to_pretty();
    if a != b {
        problems.push("JSON report differs between 1 and 4 threads".into());
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{}:\n    {}\n  all findings:\n    {}",
            manifest.display(),
            problems.join("\n    "),
            o.findings
                .iter()
                .map(|f| format!(
                    "{} {:?} {} | {}",
                    f.diag.rule, f.diag.objects, f.diag.loc, f.diag.message
                ))
                .collect::<Vec<_>>()
                .join("\n    ")
        ))
    }
}

/// P0-PLT-02: when `Q3ACDC_HASH_OUT` is set, write one line per case with the
/// 128-bit fingerprint of its JSON report; CI compares these files across platforms.
fn write_hashes(cases: &[(PathBuf, PathBuf)]) {
    let Some(out) = std::env::var_os("Q3ACDC_HASH_OUT") else {
        return;
    };
    let root = corpus_dir();
    let mut lines: Vec<String> = cases
        .iter()
        .map(|(m, _)| {
            let rel = m
                .strip_prefix(&root)
                .unwrap_or(m)
                .to_string_lossy()
                .replace('\\', "/");
            let fp = q3acdc_base::Fingerprint::of_str(&run_check(m, 2).json().to_pretty());
            format!("{rel}	{}", fp.to_hex())
        })
        .collect();
    lines.sort();
    std::fs::write(
        out,
        lines.join(
            "
",
        ) + "
",
    )
    .expect("write hash file");
}

#[test]
fn corpus_p0() {
    let cases = cases();
    assert!(
        cases.len() >= 36,
        "expected at least 36 corpus cases, found {}",
        cases.len()
    );
    write_hashes(&cases);
    let failures: Vec<String> = cases
        .iter()
        .filter_map(|(m, e)| check_case(m, e).err())
        .collect();
    if !failures.is_empty() {
        panic!(
            "{} of {} corpus cases failed:\n{}",
            failures.len(),
            cases.len(),
            failures.join("\n")
        );
    }
}

#[test]
fn html_and_sarif_exports() {
    let m = corpus_dir().join("p1/W01/case.q3acdc");
    let o = run_check(&m, 2);
    let rd = o.report_data();
    let html = q3acdc_report::to_html(&rd);
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.contains("class=waived") && html.contains("debug-only status bus"));
    assert!(
        !html.contains("<script src") && !html.contains("http://"),
        "HTML must be self-contained"
    );
    let sarif = q3acdc_report::to_sarif(&rd).to_pretty();
    let j = parse(&sarif).unwrap();
    assert_eq!(j.get("version").and_then(|v| v.as_str()), Some("2.1.0"));
    assert_eq!(sarif.matches("\"suppressions\"").count(), 2);
    assert_eq!(
        html,
        q3acdc_report::to_html(&run_check(&m, 4).report_data()),
        "HTML must be deterministic"
    );
}

#[test]
fn hierarchical_summary_attributes_findings_to_blocks() {
    let o = run_check(&corpus_dir().join("p1/H01/case.q3acdc"), 1);
    let blocks = q3acdc_report::hier::summary(&o.report_data());
    let got: Vec<(String, usize, usize, usize, usize)> = blocks
        .into_iter()
        .map(|b| (b.path, b.errors, b.info, b.crossings, b.unsafe_crossings))
        .collect();
    assert_eq!(
        got,
        vec![
            ("u_bad".to_string(), 1, 0, 2, 2),
            ("u_good".to_string(), 0, 1, 1, 0),
        ]
    );
    let text = o.text();
    assert!(text.contains("blocks with findings: 1"), "{text}");
    assert!(text.contains("u_bad: 1 error(s)"), "{text}");
}

#[test]
fn safe_comb_verdict_from_the_sat_glitch_check() {
    let ok = run_check(&corpus_dir().join("p1/K01/case.q3acdc"), 1).json();
    let verdicts: Vec<&str> = ok
        .get("crossings")
        .and_then(|c| c.as_arr())
        .unwrap()
        .iter()
        .filter_map(|c| c.get("verdict").and_then(|v| v.as_str()))
        .collect();
    assert_eq!(verdicts, vec!["SAFE_COMB"]);
    let bad = run_check(&corpus_dir().join("p1/K02/case.q3acdc"), 1);
    let g01 = bad
        .findings
        .iter()
        .find(|f| f.diag.rule == "CDC-G01")
        .expect("G01 for the hazard");
    assert!(
        g01.diag.message.contains("static hazard when e=1, f=1"),
        "{}",
        g01.diag.message
    );
}
