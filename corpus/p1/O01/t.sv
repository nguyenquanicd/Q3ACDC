// O01 (plan 0.4 C): output ports with a declared domain (set_output_delay
// -clock) are destinations in that domain; see the case_*.q3acdc manifests
module t(input wire clk_a, input wire clk_b, input wire din_a, input wire din_b,
         output wire q_own, output wire q_x, output wire q_mix, output wire q_sync,
         output wire q_div, output wire q_free);
  logic a_q, a_r, div;
  always_ff @(posedge clk_a) begin
    a_q <= din_a; a_r <= a_q; div <= ~div;  // div: clock A2 (A / 2)
  end
  logic b_q, bs1, bs2;
  always_ff @(posedge clk_b) begin
    b_q <= din_b; bs1 <= a_q; bs2 <= bs1;
  end
  assign q_own  = a_r;        // A flop into an A port: no crossing
  assign q_x    = a_r;        // A flop into a B port: crossing
  assign q_mix  = a_r & b_q;  // A and B into a B port: crossing from A only
  assign q_sync = bs2;        // synchronizer output into a B port: no crossing
  assign q_div  = a_r;        // A into a divided A clock: synchronous, other ratio
  assign q_free = b_q;        // no output delay
endmodule
