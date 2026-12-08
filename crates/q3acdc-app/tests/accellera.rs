//! Accellera CDC 1.0 abstractions: the exported abstraction of corpus block
//! `p1/A01` is reproducible, and the integration checks fire on abstractions
//! that disagree with the design.

use q3acdc_app::{accellera_abstraction, run_check};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn a01() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/p1/A01")
}

#[test]
fn export_is_the_checked_in_abstraction() {
    let t = accellera_abstraction(&a01().join("case_block.q3acdc"), 1)
        .unwrap_or_else(|_| panic!("block analysis failed"));
    let want = std::fs::read_to_string(a01().join("ipb.tcl")).unwrap();
    assert_eq!(t.replace("\r\n", "\n"), want.replace("\r\n", "\n"));
    // the export reads back without diagnostics and writes the same text
    let (mods, d) = q3acdc_sdc::accellera::parse(&Arc::from("ipb.tcl"), &t);
    assert!(d.is_empty(), "{d:?}");
    let header: Vec<String> = t
        .lines()
        .take_while(|l| l.starts_with("# "))
        .map(|l| l[2..].to_string())
        .collect();
    assert_eq!(q3acdc_sdc::accellera::write(&mods[0], &header), t);
}

/// Run the A01 integration with the abstraction `tcl` instead of `ipb.tcl`.
fn run_with(tag: &str, tcl: &str) -> Vec<(String, Vec<String>)> {
    let dir = std::env::temp_dir().join(format!("q3acdc_acc_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["top.v", "top.sdc"] {
        std::fs::copy(a01().join(f), dir.join(f)).unwrap();
    }
    std::fs::write(dir.join("ipb.tcl"), tcl).unwrap();
    std::fs::write(
        dir.join("case.q3acdc"),
        "q3acdc 1\ntop \"top\"\nrtl \"top.v\"\nsdc \"top.sdc\"\naccellera \"ipb.tcl\"\n",
    )
    .unwrap();
    let o = run_check(&dir.join("case.q3acdc"), 1);
    let _ = std::fs::remove_dir_all(&dir);
    o.findings
        .iter()
        .filter(|f| f.diag.rule.starts_with("ACC-") || f.diag.rule.starts_with("CDC-"))
        .map(|f| (f.diag.rule.to_string(), f.diag.objects.clone()))
        .collect()
}

fn base() -> String {
    std::fs::read_to_string(a01().join("ipb.tcl")).unwrap()
}

fn has(v: &[(String, Vec<String>)], rule: &str) -> bool {
    v.iter().any(|f| f.0 == rule)
}

#[test]
fn internal_sync_removed_is_an_error() {
    let t = base().replace("    -logic internal_sync \\\n", "");
    let v = run_with("nosync", &t);
    assert!(
        v.iter()
            .any(|f| f.0 == "ACC-E20" && f.1 == ["fa", "u_ip.d_sync"]),
        "{v:?}"
    );
    assert!(!has(&v, "ACC-I20"));
}

#[test]
fn clock_group_on_asynchronous_clocks() {
    let t = base() + "accellera_cdc::set_clock_group -name g -clocks {clk_a clk_b}\n";
    let v = run_with("group", &t);
    assert!(
        v.iter()
            .any(|f| f.0 == "ACC-W24" && f.1 == ["u_ip.clk_a", "u_ip.clk_b"]),
        "{v:?}"
    );
}

#[test]
fn output_domain_follows_the_abstraction() {
    // q_b declared in clk_a: the capture into ra (ca) is no longer a crossing
    let t = base().replace(
        "-name q_b \\\n    -direction output \\\n    -type data \\\n    -associated_from_clocks clk_b",
        "-name q_b \\\n    -direction output \\\n    -type data \\\n    -associated_from_clocks clk_a",
    );
    assert_ne!(t, base());
    let v = run_with("outdom", &t);
    assert!(
        !v.iter().any(|f| f.0 == "CDC-U01" && f.1[1] == "ra"),
        "{v:?}"
    );
    // undeclared: the domain is unknown (NET-W04 is not in the filter, the crossing is)
    let t = base().replace(" \\\n    -associated_from_clocks clk_b", "");
    let v = run_with("outunk", &t);
    assert!(
        v.iter().any(|f| f.0 == "CDC-U01" && f.1[1] == "ra"),
        "{v:?}"
    );
}

#[test]
fn constants_undescribed_pins_and_missing_clocks() {
    // d_raw assumed constant, but fa drives it; bus left without set_port;
    // d_sync without -associated_to_clocks
    let t = base()
        .replace(
            "-name d_raw \\\n    -direction input \\\n    -type data \\\n    -associated_to_clocks clk_a",
            "-name d_raw \\\n    -direction input \\\n    -constant 0",
        )
        .replace(
            "accellera_cdc::set_port -name bus \\\n    -direction input \\\n    -type data \\\n    -associated_to_clocks clk_b\n",
            "",
        )
        .replace(
            "    -associated_to_clocks clk_b \\\n    -associated_to_reset rst_n",
            "    -associated_to_reset rst_n",
        );
    let v = run_with("misc", &t);
    assert!(
        v.iter().any(|f| f.0 == "ACC-W20" && f.1 == ["u_ip.d_raw"]),
        "{v:?}"
    );
    assert!(
        v.iter().any(|f| f.0 == "ACC-W25" && f.1 == ["u_ip.bus"]),
        "{v:?}"
    );
    assert!(
        v.iter().any(|f| f.0 == "ACC-W22" && f.1 == ["u_ip.d_sync"]),
        "{v:?}"
    );
    assert!(!has(&v, "ACC-E20"), "{v:?}");
}

#[test]
fn format_errors_reach_the_report() {
    let t = base().replace("-type async_reset", "-type reset");
    let v = {
        let dir = std::env::temp_dir().join(format!("q3acdc_acc_err_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["top.v", "top.sdc"] {
            std::fs::copy(a01().join(f), dir.join(f)).unwrap();
        }
        std::fs::write(dir.join("ipb.tcl"), &t).unwrap();
        std::fs::write(
            dir.join("case.q3acdc"),
            "q3acdc 1\ntop \"top\"\nrtl \"top.v\"\nsdc \"top.sdc\"\naccellera \"ipb.tcl\"\n",
        )
        .unwrap();
        let o = run_check(&dir.join("case.q3acdc"), 1);
        let _ = std::fs::remove_dir_all(&dir);
        o
    };
    assert_eq!(v.exit_code, q3acdc_app::EXIT_INPUT);
    assert!(v.findings.iter().any(|f| f.diag.rule == "ACC-E05"));
}

#[test]
fn bus_synchronized_bit_by_bit_and_qualified_data() {
    // bus synchronized bit by bit inside the IP: W26 (not with -hamming1)
    // one set_port as the writer lays it out
    let sp = |parts: &[&str]| parts.join(" \\\n    ");
    let bus = sp(&[
        "-name bus",
        "-direction input",
        "-type data",
        "-associated_to_clocks clk_b",
    ]);
    let bus_sync = base().replace(
        &bus,
        &sp(&[
            "-name bus",
            "-direction input",
            "-type data",
            "-logic internal_sync",
            "-associated_to_clocks clk_b",
        ]),
    );
    assert_ne!(bus_sync, base());
    let v = run_with("w26", &bus_sync);
    assert!(
        v.iter().any(|f| f.0 == "ACC-W26" && f.1 == ["u_ip.bus"]),
        "{v:?}"
    );
    assert!(!has(&v, "ACC-E20"), "{v:?}");
    let gray = bus_sync.replace(
        &sp(&["-logic internal_sync", "-associated_to_clocks clk_b\n"]),
        &sp(&[
            "-logic internal_sync",
            "-associated_to_clocks clk_b",
            "-hamming1 true\n",
        ]),
    );
    assert_ne!(gray, bus_sync);
    assert!(!has(&run_with("gray", &gray), "ACC-W26"));
    // bus qualified by a CDC control port (d_raw used as the control)
    let q = base()
        .replace(
            &sp(&[
                "-name d_raw",
                "-direction input",
                "-type data",
                "-associated_to_clocks clk_a",
            ]),
            &sp(&[
                "-name d_raw",
                "-direction input",
                "-type cdc_control",
                "-polarity high",
                "-logic internal_sync",
                "-associated_to_clocks clk_b",
            ]),
        )
        .replace(
            &bus,
            &sp(&[
                "-name bus",
                "-direction input",
                "-type data",
                "-associated_to_clocks clk_b",
                "-cdc_control d_raw",
            ]),
        );
    assert_ne!(q, base());
    let v = run_with("ctl", &q);
    assert!(
        v.iter()
            .any(|f| f.0 == "ACC-I21" && f.1 == ["fa", "u_ip.bus[0]"]),
        "{v:?}"
    );
    assert!(
        v.iter()
            .any(|f| f.0 == "ACC-I20" && f.1 == ["fa", "u_ip.d_raw"]),
        "{v:?}"
    );
    assert!(!has(&v, "ACC-E20") && !has(&v, "ACC-W26"), "{v:?}");
}

#[test]
fn sva_of_the_checked_in_abstraction() {
    let sv = q3acdc_app::accellera_sva(&a01().join("ipb.tcl")).unwrap();
    assert!(sv.contains("bind ipb ipb_acc_sva"), "{sv}");
    assert!(
        sv.contains("a_d_sync_width: assert property (@(posedge clk_b) disable iff (rst_n == 1'b0) $changed(d_sync) |=> $stable(d_sync) ##1 $stable(d_sync));"),
        "{sv}"
    );
}

#[test]
fn reset_group_and_rdc_control() {
    let a02 = a01().join("../A02");
    let dir = std::env::temp_dir().join(format!("q3acdc_acc_rg_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(a02.join("top.sdc"), dir.join("top.sdc")).unwrap();
    let top = std::fs::read_to_string(a02.join("top.v"))
        .unwrap()
        .replace(".rst1_n(rst1_n),", ".rst1_n(rst1_n), .rst0_n(rst0_n),");
    std::fs::write(dir.join("top.v"), top).unwrap();
    let tcl = std::fs::read_to_string(a02.join("ipr.tcl")).unwrap()
        + "accellera_cdc::set_port -name rst0_n -direction input -type async_reset -polarity low -associated_to_clocks clk\n";
    let run = |tcl: &str| {
        std::fs::write(dir.join("ipr.tcl"), tcl).unwrap();
        std::fs::write(
            dir.join("case.q3acdc"),
            "q3acdc 1\ntop \"top\"\nrtl \"top.v\"\nsdc \"top.sdc\"\naccellera \"ipr.tcl\"\n",
        )
        .unwrap();
        let o = run_check(&dir.join("case.q3acdc"), 1);
        o.findings
            .iter()
            .map(|f| (f.diag.rule.to_string(), f.diag.objects.clone()))
            .collect::<Vec<_>>()
    };
    let v = run(&tcl);
    assert!(
        v.iter()
            .any(|f| f.0 == "ACC-W27" && f.1 == ["a0", "u_ip.d0"]),
        "{v:?}"
    );
    // the IP declares no RDC between its two resets
    let v =
        run(&(tcl.clone() + "accellera_cdc::set_reset_group -name g -resets {rst0_n rst1_n}\n"));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        !v.iter().any(|f| f.0 == "ACC-W27" || f.0 == "ACC-I22"),
        "{v:?}"
    );
}

#[test]
fn ipxact_of_the_checked_in_abstraction() {
    let docs = q3acdc_app::accellera_ipxact(&a01().join("ipb.tcl")).unwrap();
    assert_eq!(docs.len(), 1);
    let (name, x) = &docs[0];
    assert_eq!(name, "ipb");
    let want = std::fs::read_to_string(a01().join("ipb.xml")).unwrap();
    assert_eq!(x.replace("\r\n", "\n"), want.replace("\r\n", "\n"));
    // labelled draft: placeholder namespace, said so in the header
    assert!(x.contains(q3acdc_sdc::ipxact::DRAFT_NS));
    assert!(x.contains("DRAFT:"));
    // every port of the abstraction is an IP-XACT port with a wireCDCDef
    let (mods, _) = q3acdc_sdc::accellera::parse(
        &Arc::from("ipb.tcl"),
        &std::fs::read_to_string(a01().join("ipb.tcl")).unwrap(),
    );
    assert_eq!(
        x.matches("<ipxact:port>").count(),
        mods[0].ports.len(),
        "one ipxact:port per set_port of ipb"
    );
    assert_eq!(
        x.matches("<accellera-cdc:wireCDCDef>").count(),
        mods[0].ports.len()
    );
}

/// corpus/p1/A03 simulates `ipc_sva.sv` (see its README); the file must be
/// what `q3acdc sva` writes today.
#[test]
fn sva_matches_the_simulated_file() {
    let d = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/p1/A03");
    let sv = q3acdc_app::accellera_sva(&d.join("ipc.tcl")).unwrap();
    let want = std::fs::read_to_string(d.join("ipc_sva.sv")).unwrap();
    assert_eq!(sv.replace("\r\n", "\n"), want.replace("\r\n", "\n"));
}
