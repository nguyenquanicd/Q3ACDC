//! The GUI models open the result of every corpus case (brainstorm §7 P1:
//! "GUI mở được kết quả của corpus"), and waivers drafted by the editor are
//! accepted by the checker and waive exactly what the preview promised.

use q3acdc_app::run_check;
use q3acdc_view::{
    ClockMap, Column, CrossingFilter, FindingFilter, Report, SourceLoc, SourceWindow, WaiverDraft,
};
use std::path::{Path, PathBuf};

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

fn report_of(manifest: &Path) -> Report {
    let o = run_check(manifest, 2);
    let text = o.json().to_pretty();
    Report::parse(&text, manifest.parent().unwrap())
        .unwrap_or_else(|e| panic!("{}: {e}", manifest.display()))
}

#[test]
fn every_corpus_result_opens() {
    let (mut cases, mut crossings, mut windows) = (0, 0, 0);
    for m in corpus_cases() {
        let r = report_of(&m);
        cases += 1;
        let (e, w, i, wv) = r.counts();
        assert_eq!(e + w + i + wv, r.findings.len());

        // crossing browser: every filter result is a subset, every sort a permutation
        let all = r.crossing_view(&CrossingFilter::default(), Column::Source, false);
        assert_eq!(all.len(), r.crossings.len());
        crossings += all.len();
        for col in Column::ALL {
            for desc in [false, true] {
                let mut v = r.crossing_view(&CrossingFilter::default(), col, desc);
                v.sort();
                assert_eq!(v, (0..r.crossings.len()).collect::<Vec<_>>());
            }
        }
        let viol = CrossingFilter {
            verdicts: vec!["VIOLATION".into()],
            ..Default::default()
        };
        let bad = r.crossing_view(&viol, Column::Verdict, false);
        assert!(bad.iter().all(|&k| r.crossings[k].is_violation()));
        let groups = r.grouped(&all);
        assert_eq!(
            groups.iter().map(|g| g.rows.len()).sum::<usize>(),
            all.len()
        );
        assert_eq!(
            groups.iter().map(|g| g.violations).sum::<usize>(),
            r.crossings.iter().filter(|c| c.is_violation()).count()
        );

        // every safe crossing shows the certificate it inherits
        for x in r.crossings.iter().filter(|x| x.verdict.starts_with("SAFE")) {
            let t = r
                .template_of(x)
                .unwrap_or_else(|| panic!("{}: {} has no template", m.display(), x.dest));
            assert!(t.status == "proven" || t.status == "assumed");
            assert_eq!(t.hash.len(), 32);
        }

        // finding list
        let errs = r.finding_view(&FindingFilter {
            severities: vec!["error".into()],
            ..Default::default()
        });
        assert!(errs.iter().all(|&k| r.findings[k].severity == "error"));

        // source view: every location in the report opens on its line
        for f in &r.findings {
            for l in &f.locations {
                let Some(loc) = SourceLoc::parse(l) else {
                    continue;
                };
                let win = SourceWindow::open(&r.base, &loc, 3)
                    .unwrap_or_else(|e| panic!("{}: {e}", m.display()));
                assert!(win.rows().any(|(n, _, focus)| focus && n == loc.line));
                windows += 1;
            }
        }
        for x in 0..r.crossings.len() {
            if let Some(loc) = r.location_of_crossing(x) {
                SourceWindow::open(&r.base, &loc, 3).unwrap();
            }
        }

        // clock map: edges carry every crossing, nodes sit in the unit square
        let cm = ClockMap::build(&r);
        assert_eq!(
            cm.edges.iter().map(|e| e.crossings).sum::<usize>(),
            r.crossings.len()
        );
        assert!(
            cm.nodes
                .iter()
                .all(|n| (0.0..=1.0).contains(&n.x) && (0.0..=1.0).contains(&n.y))
        );
        assert!(cm.nodes.len() >= r.clocks.len());
    }
    eprintln!(
        "gui models: {cases} corpus results, {crossings} crossings, {windows} source windows"
    );
    assert!(cases > 50 && crossings > 0 && windows > 0);
}

/// Rerun a case with one extra constraint file holding `lines`. The new
/// manifest lives in a temporary folder; its input paths point back to the
/// case's own files.
fn rerun_with(manifest: &Path, tag: &str, lines: &[String]) -> Report {
    let dir = std::env::temp_dir().join(format!("q3acdc-view-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src_dir = manifest.parent().unwrap();
    let mut text = String::new();
    for l in std::fs::read_to_string(manifest).unwrap().lines() {
        // `kind "path"`: make a relative path absolute
        match l.split_once('"') {
            Some((head, rest))
                if rest.ends_with('"')
                    && !matches!(head.trim(), "" | "top" | "blackbox" | "option") =>
            {
                let p = &rest[..rest.len() - 1];
                let abs = if Path::new(p).is_absolute() {
                    PathBuf::from(p)
                } else {
                    src_dir.join(p)
                };
                let abs = std::fs::canonicalize(&abs).unwrap_or(abs);
                let abs = abs.to_string_lossy().replace('\\', "/");
                let abs = abs.strip_prefix("//?/").unwrap_or(&abs);
                text.push_str(&format!("{head}\"{abs}\"\n"));
            }
            _ => {
                text.push_str(l);
                text.push('\n');
            }
        }
    }
    text.push_str("cdc \"zz_waive.q3cdc\"\n");
    let m = dir.join("case.q3acdc");
    std::fs::write(&m, text).unwrap();
    let mut w = String::new();
    for l in lines {
        w.push_str(l);
        w.push('\n');
    }
    std::fs::write(dir.join("zz_waive.q3cdc"), w).unwrap();
    let o = run_check(&m, 2);
    assert!(
        o.cdc.is_some(),
        "{tag}: rerun stopped before the analysis: {:?}",
        o.findings
            .iter()
            .map(|f| f.diag.message.clone())
            .collect::<Vec<_>>()
    );
    let r = Report::parse(&o.json().to_pretty(), &dir).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    r
}

#[test]
fn drafted_waivers_waive_what_the_preview_shows() {
    // a violation on a bus bit: names with [..] need escaping in the waiver
    let mut done = 0;
    for m in corpus_cases() {
        let r = report_of(&m);
        let Some(k) = r.findings.iter().position(|f| {
            f.severity == "error"
                && f.waiver.is_none()
                && f.rule.starts_with("CDC-")
                && f.objects.len() >= 2
                && f.objects.iter().any(|o| o.contains('['))
        }) else {
            continue;
        };
        let tag = m
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();

        // one finding
        let mut d = WaiverDraft::for_finding(&r.findings[k]);
        d.reason = "reviewed: safe by design [test]".into();
        d.validate().unwrap();
        let want: Vec<usize> = d.preview(&r);
        assert!(want.contains(&k));
        let r2 = rerun_with(&m, &format!("{tag}-one"), &[d.to_line()]);
        let got: Vec<usize> = (0..r2.findings.len())
            .filter(|&i| r2.findings[i].waiver.is_some())
            .collect();
        let key = |r: &Report, i: usize| {
            let f = &r.findings[i];
            (f.rule.clone(), f.objects.clone(), f.message.clone())
        };
        let mut a: Vec<_> = want.iter().map(|&i| key(&r, i)).collect();
        let mut b: Vec<_> = got.iter().map(|&i| key(&r2, i)).collect();
        a.sort();
        b.sort();
        assert_eq!(
            a,
            b,
            "{tag}: preview and checker disagree for {}",
            d.to_line()
        );
        assert!(
            !r2.findings
                .iter()
                .any(|f| f.rule.starts_with("CON-") && f.severity == "error"),
            "{tag}: checker rejected {}",
            d.to_line()
        );

        // the whole group of that finding, when it has one
        let g = r.findings[k].group.clone();
        if let Some(mut gd) = WaiverDraft::for_group(&r, &g) {
            gd.reason = "bus reviewed".into();
            let want = gd.preview(&r).len();
            let r3 = rerun_with(&m, &format!("{tag}-grp"), &[gd.to_line()]);
            let got = r3.findings.iter().filter(|f| f.waiver.is_some()).count();
            assert_eq!(
                want,
                got,
                "{tag}: group preview and checker disagree for {}",
                gd.to_line()
            );
        }
        done += 1;
    }
    eprintln!("waiver editor: {done} corpus cases checked end to end");
    assert!(done > 0, "no corpus violation on a bus bit to test with");
}

/// Every CDC-F02 finding carries a witness, and at its failing step two or
/// more bits of the bus change (the property the counterexample breaks).
#[test]
fn formal_counterexamples_have_witnesses() {
    let mut seen = 0;
    for m in corpus_cases() {
        let r = report_of(&m);
        for f in r.findings.iter().filter(|f| f.rule == "CDC-F02") {
            let w = f
                .witness
                .as_ref()
                .unwrap_or_else(|| panic!("{}: CDC-F02 without a witness", m.display()));
            let t = w.failing_step().expect("a witness has two frames or more");
            let bus = &f.objects[0];
            let changed = w
                .changed_at(t)
                .into_iter()
                .filter(|&k| {
                    w.signals[k]
                        .0
                        .strip_prefix(bus.as_str())
                        .is_some_and(|r| r.starts_with('['))
                })
                .count();
            assert!(
                changed >= 2,
                "{}: witness of '{bus}' changes {changed} bit(s) at step {t}",
                m.display()
            );
            assert!(w.signals.iter().all(|s| s.1.len() == w.frames));
            assert!(w.bus_values(bus).is_some());
            seen += 1;
        }
    }
    eprintln!("waveform: {seen} counterexample witnesses checked");
    assert!(seen >= 5);
}

/// Cone schematic of every crossing destination in the corpus: the crossing
/// source is a highlighted source node, wires run left to right, and every
/// node sits in the unit square.
#[test]
fn every_crossing_has_a_schematic() {
    use q3acdc_view::Schematic;
    let (mut cones, mut nodes) = (0, 0);
    for m in corpus_cases() {
        let o = run_check(&m, 2);
        let (Some(sir), Some(dom), Some(cdc)) = (&o.sir, &o.dom, &o.cdc) else {
            continue;
        };
        let mut dests: Vec<&str> = cdc.crossings.iter().map(|c| c.dest.as_str()).collect();
        dests.sort();
        dests.dedup();
        for dest in dests {
            let j = q3acdc_app::cone::cone_json(sir, dom, Some(&cdc.taint), dest, 2000)
                .unwrap_or_else(|e| panic!("{}: {e}", m.display()));
            let s = Schematic::parse(&j.to_pretty()).unwrap();
            assert!(!s.truncated);
            assert_eq!(s.nodes.iter().filter(|n| n.role == "dest").count(), 1);
            assert!(
                s.nodes.iter().all(|n| !n.taint.is_empty()),
                "{}: a node of the cone of '{dest}' has no taint",
                m.display()
            );
            for e in &s.edges {
                if e.feedback {
                    assert_eq!(
                        s.nodes[e.from].role,
                        "dest",
                        "{}: return wire from '{}'",
                        m.display(),
                        s.nodes[e.from].name
                    );
                    continue;
                }
                assert!(
                    s.nodes[e.from].level > s.nodes[e.to].level,
                    "{}: wire {} -> {} does not run left to right",
                    m.display(),
                    s.nodes[e.from].name,
                    s.nodes[e.to].name
                );
            }
            assert!(
                s.nodes
                    .iter()
                    .all(|n| (0.0..=1.0).contains(&n.x) && (0.0..=1.0).contains(&n.y))
            );
            for c in cdc.crossings.iter().filter(|c| c.dest == dest) {
                let src = s
                    .nodes
                    .iter()
                    .find(|n| n.name == c.source)
                    .unwrap_or_else(|| {
                        panic!(
                            "{}: source '{}' not in the cone of '{dest}'",
                            m.display(),
                            c.source
                        )
                    });
                assert_eq!(src.role, "source");
            }
            cones += 1;
            nodes += s.nodes.len();
        }
    }
    eprintln!("schematic: {cones} cones, {nodes} nodes");
    assert!(cones > 50);
}
