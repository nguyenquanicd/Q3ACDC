//! Self-contained HTML report and SARIF 2.1.0 export. Both are deterministic
//! (no timestamps, sorted content) so they can be diffed between runs.

use crate::{RULES, ReportData, TOOL_VERSION, severity_counts, sorted_findings};
use q3acdc_text::Severity;
use q3acdc_text::json::Json;
use std::fmt::Write;

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            _ => o.push(c),
        }
    }
    o
}

const CSS: &str = r#"
:root{--bg:#fff;--fg:#1d2330;--mut:#5b6475;--line:#e3e6ec;--err:#c62828;--warn:#b26a00;--info:#2f6fbf;--ok:#2e7d32;--chip:#f3f5f8}
@media (prefers-color-scheme:dark){:root{--bg:#14171c;--fg:#e6e9ef;--mut:#9aa3b2;--line:#2a2f38;--err:#ef5350;--warn:#ffb74d;--info:#64b5f6;--ok:#81c784;--chip:#1f242c}}
*{box-sizing:border-box}body{margin:0;font:14px/1.45 system-ui,-apple-system,"Segoe UI",sans-serif;background:var(--bg);color:var(--fg)}
header{padding:20px 28px;border-bottom:1px solid var(--line)}h1{margin:0;font-size:20px}h2{font-size:16px;margin:28px 0 10px}
main{padding:0 28px 40px;max-width:1400px}.mut{color:var(--mut)}
.tiles{display:flex;gap:12px;flex-wrap:wrap;margin-top:14px}.tile{border:1px solid var(--line);border-radius:8px;padding:10px 14px;min-width:120px}
.tile b{display:block;font-size:22px}.e{color:var(--err)}.w{color:var(--warn)}.i{color:var(--info)}.s{color:var(--ok)}
table{border-collapse:collapse;width:100%;font-size:13px}th,td{text-align:left;padding:6px 8px;border-bottom:1px solid var(--line);vertical-align:top}
th{position:sticky;top:0;background:var(--bg);cursor:pointer;user-select:none}code{font:12px ui-monospace,Consolas,monospace}
.chip{display:inline-block;padding:1px 7px;border-radius:10px;background:var(--chip);font-size:12px}
input[type=search]{width:100%;max-width:420px;padding:7px 10px;border:1px solid var(--line);border-radius:6px;background:var(--bg);color:var(--fg)}
tr.waived td{opacity:.55}details{margin:4px 0}summary{cursor:pointer}
"#;

const JS: &str = r#"
function filt(inp,id){const q=inp.value.toLowerCase();for(const r of document.querySelectorAll('#'+id+' tbody tr')){r.style.display=r.textContent.toLowerCase().includes(q)?'':'none'}}
function sortT(th){const t=th.closest('table'),i=[...th.parentNode.children].indexOf(th),b=t.tBodies[0],d=th.dataset.d==='1'?-1:1;th.dataset.d=d===1?'1':'0';
[...b.rows].sort((x,y)=>x.cells[i].textContent.localeCompare(y.cells[i].textContent,undefined,{numeric:true})*d).forEach(r=>b.appendChild(r))}
"#;

fn sev_class(s: Severity) -> &'static str {
    match s {
        Severity::Error => "e",
        Severity::Warning => "w",
        Severity::Info => "i",
    }
}

fn table(out: &mut String, id: &str, head: &[&str], rows: &[Vec<String>], raw_cols: &[usize]) {
    let _ = writeln!(
        out,
        "<input type=search placeholder=\"filter…\" oninput=\"filt(this,'{id}')\">"
    );
    let _ = write!(out, "<table id={id}><thead><tr>");
    for h in head {
        let _ = write!(out, "<th onclick=\"sortT(this)\">{}</th>", esc(h));
    }
    out.push_str("</tr></thead><tbody>\n");
    for r in rows {
        let cls = if r.first().is_some_and(|c| c == "\u{1}waived") {
            " class=waived"
        } else {
            ""
        };
        let _ = write!(out, "<tr{cls}>");
        for (i, c) in r.iter().enumerate().skip(usize::from(!cls.is_empty())) {
            let cell = if raw_cols.contains(&i) {
                c.clone()
            } else {
                esc(c)
            };
            let _ = write!(out, "<td>{cell}</td>");
        }
        out.push_str("</tr>\n");
    }
    out.push_str("</tbody></table>\n");
}

pub fn to_html(r: &ReportData) -> String {
    let findings = sorted_findings(r.findings);
    let (e, w, i) = severity_counts(&findings);
    let waived = findings.iter().filter(|f| f.waiver.is_some()).count();
    let mut s = String::new();
    let _ = write!(
        s,
        "<!DOCTYPE html>\n<html lang=en><head><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\"><title>q3acdc report</title><style>{CSS}</style><script>{JS}</script></head><body>\n"
    );
    let _ = write!(
        s,
        "<header><h1>q3acdc CDC report</h1><div class=mut>q3acdc {TOOL_VERSION} · build {}</div>",
        r.build_id.to_hex()
    );
    let (nx, ng) = r
        .cdc
        .map(|c| (c.crossings.len(), c.groups.len()))
        .unwrap_or((0, 0));
    let safe = r
        .cdc
        .map(|c| {
            c.crossings
                .iter()
                .filter(|x| x.verdict != "VIOLATION")
                .count()
        })
        .unwrap_or(0);
    let _ = writeln!(
        s,
        "<div class=tiles><div class=tile><b class=e>{}</b>errors</div><div class=tile><b class=w>{w}</b>warnings</div><div class=tile><b class=i>{i}</b>info</div><div class=tile><b>{waived}</b>waived</div><div class=tile><b>{nx}</b>crossings</div><div class=tile><b class=s>{safe}</b>safe crossings</div><div class=tile><b>{ng}</b>groups</div></div></header><main>",
        e
    );

    // inputs
    s.push_str("<h2>Inputs</h2>");
    let mut inputs: Vec<_> = r.inputs.iter().collect();
    inputs.sort_by(|a, b| a.kind.cmp(b.kind).then(a.path.cmp(&b.path)));
    let rows: Vec<Vec<String>> = inputs
        .iter()
        .map(|x| vec![x.kind.to_string(), x.path.clone(), x.fingerprint.to_hex()])
        .collect();
    table(&mut s, "t_in", &["kind", "path", "fingerprint"], &rows, &[]);

    // clocks
    if let Some(d) = r.dom {
        s.push_str("<h2>Clocks</h2>");
        let mut order: Vec<usize> = (0..d.clocks.len()).collect();
        order.sort_by(|&a, &b| d.clocks[a].name.cmp(&d.clocks[b].name));
        let rows: Vec<Vec<String>> = order
            .iter()
            .map(|&k| {
                let c = &d.clocks[k];
                let cnt = d
                    .seq_clocks
                    .iter()
                    .filter(|v| v.iter().any(|e| e.0 as usize == k))
                    .count();
                vec![
                    c.name.clone(),
                    d.clocks[c.root as usize].name.clone(),
                    format!("{}/{}", c.ratio.0, c.ratio.1),
                    c.period_ps
                        .map(|p| format!("{:.3} ns", p as f64 / 1000.0))
                        .unwrap_or_else(|| "-".into()),
                    cnt.to_string(),
                    c.loc.to_string(),
                ]
            })
            .collect();
        table(
            &mut s,
            "t_clk",
            &["clock", "root", "ratio", "period", "sequential", "source"],
            &rows,
            &[],
        );
        if order.len() >= 2 {
            s.push_str("<h2>Clock relations</h2>");
            let mut rows = Vec::new();
            for (ai, &a) in order.iter().enumerate() {
                for &b in order.iter().skip(ai + 1) {
                    rows.push(vec![
                        d.clocks[a].name.clone(),
                        d.clocks[b].name.clone(),
                        d.rel(a as u32, b as u32).as_str().to_string(),
                        d.rel_reason(a as u32, b as u32).to_string(),
                    ]);
                }
            }
            table(
                &mut s,
                "t_rel",
                &["a", "b", "relation", "reason"],
                &rows,
                &[],
            );
        }
    }

    // findings by rule
    let blocks = crate::hier::summary(r);
    if !blocks.is_empty() {
        s.push_str("<h2>Hierarchy</h2>");
        let rows: Vec<Vec<String>> = blocks
            .iter()
            .map(|b| {
                vec![
                    b.path.clone(),
                    b.errors.to_string(),
                    b.warnings.to_string(),
                    b.info.to_string(),
                    b.waived.to_string(),
                    b.crossings.to_string(),
                    b.unsafe_crossings.to_string(),
                ]
            })
            .collect();
        table(
            &mut s,
            "t_h",
            &[
                "block",
                "errors",
                "warnings",
                "info",
                "waived",
                "crossings",
                "unsafe",
            ],
            &rows,
            &[],
        );
    }
    s.push_str("<h2>Findings</h2>");
    let rows: Vec<Vec<String>> = findings
        .iter()
        .map(|f| {
            let mut v = Vec::new();
            if f.waiver.is_some() {
                v.push("\u{1}waived".to_string());
            }
            let wtxt = f
                .waiver
                .and_then(|k| r.waivers.get(k as usize))
                .map(|w| format!("waived: {} ({})", esc(&w.reason), esc(&w.loc.to_string())))
                .unwrap_or_default();
            v.push(format!(
                "<span class={}>{}</span>",
                sev_class(f.diag.severity),
                f.diag.severity.as_str()
            ));
            v.push(format!("<code>{}</code>", f.diag.rule));
            v.push(esc(&f.diag.objects.join(", ")));
            v.push(esc(&f.diag.loc.to_string()));
            v.push(if wtxt.is_empty() {
                esc(&f.diag.message)
            } else {
                format!("{}<br><span class=chip>{wtxt}</span>", esc(&f.diag.message))
            });
            v
        })
        .collect();
    let head = ["severity", "rule", "objects", "location", "message"];
    // all cells are pre-escaped
    table(&mut s, "t_find", &head, &rows, &[0, 1, 2, 3, 4, 5]);

    // crossings
    if let Some(c) = r.cdc {
        s.push_str("<h2>Crossings</h2>");
        let rows: Vec<Vec<String>> = c
            .crossings
            .iter()
            .map(|x| {
                let cls = if x.verdict == "VIOLATION" { "e" } else { "s" };
                vec![
                    esc(&x.source),
                    esc(&x.dest),
                    esc(&x.source_clock),
                    esc(&x.dest_clock),
                    format!("<span class={cls}>{}</span>", x.verdict),
                    format!("<code>{}</code>", x.rule),
                    x.scheme.unwrap_or("-").to_string(),
                    x.stages.to_string(),
                    format!("<code>{}</code>", &x.group.to_hex()[..8]),
                ]
            })
            .collect();
        table(
            &mut s,
            "t_x",
            &[
                "source",
                "dest",
                "source clock",
                "dest clock",
                "verdict",
                "rule",
                "scheme",
                "stages",
                "group",
            ],
            &rows,
            &[0, 1, 2, 3, 4, 5, 6, 7, 8],
        );
        s.push_str("<h2>Groups</h2>");
        let rows: Vec<Vec<String>> = c
            .groups
            .iter()
            .map(|g| {
                vec![
                    g.key.clone(),
                    g.bits.to_string(),
                    g.rule.to_string(),
                    g.id.to_hex()[..8].to_string(),
                ]
            })
            .collect();
        table(&mut s, "t_g", &["key", "bits", "rule", "id"], &rows, &[]);
    }

    // rule catalogue (only rules that occur)
    let used: std::collections::BTreeSet<&str> = findings.iter().map(|f| f.diag.rule).collect();
    if !used.is_empty() {
        s.push_str(
            "<h2>Rules</h2><details><summary>descriptions of the rules in this report</summary>",
        );
        let rows: Vec<Vec<String>> = RULES
            .iter()
            .filter(|r| used.contains(r.0))
            .map(|r| vec![r.0.to_string(), r.1.as_str().to_string(), r.2.to_string()])
            .collect();
        table(
            &mut s,
            "t_rules",
            &["rule", "severity", "description"],
            &rows,
            &[],
        );
        s.push_str("</details>");
    }
    s.push_str("</main></body></html>\n");
    s
}

/// SARIF 2.1.0 (OASIS) for code-scanning dashboards.
pub fn to_sarif(r: &ReportData) -> Json {
    let findings = sorted_findings(r.findings);
    let used: std::collections::BTreeSet<&str> = findings.iter().map(|f| f.diag.rule).collect();
    let level = |s: Severity| match s {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "note",
    };
    let rules: Vec<Json> = RULES
        .iter()
        .filter(|x| used.contains(x.0))
        .map(|x| {
            Json::obj()
                .with("id", x.0)
                .with("shortDescription", Json::obj().with("text", x.2))
                .with(
                    "defaultConfiguration",
                    Json::obj().with("level", level(x.1)),
                )
        })
        .collect();
    let results: Vec<Json> = findings
        .iter()
        .map(|f| {
            let d = &f.diag;
            let mut j = Json::obj()
                .with("ruleId", d.rule)
                .with("level", level(d.severity))
                .with("message", Json::obj().with("text", d.message.clone()));
            if !d.loc.is_none() {
                let mut region = Json::obj().with("startLine", d.loc.line.max(1));
                if d.loc.col > 0 {
                    region.push("startColumn", d.loc.col);
                }
                j.push(
                    "locations",
                    Json::Arr(vec![
                        Json::obj().with(
                            "physicalLocation",
                            Json::obj()
                                .with(
                                    "artifactLocation",
                                    Json::obj().with("uri", d.loc.file.to_string()),
                                )
                                .with("region", region),
                        ),
                    ]),
                );
            }
            if !d.objects.is_empty() {
                j.push("properties", Json::obj().with("objects", d.objects.clone()));
            }
            if let Some(g) = f.group {
                j.push(
                    "partialFingerprints",
                    Json::obj().with("q3acdcGroup/v1", g.to_hex()),
                );
            }
            if let Some(w) = f.waiver.and_then(|k| r.waivers.get(k as usize)) {
                j.push(
                    "suppressions",
                    Json::Arr(vec![
                        Json::obj()
                            .with("kind", "external")
                            .with("justification", w.reason.clone()),
                    ]),
                );
            }
            j
        })
        .collect();
    Json::obj()
        .with("version", "2.1.0")
        .with("$schema", "https://json.schemastore.org/sarif-2.1.0.json")
        .with(
            "runs",
            Json::Arr(vec![
                Json::obj()
                    .with(
                        "tool",
                        Json::obj().with(
                            "driver",
                            Json::obj()
                                .with("name", "q3acdc")
                                .with("version", TOOL_VERSION)
                                .with("rules", Json::Arr(rules)),
                        ),
                    )
                    .with("results", Json::Arr(results)),
            ]),
        )
}
