//! Incremental analysis: two on-disk caches in one directory (plain files,
//! std only). Every key includes the tool build id, so a new build never
//! reuses old results. A damaged or unreadable entry is a miss.
//!
//! - `run/`: the rendered reports of a whole `check` run, with the list of
//!   files it read (manifest, inputs, includes) and the fingerprint of each
//!   file's raw bytes. A hit needs every file unchanged; the outputs are then
//!   written back byte for byte, without parsing or analysis.
//! - `formal/`: bus-coherency verdicts keyed by the canonical structure of
//!   the bus's model (`q3acdc_mc::at_most_one_change_key`), so a proof
//!   survives edits elsewhere in the design. Only certified or uncertified
//!   verdicts as computed are stored; the report text is rebuilt from them.

use q3acdc_base::Fingerprint;
use q3acdc_mc::Verdict;
use std::path::{Path, PathBuf};

pub struct Cache {
    dir: PathBuf,
}

/// A stored formal result: verdict, certification (proof count or failure)
/// and engine name.
pub type FormalEntry = (Verdict, Option<Result<usize, String>>, &'static str);

/// Rendered outputs of one `check` run.
#[derive(Clone, Debug, PartialEq)]
pub struct RunEntry {
    pub exit_code: i32,
    pub text: String,
    pub json: String,
    pub html: String,
    pub sarif: String,
}

const RUN_MAGIC: &str = "q3acdc-run-cache 1";

impl Cache {
    pub fn new(dir: &Path) -> Cache {
        Cache {
            dir: dir.to_path_buf(),
        }
    }

    fn path(&self, sub: &str, key: Fingerprint) -> PathBuf {
        self.dir.join(sub).join(key.to_hex())
    }

    /// Write through a temporary file and rename, so readers never see a
    /// partial entry. Failures are ignored: the cache is only an accelerator.
    fn store(&self, sub: &str, key: Fingerprint, content: &str) {
        let p = self.path(sub, key);
        let Some(parent) = p.parent() else { return };
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
        let tmp = p.with_extension(format!("tmp{}", std::process::id()));
        if std::fs::write(&tmp, content).is_ok() && std::fs::rename(&tmp, &p).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    pub fn formal_get(&self, key: Fingerprint) -> Option<FormalEntry> {
        let s = std::fs::read_to_string(self.path("formal", key)).ok()?;
        let mut lines = s.lines();
        let mut v = lines.next()?.split(' ');
        let verdict = match (v.next()?, v.next()?.parse().ok()?) {
            ("proven", k) => Verdict::Proven(k),
            ("cex", t) => Verdict::Cex(t),
            ("unknown", k) => Verdict::Unknown(k),
            _ => return None,
        };
        let engine = match lines.next()? {
            "PDR" => "PDR",
            "k-induction" => "k-induction",
            _ => return None,
        };
        let cert = match lines.next()? {
            "none" => None,
            c if c.starts_with("ok ") => Some(Ok(c[3..].parse().ok()?)),
            c if c.starts_with("err ") => Some(Err(c[4..].to_string())),
            _ => return None,
        };
        if lines.next() != Some("end") {
            return None;
        }
        Some((verdict, cert, engine))
    }

    pub fn formal_put(&self, key: Fingerprint, e: &FormalEntry) {
        let v = match e.0 {
            Verdict::Proven(k) => format!("proven {k}"),
            Verdict::Cex(t) => format!("cex {t}"),
            Verdict::Unknown(k) => format!("unknown {k}"),
        };
        let c = match &e.1 {
            None => "none".to_string(),
            Some(Ok(n)) => format!("ok {n}"),
            Some(Err(why)) => format!("err {}", why.replace('\n', " ")),
        };
        self.store("formal", key, &format!("{v}\n{}\n{c}\nend\n", e.2));
    }

    /// The entry of a manifest, if every file it depended on is unchanged.
    pub fn run_get(&self, manifest: &Path) -> Option<RunEntry> {
        let s = std::fs::read_to_string(self.path("run", run_key(manifest))).ok()?;
        let mut rest = s.strip_prefix(RUN_MAGIC)?.strip_prefix('\n')?;
        let mut exit_code = None;
        loop {
            let (line, tail) = rest.split_once('\n')?;
            rest = tail;
            if let Some(c) = line.strip_prefix("exit ") {
                exit_code = c.parse().ok();
            } else if let Some(d) = line.strip_prefix("dep ") {
                let (hex, path) = d.split_once(' ')?;
                let bytes = std::fs::read(path).ok()?;
                if raw_fingerprint(&bytes).to_hex() != hex {
                    return None;
                }
            } else if line == "outputs" {
                break;
            } else {
                return None;
            }
        }
        let mut take = || -> Option<String> {
            let (len, tail) = rest.split_once('\n')?;
            let n: usize = len.parse().ok()?;
            let body = tail.get(..n)?.to_string();
            rest = tail.get(n..)?;
            Some(body)
        };
        let e = RunEntry {
            exit_code: exit_code?,
            text: take()?,
            json: take()?,
            html: take()?,
            sarif: take()?,
        };
        (rest == "end\n").then_some(e)
    }

    /// Store a run that read `deps` (absolute or manifest-relative paths).
    pub fn run_put(&self, manifest: &Path, deps: &[PathBuf], e: &RunEntry) {
        let mut s = format!("{RUN_MAGIC}\nexit {}\n", e.exit_code);
        for d in deps {
            let Ok(bytes) = std::fs::read(d) else {
                return; // a dependency vanished meanwhile: do not cache
            };
            let Some(p) = d.to_str().filter(|p| !p.contains('\n')) else {
                return;
            };
            s += &format!("dep {} {p}\n", raw_fingerprint(&bytes).to_hex());
        }
        s += "outputs\n";
        for body in [&e.text, &e.json, &e.html, &e.sarif] {
            s += &format!("{}\n{body}", body.len());
        }
        s += "end\n";
        self.store("run", run_key(manifest), &s);
    }
}

fn raw_fingerprint(b: &[u8]) -> Fingerprint {
    let mut h = q3acdc_base::Hasher128::new();
    h.write(b);
    h.finish()
}

/// Entry name of a manifest: its absolute path and the tool build.
fn run_key(manifest: &Path) -> Fingerprint {
    let abs = std::fs::canonicalize(manifest).unwrap_or_else(|_| manifest.to_path_buf());
    let mut h = q3acdc_base::Hasher128::new();
    h.write_str("run");
    h.write_str(&abs.to_string_lossy());
    h.write_str(&crate::build_id().to_hex());
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formal_entries_round_trip_and_damage_is_a_miss() {
        let dir = std::env::temp_dir().join(format!("q3acdc-cache-test-{}", std::process::id()));
        let c = Cache::new(&dir);
        let k = Fingerprint::of_str("k");
        assert_eq!(c.formal_get(k), None);
        let e: FormalEntry = (Verdict::Proven(3), Some(Ok(4)), "PDR");
        c.formal_put(k, &e);
        assert_eq!(c.formal_get(k), Some(e));
        let e2: FormalEntry = (
            Verdict::Cex(7),
            Some(Err("bad\nproof".into())),
            "k-induction",
        );
        c.formal_put(k, &e2);
        assert_eq!(
            c.formal_get(k),
            Some((
                Verdict::Cex(7),
                Some(Err("bad proof".into())),
                "k-induction"
            ))
        );
        std::fs::write(c.path("formal", k), "proven x\n").unwrap();
        assert_eq!(c.formal_get(k), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
