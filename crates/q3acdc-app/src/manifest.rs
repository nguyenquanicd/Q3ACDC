//! `.q3acdc` manifest reader (spec §3).

use q3acdc_text::{Diag, Loc};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileKind {
    Netlist,
    Rtl,
    Liberty,
    Sdc,
    Cdc,
    /// Block model (`q3acdc model` output).
    Model,
    /// IP abstraction in the Accellera CDC 1.0 Tcl format.
    Accellera,
}

impl FileKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            FileKind::Netlist => "netlist",
            FileKind::Rtl => "rtl",
            FileKind::Liberty => "liberty",
            FileKind::Sdc => "sdc",
            FileKind::Cdc => "cdc",
            FileKind::Model => "model",
            FileKind::Accellera => "accellera",
        }
    }
}

#[derive(Clone, Debug)]
pub struct FileRef {
    pub kind: FileKind,
    /// Path as written (normalised to `/`), relative to the manifest directory.
    pub path: String,
    pub loc: Loc,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub min_sync_stages: u32,
    pub default_async: bool,
    pub sdc_strict: bool,
    pub input_async: bool,
    pub max_findings_per_rule: u64,
    pub mtbf_tau_ps: f64,
    pub mtbf_t0_ps: f64,
    pub mtbf_toggle_rate: f64,
    pub mtbf_min_years: f64,
    pub formal: bool,
    pub formal_depth: u32,
    pub formal_budget: u64,
    /// Re-check every F01 proof with DRAT output and the independent checker.
    pub formal_certify: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            min_sync_stages: 2,
            default_async: true,
            sdc_strict: true,
            input_async: true,
            max_findings_per_rule: 1_000_000_000,
            mtbf_tau_ps: 20.0,
            mtbf_t0_ps: 100.0,
            mtbf_toggle_rate: 0.1,
            mtbf_min_years: 1000.0,
            formal: true,
            formal_depth: 8,
            formal_budget: 20_000,
            formal_certify: true,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Manifest {
    pub top: String,
    pub files: Vec<FileRef>,
    pub blackboxes: Vec<String>,
    /// `define NAME [VALUE]` for RTL preprocessing.
    pub defines: Vec<(String, String)>,
    /// `incdir "dir"` include search directories (relative to the manifest).
    pub incdirs: Vec<String>,
    pub options: Options,
}

/// Split a line into (token, column) pairs; strings in `"..."` with `\"` and `\\`.
fn tokenize(line: &str) -> Result<Vec<(String, u32)>, (u32, String)> {
    let b: Vec<char> = line.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '#' {
            break;
        } else if c == '"' {
            let col = i as u32 + 1;
            i += 1;
            let mut s = String::new();
            loop {
                match b.get(i) {
                    None => return Err((col, "unterminated string".into())),
                    Some('"') => {
                        i += 1;
                        break;
                    }
                    Some('\\') => {
                        match b.get(i + 1) {
                            Some('"') => s.push('"'),
                            Some('\\') => s.push('\\'),
                            _ => {
                                return Err((
                                    i as u32 + 1,
                                    "invalid escape (only \\\" and \\\\)".into(),
                                ));
                            }
                        }
                        i += 2;
                    }
                    Some(&ch) => {
                        s.push(ch);
                        i += 1;
                    }
                }
            }
            out.push((s, col));
        } else {
            let col = i as u32 + 1;
            let mut s = String::new();
            while i < b.len() && !b[i].is_whitespace() && b[i] != '#' {
                s.push(b[i]);
                i += 1;
            }
            out.push((s, col));
        }
    }
    Ok(out)
}

pub fn parse_manifest(file: &Arc<str>, src: &str) -> (Manifest, Vec<Diag>) {
    let mut m = Manifest::default();
    let mut diags = Vec::new();
    let mut seen_header = false;
    let mut seen_top = false;
    for (ln, line) in src.lines().enumerate() {
        let ln = ln as u32 + 1;
        let toks = match tokenize(line) {
            Ok(t) => t,
            Err((col, msg)) => {
                diags.push(Diag::error("INP-E01", Loc::new(file, ln, col), msg));
                continue;
            }
        };
        if toks.is_empty() {
            continue;
        }
        let loc = |col: u32| Loc::new(file, ln, col);
        let (dir, dcol) = (&toks[0].0, toks[0].1);
        let err = |diags: &mut Vec<Diag>, col: u32, msg: String| {
            diags.push(Diag::error("INP-E01", loc(col), msg))
        };
        if !seen_header {
            if dir == "q3acdc" && toks.len() == 2 && toks[1].0 == "1" {
                seen_header = true;
            } else {
                err(
                    &mut diags,
                    dcol,
                    "first directive must be 'q3acdc 1'".into(),
                );
                return (m, diags);
            }
            continue;
        }
        let one_arg = |diags: &mut Vec<Diag>| -> Option<String> {
            if toks.len() != 2 {
                diags.push(Diag::error(
                    "INP-E01",
                    loc(dcol),
                    format!("'{dir}' takes exactly one argument"),
                ));
                None
            } else {
                Some(toks[1].0.clone())
            }
        };
        match dir.as_str() {
            "q3acdc" => err(&mut diags, dcol, "duplicate 'q3acdc' header".into()),
            "top" => {
                if let Some(a) = one_arg(&mut diags) {
                    if seen_top {
                        err(&mut diags, dcol, "'top' given more than once".into());
                    }
                    seen_top = true;
                    m.top = a;
                }
            }
            "netlist" | "rtl" | "liberty" | "sdc" | "cdc" | "model" | "accellera" => {
                if let Some(a) = one_arg(&mut diags) {
                    let kind = match dir.as_str() {
                        "netlist" => FileKind::Netlist,
                        "rtl" => FileKind::Rtl,
                        "liberty" => FileKind::Liberty,
                        "sdc" => FileKind::Sdc,
                        "model" => FileKind::Model,
                        "accellera" => FileKind::Accellera,
                        _ => FileKind::Cdc,
                    };
                    m.files.push(FileRef {
                        kind,
                        path: a.replace('\\', "/"),
                        loc: loc(toks[1].1),
                    });
                }
            }
            "define" => {
                if toks.len() < 2 || toks.len() > 3 {
                    err(
                        &mut diags,
                        dcol,
                        "'define' takes a name and an optional value".into(),
                    );
                } else {
                    m.defines.push((
                        toks[1].0.clone(),
                        toks.get(2).map(|t| t.0.clone()).unwrap_or_default(),
                    ));
                }
            }
            "incdir" => {
                if let Some(a) = one_arg(&mut diags) {
                    m.incdirs.push(a.replace('\\', "/"));
                }
            }
            "blackbox" => {
                if let Some(a) = one_arg(&mut diags) {
                    m.blackboxes.push(a);
                }
            }
            "option" => {
                if toks.len() != 3 {
                    err(&mut diags, dcol, "'option' takes a name and a value".into());
                    continue;
                }
                let (name, val, vcol) = (toks[1].0.as_str(), toks[2].0.as_str(), toks[2].1);
                let o = &mut m.options;
                let ok = match name {
                    "min_sync_stages" => match val.parse::<u32>() {
                        Ok(v) if (2..=8).contains(&v) => {
                            o.min_sync_stages = v;
                            true
                        }
                        _ => false,
                    },
                    "default_clock_relation" => match val {
                        "asynchronous" => {
                            o.default_async = true;
                            true
                        }
                        "synchronous" => {
                            o.default_async = false;
                            true
                        }
                        _ => false,
                    },
                    "sdc_mode" => match val {
                        "strict" => {
                            o.sdc_strict = true;
                            true
                        }
                        "lenient" => {
                            o.sdc_strict = false;
                            true
                        }
                        _ => false,
                    },
                    "input_default_domain" => match val {
                        "asynchronous" => {
                            o.input_async = true;
                            true
                        }
                        "none" => {
                            o.input_async = false;
                            true
                        }
                        _ => false,
                    },
                    "mtbf_tau_ps" | "mtbf_t0_ps" | "mtbf_toggle_rate" | "mtbf_min_years" => {
                        match val.parse::<f64>() {
                            Ok(v)
                                if v.is_finite()
                                    && v > 0.0
                                    && (name != "mtbf_toggle_rate" || v <= 1.0) =>
                            {
                                match name {
                                    "mtbf_tau_ps" => o.mtbf_tau_ps = v,
                                    "mtbf_t0_ps" => o.mtbf_t0_ps = v,
                                    "mtbf_toggle_rate" => o.mtbf_toggle_rate = v,
                                    _ => o.mtbf_min_years = v,
                                }
                                true
                            }
                            _ => false,
                        }
                    }
                    "formal" | "formal_certify" => match val {
                        "on" | "off" => {
                            if name == "formal" {
                                o.formal = val == "on";
                            } else {
                                o.formal_certify = val == "on";
                            }
                            true
                        }
                        _ => false,
                    },
                    "formal_depth" => match val.parse::<u32>() {
                        Ok(v) if (1..=64).contains(&v) => {
                            o.formal_depth = v;
                            true
                        }
                        _ => false,
                    },
                    "formal_budget" => match val.parse::<u64>() {
                        Ok(v) if v >= 100 => {
                            o.formal_budget = v;
                            true
                        }
                        _ => false,
                    },
                    "max_findings_per_rule" => match val.parse::<u64>() {
                        Ok(v) if (1..=1_000_000_000).contains(&v) => {
                            o.max_findings_per_rule = v;
                            true
                        }
                        _ => false,
                    },
                    _ => {
                        err(&mut diags, toks[1].1, format!("unknown option '{name}'"));
                        continue;
                    }
                };
                if !ok {
                    err(
                        &mut diags,
                        vcol,
                        format!("invalid value '{val}' for option '{name}'"),
                    );
                }
            }
            _ => err(&mut diags, dcol, format!("unknown directive '{dir}'")),
        }
    }
    if !seen_header {
        diags.push(Diag::error(
            "INP-E01",
            Loc::new(file, 1, 1),
            "missing 'q3acdc 1' header",
        ));
    } else {
        if !seen_top {
            diags.push(Diag::error(
                "INP-E01",
                Loc::new(file, 1, 1),
                "missing 'top' directive",
            ));
        }
        if !m
            .files
            .iter()
            .any(|f| matches!(f.kind, FileKind::Netlist | FileKind::Rtl))
        {
            diags.push(Diag::error(
                "INP-E01",
                Loc::new(file, 1, 1),
                "at least one 'netlist' or 'rtl' file is required",
            ));
        }
    }
    (m, diags)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic() {
        let f: Arc<str> = Arc::from("m.q3acdc");
        let (m, d) = parse_manifest(
            &f,
            "q3acdc 1\ntop \"t\"  # c\nnetlist \"a b.v\"\noption min_sync_stages 3\n",
        );
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(m.top, "t");
        assert_eq!(m.files[0].path, "a b.v");
        assert_eq!(m.options.min_sync_stages, 3);
    }

    #[test]
    fn rejects_bad() {
        let f: Arc<str> = Arc::from("m.q3acdc");
        let (_, d) = parse_manifest(
            &f,
            "q3acdc 1\ntop t\nnetlist n.v\noption min_sync_stages 9\nfoo x\n",
        );
        assert_eq!(d.len(), 2);
        assert!(d.iter().all(|x| x.rule == "INP-E01"));
        assert_eq!(d[0].loc.line, 4);
    }
}
