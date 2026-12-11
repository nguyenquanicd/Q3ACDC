// E05 (plan 0.4 A3): data-hold capture (2-phase handshake) whose qualifier
// is the third flop of a 3-flop synchronizer (latency 3; see the case_*.q3acdc manifests)
module t(input wire clk_a, input wire clk_b, input wire go, input wire din,
         output logic q);
  logic req_a, d_a;
  always_ff @(posedge clk_a) if (go) begin req_a <= ~req_a; d_a <= din; end
  logic s1, s2, s3, ack_b;
  always_ff @(posedge clk_b) begin s1 <= req_a; s2 <= s1; s3 <= s2; end
  always_ff @(posedge clk_b) if (s3 != ack_b) begin q <= d_a; ack_b <= s3; end
endmodule
