//! Hierarchical summary: findings and crossings rolled up per block
//! (instance path). A finding belongs to the block of its destination object
//! (the last object of a CDC/RDC finding, the first object otherwise) and is
//! counted for that block and every enclosing block. Internal names use `.`
//! between hierarchy levels; the top level is the whole report and is not
//! listed.

use crate::{ReportData, sorted_findings};
use q3acdc_text::Severity;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Block {
    pub path: String,
    pub errors: usize,
    pub warnings: usize,
    pub info: usize,
    pub waived: usize,
    pub crossings: usize,
    /// Crossings whose rule is an error (unsafe).
    pub unsafe_crossings: usize,
}

/// Enclosing blocks of an object name, outermost first: "a.b.q" -> ["a", "a.b"].
/// Dots inside brackets (escaped or generated names) do not split.
fn blocks_of(name: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    for (i, ch) in name.char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => depth -= 1,
            '.' if depth == 0 && i > 0 => out.push(&name[..i]),
            _ => {}
        }
    }
    out
}

fn owner<'a>(rule: &str, objects: &'a [String]) -> Option<&'a str> {
    if rule.starts_with("CDC-") || rule.starts_with("RDC-") {
        objects.last()
    } else {
        objects.first()
    }
    .map(String::as_str)
}

fn entry<'m>(m: &'m mut BTreeMap<String, Block>, p: &str) -> &'m mut Block {
    m.entry(p.to_string()).or_insert_with(|| Block {
        path: p.to_string(),
        ..Block::default()
    })
}

fn is_error_rule(rule: &str) -> bool {
    crate::RULES
        .iter()
        .any(|r| r.0 == rule && r.1 == Severity::Error)
}

/// Per-block totals, sorted by path. Empty for a flat design.
pub fn summary(r: &ReportData) -> Vec<Block> {
    let mut m: BTreeMap<String, Block> = BTreeMap::new();
    for f in sorted_findings(r.findings).iter() {
        let Some(o) = owner(f.diag.rule, &f.diag.objects) else {
            continue;
        };
        for b in blocks_of(o) {
            let e = entry(&mut m, b);
            if f.waiver.is_some() {
                e.waived += 1;
                continue;
            }
            match f.diag.severity {
                Severity::Error => e.errors += 1,
                Severity::Warning => e.warnings += 1,
                Severity::Info => e.info += 1,
            }
        }
    }
    if let Some(c) = r.cdc {
        for x in &c.crossings {
            let bad = is_error_rule(x.rule);
            for b in blocks_of(&x.dest) {
                let e = entry(&mut m, b);
                e.crossings += 1;
                if bad {
                    e.unsafe_crossings += 1;
                }
            }
        }
    }
    m.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::blocks_of;

    #[test]
    fn hierarchy_prefixes() {
        assert_eq!(blocks_of("q"), Vec::<&str>::new());
        assert_eq!(blocks_of("u_a.u_b.q[3]"), vec!["u_a", "u_a.u_b"]);
        assert_eq!(blocks_of("g[0].u.s1"), vec!["g[0]", "g[0].u"]);
        assert_eq!(blocks_of("m[a.b].q"), vec!["m[a.b]"]);
    }
}
