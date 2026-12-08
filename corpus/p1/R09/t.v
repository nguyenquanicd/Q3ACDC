// R09: two control bits synchronized separately reconverge in the destination
module t (input clk_a, input clk_b, input a_in, input b_in, output reg both);
  reg a, b, a1, a2, b1, b2;
  always @(posedge clk_a) begin a <= a_in; b <= b_in; end
  always @(posedge clk_b) begin a1 <= a; a2 <= a1; b1 <= b; b2 <= b1; end
  always @(posedge clk_b) both <= a2 & b2;
endmodule
