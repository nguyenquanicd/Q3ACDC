//! Incremental analysis (`--cache`): cached runs must give byte-identical
//! reports, and any change to a file the run read must be noticed.

use std::path::{Path, PathBuf};
use std::process::Command;

fn corpus(case: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/p1")
        .join(case)
}

fn work_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("q3acdc-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Run `q3acdc check` and return (exit code, json, html, sarif, text).
fn check(manifest: &Path, cache: Option<&Path>, out: &Path) -> (i32, Vec<String>) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_q3acdc"));
    c.arg("check").arg(manifest).arg("--quiet");
    let files: Vec<PathBuf> = ["r.json", "r.html", "r.sarif", "r.txt"]
        .iter()
        .map(|f| out.join(f))
        .collect();
    for (flag, f) in ["--json", "--html", "--sarif", "--text"].iter().zip(&files) {
        c.arg(flag).arg(f);
    }
    if let Some(d) = cache {
        c.arg("--cache").arg(d);
    }
    let st = c.status().expect("run q3acdc");
    let bodies = files
        .iter()
        .map(|f| std::fs::read_to_string(f).unwrap())
        .collect();
    (st.code().unwrap_or(-1), bodies)
}

#[test]
fn cached_runs_are_identical_and_notice_changes() {
    let w = work_dir("cache");
    let case = w.join("R15");
    std::fs::create_dir_all(&case).unwrap();
    for f in ["case.q3acdc", "t.v", "c.sdc"] {
        std::fs::copy(corpus("R15").join(f), case.join(f)).unwrap();
    }
    let m = case.join("case.q3acdc");
    let cache = w.join("cache");

    let fresh = check(&m, None, &w);
    let cold = check(&m, Some(&cache), &w);
    let warm = check(&m, Some(&cache), &w);
    assert_eq!(fresh, cold, "cold cached run differs");
    assert_eq!(fresh, warm, "warm cached run differs");
    assert_eq!(std::fs::read_dir(cache.join("formal")).unwrap().count(), 1);

    // shift every location by one line: the run cache must miss, and the
    // formal result (same model) is reused with an identical report
    let src = std::fs::read_to_string(case.join("t.v")).unwrap();
    std::fs::write(case.join("t.v"), format!("// moved\n{src}")).unwrap();
    let fresh2 = check(&m, None, &w);
    assert_ne!(fresh.1[0], fresh2.1[0], "the edit changes the report");
    let after = check(&m, Some(&cache), &w);
    assert_eq!(fresh2, after, "stale result after an edit");

    // a damaged entry is a miss, never a wrong answer
    for e in std::fs::read_dir(cache.join("run")).unwrap() {
        std::fs::write(
            e.unwrap().path(),
            "q3acdc-run-cache 1\nexit 0\noutputs\n3\nbad",
        )
        .unwrap();
    }
    assert_eq!(check(&m, Some(&cache), &w), fresh2);
    let _ = std::fs::remove_dir_all(&w);
}
