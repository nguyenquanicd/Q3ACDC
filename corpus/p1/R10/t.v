// R10: gray pointer synchronized and compared in the destination: reconvergence of one gray bus is legal
module t (input clk_a, input clk_b, input req_in, input [1:0] d, output reg eq);
  reg [1:0] bin, gray, s1, s2, rp;
  wire [1:0] bn = bin + req_in;
  always @(posedge clk_a) begin bin <= bn; gray <= bn ^ (bn >> 1); end
  always @(posedge clk_b) begin s1 <= gray; s2 <= s1; rp <= d; eq <= (s2 == rp); end
endmodule
