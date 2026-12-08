//! `q3acdc-check <formula.cnf> <proof.drat>` — exit 0 when the DRAT proof
//! establishes unsatisfiability, 1 when it does not, 2 on usage/input errors.

use std::process::ExitCode;

fn main() -> ExitCode {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() != 2 {
        eprintln!("usage: q3acdc-check <formula.cnf> <proof.drat>");
        return ExitCode::from(2);
    }
    let read = |p: &str| std::fs::read_to_string(p).map_err(|e| format!("cannot read '{p}': {e}"));
    let (cnf, drat) = match (read(&a[0]), read(&a[1])) {
        (Ok(c), Ok(d)) => (c, d),
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("q3acdc-check: {e}");
            return ExitCode::from(2);
        }
    };
    match q3acdc_check::check(&cnf, &drat) {
        q3acdc_check::Verdict::Verified => {
            println!("s VERIFIED");
            ExitCode::SUCCESS
        }
        q3acdc_check::Verdict::Failed(why) => {
            println!("s NOT VERIFIED");
            println!("c {why}");
            ExitCode::from(1)
        }
    }
}
