//! A lone netlist of 4 MB or more is parsed while it is elaborated
//! (`parse_netlist_stream` + `elaborate_streaming`). Its findings must be
//! those of the normal path, which an SDC mentioning `sync_cell` forces
//! (sync cells need a second elaboration, so the AST is kept).

use q3acdc_app::{EXIT_INPUT, run_with_cache};
use std::path::Path;

/// Two clock domains; `top` instantiates `sub` (defined before and after
/// it), with unsynchronized and 2-FF synchronized crossings.
fn design(n: usize) -> String {
    let mut s = String::from(
        "module sub_a(input clk, input d, output q);\n  q3_dff f (.CK(clk), .D(d), .Q(q));\nendmodule\n",
    );
    s += "module top(input clka, input clkb, input din, output o);\n";
    for i in 0..n {
        s += &format!(
            "  q3_dff a{i} (.CK(clka), .D(din), .Q(qa{i}));\n  q3_dff b{i} (.CK(clkb), .D(qa{i}), .Q(qb{i}));\n"
        );
        if i % 3 == 0 {
            s += &format!("  q3_dff c{i} (.CK(clkb), .D(qb{i}), .Q(qc{i}));\n");
        } else {
            s += &format!("  q3_and2 g{i} (.A(qb{i}), .B(qa{i}), .Y(x{i}));\n");
        }
        if i % 4000 == 0 {
            s += &format!("  sub_b s{i} (.clk(clkb), .d(qa{i}), .q(y{i}));\n");
        }
    }
    s += "  assign o = qb0;\nendmodule\n";
    s += "module sub_b(input clk, input d, output q);\n  sub_a u (.clk(clk), .d(d), .q(q));\nendmodule\n";
    s
}

fn run(dir: &Path, v: &str, sdc_extra: &str) -> (i32, Vec<String>) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("big.v"), v).unwrap();
    std::fs::write(
        dir.join("c.sdc"),
        format!(
            "create_clock -name A -period 2 [get_ports clka]\ncreate_clock -name B -period 3 [get_ports clkb]\nset_clock_groups -asynchronous -group A -group B\n{sdc_extra}"
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("case.q3acdc"),
        "q3acdc 1\ntop \"top\"\nnetlist \"big.v\"\nsdc \"c.sdc\"\n",
    )
    .unwrap();
    let o = run_with_cache(&dir.join("case.q3acdc"), 4, true, None);
    let f = o
        .findings
        .iter()
        .map(|f| {
            format!(
                "{} {:?} {} {}",
                f.diag.rule, f.diag.objects, f.diag.loc, f.diag.message
            )
        })
        .collect();
    (o.exit_code, f)
}

#[test]
fn streamed_run_equals_normal_run() {
    let dir = std::env::temp_dir().join(format!("q3acdc-stream-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let v = design(50_000);
    assert!(v.len() > 4 << 20, "{}", v.len());
    let streamed = run(&dir.join("s"), &v, "");
    let normal = run(&dir.join("n"), &v, "# no sync_cell here\n");
    assert!(streamed.1.len() > 1000, "{}", streamed.1.len());
    assert_eq!(streamed.0, normal.0);
    assert_eq!(streamed.1, normal.1);
    // a syntax error in a top instance shows only on the streaming pass:
    // the run falls back and reports what the normal parse reports
    let bad = v.replacen("q3_dff b30000 (", "q3_dff b30000 ((", 1);
    let streamed = run(&dir.join("s"), &bad, "");
    let normal = run(&dir.join("n"), &bad, "# no sync_cell here\n");
    assert_eq!(streamed.0, EXIT_INPUT);
    assert_eq!(streamed, normal);
    let _ = std::fs::remove_dir_all(&dir);
}
