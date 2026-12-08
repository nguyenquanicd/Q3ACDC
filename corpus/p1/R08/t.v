// R08: data-hold capture whose enable is a destination-domain input, not a synchronized signal
module t (input clk_a, input clk_b, input en_b, input [1:0] d, output reg [1:0] q);
  reg [1:0] data;
  always @(posedge clk_a) data <= d;
  always @(posedge clk_b) if (en_b) q <= data;
endmodule
