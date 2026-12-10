// F05: indexed part-select with a variable base on the left-hand side,
// lowered as a decoder (each bit of r_a gets a mux on the base).
// Expected: every bit of r_a depends on a[1:0] and s; r_a[0] -> sy[0] is a
// 2FF synchronizer (S01).
module t(input wire clk_a, input wire clk_b, input wire [3:0] a, input wire [1:0] s,
         output logic y);
  logic [7:0] r, r_a;
  always_comb begin
    r = '0;
    r[s*2 +: 2] = a[1:0];
  end
  always_ff @(posedge clk_a) r_a <= r;
  logic [1:0] sy;
  always_ff @(posedge clk_b) sy <= {sy[0], r_a[0]};
  assign y = sy[1];
endmodule
