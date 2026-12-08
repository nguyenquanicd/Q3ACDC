//! q3acdc-hdl — RTL front-end: Verilog-2005 synthesizable subset (plus common
//! SystemVerilog forms) -> structural `q3_*` netlist modules that keep every RTL
//! signal name (policy L1–L8). std-only.

pub mod ast;
pub mod lex;
pub mod lower;
pub mod parse;

pub use ast::RtlFile;
pub use lex::IncludeResolver;
pub use lower::{ExternPorts, lower_design};

use q3acdc_text::Diag;

/// Preprocess, lex and parse one RTL file.
pub fn parse_rtl(
    file: &str,
    text: &str,
    defines: &[(String, String)],
    resolver: &IncludeResolver,
) -> (RtlFile, Vec<Diag>) {
    let (toks, mut diags) = lex::lex_file(file, text, defines, resolver);
    let mut p = parse::Parser::new(toks);
    let f = p.parse_file();
    diags.extend(p.diags);
    (f, diags)
}

/// Port order of a `q3_*` primitive, for positional connections.
pub fn primitive_ports(name: &str) -> Option<Vec<String>> {
    q3acdc_netlist::primitive(name).map(|p| p.pins.iter().map(|(n, _)| n.to_string()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lower(src: &str, top: &str) -> (Vec<q3acdc_netlist::Module>, Vec<Diag>) {
        let none = |_: &str, _: &str| None;
        let (f, mut d) = parse_rtl("t.v", src, &[], &none);
        let (m, d2, _) = lower_design(&[f], top, &primitive_ports);
        d.extend(d2);
        (m, d)
    }

    fn inst<'a>(m: &'a q3acdc_netlist::Module, name: &str) -> &'a q3acdc_netlist::Instance {
        m.instances
            .iter()
            .find(|i| i.name == name)
            .unwrap_or_else(|| {
                panic!(
                    "no instance {name}: {:?}",
                    m.instances
                        .iter()
                        .map(|i| (&i.name, &i.type_name))
                        .collect::<Vec<_>>()
                )
            })
    }

    #[test]
    fn stray_block_end_after_an_error_terminates() {
        // found by fuzzing: recovery used to stop before `end` forever
        let none = |_: &str, _: &str| None;
        for src in [
            "module t;\n always @(posedge a) s <= x b)\n begin end\nendmodule\n",
            "module t;\n end end\n generate end endgenerate\nendmodule\n",
            "module t;\n generate begin end end endgenerate\nendmodule\n",
        ] {
            let (_, d) = parse_rtl("t.v", src, &[], &none);
            assert!(d.iter().any(|x| x.rule == "HDL-E01"), "{src}: {d:?}");
            assert!(d.len() < 10, "{src}: {d:?}");
        }
    }

    #[test]
    fn two_flop_sync() {
        let (m, d) = lower(
            "module s(input clk, input rst_n, input a, output reg [1:0] q);\n\
             always @(posedge clk or negedge rst_n)\n\
               if (!rst_n) q <= 2'b00; else q <= {q[0], a};\n\
             endmodule\n",
            "s",
        );
        assert!(d.iter().all(|x| x.rule.starts_with("HDL-I")), "{d:?}");
        let m = &m[0];
        assert_eq!(inst(m, "q[0]").type_name, "q3_dffr");
        assert_eq!(inst(m, "q[1]").type_name, "q3_dffr");
    }

    #[test]
    fn enable_set_and_latch() {
        let (m, d) = lower(
            "module e(input clk, input s, input en, input [3:0] d, output reg [3:0] q, output reg l);\n\
             always @(posedge clk or posedge s) if (s) q <= 4'hF; else if (en) q <= d;\n\
             always @* if (en) l = d[0];\n\
             endmodule\n",
            "e",
        );
        let m = &m[0];
        assert_eq!(inst(m, "q[2]").type_name, "q3_dffse");
        assert_eq!(inst(m, "l").type_name, "q3_latch");
        assert!(d.iter().any(|x| x.rule == "HDL-W03"));
    }

    #[test]
    fn generate_params_and_hierarchy() {
        let (m, d) = lower(
            "module sync #(parameter W = 1)(input clk, input [W-1:0] d, output [W-1:0] q);\n\
               reg [W-1:0] s1, s2; always @(posedge clk) begin s1 <= d; s2 <= s1; end assign q = s2;\n\
             endmodule\n\
             module top(input ca, input cb, input [7:0] x, output [7:0] y);\n\
               reg [7:0] r; always @(posedge ca) r <= x + 8'd1;\n\
               genvar i;\n\
               for (i = 0; i < 2; i = i + 1) begin : g\n\
                 sync #(.W(4)) u (.clk(cb), .d(r[i*4 +: 4]), .q(y[i*4 +: 4]));\n\
               end\n\
             endmodule\n",
            "top",
        );
        assert!(d.iter().all(|x| !x.rule.contains("-E")), "{d:?}");
        let top = m.iter().find(|x| x.name == "top").unwrap();
        assert_eq!(inst(top, "g[1].u").type_name, "sync#(W=4)");
        assert!(m.iter().any(|x| x.name == "sync#(W=4)"));
        assert!(m.iter().any(|x| x.name == "sync"));
    }

    #[test]
    fn memories_case_function() {
        let (_m, d) = lower(
            "module f(input clk, input [1:0] a, input [7:0] w, input we, output [7:0] r, output reg [1:0] o);\n\
               reg [7:0] mem [0:3];\n\
               function [1:0] inc; input [1:0] v; inc = v + 1; endfunction\n\
               always @(posedge clk) if (we) mem[a] <= w;\n\
               assign r = mem[a];\n\
               always @(*) case (a) 2'd0: o = 2'd3; 2'd1, 2'd2: o = inc(a); default: o = 2'd0; endcase\n\
             endmodule\n",
            "f",
        );
        assert!(
            d.iter()
                .all(|x| !x.rule.contains("-E") && x.rule != "HDL-W03"),
            "{d:?}"
        );
    }
}
