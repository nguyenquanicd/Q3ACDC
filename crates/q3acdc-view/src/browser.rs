//! Crossing browser and finding list: filtering, sorting and grouping.
//!
//! Views are lists of indices into the report, so a selection survives a new
//! filter or sort and the GPUI table virtualizes rows without copying them.

use crate::{Crossing, Finding, Report};
use std::cmp::Ordering;

/// Compare names so that bit indices and numbers sort by value:
/// `q[2]` < `q[10]`, `u9` < `u10`.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let si = i;
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            let sj = j;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let (x, y) = (trim_zeros(&a[si..i]), trim_zeros(&b[sj..j]));
            let o = x.len().cmp(&y.len()).then_with(|| x.cmp(y));
            if o != Ordering::Equal {
                return o;
            }
        } else {
            let o = a[i].cmp(&b[j]);
            if o != Ordering::Equal {
                return o;
            }
            i += 1;
            j += 1;
        }
    }
    (a.len() - i).cmp(&(b.len() - j)).then_with(|| a.cmp(b))
}

fn trim_zeros(d: &[u8]) -> &[u8] {
    let k = d.iter().take_while(|&&c| c == b'0').count();
    &d[k.min(d.len().saturating_sub(1))..]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Source,
    Dest,
    SourceClock,
    DestClock,
    Verdict,
    Rule,
    Stages,
}

impl Column {
    pub const ALL: [Column; 7] = [
        Column::Source,
        Column::Dest,
        Column::SourceClock,
        Column::DestClock,
        Column::Verdict,
        Column::Rule,
        Column::Stages,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Column::Source => "Source",
            Column::Dest => "Destination",
            Column::SourceClock => "Source clock",
            Column::DestClock => "Destination clock",
            Column::Verdict => "Verdict",
            Column::Rule => "Rule",
            Column::Stages => "Stages",
        }
    }

    /// Cell text of a row in this column.
    pub fn text(self, c: &Crossing) -> String {
        match self {
            Column::Source => c.source.clone(),
            Column::Dest => c.dest.clone(),
            Column::SourceClock => c.source_clock.clone(),
            Column::DestClock => c.dest_clock.clone(),
            Column::Verdict => c.verdict.clone(),
            Column::Rule => c.rule.clone(),
            Column::Stages => c.stages.to_string(),
        }
    }

    fn cmp(self, a: &Crossing, b: &Crossing) -> Ordering {
        match self {
            Column::Stages => a.stages.cmp(&b.stages),
            Column::Verdict => verdict_rank(&a.verdict).cmp(&verdict_rank(&b.verdict)),
            _ => natural_cmp(&self.text(a), &self.text(b)),
        }
    }
}

/// Worst first when sorted ascending.
fn verdict_rank(v: &str) -> u8 {
    match v {
        "VIOLATION" => 0,
        "ASSUMED" => 1,
        "SAFE_STRUCT" => 2,
        "SAFE_COMB" => 3,
        _ => 4,
    }
}

#[derive(Clone, Debug, Default)]
pub struct CrossingFilter {
    /// Case-insensitive substring of source, destination, clocks or rule.
    pub text: String,
    /// Verdicts to show; empty shows all.
    pub verdicts: Vec<String>,
    /// Rules to show; empty shows all.
    pub rules: Vec<String>,
    /// Source or destination clock to show; empty shows all.
    pub clock: String,
}

impl CrossingFilter {
    pub fn accepts(&self, c: &Crossing) -> bool {
        if !self.verdicts.is_empty() && !self.verdicts.contains(&c.verdict) {
            return false;
        }
        if !self.rules.is_empty() && !self.rules.contains(&c.rule) {
            return false;
        }
        if !self.clock.is_empty() && c.source_clock != self.clock && c.dest_clock != self.clock {
            return false;
        }
        if self.text.is_empty() {
            return true;
        }
        let t = self.text.to_lowercase();
        [&c.source, &c.dest, &c.source_clock, &c.dest_clock, &c.rule]
            .iter()
            .any(|f| f.to_lowercase().contains(&t))
    }
}

impl Report {
    /// Rows of the crossing browser: indices into `crossings`, filtered and
    /// sorted (ties keep the report order, so the view is deterministic).
    pub fn crossing_view(&self, f: &CrossingFilter, sort: Column, descending: bool) -> Vec<usize> {
        let mut v: Vec<usize> = (0..self.crossings.len())
            .filter(|&k| f.accepts(&self.crossings[k]))
            .collect();
        v.sort_by(|&a, &b| {
            let o = sort.cmp(&self.crossings[a], &self.crossings[b]);
            if descending { o.reverse() } else { o }
        });
        v
    }

    /// The same rows folded by crossing group (a bus is one node). Nodes come
    /// in the order of their first row.
    pub fn grouped(&self, rows: &[usize]) -> Vec<GroupNode> {
        let mut out: Vec<GroupNode> = Vec::new();
        let mut at: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for &r in rows {
            let c = &self.crossings[r];
            let k = *at.entry(c.group.as_str()).or_insert_with(|| {
                let g = self.groups.iter().find(|g| g.id == c.group);
                out.push(GroupNode {
                    id: c.group.clone(),
                    label: g
                        .map(|g| g.key.clone())
                        .unwrap_or_else(|| format!("{} -> {}", c.source, c.dest)),
                    rule: g.map(|g| g.rule.clone()).unwrap_or_else(|| c.rule.clone()),
                    rows: Vec::new(),
                    violations: 0,
                });
                out.len() - 1
            });
            out[k].rows.push(r);
            if c.is_violation() {
                out[k].violations += 1;
            }
        }
        out
    }

    /// Distinct values of a column, sorted, for the filter menus.
    pub fn column_values(&self, col: Column) -> Vec<String> {
        let mut v: Vec<String> = self.crossings.iter().map(|c| col.text(c)).collect();
        v.sort_by(|a, b| natural_cmp(a, b));
        v.dedup();
        v
    }

    /// Rows of the finding list.
    pub fn finding_view(&self, f: &FindingFilter) -> Vec<usize> {
        let mut v: Vec<usize> = (0..self.findings.len())
            .filter(|&k| f.accepts(&self.findings[k]))
            .collect();
        v.sort_by_key(|&k| severity_rank(&self.findings[k].severity));
        v
    }
}

fn severity_rank(s: &str) -> u8 {
    match s {
        "error" => 0,
        "warning" => 1,
        _ => 2,
    }
}

#[derive(Clone, Debug)]
pub struct GroupNode {
    pub id: String,
    pub label: String,
    pub rule: String,
    pub rows: Vec<usize>,
    pub violations: usize,
}

#[derive(Clone, Debug)]
pub struct FindingFilter {
    pub text: String,
    /// Severities to show ("error", "warning", "info"); empty shows all.
    pub severities: Vec<String>,
    /// Rule glob (`CDC-*`); empty shows all.
    pub rule: String,
    pub show_waived: bool,
}

impl Default for FindingFilter {
    fn default() -> Self {
        FindingFilter {
            text: String::new(),
            severities: Vec::new(),
            rule: String::new(),
            show_waived: true,
        }
    }
}

impl FindingFilter {
    pub fn accepts(&self, f: &Finding) -> bool {
        if !self.show_waived && f.waiver.is_some() {
            return false;
        }
        if !self.severities.is_empty() && !self.severities.contains(&f.severity) {
            return false;
        }
        if !self.rule.is_empty() && !q3acdc_text::glob::glob_match(&self.rule, &f.rule) {
            return false;
        }
        if self.text.is_empty() {
            return true;
        }
        let t = self.text.to_lowercase();
        f.message.to_lowercase().contains(&t)
            || f.objects.iter().any(|o| o.to_lowercase().contains(&t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = vec!["q[10]", "q[2]", "q[1]", "u10", "u9", "a", "q[02]"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["a", "q[1]", "q[02]", "q[2]", "q[10]", "u9", "u10"]);
        assert_eq!(natural_cmp("x0", "x00"), Ordering::Less);
    }
}
