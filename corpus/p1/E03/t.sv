// E01..E07 (plan 0.4 A3): two 2-flop synchronizers, one per direction, and a
// registered path inside each domain (see the case_*.q3acdc manifests)
module t(input wire clk_a, input wire clk_b, input wire din_a, input wire din_b,
         output wire qa, output wire qb);
  logic a_q, a_p, as1, as2;
  always_ff @(posedge clk_a) begin
    a_q <= din_a; a_p <= a_q ^ as2; as1 <= b_q; as2 <= as1;
  end
  logic b_q, b_p, bs1, bs2;
  always_ff @(posedge clk_b) begin
    b_q <= din_b; b_p <= b_q ^ bs2; bs1 <= a_q; bs2 <= bs1;
  end
  assign qa = a_p;
  assign qb = b_p;
endmodule
