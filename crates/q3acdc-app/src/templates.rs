//! Template proofs (brainstorm §3.3, §5 item 6).
//!
//! Every synchronizer scheme a safe crossing can rest on is a *template*: a
//! small gate netlist with a safety property. Each template is proven once
//! with `q3acdc-mc` (k-induction), every UNSAT obligation is re-solved with
//! DRAT output and checked by the independent checker, and the certificate is
//! keyed by a hash of the template (its source rule, netlist, constraints and
//! property). A crossing whose synchronizer matches a template inherits its
//! proof, so formal effort runs once per template, not once per instance.
//!
//! Soundness of the inheritance: everything a template leaves open (the data
//! input, any input the pattern does not fix, the first stage of a chain) is a
//! free input of the template, re-chosen every step. A free input can take any
//! value an instance's logic can, so the template's behaviours include every
//! instance's, and a safety property of the template holds for the instance.
//!
//! | Template | Source | Property |
//! |---|---|---|
//! | `nff:N` | the `nff` rule plus the chain walk: N flops on one clock, nothing between the stages | the first stage is a free input (a metastable flop may show any value at any time); every later stage changes only on a destination clock edge and only to its predecessor's value |
//! | `rule:i` (hold) | scheme rule i, translated to a netlist (`Rules::template_netlist`) | there is a value of the control `ctl` under which the captured value never changes |
//! | `lib_sync` | a library cell declared as a synchronizer | assumed by declaration: its inside is not visible, so it is not proven |

use q3acdc_base::Hasher128;
use q3acdc_cdc::{Template, TemplateCert};
use q3acdc_domain::{DefaultRel, Domains, InputDefault};
use q3acdc_mc::{Cnf, Ts, Unroll, Verdict};
use q3acdc_netlist::{Library, parse_netlist};
use q3acdc_sat::Lit;
use q3acdc_sdc::{Interp, SdcMode};
use q3acdc_sir::{ElabInput, Sir, elaborate};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, OnceLock};

/// Constraints of every template: one clock on port `ck`.
pub const TEMPLATE_SDC: &str = "create_clock -name ck -period 10 [get_ports ck]\n";

/// Largest `nff:N` the CLI proves when asked for all templates.
pub const MAX_STAGES: u32 = 8;

/// A template with its proof.
#[derive(Clone, Debug)]
pub struct Proof {
    pub cert: TemplateCert,
    pub netlist: String,
    pub sdc: String,
    /// UNSAT obligations and their checked DRAT proofs (empty unless proven).
    pub obligations: Vec<Cnf>,
    pub drat: Vec<String>,
}

fn design(netlist: &str) -> Result<(Sir, Domains), String> {
    let file: Arc<str> = Arc::from("template.v");
    let (sf, diags) = parse_netlist(&file, netlist);
    if let Some(d) = diags
        .iter()
        .find(|d| d.severity == q3acdc_text::Severity::Error)
    {
        return Err(format!("template netlist: {}", d.message));
    }
    let lib = Library::default();
    let files = [sf];
    let (sir, ed) = elaborate(&ElabInput {
        files: &files,
        lib: &lib,
        top: "tpl",
        blackboxes: &[],
        sync_cells: &[],
        models: &[],
        bb_dirs: &[],
    });
    let Some(sir) = sir else {
        return Err(format!(
            "template does not elaborate: {}",
            ed.first().map(|d| d.message.as_str()).unwrap_or("?")
        ));
    };
    let mut it = Interp::new(&sir, SdcMode::Strict);
    it.run_file(&Arc::from("template.sdc"), TEMPLATE_SDC);
    if let Some(d) = it.diags.first() {
        return Err(format!("template constraints: {}", d.message));
    }
    let dom = q3acdc_domain::infer(
        &sir,
        &it.cons,
        &q3acdc_domain::Options {
            default_rel: DefaultRel::Synchronous,
            input_default: InputDefault::None,
            min_sync_stages: 2,
        },
    );
    Ok((sir, dom))
}

fn net(sir: &Sir, name: &str) -> Result<u32, String> {
    sir.net_by_name(name)
        .ok_or_else(|| format!("template has no net '{name}'"))
}

/// The `nff:N` template: stage 1 is the free input `m`, stages 2..N are flops
/// `s2`..`sN` with outputs `q2`..`qN`.
fn nff_netlist(n: u32) -> String {
    let mut v = String::from("module tpl (ck, m, q);\n  input ck, m;\n  output q;\n");
    let mut prev = "m".to_string();
    for i in 2..=n {
        let q = format!("q{i}");
        v.push_str(&format!("  q3_dff s{i} (.CK(ck), .D({prev}), .Q({q}));\n"));
        prev = q;
    }
    v.push_str(&format!("  q3_buf ob (.A({prev}), .Y(q));\nendmodule\n"));
    v
}

/// Bad state of "every stage changes only on an edge, to its predecessor".
fn chain_bad(u: &mut Unroll, t: usize, stages: &[(u32, u32)]) -> Lit {
    let tick = u.tick(t, 0);
    let mut bads = Vec::new();
    for &(q, prev) in stages {
        let (a, b, p) = (u.lit(t, q), u.lit(t + 1, q), u.lit(t, prev));
        let changed = u.xor2(a, b);
        let copies = !u.xor2(b, p);
        let ok = u.and_gate(&[tick, copies]);
        bads.push(u.and_gate(&[changed, !ok]));
    }
    let none: Vec<Lit> = bads.iter().map(|&b| !b).collect();
    !u.and_gate(&none)
}

/// Bad state of "the captured value `q` changes while `ctl` = `v`".
fn hold_bad(u: &mut Unroll, t: usize, q: u32, ctl: u32, v: bool) -> Lit {
    let (a, b, c) = (u.lit(t, q), u.lit(t + 1, q), u.lit(t, ctl));
    let changed = u.xor2(a, b);
    u.and_gate(&[changed, if v { c } else { !c }])
}

const KMAX: usize = 4;
const BUDGET: u64 = 200_000;

fn hash(source: &str, netlist: &str, property: &str) -> String {
    let mut h = Hasher128::new();
    h.write_str("q3acdc-template 1");
    h.write_str(source);
    h.write_str(netlist);
    h.write_str(TEMPLATE_SDC);
    h.write_str(property);
    h.finish().to_hex()
}

/// Prove template `t` (no caching; see [`proofs_for`]).
pub fn prove(t: Template) -> Proof {
    let rules = q3acdc_cdc::scheme::builtin();
    let (source, netlist) = match t {
        Template::Nff(n) => (
            format!("scheme nff FLOP + chain of {n} stages"),
            Some(nff_netlist(n)),
        ),
        Template::Rule(i) if (i as usize) < rules.len() => (
            rules.text(i as usize).to_string(),
            rules.template_netlist(i as usize),
        ),
        Template::Rule(i) => (format!("rule {}", i + 1), None),
        Template::LibSync => ("scheme lib_sync SYNC".to_string(), None),
        Template::Fifo => ("asynchronous FIFO read (CDC-S07)".to_string(), None),
    };
    let mut cert = TemplateCert {
        id: t.id(),
        hash: String::new(),
        source,
        property: String::new(),
        status: "failed",
        engine: "k-induction",
        depth: 0,
        obligations: 0,
        note: String::new(),
    };
    let mut out = Proof {
        cert: cert.clone(),
        netlist: netlist.clone().unwrap_or_default(),
        sdc: TEMPLATE_SDC.to_string(),
        obligations: Vec::new(),
        drat: Vec::new(),
    };
    let fail = |mut out: Proof, why: String| {
        out.cert.note = why;
        out.cert.hash = hash(&out.cert.source, &out.netlist, &out.cert.property);
        out
    };
    if t == Template::LibSync {
        cert.status = "assumed";
        cert.engine = "declaration";
        cert.property =
            "library synchronizer cell: trusted as declared (its inside is not modelled)".into();
        cert.hash = hash(&cert.source, "", &cert.property);
        out.cert = cert;
        return out;
    }
    if t == Template::Fifo {
        cert.status = "assumed";
        cert.engine = "structure";
        cert.property = "memory written in one domain and read in another under a read-domain address; \
            write and read pointers cross through recognised gray-coded synchronizers, or the FIFO is \
            declared by q3_cdc_fifo; the full/empty logic is not verified"
            .into();
        cert.hash = hash(&cert.source, "", &cert.property);
        out.cert = cert;
        return out;
    }
    let Some(netlist) = netlist else {
        return fail(out, "no netlist for this template".into());
    };
    let (sir, dom) = match design(&netlist) {
        Ok(x) => x,
        Err(e) => return fail(out, e),
    };
    // property and the bad-state function
    let attempt = |property: String,
                   roots: Vec<u32>,
                   bad: &mut dyn FnMut(&mut Unroll, usize) -> Lit|
     -> (String, q3acdc_mc::Outcome) {
        let ts = Ts::coi(&sir, &dom, &roots);
        (
            property,
            q3acdc_mc::check(&sir, &dom, &ts, bad, KMAX, BUDGET),
        )
    };
    let tried: Vec<(String, q3acdc_mc::Outcome)> = match t {
        Template::Nff(n) => {
            let mut stages = Vec::new();
            let mut prev = match net(&sir, "m") {
                Ok(x) => x,
                Err(e) => return fail(out, e),
            };
            for i in 2..=n {
                let q = match net(&sir, &format!("q{i}")) {
                    Ok(x) => x,
                    Err(e) => return fail(out, e),
                };
                stages.push((q, prev));
                prev = q;
            }
            let roots: Vec<u32> = stages.iter().map(|s| s.0).collect();
            let later = if n == 2 {
                "stage 2 changes".to_string()
            } else {
                format!("each of stages 2..{n} changes")
            };
            let p = format!(
                "stage 1 is free (metastable: any value at any time); {later} only on a destination clock edge and only to the value of the stage before it"
            );
            vec![attempt(p, roots, &mut |u, t| chain_bad(u, t, &stages))]
        }
        _ => {
            let (q, ctl) = match (net(&sir, "q"), net(&sir, "ctl")) {
                (Ok(q), Ok(c)) => (q, c),
                (Err(e), _) | (_, Err(e)) => return fail(out, e),
            };
            let mut v = Vec::new();
            for val in [false, true] {
                let p = format!("the captured value never changes while ctl = {}", val as u8);
                let r = attempt(p, vec![q, ctl], &mut |u, t| hold_bad(u, t, q, ctl, val));
                let done = matches!(r.1.verdict, Verdict::Proven(_));
                v.push(r);
                if done {
                    break;
                }
            }
            v
        }
    };
    let (property, outcome) = match tried
        .iter()
        .position(|r| matches!(r.1.verdict, Verdict::Proven(_)))
    {
        Some(i) => tried[i].clone(),
        None => {
            let (p, o) = tried.last().cloned().expect("one attempt");
            out.cert.property = p;
            return fail(out, format!("not proven: {:?}", o.verdict));
        }
    };
    let Verdict::Proven(k) = outcome.verdict else {
        unreachable!()
    };
    match q3acdc_mc::drat_proofs(&outcome.obligations) {
        Ok(proofs) => {
            cert.status = "proven";
            cert.engine = outcome.engine;
            cert.depth = k;
            cert.obligations = outcome.obligations.len();
            cert.property = property;
            cert.hash = hash(&cert.source, &netlist, &cert.property);
            out.cert = cert;
            out.obligations = outcome.obligations;
            out.drat = proofs;
            out
        }
        Err(e) => {
            out.cert.property = property;
            fail(out, format!("DRAT check failed: {e}"))
        }
    }
}

/// Proofs of `templates`, each proven at most once per process.
pub fn proofs_for(templates: &BTreeSet<Template>) -> Vec<Arc<Proof>> {
    static CACHE: OnceLock<Mutex<BTreeMap<Template, Arc<Proof>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
    templates
        .iter()
        .map(|&t| {
            if let Some(p) = cache.lock().ok().and_then(|c| c.get(&t).cloned()) {
                return p;
            }
            let p = Arc::new(prove(t));
            if let Ok(mut c) = cache.lock() {
                c.insert(t, p.clone());
            }
            p
        })
        .collect()
}

/// Every template: `nff:2`..`nff:max_stages`, each hold rule, `lib_sync`.
pub fn all_templates(max_stages: u32) -> BTreeSet<Template> {
    let rules = q3acdc_cdc::scheme::builtin();
    let mut s: BTreeSet<Template> = (2..=max_stages).map(Template::Nff).collect();
    for i in 0..rules.len() {
        if rules.scheme(i) == q3acdc_cdc::scheme::Scheme::Hold {
            s.insert(Template::Rule(i as u16));
        }
    }
    s.insert(Template::LibSync);
    s.insert(Template::Fifo);
    s
}

/// Certificate as JSON (the report's `templates` entry).
pub fn cert_json(c: &TemplateCert) -> q3acdc_text::json::Json {
    let mut j = q3acdc_text::json::Json::obj()
        .with("id", c.id.clone())
        .with("hash", c.hash.clone())
        .with("source", c.source.clone())
        .with("property", c.property.clone())
        .with("status", c.status)
        .with("engine", c.engine)
        .with("depth", c.depth)
        .with("obligations", c.obligations);
    if !c.note.is_empty() {
        j.push("note", c.note.clone());
    }
    j
}

/// Write a template's evidence under `dir/<id>/`: the netlist and
/// constraints, the certificate, and every obligation with its DRAT proof
/// (`obligation_<k>.cnf`, `obligation_<k>.drat`), which `q3acdc-check`
/// verifies on its own.
pub fn write_bundle(p: &Proof, dir: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let d = dir.join(p.cert.id.replace(':', "_"));
    let w = |name: &str, text: &str| {
        std::fs::write(d.join(name), text)
            .map_err(|e| format!("cannot write '{}': {e}", d.join(name).display()))
    };
    std::fs::create_dir_all(&d).map_err(|e| format!("cannot create '{}': {e}", d.display()))?;
    if !p.netlist.is_empty() {
        w("template.v", &p.netlist)?;
        w("template.sdc", &p.sdc)?;
    }
    w(
        "certificate.json",
        &format!(
            "{}
",
            cert_json(&p.cert).to_pretty()
        ),
    )?;
    for (k, (cnf, drat)) in p.obligations.iter().zip(&p.drat).enumerate() {
        w(&format!("obligation_{}.cnf", k + 1), &cnf.dimacs())?;
        w(&format!("obligation_{}.drat", k + 1), drat)?;
    }
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_template_is_proven_or_declared() {
        for p in proofs_for(&all_templates(MAX_STAGES)) {
            let c = &p.cert;
            match c.id.as_str() {
                "lib_sync" | "fifo" => assert_eq!(c.status, "assumed"),
                _ => {
                    assert_eq!(c.status, "proven", "{}: {}", c.id, c.note);
                    assert!(c.obligations > 0 && p.drat.len() == c.obligations);
                }
            }
            assert_eq!(c.hash.len(), 32);
        }
    }

    #[test]
    fn hold_rules_freeze_on_the_expected_value() {
        let rules = q3acdc_cdc::scheme::builtin();
        let want = ["ctl = 0", "ctl = 0", "ctl = 1"];
        for (k, i) in (0..rules.len())
            .filter(|&i| rules.scheme(i) == q3acdc_cdc::scheme::Scheme::Hold)
            .enumerate()
        {
            let p = prove(Template::Rule(i as u16));
            assert!(
                p.cert.property.ends_with(want[k]),
                "{}: {}",
                rules.text(i),
                p.cert.property
            );
        }
    }

    /// The properties have teeth: broken structures are refuted.
    #[test]
    fn broken_templates_are_refuted() {
        // an inverter between two stages
        let bad_chain = nff_netlist(3)
            .replace(".D(q2)", ".D(q2n)")
            .replace("  q3_buf ob", "  q3_inv iv (.A(q2), .Y(q2n));\n  q3_buf ob");
        let (sir, dom) = design(&bad_chain).unwrap();
        let st = vec![
            (
                sir.net_by_name("q2").unwrap(),
                sir.net_by_name("m").unwrap(),
            ),
            (
                sir.net_by_name("q3").unwrap(),
                sir.net_by_name("q2").unwrap(),
            ),
        ];
        let ts = Ts::coi(&sir, &dom, &[st[1].0]);
        let o = q3acdc_mc::check(&sir, &dom, &ts, &mut |u, t| chain_bad(u, t, &st), 4, BUDGET);
        assert!(matches!(o.verdict, Verdict::Cex(_)), "{:?}", o.verdict);
        // a "hold" whose recirculation is broken: D = ctl ? x : y
        let bad_hold = "module tpl (ck, ctl, x, y, q);\n  input ck, ctl, x, y;\n  output q;\n  q3_mux2 m (.A(y), .B(x), .S(ctl), .Y(dm));\n  q3_dff h (.CK(ck), .D(dm), .Q(q));\nendmodule\n";
        let (sir, dom) = design(bad_hold).unwrap();
        let (q, c) = (
            sir.net_by_name("q").unwrap(),
            sir.net_by_name("ctl").unwrap(),
        );
        for v in [false, true] {
            let ts = Ts::coi(&sir, &dom, &[q, c]);
            let o = q3acdc_mc::check(
                &sir,
                &dom,
                &ts,
                &mut |u, t| hold_bad(u, t, q, c, v),
                4,
                BUDGET,
            );
            assert!(matches!(o.verdict, Verdict::Cex(_)), "{:?}", o.verdict);
        }
    }

    #[test]
    fn bundle_is_checked_by_q3acdc_check() {
        let dir = std::env::temp_dir().join(format!("q3acdc-tpl-{}", std::process::id()));
        let p = prove(Template::Nff(3));
        let d = write_bundle(&p, &dir).unwrap();
        for k in 1..=p.cert.obligations {
            let cnf = std::fs::read_to_string(d.join(format!("obligation_{k}.cnf"))).unwrap();
            let drat = std::fs::read_to_string(d.join(format!("obligation_{k}.drat"))).unwrap();
            assert_eq!(
                q3acdc_check::check(&cnf, &drat),
                q3acdc_check::Verdict::Verified
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hash_follows_the_template() {
        let a = prove(Template::Nff(2)).cert.hash;
        assert_eq!(a, prove(Template::Nff(2)).cert.hash);
        assert_ne!(a, prove(Template::Nff(3)).cert.hash);
    }
}
