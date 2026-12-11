//! Waiver editor (brainstorm §7 P3): draft a `q3_cdc_waive` line from a
//! finding or a whole crossing group, preview what it would waive with the
//! same matching as the checker, and append it to a constraint file.

use crate::{Finding, Report};
use q3acdc_text::glob::{glob_match, obj_match};
use std::io::Write as _;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct WaiverDraft {
    pub rule: String,
    pub from: Option<String>,
    pub to: Option<String>,
    pub objects: Option<String>,
    pub reason: String,
}

/// A name as a glob that matches only itself (`q[0]` -> `q\[0\]`).
pub fn literal_glob(name: &str) -> String {
    let mut s = String::with_capacity(name.len());
    for c in name.chars() {
        if matches!(c, '*' | '?' | '[' | ']' | '\\') {
            s.push('\\');
        }
        s.push(c);
    }
    s
}

/// Glob of a bus: bit indices replaced by `*` (`q[3]` -> `q\[*\]`), so a group
/// waiver covers every bit and nothing else.
fn bus_glob(name: &str) -> String {
    match name.strip_suffix(']').and_then(|n| n.rsplit_once('[')) {
        Some((base, idx)) if !idx.is_empty() && idx.bytes().all(|b| b.is_ascii_digit()) => {
            format!("{}\\[*\\]", literal_glob(base))
        }
        _ => literal_glob(name),
    }
}

/// One Tcl word: braces keep `[`, `$` and `\` literal.
fn tcl_word(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-./*:".contains(c))
    {
        s.to_string()
    } else {
        format!("{{{s}}}")
    }
}

impl WaiverDraft {
    /// Waive exactly this finding: its rule, sources and destination.
    pub fn for_finding(f: &Finding) -> WaiverDraft {
        let mut d = WaiverDraft {
            rule: f.rule.clone(),
            ..Default::default()
        };
        match f.objects.split_last() {
            Some((dest, srcs)) if !srcs.is_empty() => {
                d.from = Some(literal_glob(&srcs[0]));
                d.to = Some(literal_glob(dest));
            }
            Some((only, _)) => d.objects = Some(literal_glob(only)),
            None => {}
        }
        d
    }

    /// Waive every crossing of a group (a bus): bit indices become `*`.
    pub fn for_group(r: &Report, group: &str) -> Option<WaiverDraft> {
        let c = r.crossings.iter().find(|c| c.group == group)?;
        let rule = r
            .groups
            .iter()
            .find(|g| g.id == group)
            .map(|g| g.rule.clone())
            .unwrap_or_else(|| c.rule.clone());
        Some(WaiverDraft {
            rule,
            from: Some(bus_glob(&c.source)),
            to: Some(bus_glob(&c.dest)),
            objects: None,
            reason: String::new(),
        })
    }

    /// Problems that would make the checker reject the line.
    pub fn validate(&self) -> Result<(), String> {
        if self.rule.trim().is_empty() {
            return Err("a rule is required".into());
        }
        if self.reason.trim().is_empty() {
            return Err("a reason is required: say why this finding is safe".into());
        }
        let fields = [
            Some(&self.rule),
            self.from.as_ref(),
            self.to.as_ref(),
            self.objects.as_ref(),
            Some(&self.reason),
        ];
        for f in fields.into_iter().flatten() {
            if f.contains(['\n', '\r', '{', '}']) {
                return Err(format!("'{f}' must not hold a line break or braces"));
            }
        }
        if self.from.is_none() && self.to.is_none() && self.objects.is_none() {
            return Err("give -from, -to or -objects, or the waiver covers the whole rule".into());
        }
        Ok(())
    }

    /// The constraint line.
    pub fn to_line(&self) -> String {
        let mut s = format!("q3_cdc_waive -rule {}", tcl_word(&self.rule));
        for (k, v) in [
            ("-from", &self.from),
            ("-to", &self.to),
            ("-objects", &self.objects),
        ] {
            if let Some(v) = v {
                s.push_str(&format!(" {k} {}", tcl_word(v)));
            }
        }
        s.push_str(&format!(" -reason {}", tcl_word(&self.reason)));
        s
    }

    /// Same test as the checker applies (rule, any source, destination, any object).
    pub fn matches(&self, f: &Finding) -> bool {
        let (dest, srcs) = match f.objects.split_last() {
            Some((l, r)) => (Some(l), r),
            None => (None, &f.objects[..0]),
        };
        glob_match(&self.rule, &f.rule)
            && self
                .from
                .as_ref()
                .is_none_or(|g| srcs.iter().any(|s| obj_match(g, s)))
            && self
                .to
                .as_ref()
                .is_none_or(|g| dest.is_some_and(|d| obj_match(g, d)))
            && self
                .objects
                .as_ref()
                .is_none_or(|g| f.objects.iter().any(|s| obj_match(g, s)))
    }

    /// Findings the draft would waive that are not waived yet.
    pub fn preview(&self, r: &Report) -> Vec<usize> {
        (0..r.findings.len())
            .filter(|&k| r.findings[k].waiver.is_none() && self.matches(&r.findings[k]))
            .collect()
    }

    /// Append the line to a constraint file (created when missing).
    pub fn append_to(&self, path: &Path) -> Result<(), String> {
        self.validate()?;
        let old = std::fs::read_to_string(path).unwrap_or_default();
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        let sep = if old.is_empty() || old.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        writeln!(f, "{sep}{}", self.to_line())
            .map_err(|e| format!("cannot write {}: {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_and_lines() {
        assert_eq!(literal_glob("q[0]"), "q\\[0\\]");
        assert!(glob_match(&literal_glob("q[0]"), "q[0]"));
        assert!(!glob_match(&literal_glob("q[0]"), "q0"));
        let b = bus_glob("q1[3]");
        assert!(glob_match(&b, "q1[12]") && !glob_match(&b, "q12[1]"));
        let d = WaiverDraft {
            rule: "CDC-U01".into(),
            from: Some(literal_glob("a[1]")),
            to: Some("q".into()),
            objects: None,
            reason: "debug only".into(),
        };
        assert_eq!(
            d.to_line(),
            "q3_cdc_waive -rule CDC-U01 -from {a\\[1\\]} -to q -reason {debug only}"
        );
        assert!(d.validate().is_ok());
        let mut e = d.clone();
        e.reason = " ".into();
        assert!(e.validate().is_err());
    }
}
