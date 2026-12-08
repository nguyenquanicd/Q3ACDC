//! Every UNSAT answer of the solver must come with a DRAT proof the
//! independent checker accepts; corrupted proofs must be rejected.

use q3acdc_check::{Verdict, check};
use q3acdc_sat::{Lit, SolveResult, Solver};
use std::io::Write;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct Buf(Arc<Mutex<Vec<u8>>>);
impl Write for Buf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn dimacs(nv: u32, cls: &[Vec<Lit>]) -> String {
    let mut s = format!("p cnf {nv} {}\n", cls.len());
    for c in cls {
        for l in c {
            s.push_str(&format!("{} ", l.dimacs()));
        }
        s.push_str("0\n");
    }
    s
}

fn solve_with_proof(nv: u32, cls: &[Vec<Lit>]) -> (SolveResult, String) {
    let buf = Buf::default();
    let mut s = Solver::new();
    s.set_proof(Box::new(buf.clone()));
    for _ in 0..nv {
        s.new_var();
    }
    for c in cls {
        s.add_clause(c);
    }
    let r = s.solve();
    s.flush_proof();
    let p = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    (r, p)
}

fn pigeonhole(p: u32, h: u32) -> (u32, Vec<Vec<Lit>>) {
    let v = |i: u32, j: u32| Lit::pos(i * h + j);
    let mut cls = Vec::new();
    for i in 0..p {
        cls.push((0..h).map(|j| v(i, j)).collect());
    }
    for j in 0..h {
        for a in 0..p {
            for b in a + 1..p {
                cls.push(vec![!v(a, j), !v(b, j)]);
            }
        }
    }
    (p * h, cls)
}

#[test]
fn pigeonhole_proofs_verify() {
    for (p, h) in [(3, 2), (4, 3), (5, 4), (6, 5)] {
        let (nv, cls) = pigeonhole(p, h);
        let (r, proof) = solve_with_proof(nv, &cls);
        assert_eq!(r, SolveResult::Unsat);
        assert_eq!(
            check(&dimacs(nv, &cls), &proof),
            Verdict::Verified,
            "PHP({p},{h})"
        );
    }
}

#[test]
fn random_unsat_proofs_verify_and_tampering_is_caught() {
    let mut seed = 0x2545F4914F6CDD1Du64;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut unsat = 0;
    for _ in 0..300 {
        let nv = 30u32;
        let cls: Vec<Vec<Lit>> = (0..150)
            .map(|_| {
                (0..3)
                    .map(|_| Lit::new((rnd() % nv as u64) as u32, rnd() & 1 == 1))
                    .collect()
            })
            .collect();
        let (r, proof) = solve_with_proof(nv, &cls);
        if r != SolveResult::Unsat {
            continue;
        }
        unsat += 1;
        let f = dimacs(nv, &cls);
        assert_eq!(check(&f, &proof), Verdict::Verified);
        // drop every lemma: the bare empty clause is not RUP for a non-trivial instance
        if proof.lines().filter(|l| !l.starts_with('d')).count() > 1 {
            assert!(matches!(check(&f, "0\n"), Verdict::Failed(_)));
        }
    }
    assert!(unsat > 20, "expected enough UNSAT instances, got {unsat}");
}
