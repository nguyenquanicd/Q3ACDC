// W01: waivers (one used, one stale); a waived error no longer fails the run
module t (input clk_a, input clk_b, input [3:0] d, output reg [3:0] q);
  reg [3:0] a;
  always @(posedge clk_a) a <= d + 4'd1;
  always @(posedge clk_b) q <= a & 4'b1010;
endmodule
