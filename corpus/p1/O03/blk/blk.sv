// O03 block (plan 0.4 C): its outputs are declared in their capture domains
module blk (input logic clk_a, input logic clk_b, input logic din_a, input logic din_b,
            output logic q_a, output logic [1:0] q_b);
  logic a_r;
  always_ff @(posedge clk_a) a_r <= din_a;
  logic [1:0] b_r;
  always_ff @(posedge clk_b) b_r <= {b_r[0], din_b};
  assign q_a = a_r;
  assign q_b = b_r;
endmodule
