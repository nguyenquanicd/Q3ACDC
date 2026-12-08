//! Source view: the lines around a report location.

use std::path::{Path, PathBuf};

/// `file:line:col` as the report writes it (the file may hold `:`, e.g. a
/// Windows drive, so the two numbers are taken from the right).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceLoc {
    pub file: String,
    pub line: u32,
    pub col: u32,
}

impl SourceLoc {
    pub fn parse(s: &str) -> Option<SourceLoc> {
        let mut it = s.rsplitn(3, ':');
        let col = it.next()?.parse().ok()?;
        let line = it.next()?.parse().ok()?;
        let file = it.next()?;
        (!file.is_empty() && line > 0).then(|| SourceLoc {
            file: file.to_string(),
            line,
            col,
        })
    }
}

#[derive(Clone, Debug)]
pub struct SourceWindow {
    pub path: PathBuf,
    /// Line number of `lines[0]` (1-based).
    pub first_line: u32,
    pub lines: Vec<String>,
    pub focus_line: u32,
    pub focus_col: u32,
    /// Lines in the whole file, for the scroll bar.
    pub total_lines: u32,
}

impl SourceWindow {
    /// `context` lines before and after the location. The file is relative
    /// to `base` unless absolute.
    pub fn open(base: &Path, loc: &SourceLoc, context: u32) -> Result<SourceWindow, String> {
        let p = Path::new(&loc.file);
        let path = if p.is_absolute() {
            p.to_path_buf()
        } else {
            base.join(p)
        };
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
        let all: Vec<&str> = text.lines().collect();
        let total = all.len() as u32;
        if loc.line > total {
            return Err(format!(
                "{} has {total} lines; the report points at line {}",
                path.display(),
                loc.line
            ));
        }
        let first = loc.line.saturating_sub(context).max(1);
        let last = (loc.line + context).min(total);
        Ok(SourceWindow {
            path,
            first_line: first,
            lines: all[first as usize - 1..last as usize]
                .iter()
                .map(|l| l.to_string())
                .collect(),
            focus_line: loc.line,
            focus_col: loc.col,
            total_lines: total,
        })
    }

    /// (line number, text, is the focus line) for drawing.
    pub fn rows(&self) -> impl Iterator<Item = (u32, &str, bool)> {
        self.lines.iter().enumerate().map(|(k, l)| {
            let n = self.first_line + k as u32;
            (n, l.as_str(), n == self.focus_line)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_locations() {
        assert_eq!(
            SourceLoc::parse("t.v:8:3"),
            Some(SourceLoc {
                file: "t.v".into(),
                line: 8,
                col: 3
            })
        );
        assert_eq!(SourceLoc::parse("C:/w/t.v:12:1").unwrap().file, "C:/w/t.v");
        assert_eq!(SourceLoc::parse("t.v"), None);
        assert_eq!(SourceLoc::parse("t.v:0:1"), None);
    }
}
