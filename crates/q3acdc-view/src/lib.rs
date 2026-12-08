//! View models of the Q3ACDC GUI (brainstorm §7: P1 crossing browser, source
//! view and clock map; P3 waiver editor).
//!
//! The GUI opens a report written by `q3acdc check --json` and never runs the
//! analysis itself, so it reads results of any run (corpus, CI, a colleague's
//! report). Everything the screens show is computed here with std only; the
//! GPUI crate draws these models and forwards user input to them.

pub mod browser;
pub mod clockmap;
pub mod schematic;
pub mod source;
pub mod waiver;
pub mod wave;

use q3acdc_text::json::{Json, parse};
use std::path::{Path, PathBuf};

pub use browser::{Column, CrossingFilter, FindingFilter, GroupNode, natural_cmp};
pub use clockmap::{ClockMap, Edge, Node};
pub use schematic::{SchEdge, SchNode, Schematic};
pub use source::{SourceLoc, SourceWindow};
pub use waiver::WaiverDraft;
pub use wave::{Segment, Witness};

#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    pub kind: String,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clock {
    pub name: String,
    pub root: String,
    pub ratio: String,
    pub period_ps: Option<i64>,
    pub source: String,
    pub sequential_count: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Relation {
    pub a: String,
    pub b: String,
    pub relation: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Crossing {
    pub id: String,
    pub source: String,
    pub dest: String,
    pub source_clock: String,
    pub dest_clock: String,
    pub verdict: String,
    pub rule: String,
    pub scheme: Option<String>,
    pub stages: i64,
    pub group: String,
    /// Template the synchronizer inherits its proof from (safe crossings).
    pub template: Option<String>,
}

/// A template certificate (brainstorm §3.3).
#[derive(Clone, Debug, PartialEq)]
pub struct TemplateCert {
    pub id: String,
    pub hash: String,
    pub source: String,
    pub property: String,
    pub status: String,
    pub engine: String,
    pub depth: i64,
    pub obligations: i64,
}

impl Crossing {
    pub fn is_violation(&self) -> bool {
        self.verdict == "VIOLATION"
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub id: String,
    pub key: String,
    pub bits: i64,
    pub rule: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Waived {
    pub reason: String,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub rule: String,
    pub severity: String,
    pub group: String,
    pub objects: Vec<String>,
    pub locations: Vec<String>,
    pub message: String,
    pub waiver: Option<Waived>,
    /// Counterexample trace of a formal finding (CDC-F02).
    pub witness: Option<Witness>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub block: String,
    pub errors: i64,
    pub warnings: i64,
    pub info: i64,
    pub waived: i64,
    pub crossings: i64,
    pub unsafe_crossings: i64,
}

/// One opened report.
#[derive(Clone, Debug)]
pub struct Report {
    /// Folder the input paths are relative to (the manifest's folder).
    pub base: PathBuf,
    pub tool_version: String,
    pub inputs: Vec<Input>,
    pub clocks: Vec<Clock>,
    pub relations: Vec<Relation>,
    pub crossings: Vec<Crossing>,
    pub groups: Vec<Group>,
    pub findings: Vec<Finding>,
    pub hierarchy: Vec<Block>,
    pub templates: Vec<TemplateCert>,
}

fn s(j: &Json, k: &str) -> String {
    j.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string()
}

fn i(j: &Json, k: &str) -> i64 {
    j.get(k).and_then(|v| v.as_i64()).unwrap_or(0)
}

fn list<'a>(j: &'a Json, k: &str) -> &'a [Json] {
    j.get(k).and_then(|v| v.as_arr()).unwrap_or(&[])
}

fn strs(j: &Json, k: &str) -> Vec<String> {
    list(j, k)
        .iter()
        .filter_map(|v| v.as_str().map(String::from))
        .collect()
}

impl Report {
    /// Parse a report; `base` is the folder its input paths are relative to.
    pub fn parse(text: &str, base: &Path) -> Result<Report, String> {
        let j = parse(text).map_err(|e| format!("not a JSON report: {e}"))?;
        if s(&j, "format") != "q3acdc-report" {
            return Err("not a q3acdc report (format is not \"q3acdc-report\")".into());
        }
        let v = i(&j, "format_version");
        if v != 1 {
            return Err(format!("report format version {v} is not supported (1 is)"));
        }
        let tool = j.get("tool");
        Ok(Report {
            base: base.to_path_buf(),
            tool_version: tool.map(|t| s(t, "version")).unwrap_or_default(),
            inputs: list(&j, "inputs")
                .iter()
                .map(|x| Input {
                    kind: s(x, "kind"),
                    path: s(x, "path"),
                })
                .collect(),
            clocks: list(&j, "clocks")
                .iter()
                .map(|x| Clock {
                    name: s(x, "name"),
                    root: s(x, "root"),
                    ratio: s(x, "ratio"),
                    period_ps: x.get("period_ps").and_then(|v| v.as_i64()),
                    source: s(x, "source"),
                    sequential_count: i(x, "sequential_count"),
                })
                .collect(),
            relations: list(&j, "clock_relations")
                .iter()
                .map(|x| Relation {
                    a: s(x, "a"),
                    b: s(x, "b"),
                    relation: s(x, "relation"),
                    reason: s(x, "reason"),
                })
                .collect(),
            crossings: list(&j, "crossings")
                .iter()
                .map(|x| Crossing {
                    id: s(x, "id"),
                    source: s(x, "source"),
                    dest: s(x, "dest"),
                    source_clock: s(x, "source_clock"),
                    dest_clock: s(x, "dest_clock"),
                    verdict: s(x, "verdict"),
                    rule: s(x, "rule"),
                    scheme: x.get("scheme").and_then(|v| v.as_str()).map(String::from),
                    stages: i(x, "stages"),
                    group: s(x, "group"),
                    template: x.get("template").and_then(|v| v.as_str()).map(String::from),
                })
                .collect(),
            groups: list(&j, "groups")
                .iter()
                .map(|x| Group {
                    id: s(x, "id"),
                    key: s(x, "key"),
                    bits: i(x, "bits"),
                    rule: s(x, "rule"),
                })
                .collect(),
            findings: list(&j, "findings")
                .iter()
                .map(|x| Finding {
                    rule: s(x, "rule"),
                    severity: s(x, "severity"),
                    group: s(x, "group"),
                    objects: strs(x, "objects"),
                    locations: strs(x, "locations"),
                    message: s(x, "message"),
                    waiver: x.get("waiver").map(|w| Waived {
                        reason: s(w, "reason"),
                        source: s(w, "source"),
                    }),
                    witness: x.get("witness").map(Witness::from_json),
                })
                .collect(),
            hierarchy: list(&j, "hierarchy")
                .iter()
                .map(|x| Block {
                    block: s(x, "block"),
                    errors: i(x, "errors"),
                    warnings: i(x, "warnings"),
                    info: i(x, "info"),
                    waived: i(x, "waived"),
                    crossings: i(x, "crossings"),
                    unsafe_crossings: i(x, "unsafe_crossings"),
                })
                .collect(),
            templates: list(&j, "templates")
                .iter()
                .map(|x| TemplateCert {
                    id: s(x, "id"),
                    hash: s(x, "hash"),
                    source: s(x, "source"),
                    property: s(x, "property"),
                    status: s(x, "status"),
                    engine: s(x, "engine"),
                    depth: i(x, "depth"),
                    obligations: i(x, "obligations"),
                })
                .collect(),
        })
    }

    /// Certificate of the template a crossing inherits its proof from.
    pub fn template_of(&self, x: &Crossing) -> Option<&TemplateCert> {
        let id = x.template.as_deref()?;
        self.templates.iter().find(|t| t.id == id)
    }

    /// Open a report file. Input paths are taken relative to `base`, or to the
    /// report's own folder when `base` is `None`.
    pub fn load(path: &Path, base: Option<&Path>) -> Result<Report, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let dir = path.parent().unwrap_or(Path::new("."));
        Report::parse(&text, base.unwrap_or(dir))
    }

    /// Counts for the status bar: (errors, warnings, info, waived).
    pub fn counts(&self) -> (usize, usize, usize, usize) {
        let mut c = (0, 0, 0, 0);
        for f in &self.findings {
            if f.waiver.is_some() {
                c.3 += 1;
                continue;
            }
            match f.severity.as_str() {
                "error" => c.0 += 1,
                "warning" => c.1 += 1,
                _ => c.2 += 1,
            }
        }
        c
    }

    /// Findings about one crossing: same group, or naming both its source and
    /// its destination. The GUI jumps from a crossing to their locations.
    pub fn findings_of_crossing(&self, x: usize) -> Vec<usize> {
        let c = &self.crossings[x];
        self.findings
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                let names = f.objects.contains(&c.source) && f.objects.contains(&c.dest);
                names || (!c.group.is_empty() && f.group == c.group && f.rule == c.rule)
            })
            .map(|(k, _)| k)
            .collect()
    }

    /// First source location of a crossing, for the source view.
    pub fn location_of_crossing(&self, x: usize) -> Option<SourceLoc> {
        self.findings_of_crossing(x)
            .into_iter()
            .flat_map(|k| self.findings[k].locations.iter())
            .find_map(|l| SourceLoc::parse(l))
    }
}
