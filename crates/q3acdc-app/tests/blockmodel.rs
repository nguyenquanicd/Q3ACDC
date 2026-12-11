//! Block models (`q3acdc model`, manifest `model` line): the committed model
//! of corpus M01 is what the tool builds today, the text form round-trips,
//! the parent run through the model agrees with the flat run (M02) on every
//! finding at the block boundary, and a damaged model is an input error.

use q3acdc_app::{EXIT_INPUT, block_model, run_with_cache};
use q3acdc_sir::BlockModel;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn corpus(p: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/p1")
        .join(p)
}

fn findings(manifest: &Path) -> BTreeSet<(String, Vec<String>)> {
    run_with_cache(manifest, 2, true, None)
        .findings
        .iter()
        .map(|f| (f.diag.rule.to_string(), f.diag.objects.clone()))
        .collect()
}

#[test]
fn committed_model_is_current_and_round_trips() {
    let out = corpus("M01/blk.q3model");
    let (bm, cells) = block_model(&corpus("M01/blk/blk.q3acdc"), &out, 2)
        .unwrap_or_else(|o| panic!("block run failed: {:?}", o.findings));
    let text = bm.to_text();
    let committed = std::fs::read_to_string(&out).unwrap().replace("\r\n", "\n");
    assert_eq!(
        text, committed,
        "corpus/p1/M01/blk.q3model is stale: rerun `q3acdc model`"
    );
    assert!(
        bm.cells.len() < cells,
        "the model must be smaller than the block"
    );
    assert_eq!(BlockModel::parse(&text, "m").unwrap(), bm);
    // deterministic across thread counts
    let (bm1, _) = block_model(&corpus("M01/blk/blk.q3acdc"), &out, 1)
        .ok()
        .unwrap();
    assert_eq!(bm1.to_text(), text);
}

#[test]
fn model_run_agrees_with_flat_run_at_the_boundary() {
    let with_model = findings(&corpus("M01/case.q3acdc"));
    let flat = findings(&corpus("M02/case.q3acdc"));
    // nothing appears that the flat run does not report (besides the note)
    for f in &with_model {
        if f.0 != "MODEL-I01" && !f.0.ends_with("-I01") {
            assert!(flat.contains(f), "{f:?} only in the run through the model");
        }
    }
    // every flat crossing that touches the parent is kept
    let inside = |o: &String| o.starts_with("u_blk.");
    for f in &flat {
        if f.0.starts_with("CDC-") && !f.1.iter().all(inside) {
            assert!(with_model.contains(f), "{f:?} lost through the model");
        }
    }
    assert!(with_model.iter().any(|f| f.0 == "MODEL-I01"));
}

#[test]
fn damaged_model_is_an_input_error() {
    let dir = std::env::temp_dir().join(format!("q3acdc-bm-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["top.sv", "top.sdc", "case.q3acdc"] {
        std::fs::copy(corpus("M01").join(f), dir.join(f)).unwrap();
    }
    let text = std::fs::read_to_string(corpus("M01/blk.q3model")).unwrap();
    for (what, bad) in [
        ("truncated", text.replace("end\n", "")),
        ("bad net", text.replacen("\td:3:D", "\td:999:D", 1)),
        (
            "bad magic",
            text.replacen("q3acdc-model 1", "q3acdc-model 9", 1),
        ),
    ] {
        std::fs::write(dir.join("blk.q3model"), &bad).unwrap();
        let o = run_with_cache(&dir.join("case.q3acdc"), 1, true, None);
        assert_eq!(o.exit_code, EXIT_INPUT, "{what}");
        assert!(
            o.findings.iter().any(|f| f.diag.rule == "MODEL-E01"),
            "{what}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Corpus O03: the block declares its output domains (`set_output_delay
/// -clock`, `q3_cdc_output_domain`); the committed model and Accellera
/// abstraction carry them, and the parent run names them.
#[test]
fn output_domains_in_model_and_abstraction() {
    let out = corpus("O03/blk.q3model");
    let blk = corpus("O03/blk/blk.q3acdc");
    let (bm, _) =
        block_model(&blk, &out, 2).unwrap_or_else(|o| panic!("block run failed: {:?}", o.findings));
    let text = bm.to_text();
    let committed = std::fs::read_to_string(&out).unwrap().replace("\r\n", "\n");
    assert_eq!(
        text, committed,
        "corpus/p1/O03/blk.q3model is stale: rerun `q3acdc model`"
    );
    assert_eq!(BlockModel::parse(&text, "m").unwrap(), bm);
    let clocks = |p: &str| {
        bm.ports
            .iter()
            .find(|x| x.name == p)
            .map(|x| x.clocks.clone())
            .unwrap()
    };
    assert_eq!(clocks("q_a"), ["A"]);
    assert_eq!(clocks("q_b"), ["B"]);
    assert!(clocks("din_a").is_empty());
    // a clock name with a space survives the space-separated list
    let mut bm2 = bm.clone();
    bm2.ports[0].clocks = vec!["my clk".into(), "x\\s".into()];
    assert_eq!(BlockModel::parse(&bm2.to_text(), "m").unwrap(), bm2);

    let t = q3acdc_app::accellera_abstraction(&blk, 1)
        .unwrap_or_else(|_| panic!("block analysis failed"));
    let want = std::fs::read_to_string(corpus("O03/blk.tcl")).unwrap();
    assert_eq!(t.replace("\r\n", "\n"), want.replace("\r\n", "\n"));
    let (mods, d) = q3acdc_sdc::accellera::parse(&std::sync::Arc::from("blk.tcl"), &t);
    assert!(d.is_empty(), "{d:?}");
    let to = |p: &str| {
        mods[0]
            .port(p)
            .unwrap()
            .list("associated_to_clocks")
            .to_vec()
    };
    assert_eq!(to("q_a"), ["clk_a"]);
    assert_eq!(to("q_b"), ["clk_b"]);

    let o = run_with_cache(&corpus("O03/case_model.q3acdc"), 1, true, None);
    let m = o
        .findings
        .iter()
        .find(|f| f.diag.rule == "MODEL-I01")
        .expect("MODEL-I01");
    assert!(
        m.diag
            .message
            .ends_with("output domains declared by the block: q_a (A), q_b (B)"),
        "{}",
        m.diag.message
    );
}
