// O02 (plan 0.4 C): q3_cdc_output_domain and INP-W03, the output port
// without a domain (see the case_*.q3acdc manifests)
module t(input wire clk_a, input wire clk_b, input wire din_a, input wire din_b,
         output wire q_a, output wire q_b, output wire q_two, output wire q_one,
         output wire q_ft, output wire q_const, output wire q_clk);
  logic a_q, a_r;
  always_ff @(posedge clk_a) begin
    a_q <= din_a; a_r <= a_q;
  end
  logic b_q;
  always_ff @(posedge clk_b) b_q <= din_b;
  assign q_a     = a_r;        // declared A: no crossing
  assign q_b     = a_r;        // declared B (wins over the A output delay): crossing
  assign q_two   = a_r ^ b_q;  // no domain, driven from A and B
  assign q_one   = b_q;        // no domain, driven from B
  assign q_ft    = din_a;      // no domain, fed through from an input of A
  assign q_const = 1'b0;       // constant: not data
  assign q_clk   = clk_a;      // forwarded clock: not data
endmodule
