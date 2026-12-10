// F01: size cast by a constant expression: $bits(x)'(e), (expr)'(e).
// Expected: r_a[0] -> sy[0] is a 2FF synchronizer (S01).
module t(input wire clk_a, input wire clk_b, input wire [3:0] a, input wire [1:0] s,
         output logic y);
  localparam int W = 3;
  logic [3:0] r_a, w;
  assign w = $bits(w)'(a + 1);
  always_ff @(posedge clk_a) r_a <= (W + 1)'(w) ^ (W)'(s) ^ $bits(r_a)'(32'd1);
  logic [1:0] sy;
  always_ff @(posedge clk_b) sy <= {sy[0], r_a[0]};
  assign y = sy[1];
endmodule
