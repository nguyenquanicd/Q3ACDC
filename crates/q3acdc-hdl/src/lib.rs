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
mod frontend_tests;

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

    fn errors(d: &[Diag]) -> Vec<&Diag> {
        d.iter()
            .filter(|x| x.severity == q3acdc_text::Severity::Error)
            .collect()
    }

    /// Constant value of `name[0..w]` driven by `assign`s (None if a bit is not constant).
    fn const_val(m: &q3acdc_netlist::Module, name: &str, w: usize) -> Option<u64> {
        let mut v = 0u64;
        for i in 0..w {
            let a = m.assigns.iter().find(|a| {
                matches!(&a.lhs, q3acdc_netlist::Expr::Ref { name: n, sel, .. }
                    if &**n == name && matches!(sel, q3acdc_netlist::Sel::Bit(b) if *b == i as i64))
            })?;
            match &a.rhs {
                q3acdc_netlist::Expr::Const { bits, .. } => {
                    if bits == &[true] {
                        v |= 1 << i;
                    }
                }
                _ => return None,
            }
        }
        Some(v)
    }

    #[test]
    fn f1_size_cast_by_constant_expression() {
        let (m, d) = lower(
            "module t(input wire clk, input wire [3:0] a, output logic [3:0] y, output logic [3:0] z, output logic [5:0] c);\n\
               logic [3:0] w;\n\
               assign w = $bits(w)'(a + 1);\n\
               localparam int W = 3;\n\
               always_ff @(posedge clk) y <= (W + 1)'(a);\n\
               assign z = $bits(z)'(32'd9);\n\
               assign c = (W)'(5'h1f);\n\
             endmodule\n",
            "t",
        );
        assert!(errors(&d).is_empty(), "{d:?}");
        assert_eq!(const_val(&m[0], "z", 4), Some(9));
        assert_eq!(const_val(&m[0], "c", 6), Some(7));
    }

    #[test]
    fn f2_unpacked_size_and_parameter_arrays() {
        let (m, d) = lower(
            "module t(input wire clk, input wire [3:0] a, input wire [1:0] s, output logic [3:0] y, output logic [3:0] k, output logic [3:0] u);\n\
               logic [3:0] mem [4];\n\
               localparam logic [3:0] T [2] = '{4'd1, 4'd2};\n\
               localparam logic [3:0] R [1:0] = '{4'd1, 4'd2};\n\
               localparam int D [3] = '{default: 6};\n\
               always_ff @(posedge clk) begin mem[s] <= a; y <= mem[0] ^ T[s[0]]; end\n\
               assign k = T[1] + R[1];\n\
               assign u = 4'(D[2]);\n\
             endmodule\n",
            "t",
        );
        assert!(errors(&d).is_empty(), "{d:?}");
        assert_eq!(inst(&m[0], "mem[3][0]").type_name, "q3_dffe");
        // T[1] = 2 (left bound first), R[1] = 1
        assert_eq!(const_val(&m[0], "k", 4), Some(3));
        assert_eq!(const_val(&m[0], "u", 4), Some(6));
    }

    #[test]
    fn f3_block_local_declarations() {
        let (m, d) = lower(
            "module t(input wire clk, input wire [3:0] a, output logic [3:0] y, output logic [3:0] q);\n\
               always_comb begin\n\
                 logic [3:0] t;\n\
                 t = a;\n\
                 y = t;\n\
               end\n\
               always_ff @(posedge clk) begin : b\n\
                 logic [3:0] r = a;\n\
                 automatic int i;\n\
                 q <= r;\n\
               end\n\
             endmodule\n",
            "t",
        );
        assert!(errors(&d).is_empty(), "{d:?}");
        let m = &m[0];
        assert!(m.nets.iter().any(|n| &*n.name == "$blk3.t"), "{:?}", m.nets);
        assert_eq!(inst(m, "q[2]").type_name, "q3_dff");
        assert_eq!(inst(m, "b.r[2]").type_name, "q3_dff");
    }

    #[test]
    fn f4_return_leaves_the_function() {
        let src = |arg: &str| {
            format!(
                "module t(output logic [3:0] y);\n\
                   function automatic logic [3:0] f(input logic [3:0] x);\n\
                     for (int i = 0; i < 4; i++) begin\n\
                       if (x[i]) return 4'(i);\n\
                     end\n\
                     return 4'hF;\n\
                   endfunction\n\
                   function automatic logic [3:0] g(input logic [3:0] x);\n\
                     g = x;\n\
                     return g;\n\
                   endfunction\n\
                   assign y = f({arg}) ^ g(4'd0);\n\
                 endmodule\n"
            )
        };
        for (arg, want) in [("4'b0100", 2), ("4'b0110", 1), ("4'b0000", 15)] {
            let (m, d) = lower(&src(arg), "t");
            assert!(errors(&d).is_empty(), "{d:?}");
            assert_eq!(const_val(&m[0], "y", 4), Some(want), "f({arg})");
        }
    }

    #[test]
    fn f5_variable_base_part_select_on_the_left() {
        for body in [
            "always_comb begin r = '0; r[s*2 +: 2] = a[1:0]; end",
            "always_comb begin r = '0; r[s*2+1 -: 2] = a[1:0]; end",
        ] {
            let (m, d) = lower(
                &format!(
                    "module t(input wire [3:0] a, input wire [1:0] s, output logic [7:0] r);\n{body}\nendmodule\n"
                ),
                "t",
            );
            assert!(errors(&d).is_empty(), "{d:?}");
            // every bit of r is driven (a decoder, no latch)
            assert!(!d.iter().any(|x| x.rule == "HDL-W03"), "{d:?}");
            assert_eq!(m[0].assigns.len(), 8, "{body}");
        }
        let (m, d) = lower(
            "module t(input wire clk, input wire [3:0] a, input wire [1:0] s, output logic [7:0] r);\n\
               always_ff @(posedge clk) r[s*2 +: 2] <= a[1:0];\n\
             endmodule\n",
            "t",
        );
        assert!(errors(&d).is_empty(), "{d:?}");
        assert_eq!(inst(&m[0], "r[7]").type_name, "q3_dffe");
    }

    #[test]
    fn f6_generate_case() {
        let (m, d) = lower(
            "module t(input wire clk, input wire [3:0] a, output logic [3:0] y);\n\
               localparam int P = 1;\n\
               for (genvar i = 0; i < 4; i++) begin : gl\n\
                 case (i)\n\
                   0, 1: begin : lo assign y[i] = a[i]; end\n\
                   2: assign y[i] = ~a[i];\n\
                   default: begin : hi logic q; always_ff @(posedge clk) q <= a[i]; assign y[i] = q; end\n\
                 endcase\n\
               end\n\
               case (P) 0: begin : g0 end default: begin : gd logic z; assign z = a[0]; end endcase\n\
             endmodule\n",
            "t",
        );
        assert!(errors(&d).is_empty(), "{d:?}");
        assert_eq!(inst(&m[0], "gl[3].hi.q").type_name, "q3_dff");
        assert!(m[0].nets.iter().any(|n| &*n.name == "gd.z"));
    }

    #[test]
    fn f7_typed_loop_variables() {
        let (_m, d) = lower(
            "module t(input wire clk, input wire [3:0] a, output logic [3:0] y);\n\
               logic [3:0] r; int unsigned u; integer unsigned v;\n\
               always_comb begin\n\
                 r = '0;\n\
                 for (int unsigned i = 0; i < 4; i++) r[i] = a[3-i];\n\
                 for (bit [2:0] j = 0; j < 2; j++) r[j] = 1'b0;\n\
               end\n\
               for (int unsigned g = 0; g < 4; g++) begin : gl\n\
                 always_ff @(posedge clk) y[g] <= r[g];\n\
               end\n\
             endmodule\n",
            "t",
        );
        assert!(errors(&d).is_empty(), "{d:?}");
    }

    #[test]
    fn f8_attribute_values() {
        let none = |_: &str, _: &str| None;
        let (f, d) = parse_rtl(
            "t.v",
            "module t(input wire clk, input wire a, output logic y);\n\
               (* async_reg = \"true\" *) logic [1:0] sy;\n\
               (* a = 1, b *) logic z;\n\
               (* keep = 2 * 3 *) logic w;\n\
               always_ff @(posedge clk) sy <= {sy[0], a};\n\
               assign y = sy[1];\n\
             endmodule\n",
            &[],
            &none,
        );
        assert!(d.is_empty(), "{d:?}");
        let at = &f.modules[0].attrs;
        assert!(at.contains(&("sy".into(), "async_reg".into(), "true".into())));
        assert!(at.contains(&("z".into(), "a".into(), "1".into())));
        assert!(at.contains(&("z".into(), "b".into(), String::new())));
    }

    #[test]
    fn f9_elaboration_tasks() {
        let src = |p: u32| {
            format!(
                "module t(input wire clk, input wire a, output logic y);\n\
                   localparam int P = {p};\n\
                   if (P != 4) begin : g $error(\"bad P = %0d\", P); end\n\
                   if (P == 5) begin : f $fatal(1, \"fatal\"); end\n\
                   if (P == 6) $warning(\"warn %0d\", P);\n\
                   else if (P == 7) $info(\"info\");\n\
                   always_ff @(posedge clk) y <= a;\n\
                 endmodule\n"
            )
        };
        let rules = |p| {
            let (_, d) = lower(&src(p), "t");
            let mut v: Vec<(&str, String)> =
                d.iter().map(|x| (x.rule, x.message.clone())).collect();
            v.sort();
            v
        };
        assert!(rules(4).is_empty());
        assert_eq!(rules(3), vec![("HDL-E05", "$error: bad P = 3".to_string())]);
        assert_eq!(rules(5).len(), 2);
        let w = rules(6);
        assert_eq!(w[1], ("HDL-W09", "warn 6".to_string()));
        assert!(rules(7).iter().any(|x| x.0 == "HDL-I02"));
    }

    #[test]
    fn f10_simulation_only_code_is_left_out() {
        let (_m, d) = lower(
            "module t(input wire clk, input wire [3:0] a, output logic [3:0] y);\n\
               function automatic logic [3:0] h(input string x); h = 4'd0; endfunction\n\
               function automatic logic [3:0] k(input logic [3:0] x); wait (x) x = x - 1; k = x; endfunction\n\
               function automatic logic [3:0] ok(input logic [3:0] x); ok = x; endfunction\n\
               logic c; string s;\n\
               initial begin c = 0; @(posedge clk); repeat (3) #1; fork #1 c = 1; join $display(\"x\"); end\n\
               always begin #5 c = ~c; end\n\
               always #1ns c = ~c;\n\
               always_ff @(posedge clk) y <= a;\n\
             endmodule\n",
            "t",
        );
        assert!(errors(&d).is_empty(), "{d:?}");
        let mut w: Vec<(&str, Vec<String>)> = d
            .iter()
            .filter(|x| x.rule.starts_with("HDL-W1"))
            .map(|x| (x.rule, x.objects.clone()))
            .collect();
        w.sort();
        assert_eq!(
            w,
            vec![
                ("HDL-W10", vec!["always".to_string()]),
                ("HDL-W10", vec!["always".to_string()]),
                ("HDL-W10", vec!["initial".to_string()]),
                ("HDL-W11", vec!["h".to_string()]),
                ("HDL-W11", vec!["k".to_string()]),
            ]
        );
        // a called non-synthesizable function reports its error
        let (_m, d) = lower(
            "module t(input wire [3:0] a, output logic [3:0] y);\n\
               function automatic logic [3:0] k(input logic [3:0] x); wait (x) x = x - 1; k = x; endfunction\n\
               assign y = k(a) | k(a);\n\
             endmodule\n",
            "t",
        );
        let e = errors(&d);
        assert_eq!(e.len(), 1, "{d:?}");
        assert_eq!((e[0].rule, e[0].loc.line), ("HDL-E02", 2));
    }

    #[test]
    fn f11_recovery_keeps_procedural_context() {
        let none = |_: &str, _: &str| None;
        let (_f, d) = parse_rtl(
            "t.v",
            "module t(input wire clk, input wire [3:0] a, input wire [1:0] s, output logic [3:0] y);\n\
               logic [3:0] w;\n\
               always_comb begin\n\
                 w = a + ;\n\
                 case (s)\n\
                   2'd0: w = a;\n\
                   2'd1: begin wait (a) w = a; w = ~a; end\n\
                   2'd2 w = a;\n\
                   default: w = ~a;\n\
                 endcase\n\
                 if (s[0]) disable g; else w = 2;\n\
                 if (s[1] +) begin w = 1; end else begin w = 2; end\n\
                 w = w + 1;\n\
               end\n\
               always_ff @(posedge clk) y <= w;\n\
             endmodule\n",
            &[],
            &none,
        );
        let mut lines: Vec<u32> = d.iter().map(|x| x.loc.line).collect();
        lines.sort();
        assert_eq!(lines, vec![4, 7, 8, 11, 12], "{d:?}");
        assert!(!d.iter().any(|x| x.message.contains("generate")), "{d:?}");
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
