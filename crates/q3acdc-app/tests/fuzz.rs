//! Deterministic fuzzing of every input reader (manifest, gate netlist,
//! Liberty, SDC, RTL) through the whole pipeline: each corpus case is copied,
//! one of its files is mutated (byte edits, cut/duplicated ranges, inserted
//! keywords and delimiters, invalid UTF-8, truncation), and the analysis must
//! finish without a panic or a hang. Errors in the input are expected; they
//! must come out as diagnostics.
//!
//! `Q3ACDC_FUZZ_ITERS` sets the number of mutants per file (default 12, or 3 in debug builds).

use q3acdc_app::run_check;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

const TOKENS: &[&str] = &[
    "module",
    "endmodule",
    "(",
    ")",
    ";",
    ",",
    "[",
    "]",
    "{",
    "}",
    "\"",
    ".",
    "=",
    "<=",
    "@",
    "#",
    "`define X ",
    "`include \"nope.v\"",
    "`ifdef X",
    "`endif",
    "/*",
    "*/",
    "//",
    "\\",
    "begin",
    "end",
    "assign ",
    "always @(posedge ",
    "generate",
    "for (i=0;i<",
    "parameter W = ",
    "-1",
    "99999999999999999999999",
    "0",
    "4'bx1z0",
    "[31:0]",
    "q3_dff",
    "q3_syncn",
    "input ",
    "output ",
    "wire ",
    "cell (",
    "pin (",
    "create_clock",
    "-period",
    "[get_ports *]",
    "set_clock_groups -asynchronous -group",
    "q3_cdc_waive",
    "proc",
    "foreach",
    "$",
    "top ",
    "netlist ",
    "sdc ",
    "option ",
    "rtl ",
    "\n",
    "\t",
];

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

fn mutate(src: &[u8], r: &mut Rng) -> Vec<u8> {
    let mut v = src.to_vec();
    for _ in 0..1 + r.below(3) {
        let n = v.len();
        let at = r.below(n + 1);
        match r.below(7) {
            0 if n > 0 => {
                const B: &[u8] = b" ()[]{};,.=\"\\`$#0123456789az_\n";
                v[at.min(n - 1)] = B[r.below(B.len())];
            }
            1 => {
                let end = (at + 1 + r.below(64)).min(n);
                v.drain(at..end);
            }
            2 => {
                let end = (at + 1 + r.below(256)).min(n);
                let piece = v[at..end].to_vec();
                let to = r.below(v.len() + 1);
                v.splice(to..to, piece);
            }
            3 | 4 => {
                let t = TOKENS[r.below(TOKENS.len())].as_bytes();
                v.splice(at..at, t.iter().copied());
            }
            5 => v.insert(at, [0xFF, 0xC3, 0x00][r.below(3)]),
            _ => v.truncate(at),
        }
    }
    v
}

fn corpus_cases() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus");
    let mut v = Vec::new();
    for set in ["p0", "p1"] {
        let Ok(rd) = std::fs::read_dir(root.join(set)) else {
            continue;
        };
        for e in rd.flatten() {
            if e.path().join("case.q3acdc").is_file() {
                v.push(e.path());
            }
        }
    }
    v.sort();
    v
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

fn input_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            input_files(&p, out);
        } else if p.file_name().is_some_and(|n| n != "expected.json") {
            out.push(p);
        }
    }
    out.sort();
}

#[test]
fn mutated_inputs_never_panic_or_hang() {
    let iters: usize = std::env::var("Q3ACDC_FUZZ_ITERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(if cfg!(debug_assertions) { 3 } else { 12 });
    let work = std::env::temp_dir().join(format!("q3acdc-fuzz-{}", std::process::id()));
    let mut rng = Rng(0x5DEECE66D ^ 0x9E37_79B9_7F4A_7C15);
    let mut failures = Vec::new();
    let mut runs = 0;
    for case in corpus_cases() {
        let mut files = Vec::new();
        input_files(&case, &mut files);
        for f in &files {
            let rel = f.strip_prefix(&case).unwrap().to_path_buf();
            let src = std::fs::read(f).unwrap();
            for it in 0..iters {
                let dir = work.join(format!("{}-{it}", runs));
                copy_dir(&case, &dir);
                let m = mutate(&src, &mut rng);
                std::fs::write(dir.join(&rel), &m).unwrap();
                runs += 1;
                let manifest = dir.join("case.q3acdc");
                if std::env::var_os("Q3ACDC_FUZZ_TRACE").is_some() {
                    eprintln!("fuzz: {}", dir.display());
                }
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let r = std::panic::catch_unwind(|| run_check(&manifest, 1).findings.len());
                    let _ = tx.send(r.is_ok());
                });
                let what = format!("{} / {} mutant {it}", case.display(), rel.display());
                match rx.recv_timeout(Duration::from_secs(20)) {
                    Ok(true) => {
                        let _ = std::fs::remove_dir_all(&dir);
                    }
                    // keep the input for reproduction
                    Ok(false) => {
                        failures.push(format!("panic: {what} (kept in {})", dir.display()))
                    }
                    Err(_) => failures.push(format!("hang: {what} (kept in {})", dir.display())),
                }
            }
        }
    }
    assert!(runs > 100, "fuzzed only {runs} inputs");
    assert!(
        failures.is_empty(),
        "{} of {runs} mutants failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
