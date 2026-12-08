// R13: reset 4-bit gray pointer synchronized bit-by-bit: coherency proven formally
module t (input clk_a, input clk_b, input rst_n, input inc, output reg [3:0] q2);
  reg [3:0] bin, gray, q1;
  wire [3:0] bn = bin + inc;
  always @(posedge clk_a or negedge rst_n)
    if (!rst_n) begin bin <= 4'd0; gray <= 4'd0; end
    else begin bin <= bn; gray <= bn ^ (bn >> 1); end
  always @(posedge clk_b) begin q1 <= gray; q2 <= q1; end
endmodule
